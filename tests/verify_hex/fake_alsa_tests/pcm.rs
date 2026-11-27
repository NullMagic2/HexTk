//! Module: hex_toolkit.tests.verify_hex.fake_alsa_tests.pcm
//! Purpose: Prove the fake PCM state machine, pointers, clock and transfers under AudioPcmStream.
//! Created: 2026-11-25
//! Architecture: Every test opens the real AudioPcmDevice on a fake node and asserts exact
//! library results (states, pointers, delays, transfer counts, typed outcomes) together with
//! the fake's own pointers, byte logs and call log; the clock moves only through advance().

use crate::fake_alsa::abi::{
    EBADFD, EBUSY, ENODEV, EPIPE, PCM_INFO_INTERLEAVED, PCM_INFO_MMAP, PCM_INFO_MMAP_VALID,
    PCM_INFO_NO_REWINDS, PCM_INFO_NONINTERLEAVED, PCM_INFO_PAUSE, PCM_INFO_RESUME,
    PCM_STATE_PREPARED, PCM_STATE_RUNNING, PCM_STATE_XRUN,
};
use crate::fake_alsa::harness::assert_clean_process;
use crate::fake_alsa::{FakeCard, FakePcm, call_names};
use crate::hex_fake_support::{
    BOUNDARY, BUFFER, CARD, CHANNELS, PERIOD, RATE, bytes_of, endpoint, frame_bytes, pcm_spec,
    ramp, request, standard_card,
};
use hex_toolkit::{
    AudioPcmAccess, AudioPcmAudioTimestampType, AudioPcmDelayOutcome, AudioPcmDelayUnavailable,
    AudioPcmDirection, AudioPcmDrainOutcome, AudioPcmError, AudioPcmFormat, AudioPcmPauseOutcome,
    AudioPcmPointerMoveKind, AudioPcmPointerQuery, AudioPcmResumeOutcome,
    AudioPcmSoftwareThresholds, AudioPcmState, AudioPcmStream, AudioPcmThreshold,
    AudioPcmTimestampClock, AudioPcmTimestampOutcome, AudioPcmTimestampRequest,
    AudioPcmTimestampUnavailable, AudioPcmTransfer,
};

const NANOS: u64 = 1_000_000_000;
const HALF_BUFFER: usize = BUFFER / 2;
const CAPTURE_FRAMES: usize = 300;
const QUEUED_AFTER_ADVANCE: usize = HALF_BUFFER - PERIOD / 2;
const SKIP_REQUEST: usize = 400;
const WRAP_DISTANCE: u64 = 100;
const WRAP_ADVANCE: u64 = 200;
const THRESHOLD_ADVANCE: u64 = 100;
const SHORT_ADVANCE: u64 = 44;

fn frames(count: usize) -> AudioPcmTransfer {
    AudioPcmTransfer::Frames {
        frames: count,
        requested_frames: count,
    }
}

fn io_errno(error: AudioPcmError) -> Option<i32> {
    match error {
        AudioPcmError::Io { source, .. } => source.raw_os_error(),
        other => panic!("expected an Io error, got {other:?}"),
    }
}

fn configured(pcm: &FakePcm) -> AudioPcmStream {
    pcm.open_device()
        .expect("fake PCM opens")
        .configure(request(AudioPcmFormat::Signed16Le))
        .expect("configure")
}

/// Prepared playback with half a buffer queued, then started.
fn running_playback(card: &FakeCard) -> (FakePcm, AudioPcmStream) {
    let pcm = card.pcm(0, AudioPcmDirection::Playback);
    let mut stream = configured(&pcm);
    stream.prepare().expect("prepare");
    assert_eq!(
        stream.write_i16(&ramp(HALF_BUFFER, 0)).unwrap(),
        frames(HALF_BUFFER)
    );
    stream.start().expect("start");
    (pcm, stream)
}

