//! Module: hex_toolkit.tests.verify_hex.aa.ledger_core
//! Purpose: Prove the session ledger core on fake nodes: nonreused owners and one checked
//! revision guard shared by clones, pending and terminal revisions around worker completion,
//! proven nondispatch restoration without reviving stale observations, sticky effect
//! histories, current snapshots beside original typed errors, and versioned opening.
//! Created: 2026-12-04
//! Architecture: PCM-only and paired sessions on fake device 0; FakeGates park one native call
//! so later requests stay queued, faults stand in for native failures and partial transfers.

use crate::fake_alsa::abi::{
    EINTR, PCM_DELAY, PCM_DRAIN, PCM_PREPARE, PCM_RESUME, PCM_STATUS, PCM_WRITEI,
};
use crate::fake_alsa::harness::{assert_clean_process, block_on, eventually};
use crate::fake_alsa::{FakeFault, FakeRepeat, call_names};
use crate::hex_a3_support::poll_once;
use crate::hex_aa::support::{
    assert_one_revision, assert_two_revisions, drop_unobserved, failure, hold, kind, last_effect,
    last_kind, reply, same_caches, same_histories, start_playback, store_status,
};
use crate::hex_b3_support::{
    BUFFER, CHANNELS, EIO, PERIOD, SOURCE_DEVICE, card, finish, paired_session, pcm_session,
    proposal,
};
use hex_toolkit::audio_session::{AudioSessionEffect, AudioSessionRefusal, AudioSessionRevision};
use hex_toolkit::{
    AudioPcmDirection, AudioPcmDrainOutcome, AudioPcmError, AudioPcmResumeOutcome,
    AudioPcmTransfer, AudioPcmWorkerError, AudioPcmWorkerReply, AudioPcmWorkerRequest,
    AudioSessionPcmFailure,
};
use std::task::Poll;

const SAMPLE: i16 = 0x0123;
const BAD_CHANNEL: u32 = 9;

#[test]
fn sessions_get_nonreused_owners_and_clones_share_one_checked_revision_guard() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    let capture = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Capture));
    let clone = session.clone();
    assert_eq!(clone.owner(), session.owner(), "clones share the owner");
    assert_ne!(capture.owner(), session.owner());
    let opened = session.snapshot();
    assert_eq!(opened.revision, AudioSessionRevision::OPENED);
    assert_eq!(opened.owner, session.owner());
    assert_eq!(opened.pending_operations, 0);
    assert!(opened.status.is_none() && opened.pointers.is_none() && opened.mixer.is_none());
    assert!(!opened.pcm_effects.is_uncertain() && opened.pcm_effects.last.is_none());

    let (_, report) = reply(&clone, R::Status);
    assert_two_revisions(&report, 0);
    assert_eq!(
        session.revision(),
        report.terminal,
        "one guard for every clone"
    );
    assert_eq!(session.snapshot(), clone.snapshot());
    let (_, info) = reply(&session, R::Info);
    assert_one_revision(&info, 2);
    assert_eq!(
        capture.revision(),
        AudioSessionRevision::OPENED,
        "ledgers are per session"
    );

    pcm.clear_calls();
    let current = session.revision();
    let mut stale = session.pcm_operation_if_current(R::Prepare, report.terminal);
    let Poll::Ready(Err(AudioSessionPcmFailure::CancelledBeforeAdmission { request })) =
        poll_once(&mut stale)
    else {
        panic!("stale guard refusal");
    };
    assert!(
        matches!(request, R::Prepare),
        "the request comes back intact"
    );
    let refusal = stale.report().expect("refusal report");
    assert_eq!(
        refusal.refusal,
        Some(AudioSessionRefusal::StaleRevision {
            expected: report.terminal,
            current,
        })
    );
    assert!(refusal.nondispatch_proven && refusal.pending.is_none());
    assert_eq!(
        session.revision(),
        current,
        "a stale refusal changes nothing"
    );
    assert!(pcm.calls().is_empty(), "nothing reached the node");
    let mut guarded = clone.pcm_operation_if_current(R::Prepare, current);
    assert!(matches!(
        block_on(&mut guarded),
        Ok(AudioPcmWorkerReply::Prepared)
    ));
    assert_two_revisions(guarded.report().unwrap(), current.get());

    let before = session.revision();
    let unpolled = session.pcm_operation(R::Start);
    drop(unpolled);
    let mut cancelled = session.pcm_operation(R::Start);
    assert!(cancelled.cancel());
    assert!(block_on(&mut cancelled).is_err());
    assert!(
        cancelled.report().is_none(),
        "an unpolled cancel has no ledger work"
    );
    assert_eq!(session.revision(), before);
    let old_owner = session.owner();
    drop((clone, stale, guarded, cancelled));
    finish(session);
    finish(capture);
    let reopened = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    assert_ne!(reopened.owner(), old_owner, "an owner is never reused");
    assert_eq!(reopened.revision(), AudioSessionRevision::OPENED);
    finish(reopened);
    assert_clean_process();
}

