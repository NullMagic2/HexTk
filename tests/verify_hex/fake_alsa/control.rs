//! Module: hex_toolkit.tests.fake_alsa.control
//! Purpose: Model a fake ALSA control card: elements, values, TLV, locks, events and PCM queries.
//! Created: 2026-11-25
//! Architecture: CardState is shared by every control node and foreign client of one card, so a
//! write through one client queues events for the others (Linux v6.12 control.c: per-file
//! queues coalesced by numid, ELEM_WRITE change detection, LOCK/UNLOCK owners per open file).
//! Value range checks follow CONFIG_SND_CTL_INPUT_VALIDATION; read-only open mode is not
//! enforced (the kernel does not either). Channel-map elements follow pcm_lib.c chmap controls.

use super::abi::*;
use super::card::FakeCardIdentity;
use super::pcm::FakePcm;
use super::{CallLog, FakeCall, FakeFault, FaultTable, errno};
use hex_toolkit::AudioPcmDirection;
use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Mutex, MutexGuard};

/// Queued events per client beyond the per-numid coalescing; extra events are counted, dropped.
const EVENT_QUEUE_LIMIT: usize = 256;
const TLV_WORD_BYTES: usize = INT_BYTES;
const FIRST_NUMID: u32 = 1;
const UNLOCKED_OWNER: i32 = -1;

#[derive(Clone, Debug, Eq, PartialEq)]
enum ElementKind {
    Boolean,
    Integer { min: i64, max: i64, step: i64 },
    Integer64 { min: i64, max: i64, step: i64 },
    Enumerated(Vec<String>),
    Bytes,
    Iec958,
}

/// A channel-map element bound to its PCM endpoint and its fixed maps (SNDRV_CHMAP_* values).
#[derive(Clone)]
struct ChannelMapSource {
    pcm: FakePcm,
    maps: Vec<Vec<i64>>,
}

/// One element description for the builder; constructors set readable and writable access.
#[derive(Clone)]
pub struct FakeElement {
    iface: i32,
    device: u32,
    subdevice: u32,
    name: String,
    index: u32,
    kind: ElementKind,
    count: usize,
    access: u32,
    values: Vec<i64>,
    bytes: Vec<u8>,
    tlv: Option<Vec<u32>>,
    channel_map: Option<ChannelMapSource>,
}

impl FakeElement {
    fn new(name: &str, kind: ElementKind, count: usize, initial: i64) -> Self {
        Self {
            iface: IFACE_MIXER,
            device: 0,
            subdevice: 0,
            name: name.to_owned(),
            index: 0,
            kind,
            count,
            access: ACCESS_READ | ACCESS_WRITE,
            values: vec![initial; count],
            bytes: Vec::new(),
            tlv: None,
            channel_map: None,
        }
    }

    pub fn boolean(name: &str, count: usize) -> Self {
        Self::new(name, ElementKind::Boolean, count, 0)
    }

    pub fn integer(name: &str, count: usize, min: i64, max: i64, step: i64) -> Self {
        Self::new(name, ElementKind::Integer { min, max, step }, count, min)
    }

    pub fn integer64(name: &str, count: usize, min: i64, max: i64, step: i64) -> Self {
        Self::new(name, ElementKind::Integer64 { min, max, step }, count, min)
    }

    pub fn enumerated(name: &str, count: usize, items: &[&str]) -> Self {
        let items = items.iter().map(|item| (*item).to_owned()).collect();
        Self::new(name, ElementKind::Enumerated(items), count, 0)
    }

    pub fn bytes(name: &str, count: usize) -> Self {
        let mut element = Self::new(name, ElementKind::Bytes, count, 0);
        element.bytes = vec![0; count];
        element
    }

    pub fn iec958(name: &str) -> Self {
        let mut element = Self::new(name, ElementKind::Iec958, 1, 0);
        element.bytes = vec![0; IEC958_BYTES];
        element
    }

    /// A PCM channel-map element (pcm_lib.c): PCM interface, device, substream index 0.
    pub(crate) fn channel_map(pcm: FakePcm, maps: &[&[i64]], writable: bool) -> Self {
        let endpoint = pcm.endpoint();
        let name = match endpoint.direction {
            AudioPcmDirection::Playback => "Playback Channel Map",
            AudioPcmDirection::Capture => "Capture Channel Map",
        };
        let count = maps.iter().map(|map| map.len()).max().unwrap_or(1);
        let mut element = Self::integer(name, count, 0, CHMAP_POSITION_LAST, 0).interface(
            IFACE_PCM,
            endpoint.device_index,
            0,
        );
        element.access = ACCESS_READ | ACCESS_TLV_READ | ACCESS_VOLATILE | ACCESS_TLV_CALLBACK;
        if writable {
            element.access |= ACCESS_WRITE;
        }
        element.channel_map = Some(ChannelMapSource {
            pcm,
            maps: maps.iter().map(|map| map.to_vec()).collect(),
        });
        element
    }

