//! Module: hex_toolkit.tests.verify_hex.a3.stream
//! Purpose: Prove AudioPcmDevice/AudioPcmStream contracts on fake nodes: exact open and
//! configuration order, explicit lifecycle, typed transfers, status, drain, resume, pause,
//! delay, monotonic timestamps and the native refusal and malformed-reply boundaries.
//! Created: 2026-11-25
//! Architecture: Each test opens the real device on a FakePcm node and checks library results
//! together with the fake's call log (request names and errno), pointers and byte logs; faults
//! are injected per ioctl. Kernel semantics come from the fake's Linux v6.12 model.

use crate::fake_alsa::abi::{
    EAGAIN, EBADFD, EINTR, EINVAL, ENODEV, ENOSYS, EPIPE, PCM_DELAY, PCM_DRAIN,
    PCM_INFO_INTERLEAVED, PCM_INFO_MMAP, PCM_INFO_MMAP_VALID, PCM_INFO_NONINTERLEAVED,
    PCM_INFO_PAUSE, PCM_PAUSE, PCM_RESUME, PCM_STATUS_EXT, PCM_WRITEI, protocol_version,
};
use crate::fake_alsa::harness::assert_clean_process;
use crate::fake_alsa::{FakeFault, FakePcm, FakeRepeat, call_names};
use crate::hex_a3_support::{
    CHANNELS, DEVICE, PERIOD, RATE, STEREO, card_with, endpoint, float_bytes, pcm, refused,
    request, signal, spec, stream,
};
use hex_toolkit::{
    AudioPcmAccess, AudioPcmAudioTimestampType, AudioPcmDelayOutcome, AudioPcmDelayUnavailable,
    AudioPcmDevice, AudioPcmDirection, AudioPcmDrainOutcome, AudioPcmError, AudioPcmFormat,
    AudioPcmPauseOutcome, AudioPcmRateRatio, AudioPcmResumeOutcome, AudioPcmState, AudioPcmStream,
    AudioPcmTimestampClock, AudioPcmTimestampOutcome, AudioPcmTimestampRequest,
    AudioPcmTimestampUnavailable, AudioPcmTransfer,
};

const BOUNDARY: u64 = 1 << 62;
const OLD_STATUS_PATCH: u32 = 10;
const OLD_TIMESTAMP_PATCH: u32 = 17;
const NEWER_MINOR: u32 = 1;
const OTHER_RATE: u32 = 44_100;
const SHORT: usize = 10;
const NEGATIVE_DRIVER_DELAY: i64 = -300;
const NANOSECONDS: u64 = 1_000_000_000;
const CLOCK_ORIGIN_SECONDS: i64 = 1_000;
const FLOAT_BITS: u32 = 32;
const FRAME_BYTES: usize = CHANNELS * 4;
const BUFFER_FRAMES: usize = crate::hex_a3_support::BUFFER;

fn frames(count: usize) -> AudioPcmTransfer {
    AudioPcmTransfer::Frames {
        frames: count,
        requested_frames: count,
    }
}

fn errno(error: &AudioPcmError) -> Option<i32> {
    match error {
        AudioPcmError::Io { source, .. }
        | AudioPcmError::ConfigurationRejected { source, .. }
        | AudioPcmError::CommandIndeterminate { source, .. }
        | AudioPcmError::TransferIndeterminate { source }
        | AudioPcmError::CapabilityQueryRejected { source } => source.raw_os_error(),
        _ => None,
    }
}

fn float_stream(pcm: &FakePcm) -> AudioPcmStream {
    stream(pcm, AudioPcmFormat::FloatLe, AudioPcmAccess::RwInterleaved)
}

/// Playback with frames queued, started.
fn running_playback(pcm: &FakePcm, queued: usize) -> AudioPcmStream {
    let mut stream = float_stream(pcm);
    stream.prepare().unwrap();
    assert_eq!(
        stream.write_f32(&signal(queued, 0)).unwrap(),
        frames(queued)
    );
    stream.start().unwrap();
    stream
}

