//! Module: hex_toolkit.tests.verify_hex.fake_alsa_tests.control
//! Purpose: Prove the fake control card: catalog, types, values, locks, events and PCM queries.
//! Created: 2026-11-25
//! Architecture: The real AudioControlDevice talks to fake nodes of one shared card while a
//! FakeControlClient plays another process and card-level drivers model hardware changes;
//! every assertion pairs a library result with the fake's element table or call log.

use crate::fake_alsa::abi::{
    ACCESS_READ, ACCESS_VOLATILE, EBUSY, EINVAL, ENODEV, ENOENT, ENXIO, EPERM, EVENT_MASK_TLV,
    EVENT_MASK_VALUE,
};
use crate::fake_alsa::harness::assert_clean_process;
use crate::fake_alsa::{
    FOREIGN_CLIENT_PID, FakeCard, FakeCardIdentity, FakeElement, FakePcmSpec, FakeTlv, call_names,
};
use crate::hex_fake_support::{
    BLOB, BLOB_BYTES, CARD, COUNTER, HEADPHONE_JACK, MASTER_SWITCH, MASTER_VOLUME, SPDIF,
    SPEAKER_ITEMS, SPEAKER_MODE, VOLUME_INITIAL, VOLUME_MAX, id_named, pcm_spec, standard_card,
};
use hex_toolkit::{
    AudioControlEvent, AudioControlEventRead, AudioControlInterface, AudioControlLockAction,
    AudioControlOpenMode, AudioControlPcmProbe, AudioControlType, AudioControlValues,
    AudioDeviceError, AudioPcmDirection,
};

const LEVEL: i64 = 20;
const VOLATILE_METER: &str = "Peak Meter";
const ADDED: &str = "Added Switch";
const EVENT_LIMIT: usize = 8;
const SECOND_DEVICE: u32 = 1;
const MISSING_SUBDEVICE: u32 = 5;

fn io_errno(error: &AudioDeviceError) -> Option<i32> {
    match error {
        AudioDeviceError::Io { source, .. } => source.raw_os_error(),
        _ => None,
    }
}

