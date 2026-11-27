//! Module: hex_toolkit.tests.verify_hex.b3.session_recovery
//! Purpose: Prove AudioSession::recover_pcm on fake nodes: an initial STATUS qualifies XRUN or
//! SUSPENDED, a single RESUME follows the policy, PREPARE runs only with discard authorization
//! and is verified by STATUS, and no START or sample replay ever happens.
//! Created: 2026-11-25
//! Architecture: A running playback session on fake device 0 is pushed into XRUN or SUSPENDED by
//! the fake's drivers; faults stand in for EAGAIN, EINTR and missing resume support, a corrupt
//! STATUS for a disconnected stream, and a FakeGate holds a stage to latch cancellation.

use crate::fake_alsa::abi::{
    EAGAIN, EINTR, PCM_INFO_INTERLEAVED, PCM_INFO_MMAP, PCM_INFO_MMAP_VALID,
    PCM_INFO_NONINTERLEAVED, PCM_INFO_PAUSE, PCM_RESUME, PCM_STATE_DISCONNECTED, PCM_STATUS,
    STATUS_STATE, put_i32,
};
use crate::fake_alsa::harness::{assert_clean_process, block_on};
use crate::fake_alsa::{FakeCard, FakeFault, FakePcm, FakeRepeat, call_names};
use crate::hex_a3_support::poll_once;
use crate::hex_b3_support::{
    BUFFER, CARD, CHANNELS, SOURCE_DEVICE, finish, pcm_session, proposal, session_reply, spec,
};
use hex_toolkit::{
    AudioPcmDirection, AudioPcmState, AudioPcmWorkerReply, AudioPcmWorkerRequest, AudioSession,
    AudioSessionRecoveryOutcome, AudioSessionRecoveryPolicy, AudioSessionRecoveryWouldBlock,
};

const DISCARD: AudioSessionRecoveryPolicy = AudioSessionRecoveryPolicy {
    allow_prepare_discard: true,
    would_block: AudioSessionRecoveryWouldBlock::ReturnRetryRequired,
};
const KEEP: AudioSessionRecoveryPolicy = AudioSessionRecoveryPolicy {
    allow_prepare_discard: false,
    would_block: AudioSessionRecoveryWouldBlock::ReturnRetryRequired,
};
/// The fake's default info flags without PCM_INFO_RESUME.
const PCM_INFO_PAUSE_ONLY: u32 = PCM_INFO_MMAP
    | PCM_INFO_MMAP_VALID
    | PCM_INFO_INTERLEAVED
    | PCM_INFO_NONINTERLEAVED
    | PCM_INFO_PAUSE;

fn disconnected_state(record: &mut [u8]) {
    put_i32(record, STATUS_STATE, PCM_STATE_DISCONNECTED);
}

/// A running playback session (prefilled, started) on a card whose device 0 uses info flags.
fn running(info: Option<u32>) -> (FakeCard, FakePcm, AudioSession) {
    let mut playback = spec(SOURCE_DEVICE, AudioPcmDirection::Playback);
    if let Some(flags) = info {
        playback = playback.info(flags);
    }
    let card = FakeCard::new(CARD).with_pcm(playback).build();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    session_reply(&session, AudioPcmWorkerRequest::Prepare);
    session_reply(
        &session,
        AudioPcmWorkerRequest::WriteInteger(vec![0; BUFFER * CHANNELS]),
    );
    session_reply(&session, AudioPcmWorkerRequest::Start);
    pcm.clear_calls();
    (card, pcm, session)
}

fn state(session: &AudioSession) -> AudioPcmState {
    match session_reply(session, AudioPcmWorkerRequest::Status) {
        AudioPcmWorkerReply::StatusObserved(status) => status.state,
        other => panic!("status reply {other:?}"),
    }
}

fn recover(
    session: &AudioSession,
    policy: AudioSessionRecoveryPolicy,
) -> AudioSessionRecoveryOutcome {
    block_on(session.recover_pcm(policy)).expect("recovery outcome")
}

#[test]
fn xrun_recovery_prepares_only_with_discard_authorization_and_verifies_by_status() {
    let (_card, pcm, session) = running(None);
    assert_eq!(
        recover(&session, DISCARD),
        AudioSessionRecoveryOutcome::NoRecoverableFaultObserved(AudioPcmState::Running)
    );
    assert_eq!(call_names(&pcm.calls()), ["STATUS"]);
    pcm.force_xrun().expect("running stream");
    pcm.clear_calls();
    assert_eq!(
        recover(&session, KEEP),
        AudioSessionRecoveryOutcome::PrepareNotAuthorized
    );
    assert_eq!(
        call_names(&pcm.calls()),
        ["STATUS"],
        "no prepare without discard"
    );
    assert_eq!(state(&session), AudioPcmState::Xrun);
    pcm.clear_calls();
    assert_eq!(
        recover(&session, DISCARD),
        AudioSessionRecoveryOutcome::Prepared
    );
    let names = call_names(&pcm.calls());
    assert_eq!(names.first(), Some(&"STATUS"));
    assert_eq!(
        names.last(),
        Some(&"STATUS"),
        "prepare is verified by status"
    );
    assert!(names.contains(&"PREPARE"));
    assert!(
        !names
            .iter()
            .any(|name| matches!(*name, "START" | "WRITEI" | "RESUME")),
        "recovery never starts, replays or resumes an xrun: {names:?}"
    );
    assert_eq!(state(&session), AudioPcmState::Prepared);
    finish(session);
    assert_clean_process();
}

