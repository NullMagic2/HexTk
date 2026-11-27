//! Module: hex_toolkit.tests.verify_hex.b3.executor
//! Purpose: Prove AudioRouteExecutor on the fake card: admission that hands every input back,
//! a full run through the actual session, route, map and mixer APIs, source retirement that
//! waits for the exact worker's join without spinning, native failures that halt later stages,
//! and recovery that returns resources and records lost outcomes conservatively.
//! Created: 2026-11-25
//! Architecture: A PCM-only source session on fake device 0, a standalone ReadWrite control
//! worker and a target factory for fake device 1; FakeGates park a source STATUS or DROP so the
//! released worker stays busy, or a step is dropped after its action was issued.

use crate::fake_alsa::abi::{CTL_ELEM_WRITE, EINVAL, PCM_DROP, PCM_HW_PARAMS, PCM_STATUS};
use crate::fake_alsa::harness::{WAIT_LIMIT, assert_clean_process, block_on};
use crate::fake_alsa::{FakeCard, FakeFault, FakeRepeat, call_names};
use crate::hex_a3_support::poll_once;
use crate::hex_b3_support::{
    EIO, MASTER_SWITCH, MASTER_VOLUME, PLAN_LEVEL, SOURCE_DEVICE, SPEAKER_MODE, TARGET_DEVICE,
    bare_specification, card, control_worker, finish, full_specification, pcm_session, proposal,
};
use hex_toolkit::{
    AudioControlOpenMode, AudioDeviceWorker, AudioPcmDirection, AudioPcmState, AudioPcmWorkerReply,
    AudioPcmWorkerRequest, AudioRouteExecutor, AudioRouteExecutorError, AudioRouteExecutorInputs,
    AudioRouteExecutorProgress, AudioRoutePlan, AudioRoutePlanAbandonment, AudioRoutePlanOutcome,
    AudioRoutePlanStage, AudioRoutePlanState, AudioRoutePlanStopReason, AudioRouteSourceRelease,
    AudioRouteTargetPreparation, AudioSession,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

struct Rig {
    card: FakeCard,
    worker: AudioDeviceWorker,
    source: AudioSession,
}

fn rig() -> Rig {
    let card = card();
    let worker = control_worker(&card, AudioControlOpenMode::ReadWrite);
    let source = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    Rig {
        card,
        worker,
        source,
    }
}

/// Target factory for device 1 that records whether the source node was already closed.
fn target_factory(card: &FakeCard, source_closed: &Arc<AtomicBool>) -> AudioRouteExecutorInputs {
    let (source_pcm, target) = (
        card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback),
        card.pcm(TARGET_DEVICE, AudioPcmDirection::Playback),
    );
    let seen = source_closed.clone();
    AudioRouteExecutorInputs {
        control_worker: None,
        target_factory: Box::new(move || {
            seen.store(!source_pcm.is_open(), Ordering::SeqCst);
            target.open_device()
        }),
    }
}

fn admit(plan: AudioRoutePlan, inputs: AudioRouteExecutorInputs) -> AudioRouteExecutor {
    AudioRouteExecutor::new(plan, inputs)
        .map_err(|rejection| rejection.reason)
        .expect("admitted plan")
}

/// Step until the progress is no longer WaitingForSourceWorker (bounded).
fn step_past_waiting(executor: &mut AudioRouteExecutor) -> AudioRouteExecutorProgress {
    let deadline = Instant::now() + WAIT_LIMIT;
    loop {
        let progress = block_on(executor.step()).expect("step");
        if progress != AudioRouteExecutorProgress::WaitingForSourceWorker {
            return progress;
        }
        assert!(Instant::now() < deadline, "the source worker never joined");
        std::thread::yield_now();
    }
}

/// Park the source worker inside a STATUS ioctl and drop every other session owner.
fn hold_source_worker(
    executor: &AudioRouteExecutor,
    card: &FakeCard,
) -> crate::fake_alsa::FakeGate {
    let source_pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let gate = source_pcm.gate(PCM_STATUS, 0);
    let session = executor.plan().source_session().expect("source").clone();
    let mut status = session.pcm_operation(AudioPcmWorkerRequest::Status);
    assert!(poll_once(&mut status).is_pending());
    assert!(gate.wait_held());
    drop((status, session));
    gate
}

