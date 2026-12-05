//! Module: hex_toolkit.tests.verify_hex.aa.pcm_ops
//! Purpose: Prove ledger semantics of individual session PCM operations on fake nodes: pause,
//! delay, extended timestamps, reset, pointer moves and queries, software thresholds, channel
//! layout and the raw signed32, packed24, padded24 and ten planar sample operations.
//! Created: 2026-12-04
//! Architecture: Each test opens sessions on fake device 0 and checks revisions, cached status
//! and pointer slots, and the PCM effect history around normal replies, native faults,
//! preflight refusals and futures dropped while a FakeGate parks their native call.

use crate::fake_alsa::abi::{
    EAGAIN, PCM_CHANNEL_INFO, PCM_DELAY, PCM_INFO_INTERLEAVED, PCM_INFO_MMAP, PCM_INFO_MMAP_VALID,
    PCM_INFO_NONINTERLEAVED, PCM_PAUSE, PCM_PREPARE, PCM_RESET, PCM_REWIND, PCM_STATUS_EXT,
    PCM_SW_PARAMS, PCM_SYNC_PTR, PCM_WRITEI, PCM_WRITEN,
};
use crate::fake_alsa::harness::assert_clean_process;
use crate::fake_alsa::{FakeCard, FakeFault, FakeRepeat, call_names};
use crate::hex_a3_support::poll_once;
use crate::hex_aa::support::{
    assert_one_revision, assert_two_revisions, drop_held, drop_unobserved, failure, kind,
    last_effect, last_kind, reply, run, same_caches, same_histories, start_playback, store_status,
};
use crate::hex_b3_support::{
    BUFFER, CARD, CHANNELS, EIO, PERIOD, SOURCE_DEVICE, card, finish, paired_session, pcm_session,
    proposal, proposal_with, spec,
};
use hex_toolkit::audio_session::AudioSessionEffect;
use hex_toolkit::{
    AUDIO_PCM_PACKED24_SAMPLE_BYTES, AudioPcmAccess, AudioPcmAudioTimestampType,
    AudioPcmDelayOutcome, AudioPcmDelayUnavailable, AudioPcmDirection, AudioPcmFormat,
    AudioPcmPauseOutcome, AudioPcmPointerMoveKind, AudioPcmPointerQuery,
    AudioPcmSoftwareThresholds, AudioPcmThreshold, AudioPcmTimestampClock,
    AudioPcmTimestampOutcome, AudioPcmTimestampRequest, AudioPcmWorkerError, AudioPcmWorkerReply,
    AudioPcmWorkerRequest, AudioSessionPcmFailure,
};

const REWIND: usize = 16;
const LAYOUT_CHANNEL: u32 = 1;
const BAD_CHANNEL: u32 = 9;
const WORD: i32 = -0x1234_5678;
const NO_PAUSE_INFO: u32 =
    PCM_INFO_MMAP | PCM_INFO_MMAP_VALID | PCM_INFO_INTERLEAVED | PCM_INFO_NONINTERLEAVED;
const TIMESTAMPS: AudioPcmTimestampRequest = AudioPcmTimestampRequest {
    audio_type: AudioPcmAudioTimestampType::Dma,
    include_delay: false,
};

fn thresholds(avail_min_frames: usize) -> AudioPcmSoftwareThresholds {
    AudioPcmSoftwareThresholds {
        avail_min_frames,
        start_threshold: AudioPcmThreshold::Frames(BUFFER),
        stop_threshold: AudioPcmThreshold::Frames(BUFFER),
    }
}