#[test]
fn catalog_types_and_values_follow_the_element_table() {
    let identity = FakeCardIdentity {
        mixer_name: "Realtek Fake".to_owned(),
        ..FakeCardIdentity::default()
    };
    let card = FakeCard::new(CARD)
        .identity(identity.clone())
        .with_mixer(
            "Master",
            crate::fake_alsa::FakeVolume {
                channels: 2,
                minimum: 0,
                maximum: VOLUME_MAX,
                step: 1,
                initial: VOLUME_INITIAL,
                tlv: None,
            },
        )
        .with_element(FakeElement::enumerated(SPEAKER_MODE, 1, &SPEAKER_ITEMS))
        .with_element(
            FakeElement::boolean(HEADPHONE_JACK, 1)
                .interface(crate::fake_alsa::abi::IFACE_CARD, 0, 0)
                .values(&[1]),
        )
        .with_element(FakeElement::integer64(COUNTER, 1, 0, i64::MAX, 0))
        .with_element(FakeElement::bytes(BLOB, BLOB_BYTES).byte_values(&[1, 2, 3]))
        .with_element(FakeElement::iec958(SPDIF))
        .with_element(
            FakeElement::integer(VOLATILE_METER, 1, 0, VOLUME_MAX, 0)
                .access(ACCESS_READ | ACCESS_VOLATILE)
                .subdevice(0),
        )
        .build();
    let mut device = card
        .open_control(AudioControlOpenMode::ReadWrite)
        .expect("fake control opens");
    let info = device.card_info().clone();
    assert_eq!(
        (info.id, info.driver, info.mixer_name, info.components),
        (
            identity.id,
            identity.driver,
            identity.mixer_name,
            identity.components
        )
    );
    assert_eq!(
        (
            device.protocol().major,
            device.protocol().minor,
            device.protocol().patch
        ),
        (2, 0, 9)
    );
    let ids = device.list_controls().unwrap();
    let names: Vec<String> = ids.iter().map(|id| id.name().into_owned()).collect();
    assert_eq!(
        names,
        [
            MASTER_VOLUME,
            MASTER_SWITCH,
            SPEAKER_MODE,
            HEADPHONE_JACK,
            COUNTER,
            BLOB,
            SPDIF,
            VOLATILE_METER
        ]
    );
    assert_eq!(
        ids.iter().map(|id| id.numid()).collect::<Vec<_>>(),
        (1..=8).collect::<Vec<u32>>()
    );
    let kinds: Vec<AudioControlType> = ids
        .iter()
        .map(|id| device.control_info(id).unwrap().control_type())
        .collect();
    assert_eq!(
        kinds,
        [
            AudioControlType::Integer,
            AudioControlType::Boolean,
            AudioControlType::Enumerated,
            AudioControlType::Boolean,
            AudioControlType::Integer64,
            AudioControlType::Bytes,
            AudioControlType::Iec958,
            AudioControlType::Integer,
        ]
    );
    let volume = id_named(&ids, MASTER_VOLUME);
    let range = device
        .control_info(&volume)
        .unwrap()
        .integer_range()
        .unwrap();
    assert_eq!(
        (range.minimum, range.maximum, range.step),
        (0, VOLUME_MAX, 1)
    );
    assert_eq!(
        device.read_control(&volume).unwrap(),
        AudioControlValues::Integer(vec![VOLUME_INITIAL; 2])
    );
    assert_eq!(
        device.read_control(&id_named(&ids, SPEAKER_MODE)).unwrap(),
        AudioControlValues::Enumerated(vec![0])
    );
    assert_eq!(
        device
            .enumerated_item(&id_named(&ids, SPEAKER_MODE), 1)
            .unwrap()
            .name(),
        SPEAKER_ITEMS[1]
    );
    assert!(matches!(
        device.enumerated_item(&id_named(&ids, SPEAKER_MODE), 3),
        Err(AudioDeviceError::InvalidEnumeratedItem)
    ));
    let jack = device.read_jack(&id_named(&ids, HEADPHONE_JACK)).unwrap();
    assert!(jack.present() && jack.id().interface() == AudioControlInterface::Card);
    assert!(matches!(
        device.read_control(&id_named(&ids, COUNTER)),
        Err(AudioDeviceError::UnsupportedControl)
    ));
    assert!(matches!(
        device.write_control(
            &volume,
            &AudioControlValues::Integer(vec![VOLUME_MAX + 1, 0])
        ),
        Err(AudioDeviceError::InvalidValues)
    ));
    assert!(
        !call_names(&card.calls()).contains(&"ELEM_WRITE"),
        "invalid values never reach the node"
    );
    let client = card.client().unwrap();
    assert_eq!(
        client.write(MASTER_VOLUME, &[VOLUME_MAX + 1, 0]),
        Err(EINVAL),
        "the kernel path range-checks too"
    );
    assert_eq!(
        client.write(VOLATILE_METER, &[1]),
        Err(EPERM),
        "a read-only element refuses writes"
    );
    let written = device
        .write_control(&volume, &AudioControlValues::Integer(vec![LEVEL, LEVEL]))
        .unwrap();
    assert_eq!(written, AudioControlValues::Integer(vec![LEVEL, LEVEL]));
    assert_eq!(card.values(MASTER_VOLUME), [LEVEL, LEVEL]);
    card.set_inactive(MASTER_SWITCH, true);
    assert!(matches!(
        device.read_control(&id_named(&ids, MASTER_SWITCH)),
        Err(AudioDeviceError::InactiveControl)
    ));
    assert_clean_process();
}