#[test]
fn pending_revisions_span_worker_completion_shutdown_and_closed_admission() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    let clone = session.clone();
    let stored = store_status(&session);
    let gate = pcm.gate(PCM_PREPARE, 0);
    let mut prepare = session.pcm_operation(R::Prepare);
    hold(&mut prepare, &gate);
    let pending = clone.snapshot();
    assert_eq!(
        pending.pending_operations, 1,
        "the pending marker is shared"
    );
    assert_eq!(pending.revision.get(), stored.terminal.get() + 1);
    assert!(pending.status.is_none(), "status is taken before dispatch");
    let mut queued = clone.pcm_operation(R::Start);
    assert!(poll_once(&mut queued).is_pending());
    assert_eq!(session.snapshot().pending_operations, 2);
    session.request_shutdown();
    gate.release();
    let prepared = block_on(&mut prepare);
    assert!(matches!(prepared, Ok(AudioPcmWorkerReply::Prepared)));
    let completed = prepare.report().unwrap().clone();
    assert_eq!(completed.effect, Some(AudioSessionEffect::Acknowledged));
    assert_eq!(
        last_kind(&completed.snapshot.pcm_effects),
        Some(kind(&R::Prepare))
    );
    let queued_failure = block_on(&mut queued).expect_err("queued request cancelled");
    assert!(matches!(
        queued_failure,
        AudioSessionPcmFailure::Worker(AudioPcmWorkerError::Cancelled { request: R::Start })
            | AudioSessionPcmFailure::Worker(AudioPcmWorkerError::WorkerDropped {
                request: R::Start
            })
    ));
    let cancelled = queued.report().unwrap();
    assert!(cancelled.nondispatch_proven && cancelled.effect.is_none());
    assert_eq!(cancelled.snapshot.pending_operations, 0);
    assert_eq!(
        last_kind(&cancelled.snapshot.pcm_effects),
        Some(kind(&R::Prepare)),
        "an unexecuted request records no effect"
    );
    let (closed, report) = failure(&clone, R::Drain);
    assert!(matches!(closed, AudioSessionPcmFailure::Submission(_)));
    assert!(report.nondispatch_proven);
    assert_two_revisions(&report, cancelled.terminal.get());
    assert_eq!(
        report.snapshot.owner,
        session.owner(),
        "the guard outlives the worker"
    );
    assert!(!call_names(&pcm.calls()).contains(&"START"));
    drop((clone, prepare, queued));
    let worker = session.into_pcm_worker().expect("sole owner");
    assert_eq!(block_on(worker.completion()), Ok(()));
    assert_clean_process();
}