    pub fn interface(mut self, iface: i32, device: u32, index: u32) -> Self {
        self.iface = iface;
        self.device = device;
        self.index = index;
        self
    }

    pub fn subdevice(mut self, subdevice: u32) -> Self {
        self.subdevice = subdevice;
        self
    }

    /// Replace the access flags (ACCESS_* from abi).
    pub fn access(mut self, access: u32) -> Self {
        self.access = access;
        self
    }

    /// Attach TLV words and advertise TLV_READ.
    pub fn tlv(mut self, words: Vec<u32>) -> Self {
        self.tlv = Some(words);
        self.access |= ACCESS_TLV_READ;
        self
    }

    pub fn values(mut self, values: &[i64]) -> Self {
        self.values = values.to_vec();
        self
    }

    pub fn byte_values(mut self, bytes: &[u8]) -> Self {
        self.bytes[..bytes.len()].copy_from_slice(bytes);
        self
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    fn kind_code(&self) -> i32 {
        match self.kind {
            ElementKind::Boolean => ELEM_TYPE_BOOLEAN,
            ElementKind::Integer { .. } => ELEM_TYPE_INTEGER,
            ElementKind::Integer64 { .. } => ELEM_TYPE_INTEGER64,
            ElementKind::Enumerated(_) => ELEM_TYPE_ENUMERATED,
            ElementKind::Bytes => ELEM_TYPE_BYTES,
            ElementKind::Iec958 => ELEM_TYPE_IEC958,
        }
    }
}

/// sound/tlv.h item builders; dB values are in hundredths of a dB.
pub struct FakeTlv;

impl FakeTlv {
    fn item(kind: u32, payload: &[u32]) -> Vec<u32> {
        let mut words = vec![kind, (payload.len() * TLV_WORD_BYTES) as u32];
        words.extend_from_slice(payload);
        words
    }

    pub fn db_scale(minimum: i32, step: u32, mute: bool) -> Vec<u32> {
        let flags = if mute { TLV_DB_SCALE_MUTE } else { 0 };
        Self::item(TLV_DB_SCALE, &[minimum as u32, step | flags])
    }

    pub fn db_minmax(minimum: i32, maximum: i32, mute: bool) -> Vec<u32> {
        let kind = if mute {
            TLV_DB_MINMAX_MUTE
        } else {
            TLV_DB_MINMAX
        };
        Self::item(kind, &[minimum as u32, maximum as u32])
    }

    pub fn db_linear(minimum: i32, maximum: i32) -> Vec<u32> {
        Self::item(TLV_DB_LINEAR, &[minimum as u32, maximum as u32])
    }

    /// DB_RANGE: (first raw, last raw, nested dB item) triples.
    pub fn db_range(ranges: &[(u32, u32, Vec<u32>)]) -> Vec<u32> {
        let mut payload = Vec::new();
        for (first, last, item) in ranges {
            payload.extend_from_slice(&[*first, *last]);
            payload.extend_from_slice(item);
        }
        Self::item(TLV_DB_RANGE, &payload)
    }

    pub fn container(items: &[Vec<u32>]) -> Vec<u32> {
        let payload: Vec<u32> = items.iter().flatten().copied().collect();
        Self::item(TLV_CONTAINER, &payload)
    }
}

struct Slot {
    numid: u32,
    element: FakeElement,
    owner: Option<u64>,
}

struct Client {
    id: u64,
    pid: i32,
    subscribed: bool,
    events: VecDeque<(u32, [u8; ELEM_ID_BYTES])>,
    overflow: usize,
}

/// Everything the control nodes, foreign clients and the test share for one card.
pub(crate) struct CardState {
    pub(crate) index: u32,
    pub(crate) identity: FakeCardIdentity,
    pub(crate) protocol: u32,
    slots: Vec<Slot>,
    next_numid: u32,
    clients: Vec<Client>,
    next_client: u64,
    pub(crate) pcms: Vec<FakePcm>,
    pub(crate) disconnected: bool,
    pub(crate) faults: FaultTable,
    pub(crate) calls: CallLog,
}

impl CardState {
    pub(crate) fn new(index: u32, identity: FakeCardIdentity, pcms: Vec<FakePcm>) -> Self {
        Self {
            index,
            identity,
            protocol: CONTROL_PROTOCOL,
            slots: Vec::new(),
            next_numid: FIRST_NUMID,
            clients: Vec::new(),
            next_client: 0,
            pcms,
            disconnected: false,
            faults: FaultTable::default(),
            calls: CallLog::default(),
        }
    }