#[test]
fn suspended_streams_resume_once_and_unsupported_resume_needs_discard() {
    let (_card, pcm, session) = running(None);
    pcm.suspend().expect("suspendable");
    assert_eq!(
        recover(&session, KEEP),
        AudioSessionRecoveryOutcome::ResumeAcknowledged
    );
    let names = call_names(&pcm.calls());
    assert_eq!(
        names.iter().filter(|name| **name == "RESUME").count(),
        1,
        "{names:?}"
    );
    assert_eq!(state(&session), AudioPcmState::Running);
    finish(session);

    let (_card, pcm, session) = running(Some(PCM_INFO_PAUSE_ONLY));
    pcm.suspend().expect("suspendable");
    assert_eq!(
        recover(&session, KEEP),
        AudioSessionRecoveryOutcome::Unsupported
    );
    assert_eq!(state(&session), AudioPcmState::Suspended);
    pcm.clear_calls();
    assert_eq!(
        recover(&session, DISCARD),
        AudioSessionRecoveryOutcome::Prepared
    );
    let names = call_names(&pcm.calls());
    assert!(names.contains(&"PREPARE") && !names.contains(&"START"));
    assert_eq!(state(&session), AudioPcmState::Prepared);
    finish(session);
    assert_clean_process();
}

#[test]
fn resume_would_block_and_interruption_follow_the_explicit_policy_without_retry() {
    let (_card, pcm, session) = running(None);
    pcm.suspend().expect("suspendable");
    pcm.inject(PCM_RESUME, FakeFault::Errno(EAGAIN), FakeRepeat::Always);
    assert_eq!(
        recover(&session, KEEP),
        AudioSessionRecoveryOutcome::RetryRequired
    );
    let retry_prepare = AudioSessionRecoveryPolicy {
        allow_prepare_discard: false,
        would_block: AudioSessionRecoveryWouldBlock::PrepareIfAuthorized,
    };
    assert_eq!(
        recover(&session, retry_prepare),
        AudioSessionRecoveryOutcome::PrepareNotAuthorized
    );
    assert_eq!(
        call_names(&pcm.calls())
            .iter()
            .filter(|name| **name == "RESUME")
            .count(),
        2,
        "one resume attempt per recovery, never a retry loop"
    );
    pcm.clear_calls();
    let discard_on_block = AudioSessionRecoveryPolicy {
        allow_prepare_discard: true,
        would_block: AudioSessionRecoveryWouldBlock::PrepareIfAuthorized,
    };
    assert_eq!(
        recover(&session, discard_on_block),
        AudioSessionRecoveryOutcome::Prepared
    );
    assert_eq!(
        call_names(&pcm.calls()),
        ["STATUS", "STATUS", "RESUME", "PREPARE", "STATUS"],
        "initial status, the resume preflight, one resume, prepare, verification"
    );
    pcm.clear_faults();
    session_reply(
        &session,
        AudioPcmWorkerRequest::WriteInteger(vec![0; BUFFER * CHANNELS]),
    );
    session_reply(&session, AudioPcmWorkerRequest::Start);
    pcm.suspend().expect("suspendable");
    pcm.inject(PCM_RESUME, FakeFault::Errno(EINTR), FakeRepeat::Once);
    assert_eq!(
        recover(&session, DISCARD),
        AudioSessionRecoveryOutcome::Interrupted
    );
    assert_eq!(state(&session), AudioPcmState::Suspended);
    finish(session);
    assert_clean_process();
}

#[test]
fn disconnected_status_and_a_latched_cancel_end_recovery_without_later_stages() {
    let (_card, pcm, session) = running(None);
    pcm.inject(
        PCM_STATUS,
        FakeFault::Corrupt(disconnected_state),
        FakeRepeat::Once,
    );
    assert_eq!(
        recover(&session, DISCARD),
        AudioSessionRecoveryOutcome::Disconnected
    );
    pcm.force_xrun().expect("running stream");
    pcm.clear_calls();
    let gate = pcm.gate(PCM_STATUS, 0);
    let mut recovery = session.recover_pcm(DISCARD);
    assert!(poll_once(&mut recovery).is_pending());
    assert!(gate.wait_held());
    assert!(
        recovery.cancel(),
        "the first cancel latches the stop intent"
    );
    assert!(!recovery.cancel(), "a second cancel reports nothing new");
    gate.release();
    assert_eq!(
        block_on(&mut recovery).expect("the running stage is still collected"),
        AudioSessionRecoveryOutcome::Cancelled
    );
    assert_eq!(
        call_names(&pcm.calls()),
        ["STATUS"],
        "no stage after the latch"
    );
    assert_eq!(state(&session), AudioPcmState::Xrun);

    let mut early = session.recover_pcm(DISCARD);
    assert!(early.cancel());
    let failure = block_on(&mut early).expect_err("cancelled before admission");
    assert!(matches!(
        failure.into_request(),
        Some(AudioPcmWorkerRequest::Status)
    ));
    drop((recovery, early));
    session.request_shutdown();
    let closed = block_on(session.recover_pcm(DISCARD)).expect_err("closed admission");
    assert!(matches!(
        closed,
        hex_toolkit::AudioSessionPcmFailure::Submission(_)
    ));
    let worker = session.into_pcm_worker().expect("sole owner");
    assert_eq!(block_on(worker.completion()), Ok(()));
    assert_clean_process();
}
