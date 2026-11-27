//! Module: hex_toolkit.tests.verify_hex.b3.controls
//! Purpose: Prove AudioControlDevice and AudioDeviceWorker control contracts on fake nodes: one
//! owned node per device until drop, permission and removal outcomes, enumerated metadata and
//! labels with fresh capability checks, event record decoding and read outcomes, TLV bounds, and
//! current channel maps that keep every native slot for an explicit PCM association.
//! Created: 2026-11-25
//! Architecture: Devices open directly on fake control nodes (calls run on the test thread) or
//! inside AudioDeviceWorkers when a FakeGate must park a call; PCM-only sessions configure the
//! fake endpoint whose channel-map element the control side reads.

use crate::fake_alsa::abi::{
    CTL_ELEM_INFO, CTL_ELEM_READ, CTL_READ_EVENTS, CTL_TLV_READ, ELEM_ID_NUMID, ENODEV, EVENT_ID,
    EVENT_TYPE, TLV_LENGTH, put_i32, put_u32,
};
use crate::fake_alsa::harness::{assert_clean_process, block_on};
use crate::fake_alsa::{FakeElement, FakeFault, FakeRepeat, call_names};
use crate::hex_b3_support::{
    CARD, CHANNELS, CHMAP_FL, CHMAP_FR, CHMAP_MONO, EIO, HEADPHONE_VOLUME, LINE_MODE, LINE_SLOTS,
    MASTER_SWITCH, MASTER_VOLUME, MONO_VOLUME, SOURCE_DEVICE, SOURCE_MAP, SPEAKER_ITEMS,
    TARGET_DEVICE, VOLUME_INITIAL, card, card_with, control_worker, device_reply, endpoint, finish,
    id_named, pcm_session, proposal, request,
};
use hex_toolkit::{
    AudioChannelMapPosition, AudioControlEvent, AudioControlEventRead, AudioControlLockAction,
    AudioControlOpenMode, AudioControlPcmAssociation, AudioControlType, AudioControlValues,
    AudioDeviceError, AudioDeviceReply, AudioDeviceRequest, AudioDeviceWorkerError,
    AudioPcmDirection, AudioPcmFormat, AudioPcmInfo, AudioSessionProposal, ChannelPosition,
    MAX_AUDIO_CONTROL_EVENTS,
};

const NEW_LEVEL: i64 = 44;
const EVENT_LIMIT: usize = 8;
const ADDED: &str = "Added Playback Switch";
/// SNDRV_CTL_EVENT_ELEM is 0; any other type is a future record kind.
const FUTURE_EVENT_TYPE: i32 = 7;
const OVERSIZED_TLV_BYTES: u32 = 1 << 20;

fn future_event(buffer: &mut [u8]) {
    put_i32(buffer, EVENT_TYPE, FUTURE_EVENT_TYPE);
}

fn zero_numid(buffer: &mut [u8]) {
    put_u32(buffer, EVENT_ID + ELEM_ID_NUMID, 0);
}

fn oversized(record: &mut [u8]) {
    put_u32(record, TLV_LENGTH, OVERSIZED_TLV_BYTES);
}

fn association(info: &AudioPcmInfo, control_subdevice: u32) -> AudioControlPcmAssociation {
    AudioControlPcmAssociation::from_pcm_info(info, control_subdevice)
}

fn raw(values: &[i64]) -> Vec<AudioChannelMapPosition> {
    values
        .iter()
        .map(|value| AudioChannelMapPosition::from_raw(*value as u32))
        .collect()
}