#[test]
fn open_reports_identity_holds_the_substream_and_releases_it_on_drop() {
    let card = standard_card();
    let pcm = card.pcm(0, AudioPcmDirection::Playback);
    let device = pcm.open_device().expect("fake PCM opens");
    let info = device.info();
    assert_eq!(info.endpoint, endpoint(AudioPcmDirection::Playback));
    assert_eq!(
        (
            info.id.as_str(),
            info.name.as_str(),
            info.subdevice_name.as_str()
        ),
        ("FakeHDA", "Fake HDA Analog", "subdevice #0")
    );
    assert_eq!(
        (
            info.subdevice,
            info.subdevices_total,
            info.subdevices_available
        ),
        (0, 1, 0)
    );
    assert_eq!(
        (
            device.protocol().major,
            device.protocol().minor,
            device.protocol().patch
        ),
        (2, 0, 18)
    );
    assert!(matches!(
        device.node_metadata(),
        Err(AudioPcmError::NotCharacterDevice)
    ));
    let Err(busy) = pcm.open_device() else {
        panic!("the only substream is busy");
    };
    assert_eq!(io_errno(busy), Some(EBUSY));
    let wrong = card.pcm(0, AudioPcmDirection::Capture);
    let capture = wrong
        .open_device()
        .expect("the capture endpoint is separate");
    assert_eq!(
        capture.info().endpoint.direction,
        AudioPcmDirection::Capture
    );
    drop(device);
    let again = pcm.open_device().expect("reopen after close");
    assert_eq!(again.info().subdevices_available, 0);
    assert_eq!(
        call_names(&pcm.calls()),
        ["PVERSION", "INFO", "PVERSION", "INFO"]
    );
    assert_eq!(pcm.dropped_calls(), 0);
    assert_clean_process();
}

