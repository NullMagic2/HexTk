//! Module: hex_toolkit.tests.verify_hex.ab.pcm_timing
//! Purpose: Prove the fixed-storage AudioPcmTimingTracker: scope and sequence admission without
//! mutation on rejection, simultaneous typed breaks, gaps that clear baselines and checked
//! adjacent intervals.
//! Created: 2026-12-04
//! Architecture: STATUS_EXT observations come from a monotonic-timestamp stream on a FakePcm
//! node whose manual clock advances in whole periods; reply corruption forges reversals.

use crate::fake_alsa::abi::{
    EBADFD, EINVAL, PCM_STATUS_EXT, STATUS_AUDIO_TSTAMP, STATUS_HW_PTR, STATUS_TSTAMP, put_u64,
};
use crate::fake_alsa::harness::assert_clean_process;
use crate::fake_alsa::{FakeFault, FakePcm, FakeRepeat};
use crate::hex_a3_support::{BUFFER, PERIOD, RATE, pcm, request, signal};
use hex_toolkit::audio_pcm::{
    AudioPcmTimestampObservation, AudioPcmTimingGap, AudioPcmTimingRejection, AudioPcmTimingTracker,
};
use hex_toolkit::{
    AudioPcmAccess, AudioPcmAudioTimestampType, AudioPcmDelayUnavailable, AudioPcmDirection,
    AudioPcmFormat, AudioPcmState, AudioPcmStream, AudioPcmTimestampClock,
    AudioPcmTimestampRequest, AudioPcmTimestampUnavailable,
};
use std::time::Duration;

const REQUEST: AudioPcmTimestampRequest = AudioPcmTimestampRequest {
    audio_type: AudioPcmAudioTimestampType::Dma,
    include_delay: false,
};
const PERIOD_NANOS: u64 = PERIOD as u64 * 1_000_000_000 / RATE as u64;
const INVALID_FRACTION: u64 = 1_000_000_000;

fn running(pcm: &FakePcm) -> AudioPcmStream {
    let mut stream = pcm
        .open_device()
        .unwrap()
        .configure_with_timestamps(
            request(AudioPcmFormat::FloatLe),
            AudioPcmTimestampClock::Monotonic,
        )
        .unwrap();
    stream.prepare().unwrap();
    stream.write_f32(&signal(BUFFER, 0)).unwrap();
    pcm.advance(PERIOD as u64);
    stream.start().unwrap();
    stream
}

/// Advance one period and refill it, so the queue stays full and no xrun happens.
fn tick(pcm: &FakePcm, stream: &mut AudioPcmStream) {
    pcm.advance(PERIOD as u64);
    stream.write_f32(&signal(PERIOD, 0)).unwrap();
}

fn observe(stream: &mut AudioPcmStream) -> AudioPcmTimestampObservation {
    stream.observe_status_ext(REQUEST).unwrap()
}

fn earlier_reference(record: &mut [u8]) {
    put_u64(record, STATUS_TSTAMP, 0);
    put_u64(record, STATUS_TSTAMP + std::mem::size_of::<u64>(), 1);
}

fn hardware_pointer_zero(record: &mut [u8]) {
    put_u64(record, STATUS_HW_PTR, 0);
}

fn malformed_audio(record: &mut [u8]) {
    put_u64(
        record,
        STATUS_AUDIO_TSTAMP + std::mem::size_of::<u64>(),
        INVALID_FRACTION,
    );
}