fn names_after(pcm: &FakePcm, count: usize) -> Vec<&'static str> {
    call_names(&pcm.calls()).split_off(count)
}

#[test]
fn open_and_exact_configuration_follow_native_order_without_implicit_start() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let device = pcm.open_device().expect("fake node opens");
    assert_eq!(call_names(&pcm.calls()), ["PVERSION", "INFO"]);
    let info = device.info().clone();
    assert_eq!(info.endpoint, endpoint(AudioPcmDirection::Playback));
    assert_eq!(
        (
            info.subdevice,
            info.subdevices_total,
            info.subdevices_available
        ),
        (0, 1, 0)
    );
    assert_eq!(
        (info.id.as_str(), info.name.as_str()),
        ("FakeA3", "Fake hex3-a PCM")
    );
    let protocol = device.protocol();
    assert_eq!(
        u32::from(protocol.major) << 16
            | u32::from(protocol.minor) << 8
            | u32::from(protocol.patch),
        crate::fake_alsa::abi::PCM_PROTOCOL
    );
    let mut stream = device
        .configure_with_access(
            request(AudioPcmFormat::FloatLe),
            AudioPcmAccess::RwInterleaved,
        )
        .unwrap();
    assert_eq!(
        call_names(&pcm.calls()),
        ["PVERSION", "INFO", "HW_REFINE", "HW_PARAMS", "SW_PARAMS"]
    );
    let config = stream.config().clone();
    assert_eq!(config.access, AudioPcmAccess::RwInterleaved);
    assert_eq!(
        (config.format, config.rate, config.channels),
        (AudioPcmFormat::FloatLe, RATE, CHANNELS)
    );
    assert_eq!(
        config.rate_ratio,
        Some(AudioPcmRateRatio {
            numerator: RATE,
            denominator: 1
        })
    );
    assert_eq!(config.positions, STEREO);
    assert_eq!(
        (config.period_frames, config.buffer_frames, config.periods),
        (PERIOD, BUFFER_FRAMES, BUFFER_FRAMES / PERIOD)
    );
    assert_eq!(
        (config.frame_bytes, config.period_bytes, config.buffer_bytes),
        (
            FRAME_BYTES,
            FRAME_BYTES * PERIOD,
            FRAME_BYTES * BUFFER_FRAMES
        )
    );
    assert_eq!(config.significant_bits, FLOAT_BITS);
    assert_eq!(config.avail_min_frames, PERIOD as u64);
    assert_eq!(
        config.start_threshold_frames, BOUNDARY,
        "automatic start disabled"
    );
    assert_eq!(config.stop_threshold_frames, 4 * PERIOD as u64);
    assert_eq!(config.pointer_boundary_frames, BOUNDARY);
    assert!(config.timestamp_clock.is_none());
    assert_ne!(config.hardware_info_flags & PCM_INFO_PAUSE, 0);
    let software = stream.software_parameters().unwrap();
    assert_eq!(
        (software.start_threshold_frames, software.timestamp_mode),
        (BOUNDARY, 0)
    );
    assert_eq!(stream.status().unwrap().state, AudioPcmState::Setup);
    assert_eq!(
        errno(&stream.start().unwrap_err()),
        Some(EBADFD),
        "start needs prepare"
    );
    stream.prepare().unwrap();
    assert_eq!(
        errno(&stream.start().unwrap_err()),
        Some(EPIPE),
        "empty playback is not started or prefilled implicitly"
    );
    assert_eq!(
        stream.write_f32(&signal(PERIOD, 1)).unwrap(),
        frames(PERIOD)
    );
    assert_eq!(
        stream.status().unwrap().state,
        AudioPcmState::Prepared,
        "no auto start"
    );
    stream.start().unwrap();
    assert_eq!(stream.status().unwrap().state, AudioPcmState::Running);
    stream.drop_stream().unwrap();
    assert_eq!(stream.status().unwrap().state, AudioPcmState::Setup);
    stream.prepare().unwrap();
    let (_, hw, appl, _) = pcm.pointers();
    assert_eq!(hw, appl, "prepare discarded the queue");
    let names = call_names(&pcm.calls());
    assert_eq!(
        names.iter().filter(|name| **name == "PVERSION").count(),
        1,
        "no reopen"
    );
    drop(stream);
    assert!(!pcm.is_open(), "drop closes the node without drain");
    assert_clean_process();
}