    pub(crate) fn add(&mut self, element: FakeElement) -> u32 {
        let numid = self.next_numid;
        self.next_numid += 1;
        self.slots.push(Slot {
            numid,
            element,
            owner: None,
        });
        numid
    }

    fn register(&mut self, pid: i32) -> u64 {
        let id = self.next_client;
        self.next_client += 1;
        self.clients.push(Client {
            id,
            pid,
            subscribed: false,
            events: VecDeque::new(),
            overflow: 0,
        });
        id
    }

    /// snd_ctl_release: the client's queue goes away and its locks are released.
    fn unregister(&mut self, id: u64) {
        self.clients.retain(|client| client.id != id);
        for slot in &mut self.slots {
            if slot.owner == Some(id) {
                slot.owner = None;
            }
        }
    }

    pub(crate) fn slot_index(&self, name: &str) -> usize {
        self.slots
            .iter()
            .position(|slot| slot.element.name == name)
            .unwrap_or_else(|| panic!("no fake element named {name}"))
    }

    pub(crate) fn numid(&self, name: &str) -> u32 {
        self.slots[self.slot_index(name)].numid
    }

    pub(crate) fn values(&self, name: &str) -> Vec<i64> {
        self.slots[self.slot_index(name)].element.values.clone()
    }

    pub(crate) fn owner_pid(&self, name: &str) -> Option<i32> {
        let owner = self.slots[self.slot_index(name)].owner?;
        self.clients
            .iter()
            .find(|client| client.id == owner)
            .map(|client| client.pid)
    }

    /// A hardware-side value change; VALUE is notified unless the element is VOLATILE.
    pub(crate) fn set_values(&mut self, name: &str, values: &[i64]) {
        let index = self.slot_index(name);
        self.slots[index].element.values = values.to_vec();
        if self.slots[index].element.access & ACCESS_VOLATILE == 0 {
            self.notify(index, EVENT_MASK_VALUE);
        }
    }

    /// Toggle ACCESS_INACTIVE and notify INFO, as snd_ctl_activate_id does.
    pub(crate) fn set_inactive(&mut self, name: &str, inactive: bool) {
        let index = self.slot_index(name);
        let element = &mut self.slots[index].element;
        if inactive {
            element.access |= ACCESS_INACTIVE;
        } else {
            element.access &= !ACCESS_INACTIVE;
        }
        self.notify(index, EVENT_MASK_INFO);
    }

    pub(crate) fn set_tlv(&mut self, name: &str, words: Vec<u32>) {
        let index = self.slot_index(name);
        self.slots[index].element.tlv = Some(words);
        self.notify(index, EVENT_MASK_TLV);
    }

    pub(crate) fn remove(&mut self, name: &str) {
        let index = self.slot_index(name);
        self.notify(index, EVENT_MASK_REMOVE);
        self.slots.remove(index);
    }

    pub(crate) fn notify_name(&mut self, name: &str, mask: u32) {
        let index = self.slot_index(name);
        self.notify(index, mask);
    }

    /// snd_ctl_notify: every subscribed client queues or ORs into its event for this numid.
    fn notify(&mut self, slot: usize, mask: u32) {
        let mut id = [0u8; ELEM_ID_BYTES];
        write_id(&mut id, 0, &self.slots[slot]);
        let numid = self.slots[slot].numid;
        for client in self.clients.iter_mut().filter(|client| client.subscribed) {
            if let Some(event) = client
                .events
                .iter_mut()
                .find(|(_, queued)| get_u32(queued, ELEM_ID_NUMID) == numid)
            {
                event.0 |= mask;
            } else if client.events.len() < EVENT_QUEUE_LIMIT {
                client.events.push_back((mask, id));
            } else {
                client.overflow += 1;
            }
        }
    }

    pub(crate) fn clients(&self) -> usize {
        self.clients.len()
    }

    pub(crate) fn queued_events(&self) -> usize {
        self.clients.iter().map(|client| client.events.len()).sum()
    }

    pub(crate) fn overflowed_events(&self) -> usize {
        self.clients.iter().map(|client| client.overflow).sum()
    }

