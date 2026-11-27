//! Module: hex_toolkit.tests.verify_hex.fake_alsa_tests.faults
//! Purpose: Prove the fake's fault injection reaches the library's typed error paths.
//! Created: 2026-11-25
//! Architecture: Each case injects one errno, corrupted reply or state fault at a named
//! request, runs the library call that sends it and asserts the exact typed outcome plus the
//! errno the fake logged; Once faults disarm after use, so the next call succeeds.

use crate::fake_alsa::abi::*;
use crate::fake_alsa::harness::assert_clean_process;
use crate::fake_alsa::{FakeFault, FakeRepeat};
use crate::hex_fake_support::{
    BUFFER, MASTER_VOLUME, PERIOD, endpoint, id_named, ramp, request, standard_card,
};
use hex_toolkit::{
    AudioControlEventRead, AudioControlOpenMode, AudioControlValues, AudioDeviceError,
    AudioPcmAudioTimestampType, AudioPcmDelayOutcome, AudioPcmDelayUnavailable, AudioPcmDirection,
    AudioPcmDrainOutcome, AudioPcmError, AudioPcmFormat, AudioPcmPointerQuery,
    AudioPcmRefineRequest, AudioPcmState, AudioPcmTimestampClock, AudioPcmTimestampOutcome,
    AudioPcmTimestampRequest, AudioPcmTimestampUnavailable, AudioPcmTransfer,
};

const EIO: i32 = 5;
const FOREIGN_PROTOCOL: u32 = 3 << 16;

fn bump_rate(record: &mut [u8]) {
    let offset = HW_INTERVALS
        + (crate::fake_alsa::hw_params::PARAM_RATE
            - crate::fake_alsa::hw_params::PARAM_SAMPLE_BITS)
            * INTERVAL_BYTES;
    let rate = get_u32(record, offset);
    put_u32(record, offset, rate + 1);
    put_u32(record, offset + INT_BYTES, rate + 1);
}

fn zero_boundary(record: &mut [u8]) {
    put_u64(record, SW_BOUNDARY, 0);
}

fn foreign_protocol(record: &mut [u8]) {
    put_u32(record, 0, FOREIGN_PROTOCOL);
}

fn no_substreams(record: &mut [u8]) {
    put_u32(record, PCM_INFO_SUBDEVICES_COUNT, 0);
}

fn hw_pointer_at_boundary(record: &mut [u8]) {
    put_u64(record, STATUS_HW_PTR, crate::hex_fake_support::BOUNDARY);
}

fn disconnected_state(record: &mut [u8]) {
    put_i32(record, STATUS_STATE, PCM_STATE_DISCONNECTED);
}

fn drop_flags(record: &mut [u8]) {
    put_u32(record, SYNC_FLAGS, 0);
}

fn wrong_card(record: &mut [u8]) {
    put_i32(
        record,
        CARD_INFO_CARD,
        crate::hex_fake_support::CARD as i32 + 1,
    );
}

fn short_list(record: &mut [u8]) {
    let used = get_u32(record, LIST_USED);
    if get_u32(record, LIST_SPACE) > 0 {
        put_u32(record, LIST_USED, used - 1);
    }
}

fn renamed(record: &mut [u8]) {
    put_text(record, ELEM_ID_NAME, ELEM_ID_NAME_BYTES, "Renamed Volume");
}

fn zero_event_numid(buffer: &mut [u8]) {
    put_u32(buffer, EVENT_ID + ELEM_ID_NUMID, 0);
}

fn oversized_tlv(record: &mut [u8]) {
    put_u32(record, TLV_HEADER_BYTES + INT_BYTES, u32::MAX);
}

fn last_errno(calls: &[crate::fake_alsa::FakeCall], command: u32) -> Option<i32> {
    calls
        .iter()
        .rev()
        .find(|call| call.command == command)
        .and_then(|call| call.errno)
}