#[test]
fn trackers_admit_only_their_exact_scope_and_increasing_identity_without_mutation() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut stream = running(&pcm);
    let mut tracker = AudioPcmTimingTracker::new(stream.observation_scope());
    assert_eq!(tracker.scope(), stream.observation_scope());
    let first = observe(&mut stream);
    let report = tracker.admit(&first).unwrap();
    assert!(!report.breaks.any() && report.gap.is_none() && report.intervals.is_none());
    assert!(tracker.has_baseline());
    tick(&pcm, &mut stream);
    let mut second = observe(&mut stream);
    let original = second.identity;
    let other = crate::hex_a3_support::pcm(AudioPcmDirection::Capture);
    let foreign_scope = crate::hex_a3_support::stream(
        &other,
        AudioPcmFormat::FloatLe,
        AudioPcmAccess::RwInterleaved,
    )
    .observation_scope();
    let mut rejections = Vec::new();
    second.identity.scope.owner = foreign_scope.owner;
    rejections.push(tracker.admit(&second));
    second.identity = original;
    second.identity.scope.endpoint = foreign_scope.endpoint;
    rejections.push(tracker.admit(&second));
    second.identity = original;
    second.identity.scope.subdevice += 1;
    rejections.push(tracker.admit(&second));
    second.identity = original;
    second.identity.scope.clock = Some(AudioPcmTimestampClock::MonotonicRaw);
    rejections.push(tracker.admit(&second));
    second.identity = original;
    second.identity.lifecycle_epoch -= 1;
    rejections.push(tracker.admit(&second));
    assert_eq!(
        rejections,
        [
            Err(AudioPcmTimingRejection::ForeignOwner),
            Err(AudioPcmTimingRejection::ForeignEndpoint),
            Err(AudioPcmTimingRejection::ForeignSubdevice),
            Err(AudioPcmTimingRejection::ClockMismatch),
            Err(AudioPcmTimingRejection::LifecycleRegression),
        ]
    );
    second.identity = original;
    let report = tracker.admit(&second).unwrap();
    assert!(
        !report.breaks.any(),
        "rejections left the tracker untouched"
    );
    assert!(report.intervals.is_some());
    assert_eq!(
        tracker.admit(&second),
        Err(AudioPcmTimingRejection::StaleSequence)
    );
    assert_eq!(
        tracker.admit(&first),
        Err(AudioPcmTimingRejection::StaleSequence)
    );
    drop(stream);
    let mut reopened = running(&pcm);
    let fresh = observe(&mut reopened);
    assert_eq!(
        tracker.admit(&fresh),
        Err(AudioPcmTimingRejection::ForeignOwner)
    );
    assert_clean_process();
}

#[test]
fn adjacent_running_observations_yield_separate_checked_intervals() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut stream = running(&pcm);
    let mut tracker = AudioPcmTimingTracker::new(stream.observation_scope());
    tracker.admit(&observe(&mut stream)).unwrap();
    tick(&pcm, &mut stream);
    let report = tracker.admit(&observe(&mut stream)).unwrap();
    let intervals = report.intervals.expect("comparable neighbours");
    assert_eq!(intervals.system, Duration::from_nanos(PERIOD_NANOS));
    assert_eq!(intervals.driver, Duration::from_nanos(PERIOD_NANOS));
    assert_eq!(intervals.audio, Duration::from_nanos(PERIOD_NANOS));
    assert_eq!(intervals.hardware_pointer_frames, PERIOD as u64);
    assert_eq!(intervals.application_pointer_frames, PERIOD as u64);
    let idle = tracker.admit(&observe(&mut stream)).unwrap();
    let zero = idle.intervals.expect("no progress is still comparable");
    assert_eq!(
        (zero.system, zero.audio, zero.hardware_pointer_frames),
        (Duration::ZERO, Duration::ZERO, 0)
    );
    stream.pause(true).unwrap();
    stream.pause(false).unwrap();
    let broken = tracker.admit(&observe(&mut stream)).unwrap();
    assert!(
        broken.breaks.lifecycle && broken.intervals.is_none(),
        "no interval across a break"
    );
    tick(&pcm, &mut stream);
    let resumed = tracker.admit(&observe(&mut stream)).unwrap();
    assert_eq!(
        resumed.intervals.unwrap().hardware_pointer_frames,
        PERIOD as u64
    );
    assert_clean_process();
}

