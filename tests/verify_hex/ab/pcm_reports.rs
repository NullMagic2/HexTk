//! Module: hex_toolkit.tests.verify_hex.ab.pcm_reports
//! Purpose: Prove scoped observation identities, host windows, nominal delay arithmetic and the
//! once-owned pointer, channel-layout, reset, pointer-move and pause reports of AudioPcmStream.
//! Created: 2026-12-04
//! Architecture: Real streams on FakePcm nodes (hex3-a fixtures); native call sequences come from
//! the fake's call log, faults and reply corruption reach the failure and uncertainty paths.

use crate::fake_alsa::abi::{
    CHANNEL_INFO_CHANNEL, EAGAIN, EBADFD, EINVAL, ENOSYS, PCM_CHANNEL_INFO, PCM_DELAY, PCM_PAUSE,
    PCM_RESET, PCM_REWIND, PCM_STATE_PAUSED, PCM_STATUS_EXT, PCM_SYNC_PTR, SYNC_HW_PTR,
    protocol_version, put_u32, put_u64,
};
use crate::fake_alsa::harness::assert_clean_process;
use crate::fake_alsa::{FakeFault, FakePcm, FakeRepeat, call_names};
use crate::hex_a3_support::{BUFFER, DEVICE, PERIOD, RATE, card_with, pcm, request, signal, spec};
use hex_toolkit::audio_pcm::{
    AudioPcmCommandEffect, AudioPcmNativeCall, AudioPcmNominalDelayError, AudioPcmPointerMoveEffect,
};
use hex_toolkit::{
    AudioPcmAccess, AudioPcmAudioTimestampType, AudioPcmDelayOutcome, AudioPcmDelayUnavailable,
    AudioPcmDirection, AudioPcmError, AudioPcmFormat, AudioPcmPauseOutcome,
    AudioPcmPointerMoveKind, AudioPcmPointerQuery, AudioPcmState, AudioPcmStream,
    AudioPcmTimestampClock, AudioPcmTimestampOutcome, AudioPcmTimestampRequest,
    AudioPcmTimestampUnavailable,
};

const NANOS: i64 = 1_000_000_000;
const DRIVER_DELAY: i64 = 7;
const NEGATIVE_DELAY: i64 = -3 * PERIOD as i64;
const BOUNDARY: u64 = 1 << 62;
const BEFORE_TIMESTAMPS: u32 = protocol_version(2, 0, 17);
const BEFORE_POINTERS: u32 = protocol_version(2, 0, 10);
const REQUEST: AudioPcmTimestampRequest = AudioPcmTimestampRequest {
    audio_type: AudioPcmAudioTimestampType::Dma,
    include_delay: false,
};

fn names_after(pcm: &FakePcm, mark: usize) -> Vec<&'static str> {
    call_names(&pcm.calls()).split_off(mark)
}

fn float_stream(pcm: &FakePcm) -> AudioPcmStream {
    crate::hex_a3_support::stream(pcm, AudioPcmFormat::FloatLe, AudioPcmAccess::RwInterleaved)
}

fn timed_stream(pcm: &FakePcm) -> AudioPcmStream {
    pcm.open_device()
        .unwrap()
        .configure_with_timestamps(
            request(AudioPcmFormat::FloatLe),
            AudioPcmTimestampClock::Monotonic,
        )
        .unwrap()
}

fn start_playback(stream: &mut AudioPcmStream, queued: usize) {
    stream.prepare().unwrap();
    stream.write_f32(&signal(queued, 0)).unwrap();
    stream.start().unwrap();
}

fn hardware_pointer_at_boundary(record: &mut [u8]) {
    put_u64(record, SYNC_HW_PTR, BOUNDARY);
}

fn other_channel(record: &mut [u8]) {
    put_u32(record, CHANNEL_INFO_CHANNEL, 1);
}

fn huge_count(record: &mut [u8]) {
    put_u64(record, 0, u64::MAX);
}