#[test]
fn playback_configure_prepare_start_write_advance_track_exact_pointers() {
    let card = standard_card();
    let pcm = card.pcm(0, AudioPcmDirection::Playback);
    let mut stream = configured(&pcm);
    let config = stream.config().clone();
    assert_eq!(
        (
            config.period_frames,
            config.buffer_frames,
            config.periods,
            config.frame_bytes
        ),
        (PERIOD, BUFFER, 4, 4)
    );
    assert_eq!(
        (
            config.pointer_boundary_frames,
            config.start_threshold_frames,
            config.stop_threshold_frames
        ),
        (BOUNDARY, BOUNDARY, BUFFER as u64)
    );
    assert_eq!(
        (
            config.avail_min_frames,
            config.significant_bits,
            config.fifo_frames
        ),
        (PERIOD as u64, 16, 0)
    );
    let rate = config.rate_ratio.expect("single rate reports a ratio");
    assert_eq!((rate.numerator, rate.denominator), (RATE, 1));
    let expected_info = PCM_INFO_MMAP
        | PCM_INFO_MMAP_VALID
        | PCM_INFO_INTERLEAVED
        | PCM_INFO_NONINTERLEAVED
        | PCM_INFO_PAUSE
        | PCM_INFO_RESUME;
    assert_eq!(config.hardware_info_flags, expected_info);
    assert_eq!(
        call_names(&pcm.calls()),
        ["PVERSION", "INFO", "HW_REFINE", "HW_PARAMS", "SW_PARAMS"]
    );
    assert_eq!(pcm.boundary(), BOUNDARY);
    let setup = stream.status().unwrap();
    assert_eq!(
        (
            setup.state,
            setup.available_frames,
            setup.bounded_available_frames()
        ),
        (AudioPcmState::Setup, BUFFER as u64, None)
    );
    assert_eq!(io_errno(stream.start().unwrap_err()), Some(EBADFD));
    stream.prepare().unwrap();
    assert_eq!(
        io_errno(stream.start().unwrap_err()),
        Some(EPIPE),
        "playback start needs data"
    );
    let first = ramp(HALF_BUFFER, 0);
    assert_eq!(stream.write_i16(&first).unwrap(), frames(HALF_BUFFER));
    let prepared = stream.status().unwrap();
    assert_eq!(
        (
            prepared.state,
            prepared.application_pointer_frames,
            prepared.available_frames
        ),
        (
            AudioPcmState::Prepared,
            HALF_BUFFER as u64,
            HALF_BUFFER as u64
        )
    );
    assert_eq!(prepared.trigger_timestamp, None);
    let started_at = pcm.clock_ns();
    stream.start().unwrap();
    assert_eq!(pcm.advance(PERIOD as u64), PERIOD as u64);
    let running = stream.status().unwrap();
    assert_eq!(running.state, AudioPcmState::Running);
    assert_eq!(
        (
            running.hardware_pointer_frames,
            running.application_pointer_frames
        ),
        (PERIOD as u64, HALF_BUFFER as u64)
    );
    assert_eq!(
        (running.available_frames, running.delay_frames),
        ((BUFFER - PERIOD) as u64, PERIOD as i64)
    );
    let trigger = running
        .trigger_timestamp
        .expect("start stamped the trigger");
    assert_eq!(
        trigger.seconds as u64 * NANOS + u64::from(trigger.nanoseconds),
        started_at
    );
    assert_eq!(running.peak_available_frames, (BUFFER - PERIOD) as u64);
    assert_eq!(pcm.written(), bytes_of(&first));
    assert_eq!(pcm.played(), bytes_of(&first[..PERIOD * CHANNELS]));
    let second = ramp(BUFFER, 7);
    let partial = stream.write_i16(&second).unwrap();
    assert_eq!(
        partial,
        AudioPcmTransfer::Frames {
            frames: BUFFER - PERIOD,
            requested_frames: BUFFER
        }
    );
    assert_eq!(
        stream.write_i16(&second).unwrap(),
        AudioPcmTransfer::WouldBlock
    );
    let pointers = stream
        .query_pointers(AudioPcmPointerQuery::RefreshHardware)
        .unwrap();
    assert_eq!(
        (
            pointers.state,
            pointers.hardware_pointer_frames,
            pointers.application_pointer_frames
        ),
        (
            AudioPcmState::Running,
            PERIOD as u64,
            (HALF_BUFFER + BUFFER - PERIOD) as u64
        )
    );
    assert_eq!(
        (pointers.avail_min_frames, pointers.pointer_boundary_frames),
        (PERIOD as u64, BOUNDARY)
    );
    assert!(
        matches!(stream.delay().unwrap(), AudioPcmDelayOutcome::Frames(delay) if delay == BUFFER as i64)
    );
    pcm.set_driver_delay(3);
    assert!(
        matches!(stream.delay().unwrap(), AudioPcmDelayOutcome::Frames(delay) if delay == BUFFER as i64 + 3)
    );
    assert_eq!(
        pcm.written().len(),
        frame_bytes(HALF_BUFFER + BUFFER - PERIOD)
    );
    assert_eq!(pcm.dropped_log_bytes(), (0, 0));
    assert_clean_process();
}

#[test]
fn playback_drain_completes_when_the_clock_plays_the_queue() {
    let card = standard_card();
    let (pcm, mut stream) = running_playback(&card);
    assert_eq!(
        stream.drain_nonblocking().unwrap(),
        AudioPcmDrainOutcome::Pending
    );
    assert_eq!(stream.status().unwrap().state, AudioPcmState::Draining);
    assert_eq!(
        pcm.advance(BUFFER as u64),
        HALF_BUFFER as u64,
        "draining stops at the queue end"
    );
    assert_eq!(stream.status().unwrap().state, AudioPcmState::Setup);
    assert_eq!(
        stream.drain_nonblocking().unwrap(),
        AudioPcmDrainOutcome::Complete
    );
    assert_eq!(pcm.played(), pcm.written());
    stream.prepare().unwrap();
    let Err(AudioPcmError::InvalidState { state, .. }) = stream.drain_nonblocking() else {
        panic!("an idle Prepared stream is not drained");
    };
    assert_eq!(state, AudioPcmState::Prepared);
    assert_eq!(
        call_names(&pcm.calls())
            .iter()
            .filter(|name| **name == "DRAIN")
            .count(),
        1
    );
    assert_clean_process();
}

