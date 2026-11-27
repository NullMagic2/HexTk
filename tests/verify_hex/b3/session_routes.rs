//! Module: hex_toolkit.tests.verify_hex.b3.session_routes
//! Purpose: Prove session route attachment on the fake card: full-vector observations that keep
//! unmapped choices, explicit labels, selection that preserves other slots and skips no-op
//! writes, refusals before any request, races between the two preflight reads or before the
//! readback, and event reports that taint the shared paired baseline.
//! Created: 2026-11-25
//! Architecture: Paired playback sessions on fake device 0 attach the four-choice speaker and
//! two-slot line selectors; card drivers change values or metadata, FakeGates park one ELEM_READ
//! so a hardware change lands exactly between two library reads.

use crate::fake_alsa::abi::{CTL_ELEM_READ, CTL_ELEM_WRITE};
use crate::fake_alsa::harness::{assert_clean_process, block_on};
use crate::fake_alsa::{FakeCard, FakeFault, FakeRepeat, call_names};
use crate::hex_a3_support::poll_until;
use crate::hex_b3_support::{
    CARD, CHANNELS, EIO, LINE_MODE, MASTER_VOLUME, SOURCE_DEVICE, SPEAKER_ITEMS, SPEAKER_MODE,
    UNMAPPED_ITEM, card, control_worker, finish, paired_card, paired_info, paired_session,
    pcm_session, proposal, route_binding, session_reply, worker_card, worker_info,
};
use hex_toolkit::{
    AudioControlOpenMode, AudioDeviceError, AudioPcmDirection, AudioPcmState, AudioPcmWorkerReply,
    AudioPcmWorkerRequest, AudioSession, AudioSessionError, NativeRouteBinding, NativeRouteChoice,
    NativeRouteError, NativeRoutes, SoundMode,
};

const OTHER_CARD: u32 = CARD + 1;
const EVENT_LIMIT: usize = 8;
const NEW_LEVEL: i64 = 12;

fn writes(card: &FakeCard) -> usize {
    call_names(&card.calls())
        .iter()
        .filter(|name| **name == "ELEM_WRITE")
        .count()
}

fn route_cause(result: Result<impl std::fmt::Debug, AudioSessionError>) -> NativeRouteError {
    match result {
        Err(AudioSessionError::Route(failure)) => failure.cause,
        other => panic!("route failure expected, got {other:?}"),
    }
}

fn attach(session: &AudioSession, name: &str, slot: usize, writable: bool) {
    let binding = route_binding(paired_info(session, name), slot);
    block_on(session.attach_paired_routes(paired_card(session), binding, writable))
        .expect("paired routes");
}

#[test]
fn paired_routes_observe_full_vectors_and_select_one_slot_without_touching_the_pcm() {
    let card = card();
    let session = paired_session(&card);
    attach(&session, LINE_MODE, 1, true);
    assert!(session.routes_bound() && !session.routes_baseline_invalidated());
    let observation = block_on(session.observe_routes()).expect("observation");
    assert_eq!(observation.values, [0, 0]);
    assert_eq!(
        (observation.item_index, observation.mode),
        (0, Some(SoundMode::Stereo))
    );
    card.set_values(LINE_MODE, &[i64::from(UNMAPPED_ITEM), 0]);
    let observation = block_on(session.observe_routes()).unwrap();
    assert_eq!(
        observation.values,
        [UNMAPPED_ITEM, 0],
        "unmapped choices stay in the native vector"
    );
    card.clear_calls();
    let selection = block_on(session.select_route(SoundMode::Surround51)).expect("selection");
    assert!(selection.wrote_control && selection.matches_requested);
    assert_eq!(selection.requested, SoundMode::Surround51);
    assert_eq!(selection.observation.values, [UNMAPPED_ITEM, 1]);
    assert_eq!(selection.observation.mode, Some(SoundMode::Surround51));
    assert_eq!(card.values(LINE_MODE), [i64::from(UNMAPPED_ITEM), 1]);
    assert_eq!(writes(&card), 1);
    let again = block_on(session.select_route(SoundMode::Surround51)).unwrap();
    assert!(!again.wrote_control, "an observed no-op skips the write");
    assert_eq!(writes(&card), 1);
    card.set_values(LINE_MODE, &[0, i64::from(UNMAPPED_ITEM)]);
    let observation = block_on(session.observe_routes()).unwrap();
    assert_eq!(
        (observation.item_index, observation.mode),
        (UNMAPPED_ITEM, None),
        "no mode is inferred for an unmapped choice"
    );
    let item = block_on(session.observe_route_item(UNMAPPED_ITEM)).expect("label");
    assert_eq!(item.name(), SPEAKER_ITEMS[UNMAPPED_ITEM as usize]);
    assert_eq!(item.control_info(), &paired_info(&session, LINE_MODE));
    let AudioPcmWorkerReply::StatusObserved(status) =
        session_reply(&session, AudioPcmWorkerRequest::Status)
    else {
        panic!("status");
    };
    assert_eq!(
        status.state,
        AudioPcmState::Setup,
        "routes never reconfigure the PCM"
    );
    assert_eq!(session.declared_positions().len(), CHANNELS);
    assert_eq!(card.clients(), 1);
    finish(session);
    assert_clean_process();
}

