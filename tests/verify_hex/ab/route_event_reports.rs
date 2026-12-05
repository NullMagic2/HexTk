//! Module: hex_toolkit.tests.verify_hex.ab.route_event_reports
//! Purpose: Prove NativeRoutes::observe_control_event_report admits a borrowed control-event
//! report only from the attachment's exact sealed paired source and within the record and
//! retained-capacity bounds, checked before any record is read; refused reports leave the
//! shared taint untouched, and only admitted reports can invalidate the baseline.
//! Created: 2026-12-04
//! Architecture: AudioPcmWorker::new_with_controls owns fake PCM device 0 and a ReadWrite fake
//! control node; a second ReadOnly descriptor on the same fake card is the foreign source;
//! reports are built from real sealed sources without further IO.

use crate::fake_alsa::FakeCard;
use crate::fake_alsa::harness::{assert_clean_process, block_on};
use crate::hex_b3_support::{
    SOURCE_DEVICE, SPEAKER_MODE, card, endpoint, id_named, request, route_binding,
};
use hex_toolkit::audio_device::{
    AudioControlEventAdmissionError, AudioControlEventReadOutcome, AudioControlEventRecord,
    AudioControlEventReport, MAX_AUDIO_CONTROL_EVENT_BYTES,
};
use hex_toolkit::{
    AUDIO_CONTROL_EVENT_RECORD_BYTES, AudioControlEvent, AudioControlEventChanges,
    AudioControlEventSource, AudioControlId, AudioControlInfo, AudioControlOpenMode,
    AudioDeviceCard, AudioDeviceError, AudioPcmDirection, AudioPcmFormat, AudioPcmWorker,
    AudioPcmWorkerReply, AudioPcmWorkerRequest, MAX_AUDIO_CONTROL_EVENTS, NativeRouteError,
    NativeRoutes,
};

fn paired(card: &FakeCard) -> (AudioPcmWorker, AudioDeviceCard, AudioControlEventSource) {
    let worker = AudioPcmWorker::new_with_controls(
        endpoint(SOURCE_DEVICE, AudioPcmDirection::Playback),
        request(AudioPcmFormat::Signed16Le),
        card.paired_factory(
            SOURCE_DEVICE,
            AudioPcmDirection::Playback,
            AudioControlOpenMode::ReadWrite,
        ),
    )
    .expect("paired worker");
    let AudioPcmWorkerReply::ControlCardInfo { card, source, .. } = block_on(
        worker
            .submit(AudioPcmWorkerRequest::ControlCardInfo)
            .unwrap(),
    )
    .unwrap() else {
        panic!("card reply");
    };
    (worker, card, source)
}

fn info(worker: &AudioPcmWorker, name: &str) -> AudioControlInfo {
    let AudioPcmWorkerReply::Controls(Ok(ids)) =
        block_on(worker.submit(AudioPcmWorkerRequest::ListControls).unwrap()).unwrap()
    else {
        panic!("controls");
    };
    let AudioPcmWorkerReply::ControlInfo { outcome, .. } = block_on(
        worker
            .submit(AudioPcmWorkerRequest::ControlInfo(id_named(&ids, name)))
            .unwrap(),
    )
    .unwrap() else {
        panic!("info");
    };
    outcome.unwrap()
}

fn record(
    index: usize,
    decoded: Result<AudioControlEvent, AudioDeviceError>,
) -> AudioControlEventRecord {
    AudioControlEventRecord {
        offset: index * AUDIO_CONTROL_EVENT_RECORD_BYTES,
        event_type: 0,
        raw_mask: 1,
        bytes: [0; AUDIO_CONTROL_EVENT_RECORD_BYTES],
        decoded,
    }
}

fn value_only(id: AudioControlId) -> Result<AudioControlEvent, AudioDeviceError> {
    Ok(AudioControlEvent::Element {
        id,
        changes: AudioControlEventChanges {
            value: true,
            info: false,
            added: false,
            tlv: false,
            unknown_mask: 0,
        },
    })
}

fn delivered(
    source: AudioControlEventSource,
    requested_records: usize,
    records: Vec<AudioControlEventRecord>,
    trailing_bytes: usize,
) -> AudioControlEventReport {
    AudioControlEventReport {
        source,
        requested_records,
        outcome: AudioControlEventReadOutcome::Delivered {
            reported_bytes: records.len() * AUDIO_CONTROL_EVENT_RECORD_BYTES + trailing_bytes,
            records,
            trailing_bytes,
        },
    }
}

fn refused(result: Result<bool, NativeRouteError>) -> AudioControlEventAdmissionError {
    match result {
        Err(NativeRouteError::EventReportRefused(reason)) => reason,
        other => panic!("expected an admission refusal, got {other:?}"),
    }
}

