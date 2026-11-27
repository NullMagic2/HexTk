//! Module: hex_toolkit.tests.verify_hex.h02.session
//! Purpose: Prove audio-session proposals and the lazy, once-only opening paths that can run
//! without a PCM device: exact refinement queries, validation refusals and typed setup failures.
//! Created: 2026-11-18
//! Architecture: Opening factories never open a node: they wait on a gate and then return the
//! real PCM open refusal of an out-of-range endpoint or an injected control-factory refusal, so
//! every configured-session contract beyond setup failure stays unexercised here.

use crate::hex_h01_support::{
    BUFFER_FRAMES, Gate, GateGuard, PERIOD_FRAMES, SAMPLE_RATE, STEREO, endpoint, request,
    unreachable_endpoint,
};
use crate::hex_h02_support::{eventually, refused_control, wait};
use hex_toolkit::{
    AUDIO_PCM_INTERVAL_INTEGER, AUDIO_PCM_SUBFORMAT_STANDARD, AudioDeviceError, AudioPcmAccess,
    AudioPcmDevice, AudioPcmDirection, AudioPcmError, AudioPcmFormat, AudioPcmIntervalParameter,
    AudioPcmMaskParameter, AudioPcmNativeInterval, AudioPcmNativeMask, AudioPcmTimestampClock,
    AudioPcmWorkerDeviceFactoryError, AudioPcmWorkerError, AudioSessionError, AudioSessionProposal,
    MAX_AUDIO_PCM_CARD_INDEX,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const FLOAT_BYTES: u32 = 4;
const BITS_PER_BYTE: u32 = 8;

fn exact(value: usize) -> AudioPcmNativeInterval {
    AudioPcmNativeInterval::exact_integer(value as u32)
}

fn proposal(format: AudioPcmFormat, access: AudioPcmAccess) -> AudioSessionProposal {
    AudioSessionProposal::new_with_access(
        endpoint(AudioPcmDirection::Playback),
        request(format, &STEREO),
        access,
    )
    .unwrap()
}

#[test]
fn proposals_constrain_all_nine_numeric_axes_and_the_exact_access_and_format() {
    let proposal = proposal(AudioPcmFormat::FloatLe, AudioPcmAccess::RwInterleaved);
    assert_eq!(proposal.access(), AudioPcmAccess::RwInterleaved);
    assert_eq!(proposal.endpoint(), endpoint(AudioPcmDirection::Playback));
    assert_eq!(
        proposal.configuration(),
        &request(AudioPcmFormat::FloatLe, &STEREO)
    );
    assert_eq!(proposal.timestamp_clock(), None);
    let query = proposal.refinement_request();
    assert_eq!(query.endpoint, proposal.endpoint());
    let parameters = query.parameters;
    let single = |identity| AudioPcmNativeMask::single(identity).unwrap();
    assert_eq!(
        parameters.mask(AudioPcmMaskParameter::Access),
        single(AudioPcmAccess::RwInterleaved.native_identity())
    );
    assert_eq!(
        parameters.mask(AudioPcmMaskParameter::Format),
        single(AudioPcmFormat::FloatLe.native_identity())
    );
    assert_eq!(
        parameters.mask(AudioPcmMaskParameter::Subformat),
        single(AUDIO_PCM_SUBFORMAT_STANDARD)
    );
    let frame_bytes = FLOAT_BYTES as usize * STEREO.len();
    let expected = [
        (
            AudioPcmIntervalParameter::SampleBits,
            exact((FLOAT_BYTES * BITS_PER_BYTE) as usize),
        ),
        (
            AudioPcmIntervalParameter::FrameBits,
            exact(frame_bytes * BITS_PER_BYTE as usize),
        ),
        (AudioPcmIntervalParameter::Channels, exact(STEREO.len())),
        (AudioPcmIntervalParameter::Rate, exact(SAMPLE_RATE as usize)),
        (AudioPcmIntervalParameter::PeriodSize, exact(PERIOD_FRAMES)),
        (
            AudioPcmIntervalParameter::PeriodBytes,
            exact(PERIOD_FRAMES * frame_bytes),
        ),
        (
            AudioPcmIntervalParameter::Periods,
            exact(BUFFER_FRAMES / PERIOD_FRAMES),
        ),
        (AudioPcmIntervalParameter::BufferSize, exact(BUFFER_FRAMES)),
        (
            AudioPcmIntervalParameter::BufferBytes,
            exact(BUFFER_FRAMES * frame_bytes),
        ),
    ];
    for (parameter, interval) in expected {
        assert_eq!(parameters.interval(parameter), interval, "{parameter:?}");
        assert_eq!(interval.flags(), AUDIO_PCM_INTERVAL_INTEGER);
    }
    // Time axes stay unconstrained; they depend on the exact axes above.
    assert_eq!(
        parameters.interval(AudioPcmIntervalParameter::PeriodTime),
        AudioPcmNativeInterval::any()
    );
    // Non-interleaved access and an opted-in clock are retained exactly.
    let planar = proposal_with(AudioPcmAccess::RwNonInterleaved)
        .with_timestamps(AudioPcmTimestampClock::MonotonicRaw);
    assert_eq!(planar.access(), AudioPcmAccess::RwNonInterleaved);
    assert_eq!(
        planar.timestamp_clock(),
        Some(AudioPcmTimestampClock::MonotonicRaw)
    );
    assert_eq!(
        planar
            .refinement_request()
            .parameters
            .mask(AudioPcmMaskParameter::Access),
        single(AudioPcmAccess::RwNonInterleaved.native_identity())
    );
}

fn proposal_with(access: AudioPcmAccess) -> AudioSessionProposal {
    proposal(AudioPcmFormat::Signed16Le, access)
}

#[test]
fn proposals_refuse_invalid_requests_before_any_open() {
    let base = request(AudioPcmFormat::FloatLe, &STEREO);
    let mut zero_rate = base.clone();
    zero_rate.rate = 0;
    let mut no_channels = base.clone();
    no_channels.positions.clear();
    let mut ragged = base.clone();
    ragged.buffer_frames = PERIOD_FRAMES * 2 + 1;
    let mut duplicate = base.clone();
    duplicate.positions = vec![STEREO[0], STEREO[0]];
    for invalid in [zero_rate, no_channels, ragged, duplicate] {
        let error = AudioSessionProposal::new(endpoint(AudioPcmDirection::Playback), invalid)
            .err()
            .unwrap();
        assert!(matches!(error, AudioSessionError::Pcm(_)), "{error:?}");
        assert!(error.to_string().contains("PCM validation"));
    }
    // An out-of-range endpoint is refused by the proposal itself, before any worker exists.
    let error = AudioSessionProposal::new(unreachable_endpoint(AudioPcmDirection::Playback), base)
        .err()
        .unwrap();
    assert!(matches!(
        error,
        AudioSessionError::Pcm(AudioPcmError::InvalidEndpoint)
    ));
    assert!(
        MAX_AUDIO_PCM_CARD_INDEX < unreachable_endpoint(AudioPcmDirection::Playback).card_index
    );
}

#[test]
fn opening_is_lazy_once_only_and_returns_the_typed_factory_refusal() {
    let ran = Arc::new(AtomicBool::new(false));
    let flag = ran.clone();
    let unpolled =
        proposal(AudioPcmFormat::FloatLe, AudioPcmAccess::RwInterleaved).open(move || {
            flag.store(true, Ordering::SeqCst);
            AudioPcmDevice::open(unreachable_endpoint(AudioPcmDirection::Playback))
        });
    drop(unpolled);
    assert!(
        !ran.load(Ordering::SeqCst),
        "an unpolled open ran its factory"
    );
    let gate = Arc::new(Gate::default());
    let (factory_gate, flag) = (gate.clone(), ran.clone());
    let guard = GateGuard(gate);
    let mut opening =
        proposal(AudioPcmFormat::FloatLe, AudioPcmAccess::RwInterleaved).open(move || {
            flag.store(true, Ordering::SeqCst);
            factory_gate.pass();
            AudioPcmDevice::open(unreachable_endpoint(AudioPcmDirection::Playback))
        });
    let (_, waker) = crate::hex_h02_support::counting_waker();
    assert!(crate::hex_h02_support::poll_once(&mut opening, &waker).is_pending());
    eventually("the opening factory", || ran.load(Ordering::SeqCst));
    guard.release();
    match wait(&mut opening) {
        Err(AudioSessionError::PcmWorker(AudioPcmWorkerError::InitializationFailed {
            source,
            ..
        })) => assert!(matches!(*source, AudioPcmError::InvalidEndpoint)),
        Err(other) => panic!("expected the factory refusal, got {other:?}"),
        Ok(_) => panic!("an unreachable endpoint opened"),
    }
    assert!(matches!(
        wait(&mut opening),
        Err(AudioSessionError::AlreadyTaken)
    ));
}

#[test]
fn paired_opening_is_lazy_and_keeps_the_control_factory_refusal() {
    let ran = Arc::new(AtomicBool::new(false));
    let flag = ran.clone();
    let unpolled = proposal(AudioPcmFormat::FloatLe, AudioPcmAccess::RwInterleaved)
        .open_with_controls(move || {
            flag.store(true, Ordering::SeqCst);
            Err(AudioPcmWorkerDeviceFactoryError::Control(
                AudioDeviceError::InvalidCardIndex,
            ))
        });
    drop(unpolled);
    assert!(!ran.load(Ordering::SeqCst));
    let gate = Arc::new(Gate::default());
    let (factory_gate, flag) = (gate.clone(), ran.clone());
    let guard = GateGuard(gate);
    let mut opening = proposal(AudioPcmFormat::FloatLe, AudioPcmAccess::RwInterleaved)
        .with_timestamps(AudioPcmTimestampClock::Monotonic)
        .open_with_controls(move || {
            flag.store(true, Ordering::SeqCst);
            factory_gate.pass();
            Err(AudioPcmWorkerDeviceFactoryError::Control(
                refused_control().err().unwrap(),
            ))
        });
    let (_, waker) = crate::hex_h02_support::counting_waker();
    assert!(crate::hex_h02_support::poll_once(&mut opening, &waker).is_pending());
    eventually("the paired factory", || ran.load(Ordering::SeqCst));
    guard.release();
    match wait(&mut opening) {
        Err(AudioSessionError::PcmWorker(AudioPcmWorkerError::ControlInitializationFailed {
            source,
            ..
        })) => assert!(matches!(*source, AudioDeviceError::InvalidCardIndex)),
        Err(other) => panic!("expected the control factory refusal, got {other:?}"),
        Ok(_) => panic!("a refused paired factory produced a session"),
    }
    assert!(matches!(
        wait(&mut opening),
        Err(AudioSessionError::AlreadyTaken)
    ));
}