#[test]
fn rejected_configurations_and_identities_close_the_consumed_descriptor() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut wrong_rate = request(AudioPcmFormat::FloatLe);
    wrong_rate.rate = OTHER_RATE;
    let error = refused(pcm.open_device().unwrap().configure(wrong_rate));
    assert!(matches!(error, AudioPcmError::ConfigurationRejected { .. }));
    assert_eq!(errno(&error), Some(EINVAL));
    assert!(!pcm.is_open(), "a failed configure closes the descriptor");
    assert!(
        !call_names(&pcm.calls()).contains(&"HW_PARAMS"),
        "refine refused first"
    );
    let node = pcm.open_node().unwrap();
    let mut other = endpoint(AudioPcmDirection::Playback);
    other.device_index = DEVICE + 1;
    assert!(matches!(
        AudioPcmDevice::open_node(other, Box::new(node)),
        Err(AudioPcmError::IdentityChanged)
    ));
    assert!(!pcm.is_open());
    let newer =
        card_with(spec(AudioPcmDirection::Playback).protocol(protocol_version(2, NEWER_MINOR, 0)))
            .pcm(DEVICE, AudioPcmDirection::Playback);
    assert!(matches!(
        newer.open_device(),
        Err(AudioPcmError::IncompatibleProtocol)
    ));
    assert_eq!(call_names(&newer.calls()), ["PVERSION"]);
    assert!(!newer.is_open());
    let old = card_with(spec(AudioPcmDirection::Playback).protocol(protocol_version(
        2,
        0,
        OLD_STATUS_PATCH,
    )))
    .pcm(DEVICE, AudioPcmDirection::Playback);
    let mut stream = float_stream(&old);
    old.clear_calls();
    assert!(matches!(
        stream.status(),
        Err(AudioPcmError::UnsupportedStatusProtocol)
    ));
    assert!(matches!(
        stream.query_pointers(hex_toolkit::AudioPcmPointerQuery::Cached),
        Err(AudioPcmError::UnsupportedPointerProtocol)
    ));
    assert!(old.calls().is_empty(), "protocol refusals dispatch nothing");
    drop(stream);
    let pre_timestamp = card_with(spec(AudioPcmDirection::Playback).protocol(protocol_version(
        2,
        0,
        OLD_TIMESTAMP_PATCH,
    )))
    .pcm(DEVICE, AudioPcmDirection::Playback);
    let error = refused(
        pre_timestamp
            .open_device()
            .unwrap()
            .configure_with_timestamps(
                request(AudioPcmFormat::FloatLe),
                AudioPcmTimestampClock::Monotonic,
            ),
    );
    assert!(matches!(error, AudioPcmError::UnsupportedTimestampProtocol));
    assert!(!call_names(&pre_timestamp.calls()).contains(&"HW_REFINE"));
    let error = refused(pcm.open_device().unwrap().configure_with_access(
        request(AudioPcmFormat::FloatLe),
        AudioPcmAccess::MmapInterleaved,
    ));
    assert!(matches!(error, AudioPcmError::UnsupportedMapping));
    assert!(!pcm.is_open());
    assert_clean_process();
}