#[test]
fn delay_observations_carry_owner_sequence_epoch_and_a_host_window() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut stream = float_stream(&pcm);
    let scope = stream.observation_scope();
    assert_eq!(scope.endpoint, pcm.endpoint());
    assert_eq!((scope.subdevice, scope.clock), (0, None));
    let other = crate::hex_a3_support::pcm(AudioPcmDirection::Capture);
    let foreign = float_stream(&other).observation_scope();
    assert_ne!(foreign.owner, scope.owner, "owners are never shared");
    assert_eq!(stream.lifecycle_epoch(), 0);
    start_playback(&mut stream, 2 * PERIOD);
    assert_eq!(
        stream.lifecycle_epoch(),
        2,
        "prepare and start are attempts"
    );
    pcm.set_driver_delay(DRIVER_DELAY);
    let mark = pcm.calls().len();
    let first = stream.observe_delay().unwrap();
    assert_eq!(names_after(&pcm, mark), ["DELAY"], "one DELAY, no STATUS");
    assert_eq!(first.identity.scope, scope);
    assert_eq!(
        (first.identity.sequence, first.identity.lifecycle_epoch),
        (1, 2)
    );
    assert!(first.host.before <= first.host.after);
    let frames = 2 * PERIOD as i64 + DRIVER_DELAY;
    assert!(matches!(first.result, Ok(AudioPcmDelayOutcome::Frames(value)) if value == frames));
    let nominal = first.nominal_delay().unwrap();
    assert_eq!(nominal.frames, frames);
    assert_eq!(nominal.nanoseconds, frames * NANOS / i64::from(RATE));
    let window = first.nominal_host_window().unwrap();
    let span = std::time::Duration::from_nanos(nominal.nanoseconds as u64);
    assert_eq!(
        (window.before, window.after),
        (first.host.before + span, first.host.after + span)
    );
    stream.delay().unwrap();
    let shared = stream.observe_status_ext(REQUEST).unwrap();
    assert_eq!(
        shared.identity.sequence, 3,
        "DELAY and STATUS_EXT share one sequence"
    );
    assert_eq!(shared.host, None, "disabled timestamps make no call");
    assert!(matches!(
        shared.result,
        Ok(AudioPcmTimestampOutcome::Unavailable(
            AudioPcmTimestampUnavailable::Disabled
        ))
    ));
    stream.drop_stream().unwrap();
    let after_drop = stream.observe_delay().unwrap();
    assert_eq!(
        (
            after_drop.identity.sequence,
            after_drop.identity.lifecycle_epoch
        ),
        (4, 3)
    );
    drop(stream);
    let reopened = float_stream(&pcm);
    assert_ne!(reopened.observation_scope().owner, scope.owner);
    assert_clean_process();
}

#[test]
fn delay_failures_and_negative_counts_keep_identity_without_inventing_frames() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut stream = float_stream(&pcm);
    start_playback(&mut stream, PERIOD);
    pcm.set_driver_delay(NEGATIVE_DELAY);
    let negative = stream.observe_delay().unwrap();
    let nominal = negative.nominal_delay().unwrap();
    assert!(
        nominal.frames < 0 && nominal.nanoseconds < 0,
        "signed, no clamping"
    );
    assert_eq!(
        nominal.nanoseconds,
        nominal.frames * NANOS / i64::from(RATE)
    );
    let window = negative.nominal_host_window().unwrap();
    assert!(
        window.before < negative.host.before,
        "negative delay shifts backwards"
    );
    pcm.inject(PCM_DELAY, FakeFault::Errno(EBADFD), FakeRepeat::Once);
    let refused = stream.observe_delay().unwrap();
    assert_eq!(
        refused.identity.sequence, 2,
        "failed calls still consume a sequence"
    );
    assert!(matches!(
        refused.result,
        Ok(AudioPcmDelayOutcome::Unavailable(
            AudioPcmDelayUnavailable::InvalidState
        ))
    ));
    assert_eq!(
        refused.nominal_delay(),
        Err(AudioPcmNominalDelayError::NoFrames)
    );
    pcm.inject(PCM_DELAY, FakeFault::Errno(EINVAL), FakeRepeat::Once);
    let failed = stream.observe_delay().unwrap();
    assert_eq!(failed.identity.sequence, 3);
    assert!(matches!(
        failed.result,
        Err(AudioPcmError::Io { source, .. }) if source.raw_os_error() == Some(EINVAL)
    ));
    let mut extreme = stream.observe_delay().unwrap();
    extreme.result = Ok(AudioPcmDelayOutcome::Frames(i64::MAX));
    assert_eq!(
        extreme.nominal_delay(),
        Err(AudioPcmNominalDelayError::Overflow)
    );
    extreme.rate.numerator = 0;
    assert_eq!(
        extreme.nominal_delay(),
        Err(AudioPcmNominalDelayError::InvalidRate)
    );
    let delays = pcm
        .calls()
        .iter()
        .filter(|call| call.command == PCM_DELAY)
        .count();
    assert_eq!(delays, 4, "one native DELAY per observation, no retry");
    assert_clean_process();
}