#[test]
fn session_pause_is_revision_guarded_and_keeps_native_status_and_uncertain_effects() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    start_playback(&session);
    let stored = store_status(&session);
    pcm.clear_calls();
    let (paused, report) = reply(&session, R::Pause(true));
    assert!(matches!(
        paused,
        AudioPcmWorkerReply::PauseObserved(AudioPcmPauseOutcome::Acknowledged)
    ));
    assert_two_revisions(&report, stored.terminal.get());
    assert_eq!(report.effect, Some(AudioSessionEffect::Acknowledged));
    assert_eq!(
        last_kind(&report.snapshot.pcm_effects),
        Some(kind(&R::Pause(true)))
    );
    assert!(
        report.snapshot.status.is_none(),
        "no status is fabricated from a pause"
    );
    let names = call_names(&pcm.calls());
    assert_eq!(names.iter().filter(|name| **name == "PAUSE").count(), 1);
    assert!(names.iter().filter(|name| **name == "STATUS").count() <= 2);
    let paused_status = store_status(&session);
    assert_eq!(
        paused_status.snapshot.status.unwrap().value.state,
        hex_toolkit::AudioPcmState::Paused
    );

    pcm.inject(PCM_PAUSE, FakeFault::Errno(EAGAIN), FakeRepeat::Once);
    let (blocked, report) = reply(&session, R::Pause(false));
    assert!(matches!(
        blocked,
        AudioPcmWorkerReply::PauseObserved(AudioPcmPauseOutcome::WouldBlock)
    ));
    assert_eq!(report.effect, Some(AudioSessionEffect::Indeterminate));
    let uncertain = report.snapshot.pcm_effects.first_uncertain;
    let (_, released) = reply(&session, R::Pause(false));
    assert_eq!(released.effect, Some(AudioSessionEffect::Acknowledged));
    assert_eq!(released.snapshot.pcm_effects.first_uncertain, uncertain);

    drop_held(&session, pcm.gate(PCM_PAUSE, 0), R::Pause(true));
    assert_eq!(
        last_effect(&session.snapshot().pcm_effects),
        Some(AudioSessionEffect::Lost)
    );
    finish(session);

    let plain = FakeCard::new(CARD)
        .with_pcm(spec(SOURCE_DEVICE, AudioPcmDirection::Playback).info(NO_PAUSE_INFO))
        .build();
    let session = pcm_session(&plain, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    start_playback(&session);
    let (unsupported, report) = reply(&session, R::Pause(true));
    assert!(matches!(
        unsupported,
        AudioPcmWorkerReply::PauseObserved(AudioPcmPauseOutcome::Unsupported)
    ));
    assert_eq!(report.effect, Some(AudioSessionEffect::Acknowledged));
    finish(session);
    assert_clean_process();
}

#[test]
fn delay_reads_are_read_only_revisions_that_keep_prior_uncertain_effects() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    pcm.inject(PCM_PREPARE, FakeFault::ErrnoAfter(EIO), FakeRepeat::Once);
    failure(&session, R::Prepare);
    reply(&session, R::WriteInteger(vec![0; BUFFER * CHANNELS]));
    reply(&session, R::Start);
    let stored = store_status(&session);
    pcm.clear_calls();
    let (delay, report) = reply(&session, R::Delay);
    assert!(matches!(
        delay,
        AudioPcmWorkerReply::DelayObserved(AudioPcmDelayOutcome::Frames(frames))
            if frames == BUFFER as i64
    ));
    assert_eq!(call_names(&pcm.calls()), ["DELAY"], "one explicit ioctl");
    assert_one_revision(&report, stored.terminal.get());
    assert!(same_caches(&report.snapshot, &stored.snapshot));
    assert!(same_histories(&report.snapshot, &stored.snapshot));
    assert!(
        report.snapshot.pcm_effects.is_uncertain(),
        "the prior effect stays"
    );

    pcm.force_xrun().unwrap();
    let before = session.snapshot();
    let (unavailable, report) = reply(&session, R::Delay);
    assert!(matches!(
        unavailable,
        AudioPcmWorkerReply::DelayObserved(AudioPcmDelayOutcome::Unavailable(
            AudioPcmDelayUnavailable::Xrun
        ))
    ));
    assert_one_revision(&report, before.revision.get());
    assert!(same_caches(&report.snapshot, &before));
    pcm.inject(PCM_DELAY, FakeFault::Errno(EIO), FakeRepeat::Once);
    let (error, report) = failure(&session, R::Delay);
    assert!(matches!(
        error,
        AudioSessionPcmFailure::Worker(AudioPcmWorkerError::Device {
            request: R::Delay,
            ..
        })
    ));
    assert!(
        same_histories(&report.snapshot, &before),
        "a read records no effect"
    );

    let before = session.snapshot();
    drop_held(&session, pcm.gate(PCM_DELAY, 0), R::Delay);
    let after = session.snapshot();
    assert_eq!(after.revision.get(), before.revision.get() + 1);
    assert!(same_caches(&after, &before) && same_histories(&after, &before));
    finish(session);
    assert_clean_process();
}