#[test]
fn transfers_are_single_typed_nonblocking_calls_with_explicit_outcomes() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut stream = float_stream(&pcm);
    let before = pcm.calls().len();
    let mut invalid = signal(PERIOD, 2);
    invalid[3] = f32::NAN;
    assert!(matches!(
        stream.write_f32(&invalid),
        Err(AudioPcmError::InvalidSamples)
    ));
    invalid[3] = 1.5;
    assert!(matches!(
        stream.write_f32(&invalid),
        Err(AudioPcmError::InvalidSamples)
    ));
    assert!(matches!(
        stream.write_f32(&[0.0; 3]),
        Err(AudioPcmError::InvalidBuffer)
    ));
    assert!(matches!(
        stream.write_i16(&[0; 4]),
        Err(AudioPcmError::WrongFormat)
    ));
    assert!(matches!(
        stream.read_f32(&mut [0.0; 4]),
        Err(AudioPcmError::WrongDirection)
    ));
    assert_eq!(
        stream.write_f32(&[]).unwrap(),
        AudioPcmTransfer::Frames {
            frames: 0,
            requested_frames: 0
        }
    );
    assert_eq!(
        pcm.calls().len(),
        before,
        "preflight refusals and empty writes call nothing"
    );
    assert!(matches!(
        stream.write_f32(&signal(PERIOD, 0)),
        Err(AudioPcmError::TransferIndeterminate { source }) if source.raw_os_error() == Some(EBADFD)
    ));
    stream.prepare().unwrap();
    pcm.inject(
        PCM_WRITEI,
        FakeFault::ShortTransfer(SHORT),
        FakeRepeat::Once,
    );
    assert_eq!(
        stream.write_f32(&signal(PERIOD, 0)).unwrap(),
        AudioPcmTransfer::Frames {
            frames: SHORT,
            requested_frames: PERIOD
        }
    );
    pcm.inject(PCM_WRITEI, FakeFault::ExtraFrame, FakeRepeat::Once);
    assert!(matches!(
        stream.write_f32(&signal(PERIOD, 0)),
        Err(AudioPcmError::MalformedResponse)
    ));
    pcm.inject(PCM_WRITEI, FakeFault::Errno(EINTR), FakeRepeat::Once);
    assert_eq!(
        stream.write_f32(&signal(PERIOD, 0)).unwrap(),
        AudioPcmTransfer::Interrupted
    );
    let space = pcm.pointers().3 as usize;
    assert_eq!(stream.write_f32(&signal(space, 0)).unwrap(), frames(space));
    assert_eq!(
        stream.write_f32(&signal(PERIOD, 0)).unwrap(),
        AudioPcmTransfer::WouldBlock
    );
    stream.start().unwrap();
    pcm.force_xrun().unwrap();
    assert_eq!(
        stream.write_f32(&signal(PERIOD, 0)).unwrap(),
        AudioPcmTransfer::Xrun
    );
    stream.prepare().unwrap();
    pcm.suspend().unwrap();
    assert_eq!(
        stream.write_f32(&signal(PERIOD, 0)).unwrap(),
        AudioPcmTransfer::Suspended
    );
    pcm.inject(PCM_WRITEI, FakeFault::Errno(EINVAL), FakeRepeat::Once);
    assert!(matches!(
        stream.write_f32(&signal(PERIOD, 0)),
        Err(AudioPcmError::TransferIndeterminate { source }) if source.raw_os_error() == Some(EINVAL)
    ));
    pcm.disconnect();
    assert_eq!(
        stream.write_f32(&signal(PERIOD, 0)).unwrap(),
        AudioPcmTransfer::Disconnected
    );
    drop(stream);
    let capture = crate::hex_a3_support::pcm(AudioPcmDirection::Capture);
    let mut poisoned = signal(PERIOD, 3);
    poisoned[CHANNELS * SHORT] = f32::INFINITY;
    capture.push_capture(&float_bytes(&poisoned));
    let mut stream = float_stream(&capture);
    stream.prepare().unwrap();
    stream.start().unwrap();
    capture.advance(PERIOD as u64);
    let mut output = vec![0.0; PERIOD * CHANNELS];
    assert!(matches!(
        stream.read_f32(&mut output),
        Err(AudioPcmError::InvalidCapturedSamples { frames_transferred }) if frames_transferred == PERIOD
    ));
    assert_eq!(
        capture.pointers().3,
        0,
        "the invalid block was consumed natively"
    );
    assert_clean_process();
}