#[test]
fn pcm_faults_surface_as_the_library_typed_errors() {
    let card = standard_card();
    let pcm = card.pcm(0, AudioPcmDirection::Playback);
    pcm.inject(
        PCM_PVERSION,
        FakeFault::Corrupt(foreign_protocol),
        FakeRepeat::Once,
    );
    assert!(matches!(
        pcm.open_device(),
        Err(AudioPcmError::IncompatibleProtocol)
    ));
    pcm.inject(
        PCM_INFO,
        FakeFault::Corrupt(no_substreams),
        FakeRepeat::Once,
    );
    assert!(matches!(
        pcm.open_device(),
        Err(AudioPcmError::MalformedResponse)
    ));
    let mut device = pcm.open_device().unwrap();
    pcm.inject(PCM_HW_REFINE, FakeFault::Errno(EIO), FakeRepeat::Once);
    let Err(AudioPcmError::CapabilityQueryRejected { source }) = device.refine_capabilities(
        AudioPcmRefineRequest::new(endpoint(AudioPcmDirection::Playback)),
    ) else {
        panic!("refine errno");
    };
    assert_eq!(source.raw_os_error(), Some(EIO));
    assert_eq!(last_errno(&pcm.calls(), PCM_HW_REFINE), Some(EIO));
    device
        .refine_capabilities(AudioPcmRefineRequest::new(endpoint(
            AudioPcmDirection::Playback,
        )))
        .expect("Once faults disarm");
    pcm.inject(
        PCM_HW_PARAMS,
        FakeFault::Corrupt(bump_rate),
        FakeRepeat::Once,
    );
    assert!(matches!(
        device.configure(request(AudioPcmFormat::Signed16Le)),
        Err(AudioPcmError::MalformedResponse)
    ));
    pcm.inject(
        PCM_SW_PARAMS,
        FakeFault::Corrupt(zero_boundary),
        FakeRepeat::Once,
    );
    assert!(matches!(
        pcm.open_device()
            .unwrap()
            .configure(request(AudioPcmFormat::Signed16Le)),
        Err(AudioPcmError::MalformedResponse)
    ));
    let mut stream = pcm
        .open_device()
        .unwrap()
        .configure(request(AudioPcmFormat::Signed16Le))
        .unwrap();
    pcm.clear_calls();
    stream.prepare().unwrap();
    assert_eq!(crate::fake_alsa::call_names(&pcm.calls()), ["PREPARE"]);
    pcm.inject(PCM_WRITEI, FakeFault::ExtraFrame, FakeRepeat::Once);
    assert!(matches!(
        stream.write_i16(&ramp(PERIOD, 0)),
        Err(AudioPcmError::MalformedResponse)
    ));
    pcm.inject(PCM_WRITEI, FakeFault::Errno(EINTR), FakeRepeat::Once);
    assert_eq!(
        stream.write_i16(&ramp(PERIOD, 0)).unwrap(),
        AudioPcmTransfer::Interrupted
    );
    pcm.inject(PCM_WRITEI, FakeFault::Errno(EIO), FakeRepeat::Once);
    assert!(matches!(
        stream.write_i16(&ramp(PERIOD, 0)),
        Err(AudioPcmError::TransferIndeterminate { .. })
    ));
    pcm.inject(
        PCM_STATUS,
        FakeFault::Corrupt(hw_pointer_at_boundary),
        FakeRepeat::Once,
    );
    assert!(matches!(
        stream.status(),
        Err(AudioPcmError::MalformedResponse)
    ));
    pcm.inject(
        PCM_STATUS,
        FakeFault::Corrupt(disconnected_state),
        FakeRepeat::Once,
    );
    assert_eq!(stream.status().unwrap().state, AudioPcmState::Disconnected);
    pcm.inject(
        PCM_SYNC_PTR,
        FakeFault::Corrupt(drop_flags),
        FakeRepeat::Once,
    );
    assert!(matches!(
        stream.query_pointers(AudioPcmPointerQuery::Cached),
        Err(AudioPcmError::MalformedResponse)
    ));
    pcm.inject(PCM_DELAY, FakeFault::Errno(ENOSYS), FakeRepeat::Always);
    for _ in 0..2 {
        assert!(matches!(
            stream.delay().unwrap(),
            AudioPcmDelayOutcome::Unavailable(AudioPcmDelayUnavailable::Unsupported)
        ));
    }
    pcm.clear_faults();
    assert!(matches!(
        stream.delay().unwrap(),
        AudioPcmDelayOutcome::Frames(_)
    ));
    pcm.inject(PCM_PREPARE, FakeFault::ErrnoAfter(EIO), FakeRepeat::Once);
    let Err(AudioPcmError::Io { source, .. }) = stream.prepare() else {
        panic!("prepare errno");
    };
    assert_eq!(source.raw_os_error(), Some(EIO));
    assert_eq!(
        stream.status().unwrap().state,
        AudioPcmState::Prepared,
        "ErrnoAfter applied the call first"
    );
    stream.write_i16(&ramp(BUFFER, 0)).unwrap();
    stream.start().unwrap();
    pcm.inject(PCM_WRITEI, FakeFault::Xrun, FakeRepeat::Once);
    assert_eq!(
        stream.write_i16(&ramp(PERIOD, 0)).unwrap(),
        AudioPcmTransfer::Xrun
    );
    stream.prepare().unwrap();
    stream.write_i16(&ramp(PERIOD, 0)).unwrap();
    stream.start().unwrap();
    pcm.inject(PCM_WRITEI, FakeFault::Suspend, FakeRepeat::Once);
    assert_eq!(
        stream.write_i16(&ramp(PERIOD, 0)).unwrap(),
        AudioPcmTransfer::Suspended
    );
    stream.prepare().unwrap();
    stream.write_i16(&ramp(PERIOD, 0)).unwrap();
    stream.start().unwrap();
    pcm.inject(PCM_DRAIN, FakeFault::Errno(ENODEV), FakeRepeat::Once);
    assert_eq!(
        stream.drain_nonblocking().unwrap(),
        AudioPcmDrainOutcome::Disconnected
    );
    pcm.inject(PCM_STATUS, FakeFault::Disconnect, FakeRepeat::Once);
    assert!(matches!(stream.status(), Err(AudioPcmError::Io { .. })));
    assert_eq!(last_errno(&pcm.calls(), PCM_STATUS), Some(ENODEV));
    assert_clean_process();
}