#[test]
fn capture_reads_the_scripted_source_and_stops_on_drain() {
    let card = standard_card();
    let pcm = card.pcm(0, AudioPcmDirection::Capture);
    let mut stream = configured(&pcm);
    stream.prepare().unwrap();
    let mut buffer = vec![0i16; BUFFER * CHANNELS];
    assert_eq!(
        stream.read_i16(&mut buffer).unwrap(),
        AudioPcmTransfer::WouldBlock,
        "no auto start below the threshold"
    );
    let source = ramp(CAPTURE_FRAMES, 11);
    pcm.push_capture(&bytes_of(&source));
    stream.start().unwrap();
    assert_eq!(pcm.advance(PERIOD as u64), PERIOD as u64);
    let read = stream.read_i16(&mut buffer).unwrap();
    assert_eq!(
        read,
        AudioPcmTransfer::Frames {
            frames: PERIOD,
            requested_frames: BUFFER
        }
    );
    assert_eq!(buffer[..PERIOD * CHANNELS], source[..PERIOD * CHANNELS]);
    pcm.advance(SHORT_ADVANCE);
    pcm.advance(SHORT_ADVANCE);
    let mut tail = vec![0i16; 2 * SHORT_ADVANCE as usize * CHANNELS];
    assert_eq!(
        stream.read_i16(&mut tail).unwrap(),
        frames(2 * SHORT_ADVANCE as usize)
    );
    assert_eq!(
        tail[..SHORT_ADVANCE as usize * CHANNELS],
        source[PERIOD * CHANNELS..]
    );
    assert!(
        tail[SHORT_ADVANCE as usize * CHANNELS..]
            .iter()
            .all(|sample| *sample == 0),
        "an exhausted source captures silence"
    );
    pcm.advance(PERIOD as u64);
    assert_eq!(
        stream.drain_nonblocking().unwrap(),
        AudioPcmDrainOutcome::CaptureStopped {
            unread_frames: PERIOD as u64
        }
    );
    let Err(AudioPcmError::TransferIndeterminate { source }) = stream.read_i16(&mut buffer) else {
        panic!("Linux v6.12 refuses reads in DRAINING (pcm_accessible_state)");
    };
    assert_eq!(source.raw_os_error(), Some(EBADFD));
    stream.drop_stream().unwrap();
    assert_eq!(stream.status().unwrap().state, AudioPcmState::Setup);
    stream.prepare().unwrap();
    stream.start().unwrap();
    assert_eq!(
        pcm.advance(2 * BUFFER as u64),
        BUFFER as u64,
        "capture overruns when the ring fills"
    );
    assert_eq!(stream.status().unwrap().state, AudioPcmState::Xrun);
    assert_eq!(
        stream.read_i16(&mut buffer).unwrap(),
        AudioPcmTransfer::Xrun
    );
    assert_clean_process();
}