#[test]
fn proven_nondispatch_restores_only_untouched_observations_at_a_new_revision() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    reply(&session, R::Prepare);
    let stored = store_status(&session);
    let old_status = stored.snapshot.status.clone().unwrap();

    let gate = pcm.gate(PCM_DELAY, 0);
    let mut delay = session.pcm_operation(R::Delay);
    hold(&mut delay, &gate);
    let mut queued = session.pcm_operation(R::Start);
    assert!(poll_once(&mut queued).is_pending());
    assert!(session.snapshot().status.is_none());
    assert!(queued.cancel());
    assert!(block_on(&mut queued).is_err());
    let restored = queued.report().unwrap().clone();
    assert!(restored.nondispatch_proven);
    let status = restored.snapshot.status.clone().expect("restored status");
    assert_eq!(status.value, old_status.value);
    assert_eq!(
        status.revision, restored.terminal,
        "restored at the new revision"
    );
    assert!(status.revision > old_status.revision);

    let mut first = session.pcm_operation(R::Start);
    assert!(poll_once(&mut first).is_pending());
    let mut second = session.pcm_operation(R::DropStream);
    assert!(poll_once(&mut second).is_pending());
    drop(first);
    let after_drop = session.snapshot();
    assert!(
        after_drop.status.is_none(),
        "a later invalidation keeps the stale status from returning"
    );
    assert!(second.cancel());
    assert!(block_on(&mut second).is_err());
    assert!(session.snapshot().status.is_none());
    gate.release();
    assert!(block_on(&mut delay).is_ok());
    assert!(!call_names(&pcm.calls()).contains(&"START"));

    let stored = store_status(&session);
    let (refused, report) = failure(&session, R::ChannelLayout(BAD_CHANNEL));
    assert!(matches!(refused, AudioSessionPcmFailure::Preflight { .. }));
    assert_one_revision(&report, stored.terminal.get());
    assert!(same_caches(&report.snapshot, &stored.snapshot));
    let (refused, report) = failure(&session, R::WriteInteger(vec![SAMPLE; CHANNELS + 1]));
    assert!(matches!(refused, AudioSessionPcmFailure::Preflight { .. }));
    assert_eq!(report.pending, None, "preflight refusals precede admission");
    assert!(same_histories(&report.snapshot, &stored.snapshot));
    drop((delay, queued, second));
    finish(session);
    assert_clean_process();
}

#[test]
fn lost_and_indeterminate_pcm_effects_stay_sticky_through_later_success() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    pcm.inject(PCM_PREPARE, FakeFault::ErrnoAfter(EIO), FakeRepeat::Once);
    let (error, report) = failure(&session, R::Prepare);
    assert!(matches!(
        error,
        AudioSessionPcmFailure::Worker(AudioPcmWorkerError::Device {
            request: R::Prepare,
            ..
        })
    ));
    assert_eq!(report.effect, Some(AudioSessionEffect::Indeterminate));
    let first = report
        .snapshot
        .pcm_effects
        .first_uncertain
        .expect("uncertain");
    assert_eq!(first.revision, report.terminal);
    store_status(&session);
    let (_, ok) = reply(&session, R::Prepare);
    let history = ok.snapshot.pcm_effects;
    assert_eq!(
        last_effect(&history),
        Some(AudioSessionEffect::Acknowledged)
    );
    assert_eq!(
        history.first_uncertain,
        Some(first),
        "sticky through success"
    );
    assert!(history.is_uncertain());

    pcm.inject(
        PCM_WRITEI,
        FakeFault::ShortTransfer(PERIOD),
        FakeRepeat::Once,
    );
    let (_, short) = reply(&session, R::WriteInteger(vec![SAMPLE; BUFFER * CHANNELS]));
    assert_eq!(
        short.effect,
        Some(AudioSessionEffect::Partial { confirmed: PERIOD })
    );
    assert_eq!(short.snapshot.pcm_effects.last_uncertain, Some(first));

    drop_unobserved(
        &session,
        &pcm,
        R::WriteInteger(vec![SAMPLE; PERIOD * CHANNELS]),
    );
    let lost = session.snapshot().pcm_effects;
    assert_eq!(last_effect(&lost), Some(AudioSessionEffect::Lost));
    assert_eq!(lost.first_uncertain, Some(first));
    assert_eq!(lost.last_uncertain, lost.last);
    assert_eq!(session.snapshot().pending_operations, 0);
    assert!(eventually(|| session.worker_status().outstanding == 0));
    let (_, status) = reply(&session, R::Status);
    assert_eq!(
        status.snapshot.pcm_effects, lost,
        "status reads keep the history"
    );
    let others = status.snapshot;
    assert!(others.control_write_effects.last.is_none() && others.mixer_effects.last.is_none());
    finish(session);
    assert_clean_process();
}