#[test]
fn admission_refuses_started_or_uncontrolled_plans_and_returns_every_input() {
    let Rig {
        card,
        worker,
        source,
    } = rig();
    let target = card.pcm(TARGET_DEVICE, AudioPcmDirection::Playback);
    let closed = Arc::new(AtomicBool::new(false));
    let plan = AudioRoutePlan::new(source.clone(), full_specification(&worker)).unwrap();
    let Err(rejection) = AudioRouteExecutor::new(plan, target_factory(&card, &closed)) else {
        panic!("a control-stage plan needs a control worker");
    };
    assert!(matches!(
        rejection.reason,
        AudioRouteExecutorError::MissingControlWorker
    ));
    assert_eq!(rejection.plan.state(), AudioRoutePlanState::Ready);
    assert_eq!(rejection.plan.stages().len(), 7);
    assert!(rejection.inputs.control_worker.is_none());
    assert!(!target.is_open(), "the factory was not invoked");
    let mut started = rejection.plan;
    let _ = started.begin().unwrap();
    let inputs = AudioRouteExecutorInputs {
        control_worker: Some(worker.clone()),
        target_factory: rejection.inputs.target_factory,
    };
    let Err(rejection) = AudioRouteExecutor::new(started, inputs) else {
        panic!("a started plan is refused");
    };
    assert!(matches!(
        rejection.reason,
        AudioRouteExecutorError::InvalidInitialPlan
    ));
    assert_eq!(rejection.plan.state(), AudioRoutePlanState::InFlight);
    assert!(rejection.inputs.control_worker.is_some());
    let device = (rejection.inputs.target_factory)().expect("the returned factory still opens");
    assert!(target.is_open());
    drop((device, rejection.plan));
    assert!(!target.is_open());
    let bare = AudioRoutePlan::new(source.clone(), bare_specification(&worker)).unwrap();
    let admitted = AudioRouteExecutor::new(bare, target_factory(&card, &closed));
    assert!(
        admitted.is_ok(),
        "a plan without control stages needs no control worker"
    );
    let recovery = admitted.ok().unwrap().into_recovery();
    assert!(recovery.plan.outcomes().is_empty());
    assert!(recovery.resources.target_factory.is_some());
    assert!(recovery.failure.is_none() && recovery.rejected_completion.is_none());
    drop((recovery, worker));
    finish(source);
    assert!(!call_names(&card.calls()).contains(&"ELEM_WRITE"));
    assert_clean_process();
}

#[test]
fn run_drives_every_stage_and_retires_the_source_before_the_target_opens() {
    let Rig {
        card,
        worker,
        source,
    } = rig();
    let source_pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    card.set_values(SPEAKER_MODE, &[2]);
    let plan = AudioRoutePlan::new_with_target_preparation(
        source,
        full_specification(&worker),
        AudioRouteTargetPreparation::Prepare,
    )
    .unwrap();
    let closed = Arc::new(AtomicBool::new(false));
    let mut inputs = target_factory(&card, &closed);
    inputs.control_worker = Some(worker.clone());
    let mut executor = admit(plan, inputs);
    assert_eq!(
        block_on(executor.run()).expect("run"),
        AudioRouteExecutorProgress::AllStepsRecorded
    );
    assert!(
        closed.load(Ordering::SeqCst),
        "the source node closed before the target opened"
    );
    assert!(call_names(&source_pcm.calls()).contains(&"DROP"));
    let plan = executor.plan();
    assert_eq!(plan.state(), AudioRoutePlanState::AllStepsRecorded);
    let stages: Vec<AudioRoutePlanStage> = plan.outcomes().iter().map(|o| o.stage()).collect();
    assert_eq!(stages, plan.stages());
    assert!(matches!(
        plan.outcomes()[1],
        AudioRoutePlanOutcome::SourceReleased(AudioRouteSourceRelease {
            known_owners_released: true,
            local_worker_finished: Some(true)
        })
    ));
    assert_eq!(card.values(SPEAKER_MODE), [0]);
    assert_eq!(card.values(MASTER_VOLUME)[0], PLAN_LEVEL);
    assert_eq!(card.values(MASTER_SWITCH), [1, 0]);
    let target = plan.target_session().expect("target").clone();
    assert!(target.mixer_bound());
    let AudioPcmWorkerReply::StatusObserved(status) =
        block_on(target.pcm_operation(AudioPcmWorkerRequest::Status)).unwrap()
    else {
        panic!("status");
    };
    assert_eq!(status.state, AudioPcmState::Prepared);
    assert_eq!(
        block_on(executor.step()).unwrap(),
        AudioRouteExecutorProgress::AllStepsRecorded,
        "a finished executor only reports its state"
    );
    let recovery = executor.into_recovery();
    assert!(recovery.resources.source.is_none() && recovery.resources.source_worker.is_none());
    assert!(recovery.resources.control_worker.is_some());
    assert!(
        recovery.resources.target_factory.is_none(),
        "invoked exactly once"
    );
    drop((recovery, worker));
    finish(target);
    assert_clean_process();
}