#[test]
fn extended_timestamps_take_the_cached_status_and_record_no_pcm_effect() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let timed = proposal(SOURCE_DEVICE, AudioPcmDirection::Playback)
        .with_timestamps(AudioPcmTimestampClock::MonotonicRaw);
    let session = pcm_session(&card, timed);
    reply(&session, R::Prepare);
    let stored = store_status(&session);
    let (observed, report) = reply(&session, R::StatusExt(TIMESTAMPS));
    let AudioPcmWorkerReply::TimestampObserved(AudioPcmTimestampOutcome::Observed(snapshot)) =
        observed
    else {
        panic!("timestamp snapshot");
    };
    assert_eq!(snapshot.clock, AudioPcmTimestampClock::MonotonicRaw);
    assert_two_revisions(&report, stored.terminal.get());
    assert_eq!(report.effect, None);
    assert!(report.snapshot.status.is_none() && report.snapshot.pointers.is_none());
    assert!(same_histories(&report.snapshot, &stored.snapshot));
    drop_held(
        &session,
        pcm.gate(PCM_STATUS_EXT, 0),
        R::StatusExt(TIMESTAMPS),
    );
    let after = session.snapshot();
    assert!(after.status.is_none() && same_histories(&after, &stored.snapshot));
    finish(session);

    let session = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    reply(&session, R::Prepare);
    let stored = store_status(&session);
    let (disabled, report) = reply(&session, R::StatusExt(TIMESTAMPS));
    assert!(matches!(
        disabled,
        AudioPcmWorkerReply::TimestampObserved(AudioPcmTimestampOutcome::Unavailable(_))
    ));
    assert_two_revisions(&report, stored.terminal.get());
    assert!(
        report.snapshot.status.is_none(),
        "even unavailability retires the status"
    );
    finish(session);
    assert_clean_process();
}

#[test]
fn reset_retires_timing_observations_and_stores_no_fabricated_status() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    let (refused, report) = failure(&session, R::ResetPosition);
    assert!(matches!(
        refused,
        AudioSessionPcmFailure::Worker(AudioPcmWorkerError::Device {
            request: R::ResetPosition,
            ..
        })
    ));
    assert_eq!(report.effect, Some(AudioSessionEffect::Indeterminate));
    start_playback(&session);
    pcm.advance(PERIOD as u64);
    reply(
        &session,
        R::QueryPointers(AudioPcmPointerQuery::RefreshHardware),
    );
    let stored = store_status(&session);
    let (reset, report) = reply(&session, R::ResetPosition);
    assert!(matches!(reset, AudioPcmWorkerReply::PositionReset));
    assert_two_revisions(&report, stored.terminal.get());
    assert_eq!(report.effect, Some(AudioSessionEffect::Acknowledged));
    assert!(report.snapshot.status.is_none() && report.snapshot.pointers.is_none());
    assert_eq!(
        last_kind(&report.snapshot.pcm_effects),
        Some(kind(&R::ResetPosition))
    );
    drop_held(&session, pcm.gate(PCM_RESET, 0), R::ResetPosition);
    assert_eq!(
        last_effect(&session.snapshot().pcm_effects),
        Some(AudioSessionEffect::Lost)
    );
    finish(session);
    assert_clean_process();
}

#[test]
fn pointer_moves_classify_acknowledged_short_and_zero_rewinds() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    start_playback(&session);
    pcm.advance(PERIOD as u64);
    reply(
        &session,
        R::QueryPointers(AudioPcmPointerQuery::RefreshHardware),
    );
    let stored = store_status(&session);
    let rewind = |frames| R::MoveApplicationPointer {
        kind: AudioPcmPointerMoveKind::RewindPlayback,
        frames,
    };
    let (moved, report) = reply(&session, rewind(REWIND));
    assert!(matches!(moved, AudioPcmWorkerReply::PointerMoved(REWIND)));
    assert_two_revisions(&report, stored.terminal.get());
    assert_eq!(report.effect, Some(AudioSessionEffect::Acknowledged));
    assert!(report.snapshot.status.is_none() && report.snapshot.pointers.is_none());
    let (moved, report) = reply(&session, rewind(BUFFER));
    let AudioPcmWorkerReply::PointerMoved(short) = moved else {
        panic!("pointer reply");
    };
    assert!(short < BUFFER);
    assert_eq!(
        report.effect,
        Some(AudioSessionEffect::Partial { confirmed: short })
    );
    let (moved, report) = reply(&session, rewind(REWIND));
    assert!(matches!(moved, AudioPcmWorkerReply::PointerMoved(0)));
    assert_eq!(
        report.effect,
        Some(AudioSessionEffect::Indeterminate),
        "a zero rewind stays indeterminate"
    );
    let before = session.snapshot();
    let (refused, report) = failure(&session, rewind(0));
    assert!(matches!(refused, AudioSessionPcmFailure::Preflight { .. }));
    assert_one_revision(&report, before.revision.get());
    assert!(same_histories(&report.snapshot, &before));
    drop_held(&session, pcm.gate(PCM_REWIND, 0), rewind(REWIND));
    assert_eq!(
        last_effect(&session.snapshot().pcm_effects),
        Some(AudioSessionEffect::Lost)
    );
    finish(session);
    assert_clean_process();
}