#[test]
fn locks_have_per_file_owners_with_kernel_errnos() {
    let card = standard_card();
    let mut device = card.open_control(AudioControlOpenMode::ReadWrite).unwrap();
    let ids = device.list_controls().unwrap();
    let volume = id_named(&ids, MASTER_VOLUME);
    let locked = device
        .change_control_lock(&volume, AudioControlLockAction::Acquire)
        .unwrap();
    assert!(locked.is_locked() && locked.is_owned() && locked.is_writable());
    assert_eq!(locked.owner_pid(), std::process::id() as i32);
    let client = card.client().unwrap();
    assert_eq!(client.write(MASTER_VOLUME, &[LEVEL, LEVEL]), Err(EPERM));
    assert_eq!(client.lock(MASTER_VOLUME), Err(EBUSY));
    assert_eq!(client.unlock(MASTER_VOLUME), Err(EPERM));
    let released = device
        .change_control_lock(&volume, AudioControlLockAction::Release)
        .unwrap();
    assert!(!released.is_locked());
    client.lock(MASTER_VOLUME).unwrap();
    let foreign = device.control_info(&volume).unwrap();
    assert!(foreign.is_locked() && !foreign.is_owned() && !foreign.is_writable());
    assert_eq!(
        (foreign.owner_pid(), card.owner_pid(MASTER_VOLUME)),
        (FOREIGN_CLIENT_PID, Some(FOREIGN_CLIENT_PID))
    );
    assert!(matches!(
        device.write_control(&volume, &AudioControlValues::Integer(vec![LEVEL, LEVEL])),
        Err(AudioDeviceError::NotWritable)
    ));
    let still = device
        .change_control_lock(&volume, AudioControlLockAction::Release)
        .expect("EPERM on a foreign lock is absorbed");
    assert!(still.is_locked());
    client.unlock(MASTER_VOLUME).unwrap();
    let unlocked = device
        .change_control_lock(&volume, AudioControlLockAction::Release)
        .expect_err("Linux unlock of a free element is EINVAL");
    assert_eq!(io_errno(&unlocked), Some(EINVAL));
    let mut holder = card.open_control(AudioControlOpenMode::ReadWrite).unwrap();
    let holder_ids = holder.list_controls().unwrap();
    holder
        .change_control_lock(
            &id_named(&holder_ids, MASTER_VOLUME),
            AudioControlLockAction::Acquire,
        )
        .unwrap();
    assert_eq!(
        card.owner_pid(MASTER_VOLUME),
        Some(std::process::id() as i32)
    );
    drop(holder);
    assert_eq!(
        card.owner_pid(MASTER_VOLUME),
        None,
        "closing the file releases its locks"
    );
    assert_clean_process();
}

#[test]
fn events_coalesce_per_element_and_follow_subscription_and_removal() {
    let card = standard_card();
    let mut device = card.open_control(AudioControlOpenMode::ReadWrite).unwrap();
    assert!(matches!(
        device.read_events(1),
        Err(AudioDeviceError::EventsNotSubscribed)
    ));
    device.set_events_subscribed(true).unwrap();
    assert_eq!(
        device.read_events(1).unwrap(),
        AudioControlEventRead::WouldBlock
    );
    card.set_values(MASTER_VOLUME, &[1, 1]);
    card.set_tlv(MASTER_VOLUME, FakeTlv::db_minmax(-100, 0, false));
    card.set_values(SPEAKER_MODE, &[2]);
    assert_eq!(card.queued_events(), (2, 0));
    let AudioControlEventRead::Events(first) = device.read_events(1).unwrap() else {
        panic!("events");
    };
    let [AudioControlEvent::Element { id, changes }] = first.as_slice() else {
        panic!("one record per read slot");
    };
    assert_eq!(
        (id.numid(), changes.value, changes.tlv),
        (card.numid(MASTER_VOLUME), true, true)
    );
    let AudioControlEventRead::Events(rest) = device.read_events(EVENT_LIMIT).unwrap() else {
        panic!("events");
    };
    assert_eq!(rest.len(), 1);
    let numid = card.add_element(FakeElement::boolean(ADDED, 1));
    card.remove_element(ADDED);
    let AudioControlEventRead::Events(lifecycle) = device.read_events(EVENT_LIMIT).unwrap() else {
        panic!("events");
    };
    let [AudioControlEvent::Removed { id }] = lifecycle.as_slice() else {
        panic!("ADD then REMOVE coalesce into the removal sentinel: {lifecycle:?}");
    };
    assert_eq!(id.numid(), numid);
    card.notify(MASTER_SWITCH, EVENT_MASK_VALUE | EVENT_MASK_TLV);
    device.set_events_subscribed(false).unwrap();
    device.set_events_subscribed(true).unwrap();
    assert_eq!(
        device.read_events(1).unwrap(),
        AudioControlEventRead::WouldBlock,
        "unsubscribing discards the queue"
    );
    card.disconnect();
    assert_eq!(
        device.read_events(1).unwrap(),
        AudioControlEventRead::Disconnected
    );
    assert_eq!(io_errno(&device.list_controls().unwrap_err()), Some(ENODEV));
    assert!(card.client().is_err());
    assert_clean_process();
}