#[test]
fn route_refusals_precede_every_native_request() {
    let card = card();
    let session = paired_session(&card);
    assert!(matches!(
        block_on(session.observe_routes()),
        Err(AudioSessionError::RoutesNotBound)
    ));
    assert!(matches!(
        block_on(session.select_route(SoundMode::Stereo)),
        Err(AudioSessionError::RoutesNotBound)
    ));
    assert!(matches!(
        block_on(session.observe_route_item(0)),
        Err(AudioSessionError::RoutesNotBound)
    ));
    let info = paired_info(&session, SPEAKER_MODE);
    let identity = paired_card(&session);
    let standalone = control_worker(&card, AudioControlOpenMode::ReadWrite);
    let foreign = route_binding(worker_info(&standalone, SPEAKER_MODE), 0);
    let other_card = worker_card(&control_worker(
        &FakeCard::new(OTHER_CARD).build(),
        AudioControlOpenMode::ReadOnly,
    ));
    for (attach_card, binding) in [
        (other_card, route_binding(info.clone(), 0)),
        (identity.clone(), foreign.clone()),
    ] {
        assert!(matches!(
            block_on(session.attach_paired_routes(attach_card, binding, true)),
            Err(AudioSessionError::InvalidRouteBinding)
        ));
    }
    let pcm_only = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Capture));
    assert!(matches!(
        block_on(pcm_only.attach_paired_routes(
            identity.clone(),
            route_binding(info.clone(), 0),
            false
        )),
        Err(AudioSessionError::InvalidRouteBinding)
    ));
    let standalone_routes = block_on(NativeRoutes::attach(
        standalone.clone(),
        worker_card(&standalone),
        foreign,
    ))
    .expect("standalone routes");
    assert!(matches!(
        session.bind_routes(&standalone_routes),
        Err(AudioSessionError::InvalidRouteBinding)
    ));
    assert!(!session.routes_bound());

    attach(&session, SPEAKER_MODE, 0, false);
    card.clear_calls();
    assert!(matches!(
        route_cause(block_on(session.select_route(SoundMode::Surround71))),
        NativeRouteError::ReadOnlyPairedAttachment {
            requested: SoundMode::Surround71
        }
    ));
    assert!(matches!(
        route_cause(block_on(session.observe_route_item(SPEAKER_ITEMS.len() as u32))),
        NativeRouteError::InvalidItemIndex { index } if index == SPEAKER_ITEMS.len() as u32
    ));
    assert!(card.calls().is_empty(), "refusals sent nothing to the node");
    let stereo_only = NativeRouteBinding::new(
        info,
        0,
        vec![NativeRouteChoice {
            mode: SoundMode::Stereo,
            item_index: 0,
        }],
    )
    .unwrap();
    block_on(session.attach_paired_routes(identity, stereo_only, true)).unwrap();
    card.clear_calls();
    assert!(matches!(
        route_cause(block_on(session.select_route(SoundMode::Surround51))),
        NativeRouteError::UnmappedMode
    ));
    assert!(card.calls().is_empty());
    assert_eq!(card.values(SPEAKER_MODE), [0]);
    finish(pcm_only);
    drop((standalone_routes, standalone));
    finish(session);
    assert_clean_process();
}

