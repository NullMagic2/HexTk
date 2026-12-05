//! Module: hex_toolkit.tests.verify_hex.aa.support
//! Purpose: Shared helpers for the aud-a session ledger tests on the fake ALSA card.
//! Created: 2026-12-04
//! Architecture: Builds on the hex3-b fixtures (card 7, device 0 playback/capture, paired
//! control descriptor). Helpers poll session futures to completion and return their ledger
//! report, hold one native call behind a FakeGate, and store known observations so tests can
//! watch revisions, cache slots and effect histories change.

use crate::fake_alsa::harness::{block_on, eventually};
use crate::fake_alsa::{FakeCard, FakeGate, FakePcm};
use crate::hex_a3_support::poll_until;
use crate::hex_b3_support::{
    BUFFER, CHANNELS, MASTER_SWITCH, MASTER_VOLUME, SOURCE_DEVICE, SOURCE_MAP, paired_card,
    paired_ids, paired_info, paired_session, switch_binding, volume_binding,
};
use hex_toolkit::audio_session::{
    AudioSessionEffect, AudioSessionEffectHistory, AudioSessionOperationReport,
    AudioSessionRevision, AudioSessionSnapshot,
};
use hex_toolkit::{
    AudioControlId, AudioPcmWorkerReply, AudioPcmWorkerRequest, AudioSession, AudioSessionError,
    AudioSessionFuture, AudioSessionPcmFailure, AudioSessionPcmFuture,
};
use std::mem::{Discriminant, discriminant};

/// Poll a session PCM operation to completion; return its result and terminal report.
pub fn run(
    session: &AudioSession,
    request: AudioPcmWorkerRequest,
) -> (
    Result<AudioPcmWorkerReply, AudioSessionPcmFailure>,
    AudioSessionOperationReport,
) {
    let mut future = session.pcm_operation(request);
    let result = block_on(&mut future);
    let report = future.report().cloned().expect("terminal report");
    (result, report)
}

pub fn reply(
    session: &AudioSession,
    request: AudioPcmWorkerRequest,
) -> (AudioPcmWorkerReply, AudioSessionOperationReport) {
    let (result, report) = run(session, request);
    (result.expect("session reply"), report)
}

pub fn failure(
    session: &AudioSession,
    request: AudioPcmWorkerRequest,
) -> (AudioSessionPcmFailure, AudioSessionOperationReport) {
    let (result, report) = run(session, request);
    (result.expect_err("session failure"), report)
}

/// Poll a bound mixer/route/attachment future to completion with its report.
pub fn bound<T>(
    mut future: AudioSessionFuture<T>,
) -> (Result<T, AudioSessionError>, AudioSessionOperationReport) {
    let result = block_on(&mut future);
    (result, future.report().expect("bound report"))
}

pub fn kind(request: &AudioPcmWorkerRequest) -> Discriminant<AudioPcmWorkerRequest> {
    discriminant(request)
}

/// A dispatching operation reserved exactly one pending revision and ended right after it.
pub fn assert_two_revisions(report: &AudioSessionOperationReport, before: u64) {
    assert_eq!(
        report.pending.map(AudioSessionRevision::get),
        Some(before + 1)
    );
    assert_eq!(report.terminal.get(), before + 2);
    assert_eq!(report.snapshot.revision, report.terminal);
}

/// A read-only operation ended at one terminal revision without a pending one.
pub fn assert_one_revision(report: &AudioSessionOperationReport, before: u64) {
    assert_eq!(report.pending, None);
    assert_eq!(report.terminal.get(), before + 1);
    assert_eq!(report.snapshot.revision, report.terminal);
}

pub fn last_effect(history: &AudioSessionEffectHistory) -> Option<AudioSessionEffect> {
    history.last.map(|record| record.effect)
}

pub fn last_kind(
    history: &AudioSessionEffectHistory,
) -> Option<Discriminant<AudioPcmWorkerRequest>> {
    history.last.and_then(|record| record.request)
}

/// Every effect history of two snapshots is identical.
pub fn same_histories(left: &AudioSessionSnapshot, right: &AudioSessionSnapshot) -> bool {
    left.pcm_effects == right.pcm_effects
        && left.control_write_effects == right.control_write_effects
        && left.map_write_effects == right.map_write_effects
        && left.mixer_effects == right.mixer_effects
        && left.route_effects == right.route_effects
}