    fn find(&self, record: &[u8], offset: usize) -> Result<usize, i32> {
        let numid = get_u32(record, offset + ELEM_ID_NUMID);
        let found = if numid != 0 {
            self.slots.iter().position(|slot| slot.numid == numid)
        } else {
            let name = get_text(record, offset + ELEM_ID_NAME, ELEM_ID_NAME_BYTES);
            self.slots.iter().position(|slot| {
                let element = &slot.element;
                element.iface == get_i32(record, offset + ELEM_ID_IFACE)
                    && element.device == get_u32(record, offset + ELEM_ID_DEVICE)
                    && element.subdevice == get_u32(record, offset + ELEM_ID_SUBDEVICE)
                    && element.index == get_u32(record, offset + ELEM_ID_INDEX)
                    && element.name.as_bytes() == name.as_slice()
            })
        };
        found.ok_or(ENOENT)
    }
}

fn write_id(record: &mut [u8], offset: usize, slot: &Slot) {
    let element = &slot.element;
    put_u32(record, offset + ELEM_ID_NUMID, slot.numid);
    put_i32(record, offset + ELEM_ID_IFACE, element.iface);
    put_u32(record, offset + ELEM_ID_DEVICE, element.device);
    put_u32(record, offset + ELEM_ID_SUBDEVICE, element.subdevice);
    put_text(
        record,
        offset + ELEM_ID_NAME,
        ELEM_ID_NAME_BYTES,
        &element.name,
    );
    put_u32(record, offset + ELEM_ID_INDEX, element.index);
}

/// asound.h names of the control requests the fake answers.
pub fn ctl_command_name(command: u32) -> &'static str {
    match command {
        CTL_PVERSION => "PVERSION",
        CTL_CARD_INFO => "CARD_INFO",
        CTL_ELEM_LIST => "ELEM_LIST",
        CTL_ELEM_INFO => "ELEM_INFO",
        CTL_ELEM_READ => "ELEM_READ",
        CTL_ELEM_WRITE => "ELEM_WRITE",
        CTL_ELEM_LOCK => "ELEM_LOCK",
        CTL_ELEM_UNLOCK => "ELEM_UNLOCK",
        CTL_SUBSCRIBE_EVENTS => "SUBSCRIBE_EVENTS",
        CTL_TLV_READ => "TLV_READ",
        CTL_PCM_NEXT_DEVICE => "PCM_NEXT_DEVICE",
        CTL_PCM_INFO => "PCM_INFO",
        CTL_READ_EVENTS => "READ",
        _ => "UNKNOWN",
    }
}

/// Current channel-map values (pcm_chmap_ctl_get): zeros while the PCM is closed, the map of the
/// configured channel count while open, EINVAL when none matches.
fn channel_map_values(
    source: &ChannelMapSource,
    count: usize,
    custom: Option<Vec<i64>>,
) -> Result<Vec<i64>, i32> {
    let mut values = vec![0; count];
    let Some(configured) = source.pcm.lock().open_channels() else {
        return Ok(values);
    };
    if let Some(custom) = custom {
        values[..custom.len()].copy_from_slice(&custom);
        return Ok(values);
    }
    let channels = configured.ok_or(EINVAL)?;
    let map = source
        .maps
        .iter()
        .find(|map| map.len() == channels)
        .ok_or(EINVAL)?;
    values[..map.len()].copy_from_slice(map);
    Ok(values)
}

fn channel_map_tlv(source: &ChannelMapSource) -> Vec<u32> {
    let items: Vec<Vec<u32>> = source
        .maps
        .iter()
        .map(|map| {
            let positions: Vec<u32> = map.iter().map(|position| *position as u32).collect();
            FakeTlv::item(TLV_CHMAP_FIXED, &positions)
        })
        .collect();
    FakeTlv::container(&items)
}

