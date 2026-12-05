//! Module: hex_toolkit.tests.verify_hex.aa.recovery
//! Purpose: Prove the guarded session recovery workflow on fake nodes: every stage runs at the
//! revision the previous stage left and alone, an interleaved operation stops the workflow as
//! stale, and the bounded stage history keeps the policy, original replies and failures,
//! sticky uncertainty and the final snapshot through cancellation and closed admission.
//! Created: 2026-12-04
//! Architecture: A running playback session on fake device 0 is pushed into XRUN or SUSPENDED
//! by the fake's drivers; a FakeGate parks the initial STATUS so a clone can interleave.

use crate::fake_alsa::abi::{EAGAIN, PCM_RESUME, PCM_STATUS};
use crate::fake_alsa::harness::{assert_clean_process, block_on, eventually};
use crate::fake_alsa::{FakeFault, FakePcm, FakeRepeat, call_names};
use crate::hex_a3_support::poll_once;
use crate::hex_aa::support::{reply, start_playback};
use crate::hex_b3_support::{BUFFER, CHANNELS, SOURCE_DEVICE, card, finish, pcm_session, proposal};
use hex_toolkit::audio_session::{AudioSessionRecoveryReport, MAX_AUDIO_SESSION_RECOVERY_STAGES};
use hex_toolkit::{
    AudioPcmDirection, AudioPcmResumeOutcome, AudioPcmState, AudioPcmWorkerReply,
    AudioPcmWorkerRequest, AudioSession, AudioSessionPcmFailure, AudioSessionRecoveryOutcome,
    AudioSessionRecoveryPolicy, AudioSessionRecoveryStage, AudioSessionRecoveryWouldBlock,
};

const DISCARD: AudioSessionRecoveryPolicy = AudioSessionRecoveryPolicy {
    allow_prepare_discard: true,
    would_block: AudioSessionRecoveryWouldBlock::ReturnRetryRequired,
};
const DISCARD_ON_BLOCK: AudioSessionRecoveryPolicy = AudioSessionRecoveryPolicy {
    allow_prepare_discard: true,
    would_block: AudioSessionRecoveryWouldBlock::PrepareIfAuthorized,
};
const BAD_CHANNEL: u32 = 9;

fn running() -> (crate::fake_alsa::FakeCard, FakePcm, AudioSession) {
    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    start_playback(&session);
    pcm.clear_calls();
    (card, pcm, session)
}

fn stages(report: &AudioSessionRecoveryReport) -> Vec<AudioSessionRecoveryStage> {
    report.stages.iter().map(|record| record.stage).collect()
}

/// Each stage reserved the revision right after the previous stage's terminal one and ended
/// right after its own pending revision.
fn assert_exclusive_chain(report: &AudioSessionRecoveryReport) {
    let mut previous = None;
    for record in &report.stages {
        let stage = record.report.as_ref().expect("stage report");
        let pending = stage.pending.expect("stages dispatch").get();
        if let Some(previous) = previous {
            assert_eq!(pending, previous + 1, "{:?}", record.stage);
        }
        assert_eq!(stage.terminal.get(), pending + 1);
        previous = Some(stage.terminal.get());
    }
}

#[test]
fn recovery_stages_run_alone_at_the_revision_the_previous_stage_left() {
    let (_card, pcm, session) = running();
    pcm.force_xrun().unwrap();
    let report = block_on(session.recover_pcm_with_history(DISCARD));
    assert_eq!(report.outcome, Some(AudioSessionRecoveryOutcome::Prepared));
    assert_eq!(
        stages(&report),
        [
            AudioSessionRecoveryStage::InitialStatus,
            AudioSessionRecoveryStage::Prepare,
            AudioSessionRecoveryStage::VerificationStatus,
        ]
    );
    assert_exclusive_chain(&report);
    let Ok(AudioPcmWorkerReply::StatusObserved(initial)) = &report.stages[0].result else {
        panic!("initial status");
    };
    assert_eq!(
        initial.state,
        AudioPcmState::Xrun,
        "XRUN qualified the prepare stage"
    );

    reply(
        &session,
        AudioPcmWorkerRequest::WriteInteger(vec![0; BUFFER * CHANNELS]),
    );
    reply(&session, AudioPcmWorkerRequest::Start);
    pcm.force_xrun().unwrap();
    pcm.clear_calls();
    let gate = pcm.gate(PCM_STATUS, 0);
    let mut recovery = session.recover_pcm_with_history(DISCARD);
    assert!(poll_once(&mut recovery).is_pending());
    assert!(gate.wait_held());
    let clone = session.clone();
    let refused = block_on(clone.pcm_operation(AudioPcmWorkerRequest::ChannelLayout(BAD_CHANNEL)));
    assert!(matches!(
        refused,
        Err(AudioSessionPcmFailure::Preflight { .. })
    ));
    gate.release();
    let stale = block_on(&mut recovery);
    assert_eq!(stale.outcome, Some(AudioSessionRecoveryOutcome::Stale));
    assert_eq!(stages(&stale), [AudioSessionRecoveryStage::InitialStatus]);
    assert_eq!(
        call_names(&pcm.calls()),
        ["STATUS"],
        "no stage after the interleaving"
    );
    assert_eq!(stale.final_snapshot.revision, session.revision());

    pcm.clear_calls();
    let gate = pcm.gate(PCM_STATUS, 0);
    let mut plain = session.recover_pcm(DISCARD);
    assert!(poll_once(&mut plain).is_pending());
    assert!(gate.wait_held());
    let mut layout = clone.pcm_operation(AudioPcmWorkerRequest::ChannelLayout(BAD_CHANNEL));
    assert!(
        block_on(&mut layout).is_err(),
        "refused at once, without the worker"
    );
    gate.release();
    assert_eq!(
        block_on(&mut plain).unwrap(),
        AudioSessionRecoveryOutcome::Stale
    );
    drop((clone, recovery, plain, layout));

    pcm.suspend().unwrap();
    let resumed = block_on(session.recover_pcm_with_history(DISCARD));
    assert_eq!(
        resumed.outcome,
        Some(AudioSessionRecoveryOutcome::ResumeAcknowledged)
    );
    assert_exclusive_chain(&resumed);
    let Ok(AudioPcmWorkerReply::StatusObserved(initial)) = &resumed.stages[0].result else {
        panic!("initial status");
    };
    assert_eq!(initial.state, AudioPcmState::Suspended);
    reply(&session, AudioPcmWorkerRequest::Prepare);
    let healthy = block_on(session.recover_pcm_with_history(DISCARD));
    assert!(
        matches!(
            healthy.outcome,
            Some(AudioSessionRecoveryOutcome::NoRecoverableFaultObserved(_))
        ),
        "{:?} {:?}",
        healthy.outcome,
        healthy.stages
    );
    assert_eq!(
        healthy.stages.len(),
        1,
        "a healthy stream gets only the initial status"
    );
    finish(session);
    assert_clean_process();
}