#[test]
fn native_failures_keep_original_typed_errors_beside_the_current_snapshot() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    start_playback(&session);
    let first = store_status(&session);
    let (second_reply, second) = reply(&session, R::Status);
    let AudioPcmWorkerReply::StatusObserved(observed) = second_reply else {
        panic!("status reply");
    };
    let cached = second.snapshot.status.as_ref().unwrap();
    assert_eq!(cached.value, observed, "only the genuine reply is cached");
    assert_eq!(cached.revision, second.terminal);
    assert!(
        cached.revision > first.terminal,
        "each read replaces the earlier one"
    );
    pcm.inject(PCM_STATUS, FakeFault::Errno(EIO), FakeRepeat::Once);
    let (error, report) = failure(&session, R::Status);
    let AudioSessionPcmFailure::Worker(AudioPcmWorkerError::Device { request, source }) = error
    else {
        panic!("typed status failure");
    };
    assert!(matches!(request, R::Status));
    assert!(source.to_string().contains("status") || matches!(source, AudioPcmError::Io { .. }));
    assert!(
        report.snapshot.status.is_none(),
        "a failed read leaves no status"
    );
    assert_two_revisions(&report, second.terminal.get());

    pcm.inject(PCM_DRAIN, FakeFault::Errno(EINTR), FakeRepeat::Once);
    let (drain, report) = reply(&session, R::Drain);
    assert!(matches!(
        drain,
        AudioPcmWorkerReply::DrainObserved(AudioPcmDrainOutcome::Interrupted)
    ));
    assert_eq!(report.effect, Some(AudioSessionEffect::Indeterminate));
    reply(&session, R::DropStream);
    reply(&session, R::Prepare);
    reply(&session, R::WriteInteger(vec![0; BUFFER * CHANNELS]));
    reply(&session, R::Start);
    pcm.suspend().unwrap();
    pcm.inject(PCM_RESUME, FakeFault::Errno(EINTR), FakeRepeat::Once);
    let (resume, report) = reply(&session, R::Resume);
    assert!(matches!(
        resume,
        AudioPcmWorkerReply::ResumeObserved(AudioPcmResumeOutcome::Interrupted)
    ));
    assert_eq!(report.effect, Some(AudioSessionEffect::Indeterminate));
    assert!(report.snapshot.pcm_effects.is_uncertain());

    pcm.disconnect();
    let (unplugged, report) = reply(&session, R::WriteInteger(vec![SAMPLE; PERIOD * CHANNELS]));
    let AudioPcmWorkerReply::IntegerTransferred {
        buffer, outcome, ..
    } = unplugged
    else {
        panic!("transfer reply");
    };
    assert_eq!(
        buffer,
        vec![SAMPLE; PERIOD * CHANNELS],
        "the buffer comes back"
    );
    match outcome {
        Ok(AudioPcmTransfer::Disconnected) => {
            assert_eq!(report.effect, Some(AudioSessionEffect::Acknowledged));
        }
        Err(_) => assert_eq!(report.effect, Some(AudioSessionEffect::Indeterminate)),
        Ok(other) => panic!("unplugged transfer {other:?}"),
    }
    assert_eq!(report.snapshot.revision, session.revision());
    finish(session);
    assert_clean_process();
}

#[test]
fn opened_sessions_are_versioned_only_after_the_shared_terminal_setup_checks() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let only = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    let only_owner = only.owner();
    assert!(only.configuration().control_event_source().is_none());
    finish(only);
    let paired = paired_session(&card);
    assert_ne!(paired.owner(), only_owner);
    for session in [&paired] {
        let snapshot = session.snapshot();
        assert_eq!(snapshot.revision, AudioSessionRevision::OPENED);
        assert_eq!(snapshot.pending_operations, 0);
        assert_eq!(
            session.configuration().refinement().request,
            proposal(SOURCE_DEVICE, AudioPcmDirection::Playback).refinement_request()
        );
    }
    assert!(paired.configuration().control_event_source().is_some());
    finish(paired);

    let refused = block_on(
        proposal(SOURCE_DEVICE, AudioPcmDirection::Playback)
            .open(|| Err(AudioPcmError::IdentityChanged)),
    );
    assert!(refused.is_err(), "a failed setup exposes no session");
    let unpolled = proposal(SOURCE_DEVICE, AudioPcmDirection::Playback).open(pcm.factory());
    drop(unpolled);
    assert!(!pcm.is_open(), "an unpolled opening runs no factory");
    let session = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    let (_, report) = reply(&session, R::Info);
    assert_one_revision(&report, 0);
    finish(session);
    assert_clean_process();
}