/// One control ioctl for a client; record is a scratch copy of the caller's bytes.
fn dispatch(card: &mut CardState, client: u64, command: u32, record: &mut [u8]) -> Result<(), i32> {
    match command {
        CTL_PVERSION => put_u32(record, 0, card.protocol),
        CTL_CARD_INFO => {
            let identity = &card.identity;
            put_i32(record, CARD_INFO_CARD, card.index as i32);
            put_text(record, CARD_INFO_ID, CARD_INFO_ID_BYTES, &identity.id);
            put_text(
                record,
                CARD_INFO_DRIVER,
                CARD_INFO_DRIVER_BYTES,
                &identity.driver,
            );
            put_text(record, CARD_INFO_NAME, CARD_INFO_NAME_BYTES, &identity.name);
            put_text(
                record,
                CARD_INFO_LONGNAME,
                CARD_INFO_LONGNAME_BYTES,
                &identity.long_name,
            );
            put_text(
                record,
                CARD_INFO_MIXERNAME,
                CARD_INFO_MIXERNAME_BYTES,
                &identity.mixer_name,
            );
            put_text(
                record,
                CARD_INFO_COMPONENTS,
                CARD_INFO_COMPONENTS_BYTES,
                &identity.components,
            );
        }
        CTL_ELEM_INFO => element_info(card, client, record)?,
        CTL_ELEM_READ => element_read(card, record)?,
        CTL_ELEM_WRITE => element_write(card, client, record)?,
        CTL_ELEM_LOCK => {
            let slot = card.find(record, 0)?;
            if card.slots[slot].owner.is_some() {
                return Err(EBUSY);
            }
            card.slots[slot].owner = Some(client);
        }
        CTL_ELEM_UNLOCK => {
            let slot = card.find(record, 0)?;
            match card.slots[slot].owner {
                None => return Err(EINVAL),
                Some(owner) if owner != client => return Err(EPERM),
                Some(_) => card.slots[slot].owner = None,
            }
        }
        CTL_SUBSCRIBE_EVENTS => {
            let request = get_i32(record, 0);
            let entry = card
                .clients
                .iter_mut()
                .find(|entry| entry.id == client)
                .ok_or(EBADFD)?;
            if request < 0 {
                put_i32(record, 0, i32::from(entry.subscribed));
            } else if request > 0 {
                entry.subscribed = true;
            } else {
                entry.subscribed = false;
                entry.events.clear();
            }
        }
        CTL_TLV_READ => tlv_read(card, record)?,
        CTL_PCM_NEXT_DEVICE => {
            let current = get_i32(record, 0);
            let next = card
                .pcms
                .iter()
                .map(|pcm| pcm.endpoint().device_index as i32)
                .filter(|device| *device > current)
                .min()
                .unwrap_or(-1);
            put_i32(record, 0, next);
        }
        CTL_PCM_INFO => {
            let device = get_u32(record, PCM_INFO_DEVICE);
            let stream = get_i32(record, PCM_INFO_STREAM);
            let subdevice = get_u32(record, PCM_INFO_SUBDEVICE);
            let direction = match stream {
                PCM_STREAM_PLAYBACK => AudioPcmDirection::Playback,
                PCM_STREAM_CAPTURE => AudioPcmDirection::Capture,
                _ => return Err(EINVAL),
            };
            if !card
                .pcms
                .iter()
                .any(|pcm| pcm.endpoint().device_index == device)
            {
                return Err(ENXIO);
            }
            let pcm = card
                .pcms
                .iter()
                .find(|pcm| {
                    pcm.endpoint().device_index == device && pcm.endpoint().direction == direction
                })
                .ok_or(ENOENT)?;
            let state = pcm.lock();
            if subdevice >= state.spec.subdevices {
                return Err(ENXIO);
            }
            state.fill_info(record, subdevice);
        }
        _ => return Err(ENOTTY),
    }
    Ok(())
}

fn element_info(card: &mut CardState, client: u64, record: &mut [u8]) -> Result<(), i32> {
    let slot_index = card.find(record, 0)?;
    let slot = &card.slots[slot_index];
    let element = &slot.element;
    let requested_item = get_u32(record, INFO_ENUM_ITEM);
    record[INFO_TYPE..].fill(0);
    write_id(record, 0, slot);
    put_i32(record, INFO_TYPE, element.kind_code());
    put_u32(record, INFO_COUNT, element.count as u32);
    let mut access = element.access;
    let owner = match slot.owner {
        Some(owner) => {
            access |= ACCESS_LOCK;
            if owner == client {
                access |= ACCESS_OWNER;
            }
            card.clients
                .iter()
                .find(|entry| entry.id == owner)
                .map_or(UNLOCKED_OWNER, |entry| entry.pid)
        }
        None => UNLOCKED_OWNER,
    };
    put_u32(record, INFO_ACCESS, access);
    put_i32(record, INFO_OWNER, owner);
    match &element.kind {
        ElementKind::Boolean => {
            put_i64(record, INFO_INTEGER_MIN, 0);
            put_i64(record, INFO_INTEGER_MAX, 1);
        }
        ElementKind::Integer { min, max, step } | ElementKind::Integer64 { min, max, step } => {
            put_i64(record, INFO_INTEGER_MIN, *min);
            put_i64(record, INFO_INTEGER_MAX, *max);
            put_i64(record, INFO_INTEGER_STEP, *step);
        }
        ElementKind::Enumerated(items) => {
            let item = requested_item.min(items.len() as u32 - 1);
            put_u32(record, INFO_ENUM_ITEMS, items.len() as u32);
            put_u32(record, INFO_ENUM_ITEM, item);
            put_text(
                record,
                INFO_ENUM_NAME,
                INFO_ENUM_NAME_BYTES,
                &items[item as usize],
            );
        }
        ElementKind::Bytes | ElementKind::Iec958 => {}
    }
    Ok(())
}