#[test]
fn recovery_history_keeps_policy_replies_failures_uncertainty_and_the_final_snapshot() {
    let (_card, pcm, session) = running();
    pcm.force_xrun().unwrap();
    let report = block_on(session.recover_pcm_with_history(DISCARD));
    assert_eq!(report.policy, DISCARD);
    assert!(!report.uncertain);
    assert!(report.stages.iter().all(|record| record.result.is_ok()));
    assert!(matches!(
        report.stages[1].result,
        Ok(AudioPcmWorkerReply::Prepared)
    ));
    let last = report.stages.last().unwrap().report.as_ref().unwrap();
    assert_eq!(report.final_snapshot, last.snapshot);
    assert_eq!(report.final_snapshot.revision, session.revision());

    reply(
        &session,
        AudioPcmWorkerRequest::WriteInteger(vec![0; BUFFER * CHANNELS]),
    );
    reply(&session, AudioPcmWorkerRequest::Start);
    pcm.suspend().unwrap();
    pcm.inject(PCM_RESUME, FakeFault::Errno(EAGAIN), FakeRepeat::Once);
    let blocked = block_on(session.recover_pcm_with_history(DISCARD_ON_BLOCK));
    assert_eq!(blocked.outcome, Some(AudioSessionRecoveryOutcome::Prepared));
    assert_eq!(blocked.stages.len(), MAX_AUDIO_SESSION_RECOVERY_STAGES);
    assert!(matches!(
        blocked.stages[1].result,
        Ok(AudioPcmWorkerReply::ResumeObserved(
            AudioPcmResumeOutcome::WouldBlock
        ))
    ));
    assert!(
        blocked.uncertain,
        "an authorized EAGAIN discard keeps its uncertainty"
    );
    assert!(blocked.final_snapshot.pcm_effects.is_uncertain());
    assert_eq!(blocked.policy, DISCARD_ON_BLOCK);

    pcm.force_xrun().unwrap_or(());
    pcm.clear_calls();
    let gate = pcm.gate(PCM_STATUS, 0);
    let mut cancelled = session.recover_pcm_with_history(DISCARD);
    assert!(poll_once(&mut cancelled).is_pending());
    assert!(gate.wait_held());
    assert!(cancelled.cancel());
    gate.release();
    let report = block_on(&mut cancelled);
    assert_eq!(report.outcome, Some(AudioSessionRecoveryOutcome::Cancelled));
    assert_eq!(stages(&report), [AudioSessionRecoveryStage::InitialStatus]);
    assert!(
        report.stages[0].result.is_ok(),
        "the running stage is still collected"
    );
    let again = block_on(&mut cancelled);
    assert!(
        again.stages.is_empty() && again.outcome.is_none(),
        "the history transfers once"
    );

    drop(cancelled);
    let gate = pcm.gate(PCM_STATUS, 0);
    let mut dropped = session.recover_pcm_with_history(DISCARD);
    assert!(poll_once(&mut dropped).is_pending());
    assert!(gate.wait_held());
    drop(dropped);
    gate.release();
    assert!(eventually(|| session.worker_status().outstanding == 0));
    assert_eq!(session.snapshot().pending_operations, 0);
    assert!(
        session.snapshot().status.is_none(),
        "a dropped stage leaves no status"
    );

    session.request_shutdown();
    let closed = block_on(session.recover_pcm_with_history(DISCARD));
    assert_eq!(closed.outcome, None);
    assert_eq!(closed.stages.len(), 1);
    assert!(matches!(
        closed.stages[0].result,
        Err(AudioSessionPcmFailure::Submission(_))
    ));
    assert!(closed.stages[0].report.as_ref().unwrap().nondispatch_proven);
    assert!(!closed.uncertain);
    let worker = session.into_pcm_worker().expect("sole owner");
    assert_eq!(block_on(worker.completion()), Ok(()));
    assert_clean_process();
}
