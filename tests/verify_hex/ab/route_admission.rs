//! Module: hex_toolkit.tests.verify_hex.ab.route_admission
//! Purpose: Prove AudioRoutePlan tickets and evidence admission: stale, replayed, foreign and
//! wrong-stage tickets, raw sample payload exclusion (S32, packed S24, planar), paired route and
//! paired mixer refusals before any ledger change, and failure ownership of control setup.
//! Created: 2026-12-04
//! Architecture: The hex3-b fake card, a PCM-only source session and a standalone control worker
//! feed plans; the test plays the executor by hand and forges typed error payloads that only a
//! paired attachment or a refused request would produce.

use crate::fake_alsa::FakeCard;
use crate::fake_alsa::harness::{assert_clean_process, block_on};
use crate::hex_b3_support::{
    MASTER_VOLUME, SOURCE_DEVICE, TARGET_DEVICE, bare_specification, card, control_worker,
    full_specification, pcm_session, plan_updates, proposal, session_failure, session_reply,
    volume_binding, worker_info,
};
use hex_toolkit::audio_route_plan::{AudioRoutePlanFailureOwner, AudioRoutePlanTicket};
use hex_toolkit::{
    AudioControlOpenMode, AudioDeviceError, AudioDeviceRequest, AudioPcmDirection,
    AudioPcmWorkerError, AudioPcmWorkerReply, AudioPcmWorkerRequest, AudioRouteMixerRecipe,
    AudioRoutePlan, AudioRoutePlanAction, AudioRoutePlanError, AudioRoutePlanOutcome,
    AudioRoutePlanStage, AudioRoutePlanState, AudioRoutePlanStopReason, AudioRouteSourceRelease,
    AudioSession, AudioSessionError, AudioSessionPcmFailure, NativeMixerError, NativeMixerFailure,
    NativeRouteError, NativeRouteFailure, SoundMode,
};
use std::sync::Arc;

const RELEASED: AudioRouteSourceRelease = AudioRouteSourceRelease {
    known_owners_released: true,
    local_worker_finished: Some(true),
};
const SAMPLES: usize = 64;
const PACKED_ZERO: [u8; 3] = [0; 3];

fn source(card: &FakeCard) -> AudioSession {
    pcm_session(card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback))
}

fn stop_ticket(plan: &mut AudioRoutePlan) -> (AudioRoutePlanTicket, AudioSession) {
    let (ticket, AudioRoutePlanAction::StopSource { session, .. }) = plan.begin_ticketed().unwrap()
    else {
        panic!("stop source first");
    };
    (ticket, session)
}

/// Ticketed StopSource and CallerReleaseSource, joining the released worker.
fn retire(plan: &mut AudioRoutePlan) {
    let (ticket, session) = stop_ticket(plan);
    let stopped = session_reply(&session, AudioPcmWorkerRequest::DropStream);
    drop(session);
    plan.complete_ticketed(ticket, AudioRoutePlanOutcome::SourceStopped(Ok(stopped)))
        .unwrap();
    let (ticket, AudioRoutePlanAction::CallerReleaseSource { session }) =
        plan.begin_ticketed().unwrap()
    else {
        panic!("release second");
    };
    session.request_shutdown();
    let worker = session.into_pcm_worker().expect("sole owner");
    assert_eq!(block_on(worker.completion()), Ok(()));
    plan.complete_ticketed(ticket, AudioRoutePlanOutcome::SourceReleased(RELEASED))
        .unwrap();
}

fn configure(plan: &mut AudioRoutePlan, card: &FakeCard) {
    let (ticket, AudioRoutePlanAction::ConfigureTarget { proposal }) =
        plan.begin_ticketed().unwrap()
    else {
        panic!("configure");
    };
    let target = card.pcm(TARGET_DEVICE, AudioPcmDirection::Playback);
    let opened = block_on(proposal.open(target.factory()));
    plan.complete_ticketed(ticket, AudioRoutePlanOutcome::TargetConfigured(opened))
        .unwrap();
}

fn finish_target(plan: AudioRoutePlan) {
    let session = plan.target_session().cloned();
    drop(plan);
    if let Some(session) = session {
        session.request_shutdown();
        let worker = session.into_pcm_worker().expect("sole owner");
        assert_eq!(block_on(worker.completion()), Ok(()));
    }
}