#[test]
fn an_unfinished_source_join_reports_waiting_until_that_worker_returns() {
    let Rig {
        card,
        worker,
        source,
    } = rig();
    let plan = AudioRoutePlan::new(source, bare_specification(&worker)).unwrap();
    let closed = Arc::new(AtomicBool::new(false));
    let mut executor = admit(plan, target_factory(&card, &closed));
    assert_eq!(
        block_on(executor.step()).unwrap(),
        AudioRouteExecutorProgress::Advanced
    );
    let gate = hold_source_worker(&executor, &card);
    for _ in 0..2 {
        assert_eq!(
            block_on(executor.step()).unwrap(),
            AudioRouteExecutorProgress::WaitingForSourceWorker
        );
        assert_eq!(executor.plan().state(), AudioRoutePlanState::InFlight);
        assert_eq!(
            executor.plan().stage(),
            Some(AudioRoutePlanStage::CallerReleaseSource)
        );
    }
    assert!(!closed.load(Ordering::SeqCst));
    gate.release();
    assert_eq!(
        step_past_waiting(&mut executor),
        AudioRouteExecutorProgress::Advanced
    );
    assert_eq!(
        block_on(executor.step()).unwrap(),
        AudioRouteExecutorProgress::AllStepsRecorded
    );
    assert!(closed.load(Ordering::SeqCst));
    let target = executor.plan().target_session().unwrap().clone();
    drop(executor);
    finish(target);

    let source = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    let plan = AudioRoutePlan::new(source, bare_specification(&worker)).unwrap();
    let mut executor = admit(plan, target_factory(&card, &closed));
    block_on(executor.step()).unwrap();
    let gate = hold_source_worker(&executor, &card);
    let mut run = Box::pin(executor.run());
    assert!(
        poll_once(&mut run).is_pending(),
        "run awaits the busy source worker's completion instead of spinning"
    );
    gate.release();
    assert_eq!(
        block_on(run).expect("run awaits the join"),
        AudioRouteExecutorProgress::AllStepsRecorded
    );
    let target = executor.plan().target_session().unwrap().clone();
    drop((executor, worker));
    finish(target);
    assert_clean_process();
}