#[test]
fn extended_timestamp_observations_share_the_sequence_and_keep_separate_host_bounds() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut stream = timed_stream(&pcm);
    let scope = stream.observation_scope();
    assert_eq!(scope.clock, Some(AudioPcmTimestampClock::Monotonic));
    start_playback(&mut stream, 2 * PERIOD);
    pcm.advance(PERIOD as u64);
    let first = stream.observe_status_ext(REQUEST).unwrap();
    let delay = stream.observe_delay().unwrap();
    let second = stream.observe_status_ext(REQUEST).unwrap();
    assert_eq!(
        [
            first.identity.sequence,
            delay.identity.sequence,
            second.identity.sequence
        ],
        [1, 2, 3]
    );
    assert!(first.host.is_some() && second.host.is_some());
    assert!(
        first.host.unwrap().after <= second.host.unwrap().before,
        "separate call bounds"
    );
    let Ok(AudioPcmTimestampOutcome::Observed(snapshot)) = &first.result else {
        panic!("observed snapshot");
    };
    assert_eq!(snapshot.status.state, AudioPcmState::Running);
    pcm.inject(PCM_STATUS_EXT, FakeFault::Errno(EINVAL), FakeRepeat::Once);
    let failed = stream.observe_status_ext(REQUEST).unwrap();
    assert_eq!(failed.identity.sequence, 4);
    assert!(
        failed.host.is_some(),
        "a failed native call still has bounds"
    );
    assert!(matches!(failed.result, Err(AudioPcmError::Io { .. })));
    stream.pause(true).unwrap();
    let paused = stream.observe_status_ext(REQUEST).unwrap();
    assert_eq!(
        paused.identity.lifecycle_epoch,
        first.identity.lifecycle_epoch + 1
    );
    drop(stream);
    let old = card_with(spec(AudioPcmDirection::Playback).protocol(BEFORE_TIMESTAMPS))
        .pcm(DEVICE, AudioPcmDirection::Playback);
    let mut plain = float_stream(&old);
    let mark = old.calls().len();
    let unsupported = plain.observe_status_ext(REQUEST).unwrap();
    assert_eq!((unsupported.identity.sequence, unsupported.host), (1, None));
    assert!(matches!(
        unsupported.result,
        Ok(AudioPcmTimestampOutcome::Unavailable(
            AudioPcmTimestampUnavailable::Disabled
        ))
    ));
    assert_eq!(old.calls().len(), mark);
    assert_clean_process();
}