#[test]
fn route_event_reports_need_the_exact_paired_source_and_bounds_and_refusals_never_taint() {
    let card = card();
    let (worker, identity, source) = paired(&card);
    let foreign = card
        .open_control(AudioControlOpenMode::ReadOnly)
        .unwrap()
        .event_source();
    assert_ne!(
        foreign, source,
        "another descriptor of the same card is foreign"
    );
    let speaker = info(&worker, SPEAKER_MODE);
    let bound = *speaker.id();
    let routes = block_on(NativeRoutes::attach_paired(
        worker.clone(),
        source,
        identity,
        route_binding(speaker, 0),
    ))
    .unwrap();
    let clone = routes.clone();
    let removal = || record(0, Ok(AudioControlEvent::Removed { id: bound }));
    card.clear_calls();

    // Normal: admitted reports with value-only records, or nothing pending, keep the baseline.
    let harmless = delivered(source, 1, vec![record(0, value_only(bound))], 0);
    assert_eq!(
        routes.observe_control_event_report(&harmless).unwrap(),
        false
    );
    let empty = AudioControlEventReport {
        source,
        requested_records: 1,
        outcome: AudioControlEventReadOutcome::WouldBlock,
    };
    assert_eq!(routes.observe_control_event_report(&empty).unwrap(), false);

    // Lifecycle: a foreign source refuses before its tainting record is read, without taint.
    let foreign_removal = delivered(foreign, 1, vec![removal()], 0);
    assert_eq!(
        refused(routes.observe_control_event_report(&foreign_removal)),
        AudioControlEventAdmissionError::ForeignSource
    );
    let foreign_failure = AudioControlEventReport {
        source: foreign,
        requested_records: 1,
        outcome: AudioControlEventReadOutcome::Interrupted,
    };
    assert_eq!(
        refused(clone.observe_control_event_report(&foreign_failure)),
        AudioControlEventAdmissionError::ForeignSource
    );
    assert!(!routes.is_baseline_invalidated() && !clone.is_baseline_invalidated());

    // Boundary: request counts, vector lengths and retained capacities refuse without taint.
    for requested in [0, MAX_AUDIO_CONTROL_EVENTS + 1] {
        assert_eq!(
            refused(routes.observe_control_event_report(&delivered(
                source,
                requested,
                vec![removal()],
                0
            ))),
            AudioControlEventAdmissionError::RequestedRecords
        );
    }
    let too_many = delivered(source, 1, vec![removal(), record(1, value_only(bound))], 0);
    assert_eq!(
        refused(routes.observe_control_event_report(&too_many)),
        AudioControlEventAdmissionError::RecordCount
    );
    let mut oversized_capacity = Vec::with_capacity(MAX_AUDIO_CONTROL_EVENTS + 1);
    oversized_capacity.push(removal());
    assert!(
        oversized_capacity.capacity() * AUDIO_CONTROL_EVENT_RECORD_BYTES
            > MAX_AUDIO_CONTROL_EVENT_BYTES
    );
    assert_eq!(
        refused(routes.observe_control_event_report(&delivered(
            source,
            MAX_AUDIO_CONTROL_EVENTS,
            oversized_capacity,
            0
        ))),
        AudioControlEventAdmissionError::RetainedCapacity
    );
    assert!(!clone.is_baseline_invalidated(), "refusals never taint");
    let mut full = Vec::with_capacity(MAX_AUDIO_CONTROL_EVENTS);
    full.extend((0..MAX_AUDIO_CONTROL_EVENTS).map(|index| record(index, value_only(bound))));
    assert!(full.capacity() * AUDIO_CONTROL_EVENT_RECORD_BYTES <= MAX_AUDIO_CONTROL_EVENT_BYTES);
    assert_eq!(
        routes
            .observe_control_event_report(&delivered(source, MAX_AUDIO_CONTROL_EVENTS, full, 0))
            .unwrap(),
        false,
        "exactly the record and byte bounds is admitted"
    );

    assert!(
        card.calls().is_empty(),
        "admission and observation perform no IO"
    );

    // Only admitted evidence taints: undecodable records, trailing bytes and oversized reads.
    let tainting = [
        delivered(
            source,
            1,
            vec![record(0, Err(AudioDeviceError::MalformedResponse))],
            0,
        ),
        delivered(source, 1, vec![record(0, value_only(bound))], 1),
        AudioControlEventReport {
            source,
            requested_records: 1,
            outcome: AudioControlEventReadOutcome::Oversized {
                reported_bytes: MAX_AUDIO_CONTROL_EVENT_BYTES + 1,
            },
        },
        delivered(source, 1, vec![removal()], 0),
    ];
    for report in &tainting {
        let fresh = block_on(NativeRoutes::attach_paired(
            worker.clone(),
            source,
            routes.card().clone(),
            routes.binding().clone(),
        ))
        .unwrap();
        assert_eq!(
            fresh.observe_control_event_report(report).unwrap(),
            true,
            "{report:?}"
        );
        assert!(fresh.clone().is_baseline_invalidated());
    }
    assert!(
        !clone.is_baseline_invalidated(),
        "attachments keep separate baselines"
    );
    card.clear_calls();
    assert!(routes.observe_control_event_report(&tainting[3]).unwrap());
    assert!(clone.is_baseline_invalidated(), "clones share the taint");
    assert_eq!(
        refused(clone.observe_control_event_report(&foreign_removal)),
        AudioControlEventAdmissionError::ForeignSource,
        "a tainted attachment still refuses foreign reports"
    );
    assert!(
        routes.observe_control_event_report(&empty).unwrap(),
        "taint never clears"
    );
    assert!(card.calls().is_empty(), "observing reports performs no IO");

    drop((routes, clone));
    worker.request_shutdown();
    assert_eq!(block_on(worker.completion()), Ok(()));
    assert_clean_process();
}
