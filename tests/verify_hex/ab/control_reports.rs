//! Module: hex_toolkit.tests.verify_hex.ab.control_reports
//! Purpose: Prove owned control-event reports (sealed source, offsets, literal masks, raw bytes,
//! independent decode failures, untouched I/O errors, bounded admission), partial PCM
//! discovery history and associated channel-map TLV qualification that keeps the raw read.
//! Created: 2026-12-04
//! Architecture: Control descriptors on the hex3-b and fake self-test cards; a foreign fake
//! client produces events, read faults and buffer corruption reach the failure paths.

use crate::fake_alsa::abi::{
    CTL_PCM_INFO, CTL_READ_EVENTS, EINTR, EINVAL, ELEM_ID_NUMID, ENXIO, EVENT_ID, put_u32,
};
use crate::fake_alsa::harness::assert_clean_process;
use crate::fake_alsa::{FakeCard, FakeFault, FakePcmSpec, FakeRepeat};
use crate::hex_b3_support::{CHANNELS, HEADPHONE_VOLUME, MASTER_SWITCH, MASTER_VOLUME, card};
use hex_toolkit::audio_device::{
    AudioControlEventAdmissionError, AudioControlEventReadOutcome, MAX_AUDIO_CONTROL_EVENT_BYTES,
};
use hex_toolkit::{
    AUDIO_CONTROL_EVENT_RECORD_BYTES, AudioControlEvent, AudioControlOpenMode,
    AudioControlPcmAssociation, AudioControlPcmProbe, AudioDeviceError, AudioPcmDirection,
    AudioPcmFormat, MAX_AUDIO_CONTROL_EVENTS,
};

const LEVEL: i64 = 41;
const LIMIT: usize = 8;
const CHANGE_VALUE: u32 = 1;
const CHANGE_INFO: u32 = 1 << 1;
const FUTURE_BIT: u32 = 1 << 9;

fn zero_second_numid(buffer: &mut [u8]) {
    put_u32(
        buffer,
        AUDIO_CONTROL_EVENT_RECORD_BYTES + EVENT_ID + ELEM_ID_NUMID,
        0,
    );
}

#[test]
fn event_reports_keep_source_offsets_masks_bytes_and_later_records_after_a_bad_one() {
    let card = card();
    let mut device = card.open_control(AudioControlOpenMode::ReadOnly).unwrap();
    assert!(matches!(
        device.read_event_report(LIMIT),
        Err(AudioDeviceError::EventsNotSubscribed)
    ));
    device.set_events_subscribed(true).unwrap();
    let source = device.event_source();
    let empty = device.read_event_report(LIMIT).unwrap();
    assert_eq!(
        empty.source, source,
        "even an empty outcome names its descriptor"
    );
    assert!(matches!(
        empty.outcome,
        AudioControlEventReadOutcome::WouldBlock
    ));
    assert!(!empty.requires_rescan() && empty.records().is_empty());
    card.set_values(MASTER_VOLUME, &[LEVEL; CHANNELS]);
    card.notify(MASTER_SWITCH, CHANGE_INFO | FUTURE_BIT);
    let report = device.read_event_report(LIMIT).unwrap();
    let AudioControlEventReadOutcome::Delivered {
        reported_bytes,
        records,
        trailing_bytes,
    } = &report.outcome
    else {
        panic!("delivered records");
    };
    assert_eq!(*trailing_bytes, 0);
    assert_eq!(
        *reported_bytes,
        records.len() * AUDIO_CONTROL_EVENT_RECORD_BYTES
    );
    let offsets: Vec<usize> = records.iter().map(|record| record.offset).collect();
    let expected: Vec<usize> = (0..records.len())
        .map(|index| index * AUDIO_CONTROL_EVENT_RECORD_BYTES)
        .collect();
    assert_eq!(offsets, expected, "ordered delivered offsets");
    assert!(
        records
            .iter()
            .any(|record| record.raw_mask & FUTURE_BIT != 0),
        "literal mask kept"
    );
    let value_only = records
        .iter()
        .find(|record| record.raw_mask == CHANGE_VALUE)
        .expect("a value-only record");
    assert!(
        !value_only.requires_rescan(),
        "value changes need value reads, not a rescan"
    );
    assert!(
        report.requires_rescan(),
        "info and unknown bits ask for a rescan"
    );
    assert!(
        records
            .iter()
            .all(|record| record.event_type == 0 && record.decoded.is_ok())
    );
    card.set_values(MASTER_VOLUME, &[LEVEL + 1; CHANNELS]);
    card.notify(MASTER_SWITCH, CHANGE_VALUE);
    card.notify(HEADPHONE_VOLUME, CHANGE_VALUE);
    card.inject(
        CTL_READ_EVENTS,
        FakeFault::Corrupt(zero_second_numid),
        FakeRepeat::Once,
    );
    let damaged = device.read_event_report(LIMIT).unwrap();
    let records = damaged.records();
    assert!(records.len() >= 3);
    assert!(records[0].decoded.is_ok());
    assert!(matches!(
        records[1].decoded,
        Err(AudioDeviceError::MalformedResponse)
    ));
    assert!(
        records[2].decoded.is_ok(),
        "later records survive a bad one"
    );
    assert_eq!(
        &records[1].bytes[EVENT_ID + ELEM_ID_NUMID..][..4],
        &[0; 4],
        "raw bytes kept"
    );
    assert!(records[1].requires_rescan());
    assert!(matches!(
        records[2].decoded,
        Ok(AudioControlEvent::Element { ref id, .. }) if source.owns(id)
    ));
    drop(device);
    assert_clean_process();
}