#[test]
fn pcm_endpoint_probes_report_presence_absence_and_live_availability() {
    let card = FakeCard::new(CARD)
        .with_pcm(pcm_spec(AudioPcmDirection::Playback))
        .with_pcm(pcm_spec(AudioPcmDirection::Capture))
        .with_pcm(
            FakePcmSpec::new(SECOND_DEVICE, AudioPcmDirection::Playback)
                .names("FakeHDMI", "Fake HDMI 0")
                .subdevices(2),
        )
        .build();
    let mut device = card.open_control(AudioControlOpenMode::ReadOnly).unwrap();
    let probes = device.list_pcm_endpoints().unwrap();
    let shape: Vec<(u32, AudioPcmDirection, bool)> = probes
        .iter()
        .map(|probe| match probe {
            AudioControlPcmProbe::Present(info) => (
                info.info().endpoint.device_index,
                info.info().endpoint.direction,
                true,
            ),
            AudioControlPcmProbe::Absent { endpoint, source } => {
                assert_eq!(io_errno(source), Some(ENOENT));
                (endpoint.device_index, endpoint.direction, false)
            }
        })
        .collect();
    assert_eq!(
        shape,
        [
            (0, AudioPcmDirection::Playback, true),
            (0, AudioPcmDirection::Capture, true),
            (SECOND_DEVICE, AudioPcmDirection::Playback, true),
            (SECOND_DEVICE, AudioPcmDirection::Capture, false),
        ]
    );
    let AudioControlPcmProbe::Present(hdmi) = &probes[2] else {
        panic!("HDMI present");
    };
    assert_eq!(
        (hdmi.id().driver_id_bytes(), hdmi.info().subdevices_total),
        (&b"FakeHDMI"[..], 2)
    );
    let held = card
        .pcm(SECOND_DEVICE, AudioPcmDirection::Playback)
        .open_device()
        .unwrap();
    let live = device.pcm_endpoint_info(hdmi.id(), 1).unwrap();
    assert_eq!(
        (live.info().subdevice, live.info().subdevices_available),
        (1, 1)
    );
    let missing = device
        .pcm_endpoint_info(hdmi.id(), MISSING_SUBDEVICE)
        .unwrap_err();
    assert_eq!(io_errno(&missing), Some(ENXIO));
    drop(held);
    assert_eq!(
        device
            .pcm_endpoint_info(hdmi.id(), 0)
            .unwrap()
            .info()
            .subdevices_available,
        2
    );
    assert_clean_process();
}

const ELD: &str = "ELD";
const HDMI_JACK: &str = "HDMI/DP Jack";
/// An ELD header fragment: version 2, baseline length, no monitor name.
const ELD_BYTES: [u8; 4] = [0x10, 0x00, 0x05, 0x00];

#[test]
fn eld_bytes_and_the_receiver_jack_read_through_byte_values() {
    let card = FakeCard::new(CARD)
        .with_pcm(pcm_spec(AudioPcmDirection::Playback))
        .with_element(
            FakeElement::bytes(ELD, ELD_BYTES.len())
                .interface(crate::fake_alsa::abi::IFACE_PCM, 0, 0)
                .access(ACCESS_READ | ACCESS_VOLATILE)
                .byte_values(&ELD_BYTES),
        )
        .with_element(
            FakeElement::boolean(HDMI_JACK, 1)
                .interface(crate::fake_alsa::abi::IFACE_CARD, 0, 0)
                .values(&[1]),
        )
        .build();
    let mut device = card.open_control(AudioControlOpenMode::ReadOnly).unwrap();
    let ids = device.list_controls().unwrap();
    let association = hex_toolkit::AudioControlPcmAssociation {
        endpoint: crate::hex_fake_support::endpoint(AudioPcmDirection::Playback),
        subdevice: 0,
        control_subdevice: 0,
    };
    let observation = device
        .read_pcm_eld(&id_named(&ids, ELD), association)
        .unwrap();
    assert_eq!(observation.bytes(), ELD_BYTES);
    assert_eq!(observation.jack_present(), Some(true));
    card.set_values(HDMI_JACK, &[0]);
    let unplugged = device
        .read_pcm_eld(&id_named(&ids, ELD), association)
        .unwrap();
    assert_eq!(unplugged.jack_present(), Some(false));
    assert_clean_process();
}