#[test]
fn status_reports_raw_state_pointers_delay_and_resets_the_peak_counter() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut stream = float_stream(&pcm);
    let setup = stream.status().unwrap();
    assert_eq!(
        (
            setup.state,
            setup.trigger_timestamp,
            setup.application_pointer_frames
        ),
        (AudioPcmState::Setup, None, 0)
    );
    stream.prepare().unwrap();
    stream.write_f32(&signal(2 * PERIOD, 0)).unwrap();
    stream.start().unwrap();
    let running = stream.status().unwrap();
    assert_eq!(running.state, AudioPcmState::Running);
    assert_eq!(running.direction, AudioPcmDirection::Playback);
    assert_eq!(
        (
            running.application_pointer_frames,
            running.hardware_pointer_frames,
            running.available_frames,
            running.delay_frames,
            running.buffer_frames
        ),
        (
            2 * PERIOD as u64,
            0,
            2 * PERIOD as u64,
            2 * PERIOD as i64,
            4 * PERIOD
        )
    );
    let trigger = running
        .trigger_timestamp
        .expect("realtime trigger after start");
    assert_eq!(
        (trigger.seconds, trigger.nanoseconds),
        (CLOCK_ORIGIN_SECONDS, 0)
    );
    pcm.advance(PERIOD as u64);
    let advanced = stream.status().unwrap();
    assert_eq!(advanced.hardware_pointer_frames, PERIOD as u64);
    assert_eq!(advanced.available_frames, 3 * PERIOD as u64);
    assert_eq!(advanced.peak_available_frames, 3 * PERIOD as u64);
    assert_eq!(advanced.bounded_available_frames(), Some(3 * PERIOD));
    let again = stream.status().unwrap();
    assert_eq!(
        again.peak_available_frames, 0,
        "the previous STATUS cleared the peak"
    );
    pcm.suspend().unwrap();
    let suspended = stream.status().unwrap();
    assert_eq!(suspended.state, AudioPcmState::Suspended);
    assert_eq!(suspended.suspended_from, Some(AudioPcmState::Running));
    assert_eq!(suspended.bounded_available_frames(), None);
    pcm.disconnect();
    assert_eq!(errno(&stream.status().unwrap_err()), Some(ENODEV));
    assert_clean_process();
}

#[test]
fn drain_is_one_nonblocking_command_with_distinct_observed_outcomes() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut stream = running_playback(&pcm, 2 * PERIOD);
    let mark = pcm.calls().len();
    assert_eq!(
        stream.drain_nonblocking().unwrap(),
        AudioPcmDrainOutcome::Pending
    );
    assert_eq!(names_after(&pcm, mark), ["STATUS", "DRAIN", "STATUS"]);
    pcm.advance(2 * PERIOD as u64);
    let mark = pcm.calls().len();
    assert_eq!(
        stream.drain_nonblocking().unwrap(),
        AudioPcmDrainOutcome::Complete
    );
    assert_eq!(
        names_after(&pcm, mark),
        ["STATUS"],
        "Setup needs no command"
    );
    stream.prepare().unwrap();
    assert!(matches!(
        stream.drain_nonblocking(),
        Err(AudioPcmError::InvalidState {
            state: AudioPcmState::Prepared,
            ..
        })
    ));
    stream.write_f32(&signal(PERIOD, 0)).unwrap();
    stream.start().unwrap();
    pcm.inject(PCM_DRAIN, FakeFault::Errno(EINTR), FakeRepeat::Once);
    assert_eq!(
        stream.drain_nonblocking().unwrap(),
        AudioPcmDrainOutcome::Interrupted
    );
    pcm.suspend().unwrap();
    let mark = pcm.calls().len();
    assert_eq!(
        stream.drain_nonblocking().unwrap(),
        AudioPcmDrainOutcome::Suspended
    );
    assert_eq!(names_after(&pcm, mark), ["STATUS"]);
    stream.prepare().unwrap();
    stream.write_f32(&signal(PERIOD, 0)).unwrap();
    stream.start().unwrap();
    pcm.force_xrun().unwrap();
    assert_eq!(
        stream.drain_nonblocking().unwrap(),
        AudioPcmDrainOutcome::Xrun
    );
    stream.prepare().unwrap();
    stream.write_f32(&signal(PERIOD, 0)).unwrap();
    stream.start().unwrap();
    pcm.inject(PCM_DRAIN, FakeFault::Errno(EINVAL), FakeRepeat::Once);
    assert!(matches!(
        stream.drain_nonblocking(),
        Err(AudioPcmError::CommandIndeterminate { source, .. }) if source.raw_os_error() == Some(EINVAL)
    ));
    drop(stream);
    let capture = crate::hex_a3_support::pcm(AudioPcmDirection::Capture);
    let mut stream = float_stream(&capture);
    stream.prepare().unwrap();
    stream.start().unwrap();
    capture.advance(PERIOD as u64);
    assert_eq!(
        stream.drain_nonblocking().unwrap(),
        AudioPcmDrainOutcome::CaptureStopped {
            unread_frames: PERIOD as u64
        }
    );
    // Open question (phase 2): Linux v6.12 refuses reads in capture DRAINING with EBADFD, so the
    // documented "read" half of CaptureStopped is unavailable; discarding works.
    let mut output = vec![0.0; PERIOD * CHANNELS];
    assert!(matches!(
        stream.read_f32(&mut output),
        Err(AudioPcmError::TransferIndeterminate { source }) if source.raw_os_error() == Some(EBADFD)
    ));
    stream.drop_stream().unwrap();
    assert_eq!(
        stream.drain_nonblocking().unwrap(),
        AudioPcmDrainOutcome::Complete
    );
    assert_clean_process();
}