#[test]
fn underrun_reports_xrun_everywhere_until_prepare_recovers() {
    let card = standard_card();
    let (pcm, mut stream) = running_playback(&card);
    assert_eq!(
        pcm.advance(BUFFER as u64),
        HALF_BUFFER as u64,
        "the stop threshold halts the pointer"
    );
    let (state, hw, appl, avail) = pcm.pointers();
    assert_eq!(
        (state, hw, appl, avail),
        (
            PCM_STATE_XRUN,
            HALF_BUFFER as u64,
            HALF_BUFFER as u64,
            BUFFER as u64
        )
    );
    assert_eq!(
        stream.write_i16(&ramp(PERIOD, 0)).unwrap(),
        AudioPcmTransfer::Xrun
    );
    assert_eq!(stream.status().unwrap().state, AudioPcmState::Xrun);
    assert!(matches!(
        stream.delay().unwrap(),
        AudioPcmDelayOutcome::Unavailable(AudioPcmDelayUnavailable::Xrun)
    ));
    assert_eq!(
        stream.drain_nonblocking().unwrap(),
        AudioPcmDrainOutcome::Xrun
    );
    assert_eq!(stream.pause(true).unwrap(), AudioPcmPauseOutcome::Xrun);
    stream.prepare().unwrap();
    let (state, hw, appl, avail) = pcm.pointers();
    assert_eq!(
        (state, hw, appl, avail),
        (
            PCM_STATE_PREPARED,
            HALF_BUFFER as u64,
            HALF_BUFFER as u64,
            BUFFER as u64
        )
    );
    assert_eq!(stream.write_i16(&ramp(PERIOD, 0)).unwrap(), frames(PERIOD));
    stream.reset_position().unwrap();
    let reset = stream.status().unwrap();
    assert_eq!(
        (
            reset.hardware_pointer_frames,
            reset.application_pointer_frames
        ),
        (0, 0)
    );
    assert_eq!(
        pcm.force_xrun(),
        Err(EBADFD),
        "only a running stream can xrun"
    );
    assert_clean_process();
}

#[test]
fn suspend_and_resume_honour_the_resume_info_flag() {
    let card = standard_card();
    let (pcm, mut stream) = running_playback(&card);
    pcm.suspend().unwrap();
    assert_eq!(
        stream.write_i16(&ramp(PERIOD, 0)).unwrap(),
        AudioPcmTransfer::Suspended
    );
    let suspended = stream.status().unwrap();
    assert_eq!(
        (suspended.state, suspended.suspended_from),
        (AudioPcmState::Suspended, Some(AudioPcmState::Running))
    );
    assert_eq!(stream.pause(true).unwrap(), AudioPcmPauseOutcome::Suspended);
    assert!(matches!(
        stream.delay().unwrap(),
        AudioPcmDelayOutcome::Unavailable(AudioPcmDelayUnavailable::Suspended)
    ));
    assert_eq!(stream.resume().unwrap(), AudioPcmResumeOutcome::Resumed);
    assert_eq!(stream.status().unwrap().state, AudioPcmState::Running);
    assert_eq!(
        stream.resume().unwrap(),
        AudioPcmResumeOutcome::NotSuspended
    );
    assert_eq!(pcm.suspend(), Ok(()));
    assert_eq!(
        pcm.suspend(),
        Err(EBUSY),
        "a suspended stream cannot suspend again"
    );

    let plain = FakeCard::new(CARD)
        .with_pcm(pcm_spec(AudioPcmDirection::Playback).info(PCM_INFO_INTERLEAVED))
        .build();
    let (plain_pcm, mut plain_stream) = running_playback(&plain);
    plain_pcm.suspend().unwrap();
    assert_eq!(
        plain_stream.resume().unwrap(),
        AudioPcmResumeOutcome::Unsupported
    );
    assert!(
        !call_names(&plain_pcm.calls()).contains(&"RESUME"),
        "no RESUME without the info flag"
    );
    plain_stream.prepare().unwrap();
    assert_eq!(plain_pcm.pointers().0, PCM_STATE_PREPARED);
    assert_clean_process();
}

