//! Module: hex_toolkit.tests.verify_hex.b3.paired_native
//! Purpose: Prove NativeMixer and NativeRoutes attached directly to a paired AudioPcmWorker on
//! the fake card: sealed-source and opening-card qualification, read-only refusals before any
//! query, writable writes through the same worker, writes that finish after their future is
//! dropped, and which event reports taint the shared route baseline.
//! Created: 2026-11-25
//! Architecture: AudioPcmWorker::new_with_controls owns fake PCM device 0 and a ReadWrite fake
//! control node; a standalone AudioDeviceWorker and a renamed fake card provide foreign
//! identities; event reports are built from real identities without further IO.

use crate::fake_alsa::abi::CTL_ELEM_WRITE;
use crate::fake_alsa::harness::{assert_clean_process, block_on, eventually};
use crate::fake_alsa::{FakeCard, FakeCardIdentity, call_names};
use crate::hex_a3_support::poll_until;
use crate::hex_b3_support::{
    CARD, MASTER_SWITCH, MASTER_VOLUME, SOURCE_DEVICE, SPEAKER_MODE, card, control_worker,
    endpoint, id_named, request, route_binding, switch_binding, volume_binding, worker_card,
    worker_info,
};
use hex_toolkit::{
    AUDIO_CONTROL_EVENT_PAYLOAD_BYTES, AudioControlEvent, AudioControlEventChanges,
    AudioControlEventRead, AudioControlEventSource, AudioControlId, AudioControlInfo,
    AudioControlOpenMode, AudioDeviceCard, AudioDeviceError, AudioPcmDirection, AudioPcmFormat,
    AudioPcmWorker, AudioPcmWorkerReply, AudioPcmWorkerRequest, ChannelPosition, NativeMixer,
    NativeMixerError, NativeMixerGain, NativeMixerUpdate, NativeRouteError, NativeRoutes,
    SoundMode,
};

const NEW_LEVEL: i64 = 21;
const FUTURE_EVENT_TYPE: i32 = 7;
/// A notification mask bit above the four the library decodes.
const UNKNOWN_MASK_BIT: u32 = 1 << 4;

struct Paired {
    worker: AudioPcmWorker,
    card: AudioDeviceCard,
    source: AudioControlEventSource,
}