#[test]
fn control_devices_own_one_node_until_drop_and_report_permission_and_removal() {
    let card = card();
    let mut device = card
        .open_control(AudioControlOpenMode::ReadWrite)
        .expect("fake control device");
    assert_eq!(card.clients(), 1);
    assert_eq!(device.card_info().card_index, CARD);
    let ids = device.list_controls().unwrap();
    let volume = id_named(&ids, MASTER_VOLUME);
    let written = device
        .write_control(
            &volume,
            &AudioControlValues::Integer(vec![NEW_LEVEL; CHANNELS]),
        )
        .expect("write with readback");
    assert_eq!(
        written,
        AudioControlValues::Integer(vec![NEW_LEVEL; CHANNELS])
    );
    let locked = device
        .change_control_lock(&volume, AudioControlLockAction::Acquire)
        .expect("lock");
    assert!(locked.is_locked() && locked.is_owned());
    drop(device);
    assert_eq!(
        card.clients(),
        0,
        "drop closes the node and releases its lock"
    );
    assert_eq!(card.owner_pid(MASTER_VOLUME), None);

    let mut reader = card.open_control(AudioControlOpenMode::ReadOnly).unwrap();
    let ids = reader.list_controls().unwrap();
    let volume = id_named(&ids, MASTER_VOLUME);
    card.clear_calls();
    assert!(matches!(
        reader.write_control(&volume, &AudioControlValues::Integer(vec![0; CHANNELS])),
        Err(AudioDeviceError::NotWritable)
    ));
    assert!(matches!(
        reader.change_control_lock(&volume, AudioControlLockAction::Acquire),
        Err(AudioDeviceError::NotWritable)
    ));
    assert!(
        card.calls().is_empty(),
        "read-only refusals precede every request"
    );
    assert_eq!(
        reader.read_control(&volume).unwrap(),
        AudioControlValues::Integer(vec![NEW_LEVEL; CHANNELS])
    );
    let switch = id_named(&ids, MASTER_SWITCH);
    card.remove_element(MASTER_SWITCH);
    assert!(matches!(
        reader.control_info(&switch),
        Err(AudioDeviceError::RemovedControl)
    ));
    assert!(matches!(
        reader.read_control(&switch),
        Err(AudioDeviceError::RemovedControl)
    ));
    reader.set_events_subscribed(true).unwrap();
    card.disconnect();
    assert!(matches!(
        reader.read_control(&volume),
        Err(AudioDeviceError::Io { source, .. }) if source.raw_os_error() == Some(ENODEV)
    ));
    assert_eq!(
        reader.read_events(1).unwrap(),
        AudioControlEventRead::Disconnected
    );
    assert!(matches!(
        card.open_control(AudioControlOpenMode::ReadOnly),
        Err(AudioDeviceError::Io { .. })
    ));
    drop(reader);
    assert_eq!(card.clients(), 0);
    assert_clean_process();
}

#[test]
fn enumerated_controls_keep_choice_counts_labels_and_index_checks_fresh() {
    let card = card();
    let mut device = card.open_control(AudioControlOpenMode::ReadWrite).unwrap();
    let ids = device.list_controls().unwrap();
    let line = id_named(&ids, LINE_MODE);
    let info = device.control_info(&line).unwrap();
    assert_eq!(info.control_type(), AudioControlType::Enumerated);
    assert_eq!(
        (info.value_count(), info.enumerated_item_count()),
        (LINE_SLOTS, Some(SPEAKER_ITEMS.len() as u32)),
        "the choice count is independent of the slot count"
    );
    for (index, label) in SPEAKER_ITEMS.iter().enumerate() {
        let item = device.enumerated_item(&line, index as u32).unwrap();
        assert_eq!((item.index(), item.name().as_ref()), (index as u32, *label));
        assert_eq!(item.control_info(), &info);
    }
    card.clear_calls();
    assert!(matches!(
        device.enumerated_item(&line, SPEAKER_ITEMS.len() as u32),
        Err(AudioDeviceError::InvalidEnumeratedItem)
    ));
    assert_eq!(
        call_names(&card.calls()),
        ["ELEM_INFO"],
        "the index is checked first"
    );
    let choice = AudioControlValues::Enumerated(vec![3, 1]);
    assert_eq!(device.write_control(&line, &choice).unwrap(), choice);
    assert_eq!(card.values(LINE_MODE), [3, 1]);
    card.clear_calls();
    for invalid in [vec![SPEAKER_ITEMS.len() as u32, 0], vec![1]] {
        assert!(matches!(
            device.write_control(&line, &AudioControlValues::Enumerated(invalid)),
            Err(AudioDeviceError::InvalidValues)
        ));
    }
    assert!(!call_names(&card.calls()).contains(&"ELEM_WRITE"));
    card.set_inactive(LINE_MODE, true);
    assert!(matches!(
        device.enumerated_item(&line, 0),
        Err(AudioDeviceError::InactiveControl)
    ));
    assert!(matches!(
        device.read_control(&line),
        Err(AudioDeviceError::InactiveControl)
    ));
    card.set_inactive(LINE_MODE, false);
    card.inject(CTL_ELEM_READ, FakeFault::Errno(EIO), FakeRepeat::Once);
    let uncertain = device.write_control(&line, &AudioControlValues::Enumerated(vec![2, 2]));
    assert!(matches!(
        uncertain,
        Err(AudioDeviceError::WriteIndeterminate {
            acknowledged: true,
            ..
        })
    ));
    assert_eq!(
        card.values(LINE_MODE),
        [2, 2],
        "acknowledged before the readback failed"
    );
    drop(device);

    let worker = control_worker(&card, AudioControlOpenMode::ReadOnly);
    let AudioDeviceReply::Controls(worker_ids) =
        device_reply(&worker, AudioDeviceRequest::ListControls)
    else {
        panic!("controls");
    };
    let worker_line = id_named(&worker_ids, LINE_MODE);
    let gate = card.gate(CTL_ELEM_INFO, 1);
    let mut item = worker
        .submit(AudioDeviceRequest::EnumeratedItem {
            id: worker_line,
            index: 1,
        })
        .unwrap();
    assert!(gate.wait_held());
    card.set_inactive(LINE_MODE, true);
    gate.release();
    assert!(matches!(
        block_on(&mut item),
        Err(AudioDeviceWorkerError::Device(
            AudioDeviceError::MetadataChanged
        ))
    ));
    drop(worker);
    assert_clean_process();
}