/// Every cached observation slot of two snapshots is identical.
pub fn same_caches(left: &AudioSessionSnapshot, right: &AudioSessionSnapshot) -> bool {
    left.status == right.status
        && left.pointers == right.pointers
        && left.channel_map == right.channel_map
        && left.mixer == right.mixer
        && left.routes == right.routes
}

/// Store a genuine status observation through the session.
pub fn store_status(session: &AudioSession) -> AudioSessionOperationReport {
    let (reply, report) = reply(session, AudioPcmWorkerRequest::Status);
    assert!(matches!(reply, AudioPcmWorkerReply::StatusObserved(_)));
    assert!(report.snapshot.status.is_some());
    report
}

/// Prepare, fill and start a playback session.
pub fn start_playback(session: &AudioSession) {
    reply(session, AudioPcmWorkerRequest::Prepare);
    reply(
        session,
        AudioPcmWorkerRequest::WriteInteger(vec![0; BUFFER * CHANNELS]),
    );
    reply(session, AudioPcmWorkerRequest::Start);
}

/// Poll an operation until the gated native call parks in the fake.
pub fn hold(future: &mut AudioSessionPcmFuture, gate: &FakeGate) {
    assert!(poll_until(future, || {}, |_| gate.is_held()), "gate held");
}

/// Drop an operation whose native call is parked on gate, then let the worker finish it.
pub fn drop_held(session: &AudioSession, gate: FakeGate, request: AudioPcmWorkerRequest) {
    let mut future = session.pcm_operation(request);
    hold(&mut future, &gate);
    drop(future);
    gate.release();
    assert!(eventually(|| session.worker_status().outstanding == 0));
    assert_eq!(session.snapshot().pending_operations, 0);
}

/// Queue request behind a parked Delay, let the worker finish both, then drop the request's
/// future without observing its result: possible dispatch with no observed outcome.
pub fn drop_unobserved(session: &AudioSession, pcm: &FakePcm, request: AudioPcmWorkerRequest) {
    let gate = pcm.gate(crate::fake_alsa::abi::PCM_DELAY, 0);
    let mut delay = session.pcm_operation(AudioPcmWorkerRequest::Delay);
    hold(&mut delay, &gate);
    let mut future = session.pcm_operation(request);
    assert!(crate::hex_a3_support::poll_once(&mut future).is_pending());
    gate.release();
    assert!(eventually(|| session.worker_status().outstanding == 0));
    drop(future);
    assert!(block_on(&mut delay).is_ok());
    assert_eq!(session.snapshot().pending_operations, 0);
}

pub fn hold_bound<T>(future: &mut AudioSessionFuture<T>, gate: &FakeGate) {
    assert!(poll_until(future, || {}, |_| gate.is_held()), "gate held");
}

/// A paired playback session with a writable Master mixer attached and its snapshot, the
/// source map and a status cached.
pub struct Paired {
    pub card: FakeCard,
    pub session: AudioSession,
    pub map: AudioControlId,
    pub volume: AudioControlId,
}

pub fn paired_with_caches(card: FakeCard) -> Paired {
    let session = paired_session(&card);
    let bindings = vec![
        volume_binding(paired_info(&session, MASTER_VOLUME)),
        switch_binding(paired_info(&session, MASTER_SWITCH)),
    ];
    let (attached, _) = bound(session.attach_paired_mixer(paired_card(&session), bindings, true));
    attached.expect("writable mixer");
    let (snapshot, _) = bound(session.observe_mixer());
    snapshot.expect("mixer snapshot");
    let ids = paired_ids(&session);
    let map = *ids
        .iter()
        .find(|id| id.name() == SOURCE_MAP && id.device() == SOURCE_DEVICE)
        .expect("source map");
    let volume = *ids
        .iter()
        .find(|id| id.name() == MASTER_VOLUME)
        .expect("volume");
    reply(&session, AudioPcmWorkerRequest::Prepare);
    let (_, report) = reply(
        &session,
        AudioPcmWorkerRequest::ReadChannelMap {
            id: map,
            control_subdevice: 0,
        },
    );
    assert!(
        report.snapshot.channel_map.is_some(),
        "qualified map cached"
    );
    store_status(&session);
    Paired {
        card,
        session,
        map,
        volume,
    }
}

/// Mixer, map and status caches are all present.
pub fn has_control_caches(snapshot: &AudioSessionSnapshot) -> bool {
    snapshot.mixer.is_some() && snapshot.channel_map.is_some() && snapshot.status.is_some()
}