fn paired(card: &FakeCard) -> Paired {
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
    Paired {
        worker,
        card,
        source,
    }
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

fn finish(worker: AudioPcmWorker) {
    worker.request_shutdown();
    assert_eq!(block_on(worker.completion()), Ok(()));
}

fn renamed_card() -> AudioDeviceCard {
    let renamed = FakeCard::new(CARD)
        .identity(FakeCardIdentity {
            long_name: "Another fake card".to_owned(),
            ..FakeCardIdentity::default()
        })
        .build();
    worker_card(&control_worker(&renamed, AudioControlOpenMode::ReadOnly))
}

fn element(id: AudioControlId, info: bool, unknown_mask: u32) -> AudioControlEvent {
    AudioControlEvent::Element {
        id,
        changes: AudioControlEventChanges {
            value: true,
            info,
            added: false,
            tlv: false,
            unknown_mask,
        },
    }
}

#[test]
fn paired_mixers_qualify_source_and_card_and_read_only_ones_refuse_before_queries() {
    let card = card();
    let Paired {
        worker,
        card: identity,
        source,
    } = paired(&card);
    let bindings = vec![
        volume_binding(info(&worker, MASTER_VOLUME)),
        switch_binding(info(&worker, MASTER_SWITCH)),
    ];
    let standalone = control_worker(&card, AudioControlOpenMode::ReadOnly);
    let foreign = vec![volume_binding(worker_info(&standalone, MASTER_VOLUME))];
    card.clear_calls();
    let failure = block_on(NativeMixer::attach_paired(
        worker.clone(),
        source,
        identity.clone(),
        foreign,
    ))
    .map(drop)
    .unwrap_err();
    assert!(matches!(failure.cause, NativeMixerError::ForeignControls));
    let failure = block_on(NativeMixer::attach_paired(
        worker.clone(),
        source,
        renamed_card(),
        bindings.clone(),
    ))
    .map(drop)
    .unwrap_err();
    assert!(matches!(
        failure.cause,
        NativeMixerError::UnexpectedPairedReply(_)
    ));
    assert!(
        card.calls().is_empty(),
        "both refusals preceded every control ioctl"
    );
    let mixer = block_on(NativeMixer::attach_paired(
        worker.clone(),
        source,
        identity.clone(),
        bindings.clone(),
    ))
    .expect("read-only paired mixer");
    assert!(mixer.is_read_only());
    let snapshot = block_on(mixer.read()).unwrap();
    assert_eq!(snapshot.card, identity);
    assert!(block_on(mixer.read_db_metadata(ChannelPosition::FrontLeft)).is_ok());
    card.clear_calls();
    let updates = vec![NativeMixerUpdate {
        position: ChannelPosition::FrontLeft,
        gain: Some(NativeMixerGain::RawStep(NEW_LEVEL)),
        muted: None,
    }];
    let failure = block_on(mixer.apply(updates.clone())).unwrap_err();
    assert!(matches!(
        failure.cause,
        NativeMixerError::ReadOnlyPairedAttachment { updates: returned } if returned == updates
    ));
    assert!(card.calls().is_empty(), "no query or write was submitted");
    let writable = block_on(NativeMixer::attach_paired_writable(
        worker.clone(),
        source,
        identity,
        bindings,
    ))
    .expect("writable paired mixer");
    let report = block_on(writable.apply(updates.clone())).expect("paired write");
    assert_eq!(report.confirmed.len(), 1);
    assert_eq!(card.values(MASTER_VOLUME)[0], NEW_LEVEL);
    assert_eq!(
        card.clients(),
        2,
        "the paired and the standalone descriptor only"
    );

    let gate = card.gate(CTL_ELEM_WRITE, 0);
    let mut dropped = writable.apply(vec![NativeMixerUpdate {
        position: ChannelPosition::FrontRight,
        gain: None,
        muted: Some(true),
    }]);
    assert!(poll_until(&mut dropped, || {}, |_| gate.is_held()));
    drop(dropped);
    gate.release();
    assert!(
        eventually(|| card.values(MASTER_SWITCH) == [1, 0]),
        "a dispatched write finishes after its future is dropped and is not rolled back"
    );
    assert!(block_on(writable.read()).is_ok(), "the busy gate reopened");
    drop((mixer, writable, standalone));
    finish(worker);
    assert_clean_process();
}

#[test]
fn paired_routes_read_and_label_while_read_only_selection_sends_nothing() {
    let card = card();
    let Paired {
        worker,
        card: identity,
        source,
    } = paired(&card);
    let binding = route_binding(info(&worker, SPEAKER_MODE), 0);
    let standalone = control_worker(&card, AudioControlOpenMode::ReadOnly);
    let foreign = route_binding(worker_info(&standalone, SPEAKER_MODE), 0);
    card.clear_calls();
    let failure = block_on(NativeRoutes::attach_paired(
        worker.clone(),
        source,
        identity.clone(),
        foreign,
    ))
    .map(drop)
    .unwrap_err();
    assert!(matches!(failure.cause, NativeRouteError::InvalidBinding));
    let failure = block_on(NativeRoutes::attach_paired(
        worker.clone(),
        source,
        renamed_card(),
        binding.clone(),
    ))
    .map(drop)
    .unwrap_err();
    assert!(matches!(
        failure.cause,
        NativeRouteError::UnexpectedPairedReply(_)
    ));
    assert!(card.calls().is_empty());
    let routes = block_on(NativeRoutes::attach_paired(
        worker.clone(),
        source,
        identity.clone(),
        binding.clone(),
    ))
    .expect("read-only paired routes");
    assert!(routes.is_read_only());
    assert_eq!(routes.card(), &identity);
    card.set_values(SPEAKER_MODE, &[2]);
    assert_eq!(
        block_on(routes.read()).unwrap().mode,
        Some(SoundMode::Surround71)
    );
    assert_eq!(block_on(routes.enumerated_item(1)).unwrap().name(), "5.1");
    card.clear_calls();
    assert!(matches!(
        block_on(routes.select(SoundMode::Stereo))
            .unwrap_err()
            .cause,
        NativeRouteError::ReadOnlyPairedAttachment {
            requested: SoundMode::Stereo
        }
    ));
    assert!(card.calls().is_empty());
    let writable = block_on(NativeRoutes::attach_paired_writable(
        worker.clone(),
        source,
        identity,
        binding,
    ))
    .unwrap();
    let selection = block_on(writable.select(SoundMode::Stereo)).unwrap();
    assert!(selection.wrote_control);
    assert_eq!(card.values(SPEAKER_MODE), [0]);
    assert_eq!(
        call_names(&card.calls())
            .iter()
            .filter(|name| **name == "ELEM_WRITE")
            .count(),
        1
    );
    assert!(
        !routes.is_baseline_invalidated(),
        "attachments keep separate baselines"
    );
    drop((routes, writable, standalone));
    finish(worker);
    assert_clean_process();
}

#[test]
fn only_relevant_or_unknown_event_evidence_taints_every_clone_of_a_paired_route() {
    let card = card();
    let Paired {
        worker,
        card: identity,
        source,
    } = paired(&card);
    let speaker = info(&worker, SPEAKER_MODE);
    let other = *info(&worker, MASTER_VOLUME).id();
    let bound = *speaker.id();
    let routes = block_on(NativeRoutes::attach_paired(
        worker.clone(),
        source,
        identity,
        route_binding(speaker, 0),
    ))
    .unwrap();
    let clone = routes.clone();
    let harmless = [
        Ok(AudioControlEventRead::WouldBlock),
        Ok(AudioControlEventRead::Events(Vec::new())),
        Ok(AudioControlEventRead::Events(vec![
            element(bound, false, 0),
            element(other, true, 0),
            AudioControlEvent::Removed { id: other },
        ])),
    ];
    for report in harmless {
        assert_eq!(routes.observe_control_events(&report).unwrap(), false);
    }
    let tainting: Vec<Result<AudioControlEventRead, AudioDeviceError>> = vec![
        Ok(AudioControlEventRead::Events(vec![element(bound, true, 0)])),
        Ok(AudioControlEventRead::Events(vec![
            AudioControlEvent::Removed { id: bound },
        ])),
        Ok(AudioControlEventRead::Events(vec![element(
            other,
            false,
            UNKNOWN_MASK_BIT,
        )])),
        Ok(AudioControlEventRead::Events(vec![
            AudioControlEvent::Unknown {
                event_type: FUTURE_EVENT_TYPE,
                payload: [0; AUDIO_CONTROL_EVENT_PAYLOAD_BYTES],
            },
        ])),
        Ok(AudioControlEventRead::Interrupted),
        Ok(AudioControlEventRead::Disconnected),
        Err(AudioDeviceError::MalformedResponse),
    ];
    for report in tainting {
        let fresh = block_on(NativeRoutes::attach_paired(
            worker.clone(),
            source,
            routes.card().clone(),
            routes.binding().clone(),
        ))
        .unwrap();
        assert_eq!(
            fresh.observe_control_events(&report).unwrap(),
            true,
            "{report:?}"
        );
        assert!(fresh.clone().is_baseline_invalidated());
    }
    assert!(!clone.is_baseline_invalidated());
    assert!(
        routes
            .observe_control_events(&Ok(AudioControlEventRead::Disconnected))
            .unwrap()
    );
    assert!(
        clone.is_baseline_invalidated(),
        "clones share the monotonic taint"
    );
    assert!(
        routes
            .observe_control_events(&Ok(AudioControlEventRead::WouldBlock))
            .unwrap(),
        "taint never clears"
    );
    card.clear_calls();
    assert!(matches!(
        block_on(clone.read()).unwrap_err().cause,
        NativeRouteError::BaselineInvalidated
    ));
    assert!(card.calls().is_empty());
    drop((routes, clone));
    finish(worker);
    assert_clean_process();
}