#[test]
fn event_report_outcomes_distinguish_interruption_failure_and_disconnect_errno() {
    let card = card();
    let mut device = card.open_control(AudioControlOpenMode::ReadOnly).unwrap();
    device.set_events_subscribed(true).unwrap();
    assert!(matches!(
        device.read_event_report(0),
        Err(AudioDeviceError::InvalidEventLimit)
    ));
    assert!(matches!(
        device.read_event_report(MAX_AUDIO_CONTROL_EVENTS + 1),
        Err(AudioDeviceError::InvalidEventLimit)
    ));
    card.inject(CTL_READ_EVENTS, FakeFault::Errno(EINTR), FakeRepeat::Once);
    let interrupted = device.read_event_report(LIMIT).unwrap();
    assert!(matches!(
        interrupted.outcome,
        AudioControlEventReadOutcome::Interrupted
    ));
    card.inject(CTL_READ_EVENTS, FakeFault::Errno(EINVAL), FakeRepeat::Once);
    let failed = device.read_event_report(LIMIT).unwrap();
    assert!(matches!(
        &failed.outcome,
        AudioControlEventReadOutcome::Failed(source) if source.raw_os_error() == Some(EINVAL)
    ));
    assert_eq!(failed.source, device.event_source());
    card.set_values(MASTER_VOLUME, &[LEVEL; CHANNELS]);
    let one = device.read_event_report(1).unwrap();
    assert_eq!(
        (one.records().len(), one.requested_records),
        (1, 1),
        "bounded by the limit"
    );
    card.disconnect();
    let removed = device.read_event_report(LIMIT).unwrap();
    assert!(matches!(
        &removed.outcome,
        AudioControlEventReadOutcome::Disconnected(Some(source)) if source.raw_os_error().is_some()
    ));
    assert!(!removed.requires_rescan());
    drop(device);
    assert_clean_process();
}