#[test]
fn software_thresholds_take_two_revisions_and_keep_mixer_and_route_histories() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = paired_session(&card);
    reply(&session, R::Prepare);
    let stored = store_status(&session);
    let (updated, report) = reply(&session, R::SetSoftwareThresholds(thresholds(PERIOD / 2)));
    assert!(matches!(updated, AudioPcmWorkerReply::SoftwareUpdated));
    assert_two_revisions(&report, stored.terminal.get());
    assert_eq!(report.effect, Some(AudioSessionEffect::Acknowledged));
    assert!(report.snapshot.status.is_none());
    let snapshot = &report.snapshot;
    assert_eq!(snapshot.mixer_effects, stored.snapshot.mixer_effects);
    assert_eq!(snapshot.route_effects, stored.snapshot.route_effects);
    assert_eq!(
        snapshot.control_write_effects,
        stored.snapshot.control_write_effects
    );
    let before = session.snapshot();
    let (refused, report) = failure(&session, R::SetSoftwareThresholds(thresholds(0)));
    let AudioSessionPcmFailure::Preflight { request, .. } = refused else {
        panic!("threshold preflight");
    };
    assert!(matches!(request, R::SetSoftwareThresholds(original) if original == thresholds(0)));
    assert_one_revision(&report, before.revision.get());
    pcm.inject(PCM_SW_PARAMS, FakeFault::Errno(EIO), FakeRepeat::Once);
    let (error, report) = failure(&session, R::SetSoftwareThresholds(thresholds(PERIOD)));
    assert!(matches!(
        error,
        AudioSessionPcmFailure::Worker(AudioPcmWorkerError::Device { .. })
    ));
    assert_eq!(report.effect, Some(AudioSessionEffect::Indeterminate));
    drop_held(
        &session,
        pcm.gate(PCM_SW_PARAMS, 0),
        R::SetSoftwareThresholds(thresholds(PERIOD)),
    );
    assert_eq!(
        last_effect(&session.snapshot().pcm_effects),
        Some(AudioSessionEffect::Lost)
    );
    finish(session);
    assert_clean_process();
}

#[test]
fn cached_pointer_queries_are_read_only_while_hardware_refresh_reserves_two_revisions() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    start_playback(&session);
    pcm.advance(PERIOD as u64);
    let stored = store_status(&session);
    let (cached, report) = reply(&session, R::QueryPointers(AudioPcmPointerQuery::Cached));
    assert!(matches!(cached, AudioPcmWorkerReply::PointersObserved(_)));
    assert_one_revision(&report, stored.terminal.get());
    assert!(
        same_caches(&report.snapshot, &stored.snapshot),
        "nothing cached"
    );
    let (fresh, report) = reply(
        &session,
        R::QueryPointers(AudioPcmPointerQuery::RefreshHardware),
    );
    let AudioPcmWorkerReply::PointersObserved(pointers) = fresh else {
        panic!("pointer snapshot");
    };
    assert_two_revisions(&report, stored.terminal.get() + 1);
    let cached = report
        .snapshot
        .pointers
        .clone()
        .expect("refreshed pointers cached");
    assert_eq!((cached.value, cached.revision), (pointers, report.terminal));
    assert!(
        report.snapshot.status.is_none(),
        "no full status is synthesized"
    );
    assert!(same_histories(&report.snapshot, &stored.snapshot));
    pcm.inject(PCM_SYNC_PTR, FakeFault::Errno(EIO), FakeRepeat::Once);
    let (error, report) = failure(
        &session,
        R::QueryPointers(AudioPcmPointerQuery::RefreshHardware),
    );
    assert!(matches!(
        error,
        AudioSessionPcmFailure::Worker(AudioPcmWorkerError::Device { .. })
    ));
    assert!(report.snapshot.pointers.is_none());
    store_status(&session);
    drop_held(
        &session,
        pcm.gate(PCM_SYNC_PTR, 0),
        R::QueryPointers(AudioPcmPointerQuery::RefreshHardware),
    );
    let after = session.snapshot();
    assert!(after.status.is_none() && after.pointers.is_none());
    assert!(same_histories(&after, &stored.snapshot));
    finish(session);
    assert_clean_process();
}