#[test]
fn extended_status_faults_map_to_unavailable_reasons() {
    let card = standard_card();
    let pcm = card.pcm(0, AudioPcmDirection::Playback);
    let mut stream = pcm
        .open_device()
        .unwrap()
        .configure_with_timestamps(
            request(AudioPcmFormat::Signed16Le),
            AudioPcmTimestampClock::MonotonicRaw,
        )
        .unwrap();
    let dma = AudioPcmTimestampRequest {
        audio_type: AudioPcmAudioTimestampType::Dma,
        include_delay: true,
    };
    for (code, reason) in [
        (EINTR, AudioPcmTimestampUnavailable::Interrupted),
        (EPIPE, AudioPcmTimestampUnavailable::Xrun),
        (ESTRPIPE, AudioPcmTimestampUnavailable::Suspended),
        (EBADFD, AudioPcmTimestampUnavailable::InvalidState),
        (ENOTTY, AudioPcmTimestampUnavailable::Unsupported),
        (ENODEV, AudioPcmTimestampUnavailable::Disconnected),
    ] {
        pcm.inject(PCM_STATUS_EXT, FakeFault::Errno(code), FakeRepeat::Once);
        let AudioPcmTimestampOutcome::Unavailable(found) = stream.status_ext(dma).unwrap() else {
            panic!("errno {code} is unavailable");
        };
        assert_eq!(found, reason, "errno {code}");
    }
    assert!(matches!(
        stream.status_ext(dma).unwrap(),
        AudioPcmTimestampOutcome::Observed(_)
    ));
    assert_clean_process();
}