#[test]
fn event_report_admission_checks_source_and_bounds_before_reading_records() {
    let card = card();
    let mut device = card.open_control(AudioControlOpenMode::ReadOnly).unwrap();
    let mut other = card.open_control(AudioControlOpenMode::ReadOnly).unwrap();
    device.set_events_subscribed(true).unwrap();
    card.set_values(MASTER_VOLUME, &[LEVEL; CHANNELS]);
    let mut report = device.read_event_report(LIMIT).unwrap();
    assert_eq!(report.admit_for(device.event_source()), Ok(()));
    assert_eq!(
        report.admit_for(other.event_source()),
        Err(AudioControlEventAdmissionError::ForeignSource),
        "another descriptor of the same card is foreign"
    );
    report.requested_records = 0;
    assert_eq!(
        report.admit_for(device.event_source()),
        Err(AudioControlEventAdmissionError::RequestedRecords)
    );
    report.requested_records = MAX_AUDIO_CONTROL_EVENTS + 1;
    assert_eq!(
        report.admit_for(device.event_source()),
        Err(AudioControlEventAdmissionError::RequestedRecords)
    );
    report.requested_records = 1;
    if let AudioControlEventReadOutcome::Delivered { records, .. } = &mut report.outcome {
        let copy = hex_toolkit::audio_device::AudioControlEventRecord {
            offset: AUDIO_CONTROL_EVENT_RECORD_BYTES,
            event_type: records[0].event_type,
            raw_mask: records[0].raw_mask,
            bytes: records[0].bytes,
            decoded: Err(AudioDeviceError::MalformedResponse),
        };
        records.push(copy);
    }
    assert_eq!(
        report.admit_for(device.event_source()),
        Err(AudioControlEventAdmissionError::RecordCount)
    );
    report.requested_records = MAX_AUDIO_CONTROL_EVENTS;
    if let AudioControlEventReadOutcome::Delivered { records, .. } = &mut report.outcome {
        records.reserve(MAX_AUDIO_CONTROL_EVENT_BYTES);
    }
    assert_eq!(
        report.admit_for(device.event_source()),
        Err(AudioControlEventAdmissionError::RetainedCapacity),
        "retained capacity counts against the byte bound"
    );
    other.set_events_subscribed(true).unwrap();
    let foreign_empty = other.read_event_report(LIMIT).unwrap();
    assert_eq!(
        foreign_empty.admit_for(device.event_source()),
        Err(AudioControlEventAdmissionError::ForeignSource)
    );
    drop((device, other));
    assert_clean_process();
}

#[test]
fn discovery_history_keeps_probes_attempts_end_marker_and_the_original_stop() {
    let card = FakeCard::new(crate::hex_b3_support::CARD + 3)
        .with_pcm(FakePcmSpec::new(0, AudioPcmDirection::Playback))
        .with_pcm(FakePcmSpec::new(1, AudioPcmDirection::Playback))
        .with_pcm(FakePcmSpec::new(1, AudioPcmDirection::Capture))
        .build();
    let mut device = card.open_control(AudioControlOpenMode::ReadOnly).unwrap();
    let complete = device.pcm_discovery_history();
    assert!(complete.end_marker && complete.stop.is_none());
    assert_eq!(
        (complete.enumeration_attempts, complete.probe_attempts),
        (3, 4)
    );
    assert!(matches!(
        complete.probes.as_slice(),
        [
            AudioControlPcmProbe::Present(_),
            AudioControlPcmProbe::Absent { .. },
            AudioControlPcmProbe::Present(_),
            AudioControlPcmProbe::Present(_)
        ]
    ));
    card.inject(CTL_PCM_INFO, FakeFault::Errno(ENXIO), FakeRepeat::Once);
    let stopped = device.pcm_discovery_history();
    assert!(!stopped.end_marker, "no end marker after a stop");
    assert!(matches!(
        &stopped.stop,
        Some(AudioDeviceError::Io { source, .. }) if source.raw_os_error() == Some(ENXIO)
    ));
    assert_eq!(
        (stopped.enumeration_attempts, stopped.probe_attempts),
        (1, 1)
    );
    assert!(
        stopped.probes.is_empty(),
        "the failed probe is the stop, not an absence"
    );
    let old = device.list_pcm_endpoints();
    assert_eq!(old.unwrap().len(), 4, "the old API is unchanged");
    card.disconnect();
    let removed = device.pcm_discovery_history();
    assert_eq!(
        (removed.enumeration_attempts, removed.probe_attempts),
        (1, 0)
    );
    assert!(removed.stop.is_some() && removed.probes.is_empty());
    drop(device);
    assert_clean_process();
}