#[test]
fn tickets_reject_foreign_stale_replayed_and_wrong_stage_completions_unchanged() {
    let card = card();
    let source = source(&card);
    let worker = control_worker(&card, AudioControlOpenMode::ReadWrite);
    let mut plan = AudioRoutePlan::new(source.clone(), bare_specification(&worker)).unwrap();
    let mut other = AudioRoutePlan::new(source.clone(), bare_specification(&worker)).unwrap();
    assert_eq!(plan.revision(), 0);
    let (ticket, session) = stop_ticket(&mut plan);
    assert_eq!(
        (ticket.stage(), ticket.revision()),
        (AudioRoutePlanStage::StopSource, 1)
    );
    let (foreign, _) = stop_ticket(&mut other);
    let stopped = session_reply(&session, AudioPcmWorkerRequest::DropStream);
    let rejected = plan
        .complete_ticketed(foreign, AudioRoutePlanOutcome::SourceStopped(Ok(stopped)))
        .unwrap_err();
    assert_eq!(rejected.reason, AudioRoutePlanError::ForeignTicket);
    assert_eq!(rejected.ticket, foreign, "the original ticket comes back");
    let wrong = plan
        .complete_ticketed(ticket, AudioRoutePlanOutcome::SourceReleased(RELEASED))
        .unwrap_err();
    assert_eq!(wrong.reason, AudioRoutePlanError::WrongStage);
    assert!(matches!(
        wrong.outcome,
        AudioRoutePlanOutcome::SourceReleased(RELEASED)
    ));
    assert_eq!(
        (plan.revision(), plan.state()),
        (0, AudioRoutePlanState::InFlight)
    );
    assert!(plan.outcomes().is_empty(), "rejections change nothing");
    assert_eq!(
        plan.complete_ticketed(ticket, rejected.outcome).unwrap(),
        AudioRoutePlanState::Ready,
        "the exact returned outcome is still usable"
    );
    assert_eq!(plan.revision(), 1);
    let replay = plan
        .complete_ticketed(ticket, AudioRoutePlanOutcome::SourceReleased(RELEASED))
        .unwrap_err();
    assert_eq!(replay.reason, AudioRoutePlanError::StaleTicket);
    let (next, _) = plan.begin_ticketed().unwrap();
    assert_eq!(
        (next.stage(), next.revision()),
        (AudioRoutePlanStage::CallerReleaseSource, 2)
    );
    plan.abandon(hex_toolkit::AudioRoutePlanAbandonment::NotDispatched)
        .unwrap();
    let after_abandon = plan
        .complete_ticketed(next, AudioRoutePlanOutcome::SourceReleased(RELEASED))
        .unwrap_err();
    assert_eq!(after_abandon.reason, AudioRoutePlanError::StaleTicket);
    assert_eq!(
        plan.stop_reason(),
        Some(AudioRoutePlanStopReason::Abandoned)
    );
    assert_eq!(
        plan.failure_owner(),
        Some(AudioRoutePlanFailureOwner::Caller)
    );
    assert_eq!(plan.revision(), 2);
    let mut plain = AudioRoutePlan::new(source.clone(), bare_specification(&worker)).unwrap();
    let (old, _) = stop_ticket(&mut plain);
    plain
        .abandon(hex_toolkit::AudioRoutePlanAbandonment::NotDispatched)
        .unwrap();
    assert!(
        plain.begin_ticketed().is_err(),
        "a failed plan issues no ticket"
    );
    let spent = plain
        .complete_ticketed(old, AudioRoutePlanOutcome::SourceReleased(RELEASED))
        .unwrap_err();
    assert_eq!(spent.reason, AudioRoutePlanError::StaleTicket);
    drop((plan, other, plain, session));
    crate::hex_b3_support::finish(source);
    drop(worker);
    assert_clean_process();
}