#[test]
fn simultaneous_breaks_name_lifecycle_skips_requests_reversals_and_pointer_decreases() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut stream = running(&pcm);
    let mut tracker = AudioPcmTimingTracker::new(stream.observation_scope());
    tracker.admit(&observe(&mut stream)).unwrap();
    stream.delay().unwrap();
    stream.pause(true).unwrap();
    stream.pause(false).unwrap();
    let both = tracker.admit(&observe(&mut stream)).unwrap();
    assert!(
        both.breaks.lifecycle && both.breaks.skipped_queries,
        "simultaneous flags"
    );
    assert_eq!(both.lifecycle_epoch, stream.lifecycle_epoch());
    tick(&pcm, &mut stream);
    pcm.inject(
        PCM_STATUS_EXT,
        FakeFault::Corrupt(earlier_reference),
        FakeRepeat::Once,
    );
    let reversed = tracker.admit(&observe(&mut stream)).unwrap();
    assert!(reversed.breaks.system_clock_reversed);
    assert!(!reversed.breaks.driver_clock_reversed && !reversed.breaks.lifecycle);
    assert!(reversed.intervals.is_none());
    tick(&pcm, &mut stream);
    pcm.inject(
        PCM_STATUS_EXT,
        FakeFault::Corrupt(hardware_pointer_zero),
        FakeRepeat::Once,
    );
    let decreased = tracker.admit(&observe(&mut stream)).unwrap();
    assert!(
        decreased.breaks.hardware_pointer_decreased,
        "ambiguous raw decrease"
    );
    let changed = stream
        .observe_status_ext(AudioPcmTimestampRequest {
            include_delay: true,
            ..REQUEST
        })
        .unwrap();
    let request_break = tracker.admit(&changed).unwrap();
    assert!(request_break.breaks.request_changed);
    assert!(
        request_break.breaks.hardware_pointer_decreased == false,
        "baseline was replaced"
    );
    let steady = stream
        .observe_status_ext(AudioPcmTimestampRequest {
            include_delay: true,
            ..REQUEST
        })
        .unwrap();
    assert!(tracker.admit(&steady).unwrap().intervals.is_some());
    assert_clean_process();
}

#[test]
fn gaps_advance_identity_and_clear_baselines_instead_of_zero_intervals() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut stream = running(&pcm);
    let mut tracker = AudioPcmTimingTracker::new(stream.observation_scope());
    tracker.admit(&observe(&mut stream)).unwrap();
    pcm.inject(PCM_STATUS_EXT, FakeFault::Errno(EINVAL), FakeRepeat::Once);
    let failed = observe(&mut stream);
    let report = tracker.admit(&failed).unwrap();
    assert_eq!(report.gap, Some(AudioPcmTimingGap::Failed));
    assert!(report.intervals.is_none() && !tracker.has_baseline());
    assert_eq!(
        tracker.admit(&failed),
        Err(AudioPcmTimingRejection::StaleSequence)
    );
    let restart = tracker.admit(&observe(&mut stream)).unwrap();
    assert!(
        restart.gap.is_none() && restart.intervals.is_none(),
        "new baseline only"
    );
    pcm.inject(PCM_STATUS_EXT, FakeFault::Errno(EBADFD), FakeRepeat::Once);
    let unavailable = tracker.admit(&observe(&mut stream)).unwrap();
    assert_eq!(
        unavailable.gap,
        Some(AudioPcmTimingGap::Unavailable(
            AudioPcmDelayUnavailable::InvalidState.into()
        ))
    );
    tracker.admit(&observe(&mut stream)).unwrap();
    pcm.inject(
        PCM_STATUS_EXT,
        FakeFault::Corrupt(malformed_audio),
        FakeRepeat::Once,
    );
    let malformed = tracker.admit(&observe(&mut stream)).unwrap();
    assert_eq!(
        malformed.gap,
        Some(AudioPcmTimingGap::Malformed(
            AudioPcmTimestampUnavailable::MalformedTimestamp
        ))
    );
    stream.pause(true).unwrap();
    let inactive = tracker.admit(&observe(&mut stream)).unwrap();
    assert_eq!(
        inactive.gap,
        Some(AudioPcmTimingGap::Inactive(AudioPcmState::Paused))
    );
    assert!(
        inactive.breaks.lifecycle,
        "breaks and gaps are reported together"
    );
    drop(stream);
    let mut plain =
        crate::hex_a3_support::stream(&pcm, AudioPcmFormat::FloatLe, AudioPcmAccess::RwInterleaved);
    let mut disabled = AudioPcmTimingTracker::new(plain.observation_scope());
    let none = disabled.admit(&observe(&mut plain)).unwrap();
    assert_eq!(none.gap, Some(AudioPcmTimingGap::NoNativeCall));
    assert_eq!(none.sequence, 1);
    assert_clean_process();
}