#[test]
fn pointer_observations_keep_flags_literal_copyback_errno_and_bounds_apart() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut stream = float_stream(&pcm);
    start_playback(&mut stream, 2 * PERIOD);
    pcm.advance(PERIOD as u64);
    let mark = pcm.calls().len();
    let cached = stream.observe_pointers(AudioPcmPointerQuery::Cached);
    assert_eq!(names_after(&pcm, mark), ["SYNC_PTR"]);
    assert!(cached.refusal.is_none() && cached.host.is_some());
    let record = *cached.call.acknowledged().expect("copyback");
    assert_eq!(
        record.flags, cached.requested_flags,
        "flags echoed literally"
    );
    assert_eq!(record.control[0], 2 * PERIOD as u64);
    let snapshot = cached.qualified.unwrap().unwrap();
    assert_eq!(snapshot.hardware_pointer_frames, record.status[1]);
    let refreshed = stream.observe_pointers(AudioPcmPointerQuery::RefreshHardware);
    assert_ne!(
        refreshed.requested_flags, cached.requested_flags,
        "hwsync flag requested"
    );
    pcm.inject(
        PCM_SYNC_PTR,
        FakeFault::Corrupt(hardware_pointer_at_boundary),
        FakeRepeat::Once,
    );
    let corrupt = stream.observe_pointers(AudioPcmPointerQuery::Cached);
    assert_eq!(
        corrupt.call.acknowledged().unwrap().status[1],
        BOUNDARY,
        "raw kept"
    );
    assert!(matches!(
        corrupt.qualified,
        Some(Err(AudioPcmError::MalformedResponse))
    ));
    pcm.force_xrun().unwrap();
    let failed = stream.observe_pointers(AudioPcmPointerQuery::RefreshHardware);
    assert!(
        matches!(&failed.call, AudioPcmNativeCall::Failed(source) if source.raw_os_error().is_some())
    );
    assert!(failed.qualified.is_none(), "failed storage is not evidence");
    assert!(failed.host.is_some());
    let syncs = pcm
        .calls()
        .iter()
        .filter(|call| call.command == PCM_SYNC_PTR)
        .count();
    assert_eq!(syncs, 4);
    drop(stream);
    let old = card_with(spec(AudioPcmDirection::Playback).protocol(BEFORE_POINTERS))
        .pcm(DEVICE, AudioPcmDirection::Playback);
    let mut legacy = float_stream(&old);
    let refused = legacy.observe_pointers(AudioPcmPointerQuery::Cached);
    assert!(matches!(
        refused.refusal,
        Some(AudioPcmError::UnsupportedPointerProtocol)
    ));
    assert!(!refused.call.is_dispatched() && refused.host.is_none());
    assert_clean_process();
}

#[test]
fn channel_layout_observations_keep_the_record_window_and_errno_beside_qualification() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut stream = float_stream(&pcm);
    let layout = stream.observe_channel_layout(1);
    assert!(layout.host.is_some() && layout.refusal.is_none());
    let record = *layout.call.acknowledged().unwrap();
    assert_eq!(layout.qualified.unwrap().unwrap(), record);
    assert_eq!(
        record,
        stream.channel_layout(1).unwrap(),
        "same literal record"
    );
    pcm.inject(
        PCM_CHANNEL_INFO,
        FakeFault::Corrupt(other_channel),
        FakeRepeat::Once,
    );
    let foreign = stream.observe_channel_layout(0);
    assert_eq!(foreign.call.acknowledged().unwrap().channel, 1);
    assert!(matches!(
        foreign.qualified,
        Some(Err(AudioPcmError::MalformedResponse))
    ));
    pcm.inject(PCM_CHANNEL_INFO, FakeFault::Errno(EINVAL), FakeRepeat::Once);
    let failed = stream.observe_channel_layout(0);
    assert!(
        matches!(&failed.call, AudioPcmNativeCall::Failed(source) if source.raw_os_error() == Some(EINVAL))
    );
    assert!(failed.qualified.is_none() && failed.host.is_some());
    let mark = pcm.calls().len();
    let invalid = stream.observe_channel_layout(2);
    assert!(matches!(
        invalid.refusal,
        Some(AudioPcmError::InvalidChannel)
    ));
    assert!(invalid.host.is_none() && !invalid.call.is_dispatched());
    assert_eq!(pcm.calls().len(), mark, "refusal makes no call");
    assert_clean_process();
}