#[test]
fn raw_sample_replies_and_recovered_sample_requests_are_never_retained() {
    let card = card();
    let source = source(&card);
    let worker = control_worker(&card, AudioControlOpenMode::ReadWrite);
    let mut plan = AudioRoutePlan::new(source.clone(), bare_specification(&worker)).unwrap();
    let (ticket, session) = stop_ticket(&mut plan);
    session_reply(&session, AudioPcmWorkerRequest::Prepare);
    let transferred = session_reply(
        &session,
        AudioPcmWorkerRequest::WriteInteger(vec![0; SAMPLES]),
    );
    assert!(transferred.carries_samples());
    let raw_requests = [
        AudioPcmWorkerRequest::WriteInteger32(vec![0; SAMPLES]),
        AudioPcmWorkerRequest::ReadInteger32(vec![0; SAMPLES]),
        AudioPcmWorkerRequest::WritePacked24(vec![PACKED_ZERO; SAMPLES]),
        AudioPcmWorkerRequest::ReadPacked24(vec![PACKED_ZERO; SAMPLES]),
        AudioPcmWorkerRequest::WriteFloatPlanar(vec![vec![0.0; SAMPLES]; 2]),
        AudioPcmWorkerRequest::ReadInteger32Planar(vec![vec![0; SAMPLES]; 2]),
    ];
    let mut outcomes = vec![AudioRoutePlanOutcome::SourceStopped(Ok(transferred))];
    for request in raw_requests {
        let failure = session_failure(&session, request);
        assert!(
            matches!(&failure, AudioSessionPcmFailure::Preflight { request, .. } if request.carries_samples()),
            "the refused request comes back with its vector"
        );
        outcomes.push(AudioRoutePlanOutcome::SourceStopped(Err(failure)));
    }
    outcomes.push(AudioRoutePlanOutcome::SourceStopped(Err(
        AudioSessionPcmFailure::Worker(AudioPcmWorkerError::Cancelled {
            request: AudioPcmWorkerRequest::WriteInteger32(vec![1; SAMPLES]),
        }),
    )));
    for outcome in outcomes {
        assert_eq!(
            AudioRoutePlan::admit_outcome(&outcome),
            Err(AudioRoutePlanError::RawSamplePayload)
        );
        let rejected = plan.complete_ticketed(ticket, outcome).unwrap_err();
        assert_eq!(rejected.reason, AudioRoutePlanError::RawSamplePayload);
        assert_eq!(plan.revision(), 0);
    }
    let rejected = plan
        .complete(AudioRoutePlanOutcome::TargetPrepared(Ok(session_reply(
            &session,
            AudioPcmWorkerRequest::WriteInteger(vec![0; SAMPLES]),
        ))))
        .unwrap_err();
    assert_eq!(
        rejected.reason,
        AudioRoutePlanError::WrongStage,
        "stage checks run first"
    );
    assert!(plan.outcomes().is_empty() && plan.state() == AudioRoutePlanState::InFlight);
    let dropped = session_reply(&session, AudioPcmWorkerRequest::DropStream);
    plan.complete_ticketed(ticket, AudioRoutePlanOutcome::SourceStopped(Ok(dropped)))
        .unwrap();
    assert_eq!((plan.revision(), plan.outcomes().len()), (1, 1));
    drop((plan, session));
    crate::hex_b3_support::finish(source);
    drop(worker);
    assert_clean_process();
}