#[test]
fn associated_tlv_reports_keep_the_raw_read_beside_an_independent_qualification() {
    let card = crate::hex_fake_support::standard_card();
    let pcm = card.pcm(0, AudioPcmDirection::Playback);
    let stream = pcm
        .open_device()
        .unwrap()
        .configure(crate::hex_fake_support::request(AudioPcmFormat::Signed16Le))
        .unwrap();
    let mut control = card.open_control(AudioControlOpenMode::ReadOnly).unwrap();
    let ids = control.list_controls().unwrap();
    let map = crate::hex_fake_support::id_named(&ids, "Playback Channel Map");
    let channels = stream.config().channels;
    let qualified = control.read_associated_channel_map_tlv_report(
        &map,
        AudioControlPcmAssociation::from_pcm_info(stream.info(), 0),
        channels,
    );
    assert!(qualified.qualified().is_some());
    assert!(matches!(qualified.qualification, Some(Ok(()))));
    let other_subdevice = control.read_associated_channel_map_tlv_report(
        &map,
        AudioControlPcmAssociation::from_pcm_info(stream.info(), 1),
        channels,
    );
    assert!(matches!(other_subdevice.qualification, Some(Err(_))));
    assert_eq!(
        other_subdevice.raw.as_ref().unwrap().words(),
        qualified.raw.as_ref().unwrap().words(),
        "the raw success survives a failed qualification"
    );
    assert!(other_subdevice.qualified().is_none());
    let mut foreign = card.open_control(AudioControlOpenMode::ReadOnly).unwrap();
    let foreign_report = foreign.read_associated_channel_map_tlv_report(
        &map,
        AudioControlPcmAssociation::from_pcm_info(stream.info(), 0),
        channels,
    );
    assert!(
        foreign_report.raw.is_err() || matches!(foreign_report.qualification, Some(Err(_))),
        "an id sealed to another descriptor never qualifies"
    );
    let volume = crate::hex_fake_support::id_named(&ids, crate::hex_fake_support::MASTER_VOLUME);
    let wrong = control.read_associated_channel_map_tlv_report(
        &volume,
        AudioControlPcmAssociation::from_pcm_info(stream.info(), 0),
        channels,
    );
    assert!(
        wrong.raw.is_err() && wrong.qualification.is_none(),
        "None only after a failed read"
    );
    drop((control, foreign, stream));
    assert_clean_process();
}

#[test]
fn device_workers_forward_the_original_event_report_with_its_sealed_source() {
    use hex_toolkit::{AudioDeviceReply, AudioDeviceRequest};
    let card = card();
    let worker = crate::hex_b3_support::control_worker(&card, AudioControlOpenMode::ReadOnly);
    let ids = crate::hex_b3_support::worker_ids(&worker);
    let volume = crate::hex_b3_support::id_named(&ids, MASTER_VOLUME);
    assert!(matches!(
        crate::hex_b3_support::device_reply(&worker, AudioDeviceRequest::SubscribeEvents(true)),
        AudioDeviceReply::EventsSubscribed(true)
    ));
    let AudioDeviceReply::EventReport(empty) = crate::hex_b3_support::device_reply(
        &worker,
        AudioDeviceRequest::ReadEventReport { limit: LIMIT },
    ) else {
        panic!("event report");
    };
    assert!(
        empty.source.owns(&volume),
        "the empty report names the worker's descriptor"
    );
    assert!(matches!(
        empty.outcome,
        AudioControlEventReadOutcome::WouldBlock
    ));
    card.set_values(MASTER_VOLUME, &[LEVEL; CHANNELS]);
    card.notify(MASTER_VOLUME, CHANGE_INFO);
    let AudioDeviceReply::EventReport(report) = crate::hex_b3_support::device_reply(
        &worker,
        AudioDeviceRequest::ReadEventReport { limit: LIMIT },
    ) else {
        panic!("event report");
    };
    assert_eq!(report.source, empty.source);
    assert!(
        report.requires_rescan(),
        "the info change is forwarded as a rescan trigger"
    );
    assert!(report.records().iter().all(|record| matches!(
        &record.decoded,
        Ok(AudioControlEvent::Element { id, .. }) if *id == volume
    )));
    assert_eq!(report.admit_for(empty.source), Ok(()));
    drop(worker);
    assert_clean_process();
}