#[test]
fn pause_freezes_the_pointer_and_needs_the_pause_info_flag() {
    let card = standard_card();
    let (pcm, mut stream) = running_playback(&card);
    pcm.advance(PERIOD as u64);
    assert_eq!(
        stream.pause(true).unwrap(),
        AudioPcmPauseOutcome::Acknowledged
    );
    assert_eq!(
        stream.pause(true).unwrap(),
        AudioPcmPauseOutcome::AlreadyInRequestedState
    );
    assert_eq!(
        pcm.advance(PERIOD as u64),
        0,
        "a paused stream does not move"
    );
    let paused = stream.status().unwrap();
    assert_eq!(
        (
            paused.state,
            paused.hardware_pointer_frames,
            paused.delay_frames
        ),
        (AudioPcmState::Paused, PERIOD as u64, 0)
    );
    assert_eq!(
        stream.write_i16(&ramp(PERIOD, 0)).unwrap(),
        frames(PERIOD),
        "writes are accepted while paused"
    );
    assert_eq!(
        stream.pause(false).unwrap(),
        AudioPcmPauseOutcome::Acknowledged
    );
    assert_eq!(pcm.pointers().0, PCM_STATE_RUNNING);
    let plain = FakeCard::new(CARD)
        .with_pcm(pcm_spec(AudioPcmDirection::Playback).info(PCM_INFO_INTERLEAVED))
        .build();
    let (plain_pcm, mut plain_stream) = running_playback(&plain);
    assert_eq!(
        plain_stream.pause(true).unwrap(),
        AudioPcmPauseOutcome::Unsupported
    );
    assert!(!call_names(&plain_pcm.calls()).contains(&"PAUSE"));
    assert_clean_process();
}

#[test]
fn disconnect_mid_stream_turns_every_call_into_enodev() {
    let card = standard_card();
    let (pcm, mut stream) = running_playback(&card);
    card.disconnect();
    assert_eq!(
        stream.write_i16(&ramp(PERIOD, 0)).unwrap(),
        AudioPcmTransfer::Disconnected
    );
    assert_eq!(io_errno(stream.status().unwrap_err()), Some(ENODEV));
    assert!(matches!(
        stream.delay().unwrap(),
        AudioPcmDelayOutcome::Unavailable(AudioPcmDelayUnavailable::Disconnected)
    ));
    assert_eq!(io_errno(stream.prepare().unwrap_err()), Some(ENODEV));
    assert_eq!(
        io_errno(pcm.open_device().err().expect("no reopen after removal")),
        Some(ENODEV)
    );
    drop(stream);
    assert!(!pcm.is_open());
    assert_clean_process();
}

#[test]
fn rewind_and_skip_are_bounded_by_queued_and_available_frames() {
    let card = standard_card();
    let (pcm, mut stream) = running_playback(&card);
    pcm.advance((PERIOD / 2) as u64);
    let rewound = stream
        .move_application_pointer(AudioPcmPointerMoveKind::RewindPlayback, HALF_BUFFER)
        .unwrap();
    assert_eq!(rewound, QUEUED_AFTER_ADVANCE);
    let (_, hw, appl, _) = pcm.pointers();
    assert_eq!((hw, appl), ((PERIOD / 2) as u64, (PERIOD / 2) as u64));
    let replacement = ramp(PERIOD, 99);
    assert_eq!(stream.write_i16(&replacement).unwrap(), frames(PERIOD));
    pcm.advance(PERIOD as u64);
    let played = pcm.played();
    assert_eq!(
        played[frame_bytes(PERIOD / 2)..],
        bytes_of(&replacement),
        "rewound frames were replaced"
    );
    assert!(matches!(
        stream.move_application_pointer(AudioPcmPointerMoveKind::SkipCapture, 1),
        Err(AudioPcmError::WrongDirection)
    ));

    let capture = card.pcm(0, AudioPcmDirection::Capture);
    let mut capture_stream = configured(&capture);
    capture_stream.prepare().unwrap();
    capture_stream.start().unwrap();
    capture.advance(CAPTURE_FRAMES as u64);
    let skipped = capture_stream
        .move_application_pointer(AudioPcmPointerMoveKind::SkipCapture, SKIP_REQUEST)
        .unwrap();
    assert_eq!(skipped, CAPTURE_FRAMES);
    assert_eq!(capture.pointers().3, 0);

    let strict = FakeCard::new(CARD)
        .with_pcm(
            pcm_spec(AudioPcmDirection::Playback).info(PCM_INFO_INTERLEAVED | PCM_INFO_NO_REWINDS),
        )
        .build();
    let (_, mut strict_stream) = running_playback(&strict);
    assert_eq!(
        strict_stream
            .move_application_pointer(AudioPcmPointerMoveKind::RewindPlayback, PERIOD)
            .unwrap(),
        0
    );
    assert_clean_process();
}