#[test]
fn paired_route_causes_and_session_route_errors_are_refused_before_any_ledger_change() {
    let card = card();
    let worker = control_worker(&card, AudioControlOpenMode::ReadWrite);
    let mut plan = AudioRoutePlan::new(source(&card), full_specification(&worker)).unwrap();
    retire(&mut plan);
    let (ticket, AudioRoutePlanAction::SelectRoute { .. }) = plan.begin_ticketed().unwrap() else {
        panic!("select route");
    };
    let pcm_only = crate::hex_a3_support::worker(
        &crate::hex_a3_support::pcm(AudioPcmDirection::Playback),
        hex_toolkit::AudioPcmFormat::FloatLe,
        hex_toolkit::AudioPcmAccess::RwInterleaved,
    );
    let submission = pcm_only
        .submit(AudioPcmWorkerRequest::ListControls)
        .map(drop)
        .unwrap_err();
    let causes = vec![
        NativeRouteError::PairedSubmission(submission),
        NativeRouteError::PairedWorker(AudioPcmWorkerError::AlreadyTaken),
        NativeRouteError::PairedControlOperation {
            request: AudioDeviceRequest::SubscribeEvents(true),
            source: AudioDeviceError::NotWritable,
        },
        NativeRouteError::UnexpectedPairedReply(Box::new(AudioPcmWorkerReply::Prepared)),
        NativeRouteError::ReadOnlyPairedAttachment {
            requested: SoundMode::Stereo,
        },
        NativeRouteError::UnsupportedPairedRequest {
            request: AudioDeviceRequest::SubscribeEvents(false),
        },
    ];
    let before = plan.outcomes().len();
    for cause in causes {
        let outcome = AudioRoutePlanOutcome::RouteSelected(Err(NativeRouteFailure::from(cause)));
        let rejected = plan.complete_ticketed(ticket, outcome).unwrap_err();
        assert_eq!(rejected.reason, AudioRoutePlanError::PairedRouteEvidence);
        assert_eq!(rejected.ticket, ticket);
        assert!(matches!(
            rejected.outcome,
            AudioRoutePlanOutcome::RouteSelected(Err(_))
        ));
    }
    assert_eq!((plan.outcomes().len(), plan.revision()), (before, 2));
    assert_eq!(plan.state(), AudioRoutePlanState::InFlight);
    assert!(plan.target_session().is_none());
    let invalid = NativeRouteFailure::from(NativeRouteError::InvalidItemIndex { index: 9 });
    assert_eq!(
        plan.complete_ticketed(ticket, AudioRoutePlanOutcome::RouteSelected(Err(invalid)))
            .unwrap(),
        AudioRoutePlanState::Failed,
        "an invalid item index stays an ordinary bounded failure"
    );
    assert_eq!(
        plan.stop_reason(),
        Some(AudioRoutePlanStopReason::OperationFailed)
    );
    assert_eq!(
        plan.failure_owner(),
        Some(AudioRoutePlanFailureOwner::Route)
    );
    for error in [
        AudioSessionError::RoutesNotBound,
        AudioSessionError::InvalidRouteBinding,
        AudioSessionError::Route(NativeRouteFailure::from(NativeRouteError::Busy)),
    ] {
        assert_eq!(
            AudioRoutePlan::admit_outcome(&AudioRoutePlanOutcome::MixerBound(Err(error))),
            Err(AudioRoutePlanError::PairedRouteEvidence)
        );
    }
    drop(plan);
    crate::hex_a3_support::finish(pcm_only);
    drop(worker);
    assert_clean_process();
}

#[test]
fn paired_mixer_causes_are_refused_while_standalone_mixer_failures_stop_the_plan() {
    let card = card();
    let worker = control_worker(&card, AudioControlOpenMode::ReadWrite);
    let specification = hex_toolkit::AudioRoutePlanSpecification {
        mixer: Some(AudioRouteMixerRecipe {
            bindings: vec![volume_binding(worker_info(&worker, MASTER_VOLUME))],
            updates: plan_updates()[..1].to_vec(),
        }),
        ..bare_specification(&worker)
    };
    let mut plan = AudioRoutePlan::new(source(&card), specification).unwrap();
    retire(&mut plan);
    configure(&mut plan, &card);
    let (ticket, AudioRoutePlanAction::BindMixer { .. }) = plan.begin_ticketed().unwrap() else {
        panic!("bind mixer");
    };
    let failure = |cause| {
        AudioSessionError::Mixer(NativeMixerFailure {
            cause,
            confirmed: Vec::new(),
            indeterminate: None,
        })
    };
    let pcm_only = crate::hex_a3_support::worker(
        &crate::hex_a3_support::pcm(AudioPcmDirection::Playback),
        hex_toolkit::AudioPcmFormat::FloatLe,
        hex_toolkit::AudioPcmAccess::RwInterleaved,
    );
    let submission = pcm_only
        .submit(AudioPcmWorkerRequest::ListControls)
        .map(drop)
        .unwrap_err();
    let causes = vec![
        NativeMixerError::PairedSubmission(submission),
        NativeMixerError::PairedWorker(AudioPcmWorkerError::AlreadyTaken),
        NativeMixerError::UnexpectedPairedReply(Box::new(AudioPcmWorkerReply::Prepared)),
        NativeMixerError::ReadOnlyPairedAttachment {
            updates: plan_updates(),
        },
        NativeMixerError::UnsupportedPairedRequest {
            request: AudioDeviceRequest::SubscribeEvents(true),
        },
    ];
    let revision = plan.revision();
    for cause in causes {
        let rejected = plan
            .complete_ticketed(
                ticket,
                AudioRoutePlanOutcome::MixerBound(Err(failure(cause))),
            )
            .unwrap_err();
        assert_eq!(rejected.reason, AudioRoutePlanError::PairedMixerEvidence);
        assert!(matches!(
            rejected.outcome,
            AudioRoutePlanOutcome::MixerBound(Err(AudioSessionError::Mixer(_)))
        ));
    }
    assert_eq!(
        (plan.revision(), plan.state()),
        (revision, AudioRoutePlanState::InFlight)
    );
    assert!(
        plan.target_session().is_some(),
        "the target stays as configured"
    );
    assert_eq!(
        plan.complete_ticketed(
            ticket,
            AudioRoutePlanOutcome::MixerBound(Err(failure(NativeMixerError::Busy)))
        )
        .unwrap(),
        AudioRoutePlanState::Failed
    );
    assert_eq!(
        plan.failure_owner(),
        Some(AudioRoutePlanFailureOwner::Session)
    );
    crate::hex_a3_support::finish(pcm_only);
    finish_target(plan);
    drop(worker);
    assert_clean_process();
}