#[test]
fn reset_reports_keep_refusal_command_errno_and_follow_up_status_separately() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut stream = float_stream(&pcm);
    let mark = pcm.calls().len();
    let refused = stream.reset_position_report().unwrap();
    assert_eq!(names_after(&pcm, mark), ["STATUS"]);
    assert_eq!(
        refused.lifecycle_epoch, 1,
        "a refused attempt advances the epoch"
    );
    assert_eq!(refused.effect(), AudioPcmCommandEffect::NotDispatched);
    assert!(matches!(
        refused.refusal,
        Some(AudioPcmError::InvalidState {
            state: AudioPcmState::Setup,
            ..
        })
    ));
    assert!(refused.post_status.is_none());
    start_playback(&mut stream, 2 * PERIOD);
    pcm.advance(PERIOD as u64);
    let mark = pcm.calls().len();
    let reset = stream.reset_position_report().unwrap();
    assert_eq!(names_after(&pcm, mark), ["STATUS", "RESET", "STATUS"]);
    assert_eq!(reset.effect(), AudioPcmCommandEffect::Acknowledged);
    let after = reset.post_status.unwrap().unwrap();
    assert_eq!(
        after.hardware_pointer_frames,
        after.application_pointer_frames
    );
    assert_eq!(
        reset.preflight.unwrap().unwrap().state,
        AudioPcmState::Running
    );
    pcm.inject(PCM_RESET, FakeFault::ErrnoAfter(EINVAL), FakeRepeat::Once);
    let uncertain = stream.reset_position_report().unwrap();
    assert_eq!(uncertain.effect(), AudioPcmCommandEffect::Indeterminate);
    assert!(
        matches!(&uncertain.call, AudioPcmNativeCall::Failed(source) if source.raw_os_error() == Some(EINVAL))
    );
    assert!(
        uncertain.post_status.unwrap().is_ok(),
        "follow-up status kept independently"
    );
    pcm.inject(PCM_RESET, FakeFault::Errno(EINVAL), FakeRepeat::Once);
    pcm.disconnect();
    let removed = stream.reset_position_report().unwrap();
    assert_eq!(removed.effect(), AudioPcmCommandEffect::NotDispatched);
    assert_eq!(removed.lifecycle_epoch, 6);
    assert!(
        removed.preflight.unwrap().is_err(),
        "preflight failure stays owned"
    );

    let resets = pcm
        .calls()
        .iter()
        .filter(|call| call.command == PCM_RESET)
        .count();
    assert_eq!(resets, 2, "at most one RESET per report");
    assert_clean_process();
}

#[test]
fn pointer_move_reports_keep_the_raw_scalar_acknowledgement_and_post_status() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut stream = float_stream(&pcm);
    let mark = pcm.calls().len();
    let invalid = stream
        .move_application_pointer_report(AudioPcmPointerMoveKind::RewindPlayback, 0)
        .unwrap();
    assert_eq!(pcm.calls().len(), mark, "pure refusal calls nothing");
    assert!(invalid.command.preflight.is_none());
    assert!(matches!(
        invalid.command.refusal,
        Some(AudioPcmError::InvalidBuffer)
    ));
    assert_eq!(invalid.effect(), AudioPcmPointerMoveEffect::NotDispatched);
    assert_eq!(invalid.command.lifecycle_epoch, 1);
    start_playback(&mut stream, 2 * PERIOD);
    pcm.advance(PERIOD as u64);
    let mark = pcm.calls().len();
    let moved = stream
        .move_application_pointer_report(AudioPcmPointerMoveKind::RewindPlayback, BUFFER)
        .unwrap();
    assert_eq!(names_after(&pcm, mark), ["STATUS", "REWIND", "STATUS"]);
    assert_eq!(moved.requested_frames, BUFFER);
    assert!(
        matches!(moved.command.call, AudioPcmNativeCall::Acknowledged(raw) if raw == PERIOD as u64)
    );
    assert_eq!(
        moved.effect(),
        AudioPcmPointerMoveEffect::Moved(PERIOD),
        "short count kept"
    );
    let post = moved.command.post_status.unwrap().unwrap();
    assert_eq!(
        post.application_pointer_frames,
        post.hardware_pointer_frames
    );
    let zero = stream
        .move_application_pointer_report(AudioPcmPointerMoveKind::RewindPlayback, PERIOD)
        .unwrap();
    assert_eq!(
        zero.effect(),
        AudioPcmPointerMoveEffect::ZeroRewindIndeterminate
    );
    stream.write_f32(&signal(PERIOD, 0)).unwrap();
    pcm.inject(PCM_REWIND, FakeFault::Corrupt(huge_count), FakeRepeat::Once);
    let malformed = stream
        .move_application_pointer_report(AudioPcmPointerMoveKind::RewindPlayback, PERIOD)
        .unwrap();
    assert_eq!(
        malformed.effect(),
        AudioPcmPointerMoveEffect::Malformed(u64::MAX)
    );
    pcm.inject(PCM_REWIND, FakeFault::Errno(EINVAL), FakeRepeat::Once);
    let failed = stream
        .move_application_pointer_report(AudioPcmPointerMoveKind::RewindPlayback, PERIOD)
        .unwrap();
    assert_eq!(failed.effect(), AudioPcmPointerMoveEffect::Indeterminate);
    assert!(failed.command.post_status.is_some());
    pcm.force_xrun().unwrap();
    let state = stream
        .move_application_pointer_report(AudioPcmPointerMoveKind::RewindPlayback, PERIOD)
        .unwrap();
    assert!(matches!(
        state.command.refusal,
        Some(AudioPcmError::InvalidState {
            state: AudioPcmState::Xrun,
            ..
        })
    ));
    assert_eq!(
        state.command.lifecycle_epoch, 8,
        "refusals retire timing continuity"
    );
    drop(stream);
    let capture = crate::hex_a3_support::pcm(AudioPcmDirection::Capture);
    let mut stream = float_stream(&capture);
    stream.prepare().unwrap();
    stream.start().unwrap();
    let none = stream
        .move_application_pointer_report(AudioPcmPointerMoveKind::SkipCapture, PERIOD)
        .unwrap();
    assert_eq!(none.effect(), AudioPcmPointerMoveEffect::NoneMoved);
    assert_clean_process();
}