#[test]
fn event_records_decode_element_changes_removals_and_future_kinds_in_order() {
    let card = card();
    let mut device = card.open_control(AudioControlOpenMode::ReadWrite).unwrap();
    let ids = device.list_controls().unwrap();
    assert!(matches!(
        device.read_events(1),
        Err(AudioDeviceError::EventsNotSubscribed)
    ));
    device.set_events_subscribed(true).unwrap();
    assert!(device.events_subscribed());
    for limit in [0, MAX_AUDIO_CONTROL_EVENTS + 1] {
        assert!(matches!(
            device.read_events(limit),
            Err(AudioDeviceError::InvalidEventLimit)
        ));
    }
    card.clear_calls();
    assert_eq!(
        device.read_events(EVENT_LIMIT).unwrap(),
        AudioControlEventRead::WouldBlock
    );
    assert_eq!(call_names(&card.calls()), ["READ"]);
    card.set_values(MASTER_VOLUME, &[NEW_LEVEL; CHANNELS]);
    card.set_inactive(LINE_MODE, true);
    card.set_tlv(
        HEADPHONE_VOLUME,
        crate::fake_alsa::FakeTlv::db_minmax(-3_000, 0, false),
    );
    let added = card.add_element(FakeElement::boolean(ADDED, 1));
    card.remove_element(MASTER_SWITCH);
    let AudioControlEventRead::Events(events) = device.read_events(EVENT_LIMIT).unwrap() else {
        panic!("events");
    };
    assert_eq!(events.len(), 5);
    let source = device.event_source();
    let summary: Vec<String> = events
        .iter()
        .map(|event| match event {
            AudioControlEvent::Element { id, changes } => {
                assert!(source.owns(id));
                assert_eq!(changes.unknown_mask, 0);
                format!(
                    "{} v{} i{} a{} t{}",
                    id.name(),
                    changes.value as u8,
                    changes.info as u8,
                    changes.added as u8,
                    changes.tlv as u8
                )
            }
            AudioControlEvent::Removed { id } => format!("{} removed", id.name()),
            AudioControlEvent::Unknown { .. } => "unknown".to_owned(),
        })
        .collect();
    assert_eq!(
        summary,
        [
            format!("{MASTER_VOLUME} v1 i0 a0 t0"),
            format!("{LINE_MODE} v0 i1 a0 t0"),
            format!("{HEADPHONE_VOLUME} v0 i0 a0 t1"),
            format!("{ADDED} v0 i0 a1 t0"),
            format!("{MASTER_SWITCH} removed"),
        ]
    );
    let AudioControlEvent::Element { id: added_id, .. } = &events[3] else {
        panic!("added element");
    };
    assert_eq!(added_id.numid(), added);
    let removed = id_named(&ids, MASTER_SWITCH);
    assert!(matches!(
        device.control_info(&removed),
        Err(AudioDeviceError::RemovedControl)
    ));

    card.set_values(MASTER_VOLUME, &[VOLUME_INITIAL; CHANNELS]);
    card.inject(
        CTL_READ_EVENTS,
        FakeFault::Corrupt(future_event),
        FakeRepeat::Once,
    );
    let AudioControlEventRead::Events(events) = device.read_events(EVENT_LIMIT).unwrap() else {
        panic!("events");
    };
    assert!(matches!(
        events.as_slice(),
        [AudioControlEvent::Unknown {
            event_type: FUTURE_EVENT_TYPE,
            ..
        }]
    ));
    card.set_values(MASTER_VOLUME, &[NEW_LEVEL; CHANNELS]);
    card.inject(
        CTL_READ_EVENTS,
        FakeFault::Corrupt(zero_numid),
        FakeRepeat::Once,
    );
    assert!(matches!(
        device.read_events(EVENT_LIMIT),
        Err(AudioDeviceError::MalformedResponse)
    ));
    device.set_events_subscribed(false).unwrap();
    assert!(matches!(
        device.read_events(1),
        Err(AudioDeviceError::EventsNotSubscribed)
    ));
    drop(device);
    assert_clean_process();
}