#[test]
fn resume_and_pause_dispatch_only_after_state_and_capability_preflight() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut stream = running_playback(&pcm, 2 * PERIOD);
    let mark = pcm.calls().len();
    assert_eq!(
        stream.resume().unwrap(),
        AudioPcmResumeOutcome::NotSuspended
    );
    assert_eq!(
        stream.pause(false).unwrap(),
        AudioPcmPauseOutcome::AlreadyInRequestedState
    );
    assert_eq!(names_after(&pcm, mark), ["STATUS", "STATUS"]);
    assert_eq!(
        stream.pause(true).unwrap(),
        AudioPcmPauseOutcome::Acknowledged
    );
    assert_eq!(stream.status().unwrap().state, AudioPcmState::Paused);
    assert_eq!(
        stream.pause(true).unwrap(),
        AudioPcmPauseOutcome::AlreadyInRequestedState
    );
    assert_eq!(
        stream.pause(false).unwrap(),
        AudioPcmPauseOutcome::Acknowledged
    );
    pcm.inject(PCM_PAUSE, FakeFault::Errno(EBADFD), FakeRepeat::Once);
    assert_eq!(
        stream.pause(true).unwrap(),
        AudioPcmPauseOutcome::StateChanged
    );
    pcm.inject(PCM_PAUSE, FakeFault::Errno(EAGAIN), FakeRepeat::Once);
    assert_eq!(
        stream.pause(true).unwrap(),
        AudioPcmPauseOutcome::WouldBlock
    );
    pcm.inject(PCM_PAUSE, FakeFault::Errno(EINVAL), FakeRepeat::Once);
    assert!(matches!(
        stream.pause(true),
        Err(AudioPcmError::CommandIndeterminate { source, .. }) if source.raw_os_error() == Some(EINVAL)
    ));
    pcm.suspend().unwrap();
    assert_eq!(stream.pause(true).unwrap(), AudioPcmPauseOutcome::Suspended);
    let mark = pcm.calls().len();
    assert_eq!(stream.resume().unwrap(), AudioPcmResumeOutcome::Resumed);
    assert_eq!(names_after(&pcm, mark), ["STATUS", "RESUME"]);
    assert_eq!(
        stream.status().unwrap().state,
        AudioPcmState::Running,
        "saved state restored"
    );
    for (code, outcome) in [
        (EAGAIN, AudioPcmResumeOutcome::WouldBlock),
        (EINTR, AudioPcmResumeOutcome::Interrupted),
        (ENOSYS, AudioPcmResumeOutcome::Unsupported),
    ] {
        pcm.suspend().unwrap();
        pcm.inject(PCM_RESUME, FakeFault::Errno(code), FakeRepeat::Once);
        assert_eq!(stream.resume().unwrap(), outcome);
        assert_eq!(
            stream.status().unwrap().state,
            AudioPcmState::Suspended,
            "no fallback"
        );
        stream.resume().unwrap();
    }
    pcm.force_xrun().unwrap();
    assert_eq!(stream.pause(true).unwrap(), AudioPcmPauseOutcome::Xrun);
    stream.prepare().unwrap();
    assert!(matches!(
        stream.pause(true),
        Err(AudioPcmError::InvalidState {
            state: AudioPcmState::Prepared,
            ..
        })
    ));
    drop(stream);
    let plain = card_with(spec(AudioPcmDirection::Playback).info(
        PCM_INFO_MMAP | PCM_INFO_MMAP_VALID | PCM_INFO_INTERLEAVED | PCM_INFO_NONINTERLEAVED,
    ))
    .pcm(DEVICE, AudioPcmDirection::Playback);
    let mut stream = running_playback(&plain, PERIOD);
    assert_eq!(
        stream.pause(true).unwrap(),
        AudioPcmPauseOutcome::Unsupported
    );
    plain.suspend().unwrap();
    assert_eq!(stream.resume().unwrap(), AudioPcmResumeOutcome::Unsupported);
    let names = call_names(&plain.calls());
    assert!(
        !names.contains(&"PAUSE") && !names.contains(&"RESUME"),
        "never dispatched"
    );
    assert_clean_process();
}