fn element_read(card: &mut CardState, record: &mut [u8]) -> Result<(), i32> {
    let slot_index = card.find(record, 0)?;
    let slot = &card.slots[slot_index];
    let element = &slot.element;
    if element.access & ACCESS_READ == 0 {
        return Err(EPERM);
    }
    write_id(record, 0, slot);
    let values = match &element.channel_map {
        Some(source) => {
            let custom = source.pcm.lock().channel_map.clone();
            channel_map_values(source, element.count, custom)?
        }
        None => element.values.clone(),
    };
    match element.kind {
        ElementKind::Enumerated(_) => {
            for (slot, value) in values.iter().enumerate() {
                put_u32(record, VALUE_DATA + slot * INT_BYTES, *value as u32);
            }
        }
        ElementKind::Bytes | ElementKind::Iec958 => {
            record[VALUE_DATA..VALUE_DATA + element.bytes.len()].copy_from_slice(&element.bytes);
        }
        _ => {
            for (slot, value) in values.iter().enumerate() {
                put_i64(record, VALUE_DATA + slot * LONG_BYTES, *value);
            }
        }
    }
    Ok(())
}

/// Decode and validate the written values of an element; None for byte-typed elements.
fn decode_values(element: &FakeElement, record: &[u8]) -> Result<Option<Vec<i64>>, i32> {
    let long = |slot: usize| get_i64(record, VALUE_DATA + slot * LONG_BYTES);
    let on_grid = |value: i64, min: i64, max: i64, step: i64| {
        (min..=max).contains(&value)
            && (step == 0 || (i128::from(value) - i128::from(min)) % i128::from(step) == 0)
    };
    let values: Vec<i64> = match &element.kind {
        ElementKind::Enumerated(_) => (0..element.count)
            .map(|slot| i64::from(get_u32(record, VALUE_DATA + slot * INT_BYTES)))
            .collect(),
        ElementKind::Bytes | ElementKind::Iec958 => return Ok(None),
        _ => (0..element.count).map(long).collect(),
    };
    let valid = match &element.kind {
        _ if element.channel_map.is_some() => true,
        ElementKind::Boolean => values.iter().all(|value| (0..=1).contains(value)),
        ElementKind::Integer { min, max, step } | ElementKind::Integer64 { min, max, step } => {
            values
                .iter()
                .all(|value| on_grid(*value, *min, *max, *step))
        }
        ElementKind::Enumerated(items) => {
            values.iter().all(|value| (*value as usize) < items.len())
        }
        ElementKind::Bytes | ElementKind::Iec958 => true,
    };
    if valid { Ok(Some(values)) } else { Err(EINVAL) }
}

fn element_write(card: &mut CardState, client: u64, record: &mut [u8]) -> Result<(), i32> {
    let slot_index = card.find(record, 0)?;
    let slot = &card.slots[slot_index];
    let element = &slot.element;
    if element.access & ACCESS_WRITE == 0 || slot.owner.is_some_and(|owner| owner != client) {
        return Err(EPERM);
    }
    write_id(record, 0, slot);
    let changed = match decode_values(element, record)? {
        None => {
            let length = element.bytes.len();
            let incoming = record[VALUE_DATA..VALUE_DATA + length].to_vec();
            let element = &mut card.slots[slot_index].element;
            let changed = element.bytes != incoming;
            element.bytes = incoming;
            changed
        }
        Some(values) => match &element.channel_map {
            Some(source) => {
                let mut pcm = source.pcm.lock();
                if pcm.open_channels().is_none() {
                    return Ok(());
                }
                if !matches!(
                    pcm.state(),
                    PCM_STATE_OPEN | PCM_STATE_SETUP | PCM_STATE_PREPARED
                ) {
                    return Err(EBUSY);
                }
                let changed = pcm.channel_map.as_ref() != Some(&values);
                pcm.channel_map = Some(values);
                changed
            }
            None => {
                let element = &mut card.slots[slot_index].element;
                let changed = element.values != values;
                element.values = values;
                changed
            }
        },
    };
    if changed {
        card.notify(slot_index, EVENT_MASK_VALUE);
    }
    Ok(())
}

fn tlv_read(card: &mut CardState, record: &mut [u8]) -> Result<(), i32> {
    let numid = get_u32(record, TLV_NUMID);
    let length = get_u32(record, TLV_LENGTH) as usize;
    if numid == 0 || length < TLV_HEADER_BYTES {
        return Err(EINVAL);
    }
    let slot = card
        .slots
        .iter()
        .find(|slot| slot.numid == numid)
        .ok_or(ENOENT)?;
    let element = &slot.element;
    if element.access & ACCESS_TLV_READ == 0 {
        return Err(ENXIO);
    }
    let words = match (&element.channel_map, &element.tlv) {
        (Some(source), _) => channel_map_tlv(source),
        (None, Some(words)) => words.clone(),
        (None, None) => return Err(ENXIO),
    };
    let bytes = words.len() * TLV_WORD_BYTES;
    if length < bytes || TLV_HEADER_BYTES + bytes > record.len() {
        return Err(ENOMEM);
    }
    for (index, word) in words.iter().enumerate() {
        put_u32(record, TLV_HEADER_BYTES + index * TLV_WORD_BYTES, *word);
    }
    Ok(())
}