#[test]
fn thresholds_auto_start_and_timestamps_follow_the_manual_clock() {
    let card = standard_card();
    let pcm = card.pcm(0, AudioPcmDirection::Playback);
    let device = pcm.open_device().unwrap();
    let mut stream = device
        .configure_with_timestamps(
            request(AudioPcmFormat::Signed16Le),
            AudioPcmTimestampClock::Monotonic,
        )
        .unwrap();
    let dma = AudioPcmTimestampRequest {
        audio_type: AudioPcmAudioTimestampType::Dma,
        include_delay: false,
    };
    let AudioPcmTimestampOutcome::Observed(idle) = stream.status_ext(dma).unwrap() else {
        panic!("STATUS_EXT answers in SETUP");
    };
    assert_eq!(
        idle.audio_timestamp(),
        Err(AudioPcmTimestampUnavailable::AudioReportUnavailable)
    );
    let thresholds = AudioPcmSoftwareThresholds {
        avail_min_frames: PERIOD / 2,
        start_threshold: AudioPcmThreshold::Frames(PERIOD),
        stop_threshold: AudioPcmThreshold::PointerBoundary,
    };
    stream.set_software_thresholds(thresholds).unwrap();
    let software = stream.software_parameters().expect("acknowledged");
    assert_eq!(
        (
            software.avail_min_frames,
            software.start_threshold_frames,
            software.stop_threshold_frames
        ),
        ((PERIOD / 2) as u64, PERIOD as u64, BOUNDARY)
    );
    stream.prepare().unwrap();
    assert_eq!(stream.write_i16(&ramp(PERIOD, 0)).unwrap(), frames(PERIOD));
    assert_eq!(
        pcm.pointers().0,
        PCM_STATE_RUNNING,
        "reaching the start threshold starts playback"
    );
    let before = pcm.clock_ns();
    pcm.advance(THRESHOLD_ADVANCE);
    let AudioPcmTimestampOutcome::Observed(snapshot) = stream.status_ext(dma).unwrap() else {
        panic!("STATUS_EXT answers while running");
    };
    assert_eq!(snapshot.status.state, AudioPcmState::Running);
    assert_eq!(
        snapshot.status.trigger_timestamp, None,
        "timestamp mode leaves the realtime trigger out"
    );
    let audio = snapshot.audio_timestamp().expect("DMA audio time");
    assert_eq!(audio.actual_type, AudioPcmAudioTimestampType::Dma);
    assert_eq!(
        audio.seconds * NANOS + u64::from(audio.nanoseconds),
        THRESHOLD_ADVANCE * NANOS / u64::from(RATE)
    );
    let reference = snapshot.reference_timestamp().expect("reference time");
    assert_eq!(
        reference.seconds * NANOS + u64::from(reference.nanoseconds),
        before + THRESHOLD_ADVANCE * NANOS / u64::from(RATE)
    );
    assert_eq!(snapshot.audio_accuracy_nanoseconds(), None);
    assert_eq!(
        pcm.advance(2 * BUFFER as u64),
        2 * BUFFER as u64,
        "a boundary stop threshold never stops"
    );
    assert_eq!(pcm.pointers().0, PCM_STATE_RUNNING);
    assert_clean_process();
}