#[test]
fn tlv_reads_check_fresh_capabilities_and_bound_the_returned_words() {
    let card = card_with(vec![FakeElement::integer(
        "Plain Playback Volume",
        1,
        0,
        3,
        1,
    )]);
    let mut device = card.open_control(AudioControlOpenMode::ReadOnly).unwrap();
    let ids = device.list_controls().unwrap();
    let headphone = id_named(&ids, HEADPHONE_VOLUME);
    let first = device.read_control_tlv(&headphone).unwrap();
    assert_eq!(
        first.control_info(),
        &device.control_info(&headphone).unwrap()
    );
    card.set_tlv(
        HEADPHONE_VOLUME,
        crate::fake_alsa::FakeTlv::db_minmax(-3_000, 0, true),
    );
    assert_eq!(
        first.parse_db_metadata().unwrap().format(),
        hex_toolkit::AudioControlDbFormat::Scale,
        "an owned TLV snapshot keeps its words"
    );
    let second = device.read_control_tlv(&headphone).unwrap();
    assert_eq!(
        second.parse_db_metadata().unwrap().format(),
        hex_toolkit::AudioControlDbFormat::MinMaxMute
    );
    for (name, expected) in [
        (MASTER_SWITCH, "UnsupportedControl"),
        (MONO_VOLUME, "TlvNotReadable"),
        ("Plain Playback Volume", "TlvNotReadable"),
    ] {
        let error = device.read_control_tlv(&id_named(&ids, name)).unwrap_err();
        assert_eq!(format!("{error:?}"), expected, "{name}");
    }
    let map = *ids
        .iter()
        .find(|id| id.name() == SOURCE_MAP && id.device() == SOURCE_DEVICE)
        .unwrap();
    assert!(matches!(
        device.read_control_tlv(&map),
        Err(AudioDeviceError::UnsupportedControl)
    ));
    assert!(matches!(
        device.read_channel_map_tlv(&headphone),
        Err(AudioDeviceError::UnsupportedControl)
    ));
    card.inject(
        CTL_TLV_READ,
        FakeFault::Corrupt(oversized),
        FakeRepeat::Once,
    );
    assert!(matches!(
        device.read_control_tlv(&headphone),
        Err(AudioDeviceError::MalformedResponse | AudioDeviceError::TlvTooLarge)
    ));
    drop(device);
    assert_clean_process();
}

#[test]
fn current_maps_keep_every_native_slot_for_an_explicit_pcm_association() {
    let card = card();
    let worker = control_worker(&card, AudioControlOpenMode::ReadOnly);
    let AudioDeviceReply::Controls(ids) = device_reply(&worker, AudioDeviceRequest::ListControls)
    else {
        panic!("controls");
    };
    let map = *ids
        .iter()
        .find(|id| id.name() == SOURCE_MAP && id.device() == SOURCE_DEVICE)
        .unwrap();
    let target_map = *ids
        .iter()
        .find(|id| id.name() == SOURCE_MAP && id.device() == TARGET_DEVICE)
        .unwrap();
    let read = |id, association| {
        block_on(
            worker
                .submit(AudioDeviceRequest::ReadChannelMap { id, association })
                .unwrap(),
        )
    };
    let stereo = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    let info = stereo.configuration().info().clone();
    let Ok(AudioDeviceReply::CurrentChannelMap(current)) = read(map, association(&info, 0)) else {
        panic!("current map");
    };
    assert_eq!(current.positions(), raw(&[CHMAP_FL, CHMAP_FR]));
    assert_eq!(current.association(), association(&info, 0));
    finish(stereo);
    let Ok(AudioDeviceReply::CurrentChannelMap(closed)) = read(map, association(&info, 0)) else {
        panic!("closed map");
    };
    assert_eq!(
        closed.positions(),
        raw(&[0, 0]),
        "a closed PCM reports UNKNOWN slots"
    );
    assert_eq!(closed.slot_capacity(), CHANNELS);

    let mut mono_request = request(AudioPcmFormat::Signed16Le);
    mono_request.positions = vec![ChannelPosition::FrontCenter];
    let mono = crate::hex_b3_support::pcm_session(
        &card,
        AudioSessionProposal::new(
            endpoint(SOURCE_DEVICE, AudioPcmDirection::Playback),
            mono_request,
        )
        .unwrap(),
    );
    let Ok(AudioDeviceReply::CurrentChannelMap(tail)) = read(map, association(&info, 0)) else {
        panic!("mono map");
    };
    assert_eq!(
        tail.positions(),
        raw(&[CHMAP_MONO, 0]),
        "the zero tail is kept, not trimmed to the active channel count"
    );
    assert_eq!(tail.slot_capacity(), CHANNELS);
    let capture = AudioControlPcmAssociation {
        endpoint: endpoint(SOURCE_DEVICE, AudioPcmDirection::Capture),
        ..association(&info, 0)
    };
    for (id, wrong) in [
        (map, association(&info, 1)),
        (map, capture),
        (target_map, association(&info, 0)),
    ] {
        assert!(matches!(
            read(id, wrong),
            Err(AudioDeviceWorkerError::Device(
                AudioDeviceError::ChannelMapAssociationMismatch
            ))
        ));
    }
    let AudioDeviceReply::ControlTlv(available) =
        device_reply(&worker, AudioDeviceRequest::ReadChannelMapTlv(map))
    else {
        panic!("available maps");
    };
    let catalog = available.parse_channel_map_metadata().unwrap();
    assert_eq!(catalog.maps().len(), 2);
    let volume = id_named(&ids, MASTER_VOLUME);
    assert!(matches!(
        block_on(
            worker
                .submit(AudioDeviceRequest::ReadChannelMapTlv(volume))
                .unwrap()
        ),
        Err(AudioDeviceWorkerError::Device(
            AudioDeviceError::UnsupportedControl
        ))
    ));
    finish(mono);
    card.disconnect();
    assert!(matches!(
        read(map, association(&info, 0)),
        Err(AudioDeviceWorkerError::Device(AudioDeviceError::Io { .. }))
    ));
    drop(worker);
    assert_clean_process();
}