#[test]
fn pause_reports_bound_status_reads_and_keep_raced_post_command_state() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut stream = float_stream(&pcm);
    start_playback(&mut stream, 2 * PERIOD);
    let mark = pcm.calls().len();
    let paused = stream.pause_report(true).unwrap();
    assert_eq!(names_after(&pcm, mark), ["STATUS", "PAUSE", "STATUS"]);
    assert_eq!(paused.outcome, Some(AudioPcmPauseOutcome::Acknowledged));
    assert_eq!(
        paused.command.post_status.unwrap().unwrap().state,
        AudioPcmState::Paused
    );
    let mark = pcm.calls().len();
    let again = stream.pause_report(true).unwrap();
    assert_eq!(
        names_after(&pcm, mark),
        ["STATUS"],
        "no command, no follow-up"
    );
    assert_eq!(
        again.outcome,
        Some(AudioPcmPauseOutcome::AlreadyInRequestedState)
    );
    pcm.inject(PCM_PAUSE, FakeFault::ErrnoAfter(EAGAIN), FakeRepeat::Once);
    let raced = stream.pause_report(false).unwrap();
    assert_eq!(raced.outcome, Some(AudioPcmPauseOutcome::WouldBlock));
    assert!(
        matches!(&raced.command.call, AudioPcmNativeCall::Failed(source) if source.raw_os_error() == Some(EAGAIN))
    );
    assert_eq!(
        raced.command.post_status.unwrap().unwrap().state,
        AudioPcmState::Running,
        "the post-command status shows the uncertain effect"
    );
    pcm.inject(PCM_PAUSE, FakeFault::Errno(ENOSYS + 1), FakeRepeat::Once);
    let unknown = stream.pause_report(true).unwrap();
    assert_eq!(
        unknown.outcome, None,
        "unclassified errno stays in the command"
    );
    assert_eq!(
        unknown.command.effect(),
        AudioPcmCommandEffect::Indeterminate
    );
    assert_ne!(pcm.pointers().0, PCM_STATE_PAUSED);
    stream.drop_stream().unwrap();
    let refused = stream.pause_report(true).unwrap();
    assert!(matches!(
        refused.command.refusal,
        Some(AudioPcmError::InvalidState {
            state: AudioPcmState::Setup,
            ..
        })
    ));
    assert_eq!(refused.outcome, None);
    let statuses_per_report = pcm
        .calls()
        .iter()
        .filter(|call| call.command == PCM_PAUSE)
        .count();
    assert_eq!(statuses_per_report, 3, "one PAUSE per dispatched report");
    assert_clean_process();
}