#[test]
fn channel_layout_queries_keep_every_cache_and_history_even_on_failure() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = paired_session(&card);
    reply(&session, R::Prepare);
    let stored = store_status(&session);
    let (layout, report) = reply(&session, R::ChannelLayout(LAYOUT_CHANNEL));
    assert!(matches!(
        layout,
        AudioPcmWorkerReply::ChannelLayoutObserved(record) if record.channel == LAYOUT_CHANNEL
    ));
    assert_one_revision(&report, stored.terminal.get());
    assert!(same_caches(&report.snapshot, &stored.snapshot));
    let (refused, report) = failure(&session, R::ChannelLayout(BAD_CHANNEL));
    assert!(matches!(refused, AudioSessionPcmFailure::Preflight { .. }));
    assert!(same_caches(&report.snapshot, &stored.snapshot));
    pcm.inject(PCM_CHANNEL_INFO, FakeFault::Errno(EIO), FakeRepeat::Once);
    let (error, report) = failure(&session, R::ChannelLayout(LAYOUT_CHANNEL));
    assert!(matches!(
        error,
        AudioSessionPcmFailure::Worker(AudioPcmWorkerError::Device {
            request: R::ChannelLayout(LAYOUT_CHANNEL),
            ..
        })
    ));
    assert!(
        same_caches(&report.snapshot, &stored.snapshot),
        "an ambiguous failure keeps caches"
    );
    assert!(same_histories(&report.snapshot, &stored.snapshot));
    drop_held(
        &session,
        pcm.gate(PCM_CHANNEL_INFO, 0),
        R::ChannelLayout(LAYOUT_CHANNEL),
    );
    assert!(same_caches(&session.snapshot(), &stored.snapshot));
    finish(session);
    assert_clean_process();
}

/// One raw format: a full, a short and a failing write, a refused wrong-format request and a
/// dropped held write, each checked against the PCM effect history.
fn raw_format_effects(
    format: AudioPcmFormat,
    request: impl Fn(usize) -> AudioPcmWorkerRequest,
    wrong: AudioPcmWorkerRequest,
) {
    let card = card();
    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = pcm_session(
        &card,
        proposal_with(
            AudioPcmDirection::Playback,
            format,
            AudioPcmAccess::RwInterleaved,
        ),
    );
    reply(&session, AudioPcmWorkerRequest::Prepare);
    let stored = store_status(&session);
    let (written, report) = reply(&session, request(PERIOD));
    assert_two_revisions(&report, stored.terminal.get());
    assert_eq!(
        report.effect,
        Some(AudioSessionEffect::Acknowledged),
        "{format:?}"
    );
    assert_eq!(
        last_kind(&report.snapshot.pcm_effects),
        Some(kind(&request(PERIOD)))
    );
    assert!(report.snapshot.status.is_none());
    assert_eq!(
        report.snapshot.control_write_effects,
        stored.snapshot.control_write_effects
    );
    assert_eq!(report.snapshot.route_effects, stored.snapshot.route_effects);
    drop(written);
    pcm.inject(
        PCM_WRITEI,
        FakeFault::ShortTransfer(PERIOD / 2),
        FakeRepeat::Once,
    );
    let (_, report) = reply(&session, request(PERIOD));
    assert_eq!(
        report.effect,
        Some(AudioSessionEffect::Partial {
            confirmed: PERIOD / 2
        })
    );
    pcm.inject(PCM_WRITEI, FakeFault::Errno(EIO), FakeRepeat::Once);
    let (_, report) = reply(&session, request(PERIOD));
    assert_eq!(report.effect, Some(AudioSessionEffect::Indeterminate));
    let before = session.snapshot();
    let (refused, report) = failure(&session, wrong);
    assert!(matches!(refused, AudioSessionPcmFailure::Preflight { .. }));
    assert!(same_histories(&report.snapshot, &before));
    drop_unobserved(&session, &pcm, request(PERIOD));
    let after = session.snapshot().pcm_effects;
    assert_eq!(last_effect(&after), Some(AudioSessionEffect::Lost));
    assert_eq!(after.first_uncertain, before.pcm_effects.first_uncertain);
    finish(session);
}