#[test]
fn races_between_reads_and_before_the_readback_keep_exact_selection_outcomes() {
    let card = card();
    let session = paired_session(&card);
    attach(&session, SPEAKER_MODE, 0, true);
    let changed = card.gate(CTL_ELEM_READ, 1);
    let mut select = session.select_route(SoundMode::Surround71);
    assert!(poll_until(&mut select, || {}, |_| changed.is_held()));
    card.set_values(SPEAKER_MODE, &[i64::from(UNMAPPED_ITEM)]);
    changed.release();
    let failure = match block_on(&mut select) {
        Err(AudioSessionError::Route(failure)) => failure,
        other => panic!("values changed {other:?}"),
    };
    assert!(matches!(failure.cause, NativeRouteError::ValuesChanged));
    assert!(failure.confirmed.is_none() && failure.indeterminate.is_none());
    assert_eq!(writes(&card), 0, "a changed vector is never overwritten");

    card.set_values(SPEAKER_MODE, &[0]);
    let readback = card.gate(CTL_ELEM_READ, 2);
    let mut select = session.select_route(SoundMode::Surround71);
    assert!(poll_until(&mut select, || {}, |_| readback.is_held()));
    card.set_values(SPEAKER_MODE, &[i64::from(UNMAPPED_ITEM)]);
    readback.release();
    let failure = match block_on(&mut select) {
        Err(AudioSessionError::Route(failure)) => failure,
        other => panic!("readback differs {other:?}"),
    };
    assert!(matches!(failure.cause, NativeRouteError::ReadbackDifferent));
    let confirmed = failure
        .confirmed
        .expect("the acknowledged readback is kept");
    assert!(confirmed.wrote_control && !confirmed.matches_requested);
    assert_eq!(confirmed.observation.values, [UNMAPPED_ITEM]);
    assert_eq!(confirmed.observation.mode, None);
    assert!(failure.indeterminate.is_none());

    card.set_values(SPEAKER_MODE, &[0]);
    card.inject(CTL_ELEM_WRITE, FakeFault::ErrnoAfter(EIO), FakeRepeat::Once);
    let failure = match block_on(session.select_route(SoundMode::Surround51)) {
        Err(AudioSessionError::Route(failure)) => failure,
        other => panic!("indeterminate write {other:?}"),
    };
    assert!(matches!(
        failure.cause,
        NativeRouteError::PairedControlOperation {
            source: AudioDeviceError::WriteIndeterminate {
                acknowledged: false,
                ..
            },
            ..
        }
    ));
    let id = *paired_info(&session, SPEAKER_MODE).id();
    assert_eq!(failure.indeterminate, Some(id));
    assert_eq!(
        card.values(SPEAKER_MODE),
        [1],
        "the dispatched write stays applied"
    );
    finish(session);
    assert_clean_process();
}

#[test]
fn session_event_reads_taint_the_route_baseline_only_for_relevant_records() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let session = paired_session(&card);
    attach(&session, SPEAKER_MODE, 0, true);
    session_reply(&session, R::SubscribeEvents(true));
    card.set_values(MASTER_VOLUME, &[NEW_LEVEL; CHANNELS]);
    card.set_values(SPEAKER_MODE, &[1]);
    let AudioPcmWorkerReply::EventsRead { outcome, .. } =
        session_reply(&session, R::ReadEvents { limit: EVENT_LIMIT })
    else {
        panic!("events");
    };
    assert!(outcome.is_ok());
    assert!(
        !session.routes_baseline_invalidated(),
        "value changes do not invalidate the selector metadata"
    );
    assert_eq!(
        block_on(session.observe_routes()).unwrap().mode,
        Some(SoundMode::Surround51)
    );
    card.set_inactive(SPEAKER_MODE, true);
    card.set_inactive(SPEAKER_MODE, false);
    session_reply(&session, R::ReadEvents { limit: EVENT_LIMIT });
    assert!(session.routes_baseline_invalidated());
    card.clear_calls();
    assert!(matches!(
        route_cause(block_on(session.select_route(SoundMode::Stereo))),
        NativeRouteError::BaselineInvalidated
    ));
    assert!(matches!(
        route_cause(block_on(session.observe_routes())),
        NativeRouteError::BaselineInvalidated
    ));
    assert!(
        card.calls().is_empty(),
        "a tainted baseline sends no request"
    );
    assert_eq!(card.values(SPEAKER_MODE), [1]);
    let clone = session.clone();
    assert!(
        clone.routes_baseline_invalidated(),
        "clones share the taint"
    );
    attach(&session, SPEAKER_MODE, 0, true);
    assert!(
        !session.routes_baseline_invalidated(),
        "a fresh attachment has a fresh baseline"
    );
    drop(clone);
    finish(session);
    assert_clean_process();
}

#[test]
fn a_session_label_read_keeps_the_item_when_later_qualification_fails() {
    let card = card();
    let session = paired_session(&card);
    let baseline = paired_info(&session, SPEAKER_MODE);
    attach(&session, SPEAKER_MODE, 0, false);
    let gate = card.gate(crate::fake_alsa::abi::CTL_ELEM_INFO, 3);
    let mut item = session.observe_route_item(2);
    assert!(poll_until(&mut item, || {}, |_| gate.is_held()));
    card.set_inactive(SPEAKER_MODE, true);
    gate.release();
    let NativeRouteError::EnumeratedItemQualification { item, source } =
        route_cause(block_on(&mut item))
    else {
        panic!("qualification failure");
    };
    assert_eq!((item.index(), item.name().as_ref()), (2, SPEAKER_ITEMS[2]));
    assert_eq!(
        item.control_info(),
        &baseline,
        "the label keeps the metadata read with it"
    );
    assert!(matches!(*source, NativeRouteError::MetadataChanged));
    assert!(matches!(
        route_cause(block_on(session.observe_routes())),
        NativeRouteError::MetadataChanged
    ));
    card.set_inactive(SPEAKER_MODE, false);
    assert_eq!(
        block_on(session.observe_route_item(2)).unwrap().name(),
        SPEAKER_ITEMS[2],
        "the unchanged baseline qualifies again once the metadata is restored"
    );
    finish(session);
    assert_clean_process();
}