#[test]
fn native_failures_halt_later_stages_and_recovery_keeps_uninvoked_resources() {
    let Rig {
        card,
        worker,
        source,
    } = rig();
    let target = card.pcm(TARGET_DEVICE, AudioPcmDirection::Playback);
    target.inject(PCM_HW_PARAMS, FakeFault::Errno(EINVAL), FakeRepeat::Once);
    let plan = AudioRoutePlan::new(source, full_specification(&worker)).unwrap();
    let closed = Arc::new(AtomicBool::new(false));
    let mut inputs = target_factory(&card, &closed);
    inputs.control_worker = Some(worker.clone());
    let mut executor = admit(plan, inputs);
    assert_eq!(
        block_on(executor.run()).unwrap(),
        AudioRouteExecutorProgress::Stopped(AudioRoutePlanStopReason::OperationFailed)
    );
    let plan = executor.plan();
    assert_eq!(plan.stage(), Some(AudioRoutePlanStage::ConfigureTarget));
    assert!(matches!(
        plan.outcomes().last(),
        Some(AudioRoutePlanOutcome::TargetConfigured(Err(_)))
    ));
    assert_eq!(plan.outcomes().len(), 4, "no map or mixer stage ran");
    assert!(plan.target_session().is_none());
    assert_eq!(
        card.values(MASTER_VOLUME)[0],
        crate::hex_b3_support::VOLUME_INITIAL
    );
    assert_eq!(
        block_on(executor.step()).unwrap(),
        AudioRouteExecutorProgress::Stopped(AudioRoutePlanStopReason::OperationFailed)
    );
    assert!(executor.failure().is_none() && executor.rejected_completion().is_none());
    let recovery = executor.into_recovery();
    assert!(recovery.resources.target_factory.is_none());
    assert!(recovery.resources.control_worker.is_some());
    drop(recovery);
    assert!(crate::fake_alsa::harness::eventually(|| !target.is_open()));

    let source = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    card.inject(CTL_ELEM_WRITE, FakeFault::Errno(EIO), FakeRepeat::Once);
    card.set_values(SPEAKER_MODE, &[1]);
    let plan = AudioRoutePlan::new(source, full_specification(&worker)).unwrap();
    let mut inputs = target_factory(&card, &closed);
    inputs.control_worker = Some(worker.clone());
    let mut executor = admit(plan, inputs);
    assert_eq!(
        block_on(executor.run()).unwrap(),
        AudioRouteExecutorProgress::Stopped(AudioRoutePlanStopReason::OperationFailed)
    );
    assert!(matches!(
        executor.plan().outcomes().last(),
        Some(AudioRoutePlanOutcome::RouteSelected(Err(_)))
    ));
    let recovery = executor.into_recovery();
    let factory = recovery.resources.target_factory.expect("never invoked");
    assert!(!target.is_open());
    let device = factory().expect("the uninvoked factory still opens the target");
    assert!(target.is_open());
    drop(device);
    drop((recovery.plan, worker));
    assert_clean_process();
}

#[test]
fn shared_sources_and_dropped_steps_keep_resources_and_record_lost_outcomes() {
    let Rig {
        card,
        worker,
        source,
    } = rig();
    let closed = Arc::new(AtomicBool::new(false));
    let plan = AudioRoutePlan::new(source.clone(), bare_specification(&worker)).unwrap();
    let mut executor = admit(plan, target_factory(&card, &closed));
    assert_eq!(
        block_on(executor.run()).unwrap(),
        AudioRouteExecutorProgress::Stopped(AudioRoutePlanStopReason::SourceReleaseIncomplete)
    );
    let recovery = executor.into_recovery();
    let retained = recovery
        .resources
        .source
        .expect("the shared source is handed back");
    assert!(retained.is_same_session(&source));
    assert!(recovery.resources.source_worker.is_none());
    assert!(recovery.resources.target_factory.is_some());
    drop((retained, recovery.plan));

    let source_pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let plan = AudioRoutePlan::new(source.clone(), bare_specification(&worker)).unwrap();
    let mut executor = admit(plan, target_factory(&card, &closed));
    drop(executor.step());
    assert_eq!(executor.plan().state(), AudioRoutePlanState::Ready);
    assert!(
        executor.plan().outcomes().is_empty(),
        "an unpolled step changes nothing"
    );
    let gate = source_pcm.gate(PCM_DROP, 0);
    {
        let mut step = Box::pin(executor.step());
        assert!(poll_once(&mut step).is_pending());
        assert!(gate.wait_held());
    }
    assert_eq!(executor.plan().state(), AudioRoutePlanState::Failed);
    assert!(matches!(
        executor.plan().outcomes(),
        [AudioRoutePlanOutcome::Abandoned {
            stage: AudioRoutePlanStage::StopSource,
            disposition: AudioRoutePlanAbandonment::OutcomeLost
        }]
    ));
    gate.release();
    assert_eq!(
        block_on(executor.step()).unwrap(),
        AudioRouteExecutorProgress::Stopped(AudioRoutePlanStopReason::Abandoned)
    );
    drop(executor);

    let plan = AudioRoutePlan::new(source.clone(), bare_specification(&worker)).unwrap();
    let mut executor = admit(plan, target_factory(&card, &closed));
    let gate = source_pcm.gate(PCM_DROP, 0);
    {
        let mut run = Box::pin(executor.run());
        assert!(poll_once(&mut run).is_pending());
        assert!(gate.wait_held());
    }
    gate.release();
    let recovery = executor.into_recovery();
    assert!(matches!(
        recovery.plan.outcomes(),
        [AudioRoutePlanOutcome::Abandoned {
            stage: AudioRoutePlanStage::StopSource,
            disposition: AudioRoutePlanAbandonment::OutcomeLost
        }]
    ));
    assert!(
        recovery.resources.target_factory.is_some() && recovery.failure.is_none(),
        "a dropped run keeps every resource and records only the lost outcome"
    );
    assert!(recovery.plan.source_session().is_some());
    drop(recovery);

    let plan = AudioRoutePlan::new(source, bare_specification(&worker)).unwrap();
    let mut executor = admit(plan, target_factory(&card, &closed));
    block_on(executor.step()).unwrap();
    let gate = hold_source_worker(&executor, &card);
    assert_eq!(
        block_on(executor.step()).unwrap(),
        AudioRouteExecutorProgress::WaitingForSourceWorker
    );
    let recovery = executor.into_recovery();
    assert!(matches!(
        recovery.plan.outcomes().last(),
        Some(AudioRoutePlanOutcome::Abandoned {
            stage: AudioRoutePlanStage::CallerReleaseSource,
            disposition: AudioRoutePlanAbandonment::OutcomeLost
        })
    ));
    let still_running = recovery
        .resources
        .source_worker
        .expect("the shut-down worker");
    gate.release();
    assert_eq!(block_on(still_running.completion()), Ok(()));
    assert!(!source_pcm.is_open());
    drop((recovery.plan, worker));
    assert_clean_process();
}