#[test]
fn signed32_session_writes_keep_raw_words_and_classify_native_progress() {
    raw_format_effects(
        AudioPcmFormat::Signed32Le,
        |frames| AudioPcmWorkerRequest::WriteInteger32(vec![WORD; frames * CHANNELS]),
        AudioPcmWorkerRequest::WriteInteger(vec![0; PERIOD * CHANNELS]),
    );
    let card = card();
    let capture = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Capture);
    let session = pcm_session(
        &card,
        proposal_with(
            AudioPcmDirection::Capture,
            AudioPcmFormat::Signed32Le,
            AudioPcmAccess::RwInterleaved,
        ),
    );
    reply(&session, AudioPcmWorkerRequest::Prepare);
    reply(&session, AudioPcmWorkerRequest::Start);
    let words: Vec<i32> = (0..(PERIOD * CHANNELS) as i32)
        .map(|index| WORD + index)
        .collect();
    capture.push_capture(
        &words
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect::<Vec<u8>>(),
    );
    capture.advance(PERIOD as u64);
    let (read, report) = reply(
        &session,
        AudioPcmWorkerRequest::ReadInteger32(vec![0; PERIOD * CHANNELS]),
    );
    let AudioPcmWorkerReply::Integer32Transferred { buffer, .. } = read else {
        panic!("capture reply");
    };
    assert_eq!(buffer, words, "raw words are not normalized");
    assert_eq!(report.effect, Some(AudioSessionEffect::Acknowledged));
    finish(session);
    assert_clean_process();
}

#[test]
fn packed24_session_writes_keep_raw_bytes_and_classify_native_progress() {
    let sample = [0x56, 0x34, 0x92];
    raw_format_effects(
        AudioPcmFormat::Signed24PackedLe,
        |frames| AudioPcmWorkerRequest::WritePacked24(vec![sample; frames * CHANNELS]),
        AudioPcmWorkerRequest::WriteInteger32(vec![0; PERIOD * CHANNELS]),
    );
    assert_eq!(sample.len(), AUDIO_PCM_PACKED24_SAMPLE_BYTES);
    assert_clean_process();
}

#[test]
fn padded24_session_writes_keep_opaque_upper_bytes_and_classify_native_progress() {
    raw_format_effects(
        AudioPcmFormat::Signed24Le,
        |frames| AudioPcmWorkerRequest::WritePadded24(vec![WORD; frames * CHANNELS]),
        AudioPcmWorkerRequest::WritePacked24(vec![[0; AUDIO_PCM_PACKED24_SAMPLE_BYTES]; PERIOD]),
    );
    assert_clean_process();
}

fn planar_requests(direction: AudioPcmDirection, format: AudioPcmFormat) -> AudioPcmWorkerRequest {
    use AudioPcmWorkerRequest as R;
    let playback = direction == AudioPcmDirection::Playback;
    match format {
        AudioPcmFormat::FloatLe if playback => {
            R::WriteFloatPlanar(vec![vec![0.25; PERIOD]; CHANNELS])
        }
        AudioPcmFormat::FloatLe => R::ReadFloatPlanar(vec![vec![0.0; PERIOD]; CHANNELS]),
        AudioPcmFormat::Signed16Le if playback => {
            R::WriteIntegerPlanar(vec![vec![7; PERIOD]; CHANNELS])
        }
        AudioPcmFormat::Signed16Le => R::ReadIntegerPlanar(vec![vec![0; PERIOD]; CHANNELS]),
        AudioPcmFormat::Signed32Le if playback => {
            R::WriteInteger32Planar(vec![vec![WORD; PERIOD]; CHANNELS])
        }
        AudioPcmFormat::Signed32Le => R::ReadInteger32Planar(vec![vec![0; PERIOD]; CHANNELS]),
        AudioPcmFormat::Signed24Le if playback => {
            R::WritePadded24Planar(vec![vec![WORD; PERIOD]; CHANNELS])
        }
        AudioPcmFormat::Signed24Le => R::ReadPadded24Planar(vec![vec![0; PERIOD]; CHANNELS]),
        _ if playback => R::WritePacked24Planar(vec![vec![[1, 2, 3]; PERIOD]; CHANNELS]),
        _ => R::ReadPacked24Planar(vec![vec![[0; 3]; PERIOD]; CHANNELS]),
    }
}