#[test]
fn control_faults_surface_as_the_library_typed_errors() {
    let card = standard_card();
    card.set_control_protocol(FOREIGN_PROTOCOL);
    assert!(matches!(
        card.open_control(AudioControlOpenMode::ReadWrite),
        Err(AudioDeviceError::IncompatibleProtocol)
    ));
    card.set_control_protocol(CONTROL_PROTOCOL);
    card.inject(
        CTL_CARD_INFO,
        FakeFault::Corrupt(wrong_card),
        FakeRepeat::Once,
    );
    assert!(matches!(
        card.open_control(AudioControlOpenMode::ReadWrite),
        Err(AudioDeviceError::MalformedResponse)
    ));
    let mut device = card.open_control(AudioControlOpenMode::ReadWrite).unwrap();
    card.inject(
        CTL_ELEM_LIST,
        FakeFault::Corrupt(short_list),
        FakeRepeat::Always,
    );
    assert!(matches!(
        device.list_controls(),
        Err(AudioDeviceError::CatalogChanged)
    ));
    card.clear_faults();
    card.clear_calls();
    card.inject(CTL_ELEM_LIST, FakeFault::Errno(EIO), FakeRepeat::Once);
    assert!(matches!(
        device.list_controls(),
        Err(AudioDeviceError::Io { .. })
    ));
    assert_eq!(crate::fake_alsa::call_names(&card.calls()), ["ELEM_LIST"]);
    assert_eq!(last_errno(&card.calls(), CTL_ELEM_LIST), Some(EIO));
    let ids = device.list_controls().unwrap();
    let volume = id_named(&ids, MASTER_VOLUME);
    card.inject(CTL_ELEM_INFO, FakeFault::Corrupt(renamed), FakeRepeat::Once);
    assert!(matches!(
        device.control_info(&volume),
        Err(AudioDeviceError::StaleControl)
    ));
    card.inject(CTL_ELEM_WRITE, FakeFault::ErrnoAfter(EIO), FakeRepeat::Once);
    let Err(AudioDeviceError::WriteIndeterminate { acknowledged, .. }) =
        device.write_control(&volume, &AudioControlValues::Integer(vec![1, 1]))
    else {
        panic!("write errno after dispatch");
    };
    assert!(!acknowledged);
    assert_eq!(
        card.values(MASTER_VOLUME),
        [1, 1],
        "the write took effect before the errno"
    );
    card.inject(CTL_ELEM_READ, FakeFault::Errno(EIO), FakeRepeat::Once);
    assert!(matches!(
        device.read_control(&volume),
        Err(AudioDeviceError::Io { .. })
    ));
    card.inject(
        CTL_TLV_READ,
        FakeFault::Corrupt(oversized_tlv),
        FakeRepeat::Once,
    );
    assert!(matches!(
        device.read_control_tlv(&volume),
        Err(AudioDeviceError::TlvTooLarge)
    ));
    device.set_events_subscribed(true).unwrap();
    card.set_values(MASTER_VOLUME, &[2, 2]);
    card.inject(
        CTL_READ_EVENTS,
        FakeFault::Corrupt(zero_event_numid),
        FakeRepeat::Once,
    );
    assert!(matches!(
        device.read_events(1),
        Err(AudioDeviceError::MalformedResponse)
    ));
    card.inject(CTL_ELEM_INFO, FakeFault::Disconnect, FakeRepeat::Once);
    assert!(matches!(
        device.control_info(&volume),
        Err(AudioDeviceError::Io { .. })
    ));
    assert_eq!(
        device.read_events(1).unwrap(),
        AudioControlEventRead::Disconnected
    );
    assert_clean_process();
}