fn element_list(card: &mut CardState, record: &mut [u8], ids: &mut [u8]) -> Result<(), i32> {
    let space = get_u32(record, LIST_SPACE) as usize;
    let offset = get_u32(record, LIST_OFFSET) as usize;
    put_u32(record, LIST_COUNT, card.slots.len() as u32);
    put_u32(record, LIST_USED, 0);
    if space == 0 {
        return Ok(());
    }
    let mut used = 0;
    for slot in card
        .slots
        .iter()
        .skip(offset)
        .take(space.min(ids.len() / ELEM_ID_BYTES))
    {
        write_id(ids, used * ELEM_ID_BYTES, slot);
        used += 1;
    }
    put_u32(record, LIST_USED, used as u32);
    Ok(())
}

fn read_events(card: &mut CardState, client: u64, buffer: &mut [u8]) -> Result<usize, i32> {
    let entry = card
        .clients
        .iter_mut()
        .find(|entry| entry.id == client)
        .ok_or(EBADFD)?;
    if !entry.subscribed {
        return Err(EBADFD);
    }
    if buffer.len() < EVENT_BYTES {
        return Err(EINVAL);
    }
    if entry.events.is_empty() {
        return Err(EAGAIN);
    }
    let mut written = 0;
    while written + EVENT_BYTES <= buffer.len() {
        let Some((mask, id)) = entry.events.pop_front() else {
            break;
        };
        put_i32(buffer, written + EVENT_TYPE, EVENT_ELEM);
        put_u32(buffer, written + EVENT_MASK, mask);
        buffer[written + EVENT_ID..written + EVENT_BYTES].copy_from_slice(&id);
        written += EVENT_BYTES;
    }
    Ok(written)
}

/// One open control file of a card: a node for the library or a foreign test client.
struct ControlClient {
    card: Arc<Mutex<CardState>>,
    id: u64,
}

impl ControlClient {
    fn open(card: &Arc<Mutex<CardState>>, pid: i32) -> io::Result<Self> {
        let mut state = lock(card);
        if state.disconnected {
            return Err(errno(ENODEV));
        }
        let id = state.register(pid);
        Ok(Self {
            card: card.clone(),
            id,
        })
    }

    /// Run one call with fault handling and logging; work returns the summary on success.
    fn call(
        &self,
        command: u32,
        record: &mut [u8],
        work: impl FnOnce(&mut CardState, u64, &mut [u8]) -> Result<String, i32>,
    ) -> Result<(), i32> {
        let gate = lock(&self.card).faults.take_gate(command);
        if let Some(gate) = gate {
            gate.hold();
        }
        let mut card = lock(&self.card);
        let fault = card.faults.take(command);
        let result = match fault {
            Some(FakeFault::Errno(code)) => Err(code),
            _ if card.disconnected => Err(ENODEV),
            Some(FakeFault::Disconnect) => {
                card.disconnected = true;
                Err(ENODEV)
            }
            _ => {
                let mut scratch = record.to_vec();
                match work(&mut card, self.id, &mut scratch) {
                    Ok(summary) => {
                        record.copy_from_slice(&scratch);
                        match fault {
                            Some(FakeFault::Corrupt(corrupt)) => {
                                corrupt(record);
                                Ok(summary)
                            }
                            Some(FakeFault::ErrnoAfter(code)) => Err(code),
                            _ => Ok(summary),
                        }
                    }
                    Err(code) => Err(code),
                }
            }
        };
        let detail = match &result {
            Ok(summary) => summary.clone(),
            Err(code) => format!("errno {code}"),
        };
        card.calls.push(FakeCall {
            command,
            name: ctl_command_name(command),
            detail,
            errno: result.as_ref().err().copied(),
        });
        result.map(|_| ())
    }

    fn ioctl(&self, command: u32, record: &mut [u8]) -> Result<(), i32> {
        self.call(command, record, |card, client, scratch| {
            dispatch(card, client, command, scratch)?;
            let numid = if scratch.len() >= ELEM_ID_BYTES {
                get_u32(scratch, ELEM_ID_NUMID)
            } else {
                0
            };
            Ok(format!("numid {numid}"))
        })
    }

    fn read(&self, buffer: &mut [u8]) -> Result<usize, i32> {
        let mut count = 0;
        self.call(CTL_READ_EVENTS, buffer, |card, client, scratch| {
            count = read_events(card, client, scratch)?;
            Ok(format!("{count} bytes"))
        })?;
        Ok(count)
    }
}

impl Drop for ControlClient {
    fn drop(&mut self) {
        lock(&self.card).unregister(self.id);
    }
}