#[test]
fn all_ten_planar_operations_keep_requested_access_and_their_own_effect_records() {
    use AudioPcmWorkerRequest as R;
    let card = card();
    let formats = [
        AudioPcmFormat::FloatLe,
        AudioPcmFormat::Signed16Le,
        AudioPcmFormat::Signed32Le,
        AudioPcmFormat::Signed24Le,
        AudioPcmFormat::Signed24PackedLe,
    ];
    let mut kinds = Vec::new();
    for direction in [AudioPcmDirection::Playback, AudioPcmDirection::Capture] {
        let pcm = card.pcm(SOURCE_DEVICE, direction);
        for format in formats {
            let session = pcm_session(
                &card,
                proposal_with(direction, format, AudioPcmAccess::RwNonInterleaved),
            );
            let configuration = session.configuration();
            assert_eq!(
                configuration.requested_access(),
                AudioPcmAccess::RwNonInterleaved
            );
            assert_eq!(
                configuration.accepted().access,
                AudioPcmAccess::RwNonInterleaved
            );
            reply(&session, R::Prepare);
            if direction == AudioPcmDirection::Capture {
                reply(&session, R::Start);
                pcm.advance(PERIOD as u64);
            }
            let request = planar_requests(direction, format);
            let expected = kind(&request);
            let (result, report) = run(&session, request);
            assert!(result.is_ok(), "{direction:?} {format:?}: {result:?}");
            assert!(matches!(
                report.effect,
                Some(AudioSessionEffect::Acknowledged | AudioSessionEffect::Partial { .. })
            ));
            assert_eq!(last_kind(&report.snapshot.pcm_effects), Some(expected));
            assert!(!kinds.contains(&expected), "ten distinct operations");
            kinds.push(expected);
            let before = session.snapshot();
            let (refused, report) = failure(&session, R::WriteInteger(vec![0; PERIOD * CHANNELS]));
            assert!(matches!(refused, AudioSessionPcmFailure::Preflight { .. }));
            assert!(same_histories(&report.snapshot, &before));
            finish(session);
        }
    }
    assert_eq!(kinds.len(), 10);

    let pcm = card.pcm(SOURCE_DEVICE, AudioPcmDirection::Playback);
    let session = pcm_session(
        &card,
        proposal_with(
            AudioPcmDirection::Playback,
            AudioPcmFormat::Signed16Le,
            AudioPcmAccess::RwNonInterleaved,
        ),
    );
    reply(&session, R::Prepare);
    pcm.inject(
        PCM_WRITEN,
        FakeFault::ShortTransfer(PERIOD / 2),
        FakeRepeat::Once,
    );
    let planes = vec![vec![3_i16; PERIOD]; CHANNELS];
    let (written, report) = reply(&session, R::WriteIntegerPlanar(planes.clone()));
    let AudioPcmWorkerReply::IntegerPlanarTransferred {
        planes: returned, ..
    } = written
    else {
        panic!("planar reply");
    };
    assert_eq!(
        returned, planes,
        "the original planes survive a partial transfer"
    );
    assert_eq!(
        report.effect,
        Some(AudioSessionEffect::Partial {
            confirmed: PERIOD / 2
        })
    );
    drop_unobserved(&session, &pcm, R::WriteIntegerPlanar(planes));
    assert_eq!(
        last_effect(&session.snapshot().pcm_effects),
        Some(AudioSessionEffect::Lost)
    );
    let mut unpolled =
        session.pcm_operation(R::WriteIntegerPlanar(vec![vec![0; PERIOD]; CHANNELS]));
    assert!(unpolled.cancel());
    assert!(poll_once(&mut unpolled).is_ready());
    assert!(
        unpolled.report().is_none(),
        "an unpolled cancel has no ledger work"
    );
    finish(session);
    assert_clean_process();
}