fn ascending_twice(record: &mut [u8]) {
    put_i32(record, 0, 0);
}

fn foreign_card(record: &mut [u8]) {
    put_i32(
        record,
        crate::fake_alsa::abi::PCM_INFO_CARD,
        CARD as i32 + 1,
    );
}

#[test]
fn pcm_discovery_separates_absent_directions_from_malformed_and_removed_replies() {
    let card = card();
    let mut device = card.open_control(AudioControlOpenMode::ReadOnly).unwrap();
    let probes = device.list_pcm_endpoints().expect("discovery");
    assert_eq!(probes.len(), 4, "two devices, playback before capture");
    let absent: Vec<_> = probes
        .iter()
        .filter_map(|probe| match probe {
            hex_toolkit::AudioControlPcmProbe::Absent { endpoint, .. } => Some(*endpoint),
            hex_toolkit::AudioControlPcmProbe::Present(_) => None,
        })
        .collect();
    assert_eq!(
        absent,
        [endpoint(TARGET_DEVICE, AudioPcmDirection::Capture)]
    );
    let hex_toolkit::AudioControlPcmProbe::Present(first) = &probes[0] else {
        panic!("present playback");
    };
    let token = *first.id();
    card.clear_calls();
    card.inject(
        crate::fake_alsa::abi::CTL_PCM_NEXT_DEVICE,
        FakeFault::Corrupt(ascending_twice),
        FakeRepeat::Always,
    );
    assert!(matches!(
        device.list_pcm_endpoints(),
        Err(AudioDeviceError::MalformedResponse)
    ));
    let names = call_names(&card.calls());
    assert_eq!(
        names
            .iter()
            .filter(|name| **name == "PCM_NEXT_DEVICE")
            .count(),
        2,
        "a repeated device index stops at the second probe: {names:?}"
    );
    card.clear_faults();
    card.inject(
        crate::fake_alsa::abi::CTL_PCM_INFO,
        FakeFault::Corrupt(foreign_card),
        FakeRepeat::Once,
    );
    assert!(matches!(
        device.pcm_endpoint_info(&token, 0),
        Err(AudioDeviceError::MalformedResponse)
    ));
    assert_eq!(device.pcm_endpoint_info(&token, 0).unwrap().id(), &token);
    assert!(
        card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback)
            .calls()
            .is_empty(),
        "discovery never opens a PCM"
    );
    card.disconnect();
    assert!(matches!(
        device.list_pcm_endpoints(),
        Err(AudioDeviceError::Io { source, .. }) if source.raw_os_error() == Some(ENODEV)
    ));
    assert!(matches!(
        device.pcm_endpoint_info(&token, 0),
        Err(AudioDeviceError::Io { .. })
    ));
    drop(device);
    assert_clean_process();
}