#[test]
fn a_map_mismatch_or_failed_prepare_halts_later_stages_and_keeps_the_target() {
    let Rig {
        card,
        worker,
        source,
    } = rig();
    let mut specification = full_specification(&worker);
    if let Some(map) = specification.channel_map.as_mut() {
        map.expected_native_positions.reverse();
    }
    let plan = AudioRoutePlan::new(source, specification).unwrap();
    let closed = Arc::new(AtomicBool::new(false));
    let mut inputs = target_factory(&card, &closed);
    inputs.control_worker = Some(worker.clone());
    let mut executor = admit(plan, inputs);
    assert_eq!(
        block_on(executor.run()).unwrap(),
        AudioRouteExecutorProgress::Stopped(AudioRoutePlanStopReason::ConfirmationMismatch)
    );
    let plan = executor.plan();
    assert_eq!(plan.stage(), Some(AudioRoutePlanStage::ObserveCurrentMap));
    assert!(matches!(
        plan.outcomes().last(),
        Some(AudioRoutePlanOutcome::ChannelMapObserved(Ok(_)))
    ));
    assert_eq!(
        card.values(MASTER_VOLUME)[0],
        crate::hex_b3_support::VOLUME_INITIAL,
        "the mixer stages never ran"
    );
    let target = plan
        .target_session()
        .expect("the configured target stays owned")
        .clone();
    assert!(!target.mixer_bound());
    drop(executor);
    finish(target);

    let target_pcm = card.pcm(TARGET_DEVICE, AudioPcmDirection::Playback);
    target_pcm.inject(
        crate::fake_alsa::abi::PCM_PREPARE,
        FakeFault::Errno(EIO),
        FakeRepeat::Once,
    );
    let source = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    let plan = AudioRoutePlan::new_with_target_preparation(
        source,
        bare_specification(&worker),
        AudioRouteTargetPreparation::Prepare,
    )
    .unwrap();
    let mut executor = admit(plan, target_factory(&card, &closed));
    assert_eq!(
        block_on(executor.run()).unwrap(),
        AudioRouteExecutorProgress::Stopped(AudioRoutePlanStopReason::OperationFailed)
    );
    assert!(matches!(
        executor.plan().outcomes().last(),
        Some(AudioRoutePlanOutcome::TargetPrepared(Err(_)))
    ));
    let recovery = executor.into_recovery();
    let target = recovery.plan.target_session().unwrap().clone();
    let AudioPcmWorkerReply::StatusObserved(status) =
        block_on(target.pcm_operation(AudioPcmWorkerRequest::Status)).unwrap()
    else {
        panic!("status");
    };
    assert_eq!(
        status.state,
        AudioPcmState::Setup,
        "the failed prepare is not retried"
    );
    drop((recovery, worker));
    finish(target);
    assert_clean_process();
}