#[test]
fn noninterleaved_access_logs_frames_and_reports_planar_channel_layout() {
    let card = standard_card();
    let pcm = card.pcm(0, AudioPcmDirection::Playback);
    let mut stream = pcm
        .open_device()
        .unwrap()
        .configure_with_access(
            request(AudioPcmFormat::Signed16Le),
            AudioPcmAccess::RwNonInterleaved,
        )
        .unwrap();
    stream.prepare().unwrap();
    let (left, right): (Vec<i16>, Vec<i16>) = (
        (0..PERIOD as i16).collect(),
        (0..PERIOD as i16).map(|value| -value).collect(),
    );
    assert_eq!(
        stream.write_i16_planar(&[&left, &right]).unwrap(),
        frames(PERIOD)
    );
    let interleaved: Vec<i16> = left
        .iter()
        .zip(&right)
        .flat_map(|(l, r)| [*l, *r])
        .collect();
    assert_eq!(pcm.written(), bytes_of(&interleaved));
    let layout = stream.channel_layout(1).unwrap();
    assert_eq!(
        (
            layout.offset_bytes,
            layout.first_sample_bits,
            layout.step_bits
        ),
        (0, (BUFFER * 16) as u32, 16)
    );
    assert!(matches!(
        stream.write_i16(&interleaved),
        Err(AudioPcmError::WrongAccess)
    ));

    let capture = card.pcm(0, AudioPcmDirection::Capture);
    let mut capture_stream = capture
        .open_device()
        .unwrap()
        .configure_with_access(
            request(AudioPcmFormat::Signed16Le),
            AudioPcmAccess::RwNonInterleaved,
        )
        .unwrap();
    capture.push_capture(&bytes_of(&interleaved));
    capture_stream.prepare().unwrap();
    capture_stream.start().unwrap();
    capture.advance(PERIOD as u64);
    let (mut got_left, mut got_right) = (vec![0i16; PERIOD], vec![0i16; PERIOD]);
    assert_eq!(
        capture_stream
            .read_i16_planar(&mut [&mut got_left, &mut got_right])
            .unwrap(),
        frames(PERIOD)
    );
    assert_eq!((got_left, got_right), (left, right));

    let flat = FakeCard::new(CARD)
        .with_pcm(pcm_spec(AudioPcmDirection::Playback).info(PCM_INFO_INTERLEAVED))
        .build();
    let mut flat_stream = configured(&flat.pcm(0, AudioPcmDirection::Playback));
    let unmappable = flat_stream.channel_layout(0).unwrap();
    assert_eq!(
        (
            unmappable.offset_bytes,
            unmappable.first_sample_bits,
            unmappable.step_bits
        ),
        (-1, 0, 0)
    );
    assert_clean_process();
}

#[test]
fn pointers_wrap_at_the_boundary_with_consistent_avail() {
    let card = standard_card();
    let (pcm, mut stream) = running_playback(&card);
    pcm.jump_pointers(BOUNDARY - WRAP_DISTANCE);
    let near = stream.status().unwrap();
    assert_eq!(near.hardware_pointer_frames, BOUNDARY - WRAP_DISTANCE);
    assert_eq!(
        near.application_pointer_frames,
        HALF_BUFFER as u64 - WRAP_DISTANCE
    );
    assert_eq!(near.available_frames, HALF_BUFFER as u64);
    pcm.advance(WRAP_ADVANCE);
    let wrapped = stream.status().unwrap();
    assert_eq!(
        wrapped.hardware_pointer_frames,
        WRAP_ADVANCE - WRAP_DISTANCE
    );
    assert_eq!(wrapped.available_frames, HALF_BUFFER as u64 + WRAP_ADVANCE);
    assert_eq!(
        wrapped.delay_frames,
        (HALF_BUFFER as u64 - WRAP_ADVANCE) as i64
    );
    let pointers = stream.query_pointers(AudioPcmPointerQuery::Cached).unwrap();
    assert_eq!(
        pointers.hardware_pointer_frames,
        WRAP_ADVANCE - WRAP_DISTANCE
    );
    assert_eq!(stream.write_i16(&ramp(PERIOD, 0)).unwrap(), frames(PERIOD));
    assert_clean_process();
}