fn lock(card: &Arc<Mutex<CardState>>) -> MutexGuard<'_, CardState> {
    card.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The control node the library owns (AudioControlDevice::open_node).
pub struct FakeControlNode {
    client: ControlClient,
}

impl FakeControlNode {
    pub(crate) fn open(card: &Arc<Mutex<CardState>>) -> io::Result<Self> {
        let pid = std::process::id() as i32;
        Ok(Self {
            client: ControlClient::open(card, pid)?,
        })
    }
}

impl hex_toolkit::AudioControlCharacterNode for FakeControlNode {
    fn ioctl(&mut self, command: u32, record: &mut [u8]) -> io::Result<()> {
        assert_eq!(
            record.len(),
            ctl_record_bytes(command),
            "record size of {command:#x}"
        );
        self.client.ioctl(command, record).map_err(errno)
    }

    fn element_list(&mut self, record: &mut [u8], ids: &mut [u8]) -> io::Result<()> {
        assert_eq!(record.len(), ELEM_LIST_BYTES, "ELEM_LIST record size");
        assert_eq!(
            get_u64(record, LIST_PIDS),
            0,
            "the pids pointer slot stays zero"
        );
        self.client
            .call(CTL_ELEM_LIST, record, |card, _, scratch| {
                element_list(card, scratch, ids)?;
                Ok(format!(
                    "space {} used {}",
                    get_u32(scratch, LIST_SPACE),
                    get_u32(scratch, LIST_USED)
                ))
            })
            .map_err(errno)
    }

    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.client.read(buffer).map_err(errno)
    }
}

/// TLV_READ encodes only its header size; the node slice adds the 4096-byte payload.
fn ctl_record_bytes(command: u32) -> usize {
    if command == CTL_TLV_READ {
        TLV_HEADER_BYTES + hex_toolkit::MAX_AUDIO_CONTROL_TLV_BYTES
    } else {
        ioc_size(command)
    }
}

/// Another process's open control file on the same card (owner pid of its locks: pid).
pub struct FakeControlClient {
    client: ControlClient,
}

impl FakeControlClient {
    pub(crate) fn open(card: &Arc<Mutex<CardState>>, pid: i32) -> io::Result<Self> {
        Ok(Self {
            client: ControlClient::open(card, pid)?,
        })
    }

    fn id_record(&self, name: &str, size: usize) -> Vec<u8> {
        let mut record = vec![0; size];
        let numid = lock(&self.client.card).numid(name);
        put_u32(&mut record, ELEM_ID_NUMID, numid);
        record
    }

    /// ELEM_WRITE of long (or enumerated item) values through the kernel path.
    pub fn write(&self, name: &str, values: &[i64]) -> Result<(), i32> {
        let mut record = self.id_record(name, ELEM_VALUE_BYTES);
        let enumerated = {
            let card = lock(&self.client.card);
            let index = card.slot_index(name);
            matches!(card.slots[index].element.kind, ElementKind::Enumerated(_))
        };
        for (slot, value) in values.iter().enumerate() {
            if enumerated {
                put_u32(&mut record, VALUE_DATA + slot * INT_BYTES, *value as u32);
            } else {
                put_i64(&mut record, VALUE_DATA + slot * LONG_BYTES, *value);
            }
        }
        self.client.ioctl(CTL_ELEM_WRITE, &mut record)
    }

    pub fn lock(&self, name: &str) -> Result<(), i32> {
        let mut record = self.id_record(name, ELEM_ID_BYTES);
        self.client.ioctl(CTL_ELEM_LOCK, &mut record)
    }

    pub fn unlock(&self, name: &str) -> Result<(), i32> {
        let mut record = self.id_record(name, ELEM_ID_BYTES);
        self.client.ioctl(CTL_ELEM_UNLOCK, &mut record)
    }

    pub fn subscribe(&self, enabled: bool) -> Result<(), i32> {
        let mut record = i32::from(enabled).to_ne_bytes();
        self.client.ioctl(CTL_SUBSCRIBE_EVENTS, &mut record)
    }

    /// Drain queued events as (mask, numid) pairs; empty when none is queued.
    pub fn events(&self) -> Result<Vec<(u32, u32)>, i32> {
        let mut buffer = [0u8; EVENT_BYTES * EVENT_QUEUE_LIMIT];
        let count = match self.client.read(&mut buffer) {
            Err(EAGAIN) => return Ok(Vec::new()),
            other => other?,
        };
        Ok(buffer[..count]
            .chunks_exact(EVENT_BYTES)
            .map(|event| {
                (
                    get_u32(event, EVENT_MASK),
                    get_u32(event, EVENT_ID + ELEM_ID_NUMID),
                )
            })
            .collect())
    }
}