#[test]
fn delay_keeps_signed_frames_and_classifies_failures_without_zero_values() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut stream = float_stream(&pcm);
    assert!(matches!(
        stream.delay().unwrap(),
        AudioPcmDelayOutcome::Unavailable(AudioPcmDelayUnavailable::InvalidState)
    ));
    stream.prepare().unwrap();
    stream.write_f32(&signal(2 * PERIOD, 0)).unwrap();
    stream.start().unwrap();
    assert!(
        matches!(stream.delay().unwrap(), AudioPcmDelayOutcome::Frames(frames) if frames == 2 * PERIOD as i64)
    );
    pcm.set_driver_delay(NEGATIVE_DRIVER_DELAY);
    assert!(matches!(
        stream.delay().unwrap(),
        AudioPcmDelayOutcome::Frames(frames) if frames == 2 * PERIOD as i64 + NEGATIVE_DRIVER_DELAY
    ));
    for (code, reason) in [
        (EAGAIN, AudioPcmDelayUnavailable::WouldBlock),
        (EINTR, AudioPcmDelayUnavailable::Interrupted),
        (ENOSYS, AudioPcmDelayUnavailable::Unsupported),
        (ENODEV, AudioPcmDelayUnavailable::Disconnected),
    ] {
        pcm.inject(PCM_DELAY, FakeFault::Errno(code), FakeRepeat::Once);
        assert!(
            matches!(stream.delay().unwrap(), AudioPcmDelayOutcome::Unavailable(found) if found == reason)
        );
    }
    pcm.inject(PCM_DELAY, FakeFault::ErrnoAfter(EINVAL), FakeRepeat::Once);
    assert!(
        matches!(
            stream.delay(),
            Err(AudioPcmError::Io { source, .. }) if source.raw_os_error() == Some(EINVAL)
        ),
        "a failed call with a copied-back value is never promoted"
    );
    pcm.suspend().unwrap();
    assert!(matches!(
        stream.delay().unwrap(),
        AudioPcmDelayOutcome::Unavailable(AudioPcmDelayUnavailable::Suspended)
    ));
    stream.resume().unwrap();
    pcm.force_xrun().unwrap();
    assert!(matches!(
        stream.delay().unwrap(),
        AudioPcmDelayOutcome::Unavailable(AudioPcmDelayUnavailable::Xrun)
    ));
    let delays = pcm
        .calls()
        .iter()
        .filter(|call| call.command == PCM_DELAY)
        .count();
    assert_eq!(delays, 10, "one native DELAY per observation");
    assert_clean_process();
}