#[test]
fn failure_ownership_recognizes_control_initialization_beside_bounded_sample_exclusion() {
    let card = card();
    let source = source(&card);
    let worker = control_worker(&card, AudioControlOpenMode::ReadWrite);
    let plan_of = || AudioRoutePlan::new(source.clone(), bare_specification(&worker)).unwrap();
    let control_failure = |request| {
        AudioSessionPcmFailure::Worker(AudioPcmWorkerError::ControlInitializationFailed {
            request,
            source: Arc::new(AudioDeviceError::NotWritable),
        })
    };
    let mut plan = plan_of();
    let (ticket, session) = stop_ticket(&mut plan);
    let sampled = control_failure(AudioPcmWorkerRequest::WriteInteger32(vec![0; SAMPLES]));
    let rejected = plan
        .complete_ticketed(ticket, AudioRoutePlanOutcome::SourceStopped(Err(sampled)))
        .unwrap_err();
    assert_eq!(rejected.reason, AudioRoutePlanError::RawSamplePayload);
    let metadata = control_failure(AudioPcmWorkerRequest::DropStream);
    assert_eq!(
        plan.complete_ticketed(ticket, AudioRoutePlanOutcome::SourceStopped(Err(metadata)))
            .unwrap(),
        AudioRoutePlanState::Failed
    );
    assert_eq!(
        plan.stop_reason(),
        Some(AudioRoutePlanStopReason::OperationFailed)
    );
    assert_eq!(
        plan.failure_owner(),
        Some(AudioRoutePlanFailureOwner::ControlInitialization)
    );
    let mut pcm_plan = plan_of();
    let (ticket, _) = stop_ticket(&mut pcm_plan);
    let cancelled = AudioSessionPcmFailure::Worker(AudioPcmWorkerError::Cancelled {
        request: AudioPcmWorkerRequest::DropStream,
    });
    pcm_plan
        .complete_ticketed(ticket, AudioRoutePlanOutcome::SourceStopped(Err(cancelled)))
        .unwrap();
    assert_eq!(
        pcm_plan.failure_owner(),
        Some(AudioRoutePlanFailureOwner::Pcm)
    );
    let mut map_plan = plan_of();
    assert_eq!(map_plan.failure_owner(), None);
    let (ticket, _) = stop_ticket(&mut map_plan);
    let stopped = session_reply(&session, AudioPcmWorkerRequest::DropStream);
    map_plan
        .complete_ticketed(ticket, AudioRoutePlanOutcome::SourceStopped(Ok(stopped)))
        .unwrap();
    assert_eq!(
        map_plan.failure_owner(),
        None,
        "success has no failure owner"
    );
    let session_control =
        AudioSessionError::PcmWorker(AudioPcmWorkerError::ControlInitializationFailed {
            request: AudioPcmWorkerRequest::ListControls,
            source: Arc::new(AudioDeviceError::NotWritable),
        });
    assert_eq!(
        AudioRoutePlan::admit_outcome(&AudioRoutePlanOutcome::ChannelMapObserved(Err(
            session_control
        ))),
        Ok(()),
        "control setup failures are admissible evidence"
    );
    drop((plan, pcm_plan, map_plan, session));
    crate::hex_b3_support::finish(source);
    drop(worker);
    assert_clean_process();
}