#[test]
fn monotonic_timestamps_are_selected_before_configuration_and_read_through_status_ext() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let mut plain = float_stream(&pcm);
    let request = AudioPcmTimestampRequest {
        audio_type: AudioPcmAudioTimestampType::Dma,
        include_delay: false,
    };
    let mark = pcm.calls().len();
    assert!(matches!(
        plain.status_ext(request).unwrap(),
        AudioPcmTimestampOutcome::Unavailable(AudioPcmTimestampUnavailable::Disabled)
    ));
    assert_eq!(
        pcm.calls().len(),
        mark,
        "disabled mode makes no native call"
    );
    drop(plain);
    let mut stream = pcm
        .open_device()
        .unwrap()
        .configure_with_timestamps(request_float(), AudioPcmTimestampClock::MonotonicRaw)
        .unwrap();
    assert_eq!(
        stream.config().timestamp_clock,
        Some(AudioPcmTimestampClock::MonotonicRaw)
    );
    let software = stream.software_parameters().unwrap();
    assert_eq!(
        (software.timestamp_mode, software.timestamp_type),
        (
            crate::fake_alsa::abi::PCM_TSTAMP_ENABLE,
            AudioPcmTimestampClock::MonotonicRaw as u32
        )
    );
    stream.prepare().unwrap();
    stream.write_f32(&signal(2 * PERIOD, 0)).unwrap();
    stream.start().unwrap();
    pcm.advance(PERIOD as u64);
    let AudioPcmTimestampOutcome::Observed(snapshot) = stream.status_ext(request).unwrap() else {
        panic!("observed snapshot");
    };
    assert_eq!(snapshot.clock, AudioPcmTimestampClock::MonotonicRaw);
    assert_eq!(snapshot.status.state, AudioPcmState::Running);
    assert!(
        snapshot.status.trigger_timestamp.is_none(),
        "legacy realtime field unused"
    );
    let now = pcm.clock_ns();
    let reference = snapshot.reference_timestamp().unwrap();
    assert_eq!(
        (reference.seconds, u64::from(reference.nanoseconds)),
        (now / NANOSECONDS, now % NANOSECONDS)
    );
    let audio = snapshot.audio_timestamp().unwrap();
    assert_eq!(audio.actual_type, AudioPcmAudioTimestampType::Dma);
    let audio_ns = PERIOD as u64 * NANOSECONDS / u64::from(RATE);
    assert_eq!((audio.seconds, u64::from(audio.nanoseconds)), (0, audio_ns));
    assert_eq!(names_after(&pcm, pcm.calls().len() - 1), ["STATUS_EXT"]);
    pcm.inject(PCM_STATUS_EXT, FakeFault::Errno(EPIPE), FakeRepeat::Once);
    assert!(matches!(
        stream.status_ext(request).unwrap(),
        AudioPcmTimestampOutcome::Unavailable(AudioPcmTimestampUnavailable::Xrun)
    ));
    pcm.inject(PCM_STATUS_EXT, FakeFault::Errno(EINVAL), FakeRepeat::Once);
    assert!(matches!(
        stream.status_ext(request),
        Err(AudioPcmError::Io { .. })
    ));
    stream.drop_stream().unwrap();
    let AudioPcmTimestampOutcome::Observed(stopped) = stream.status_ext(request).unwrap() else {
        panic!("observed snapshot");
    };
    assert_eq!(
        stopped.audio_timestamp(),
        Err(AudioPcmTimestampUnavailable::AudioReportUnavailable),
        "inactive states carry no audio report"
    );
    assert_clean_process();
}

fn request_float() -> hex_toolkit::AudioPcmRequest {
    request(AudioPcmFormat::FloatLe)
}
