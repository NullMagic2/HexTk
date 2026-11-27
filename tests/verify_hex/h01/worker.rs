//! Module: hex_toolkit.tests.verify_hex.h01.worker
//! Purpose: Prove PCM worker initialization, bounded admission, once-only completion,
//! cancellation, shutdown, joining and streaming admission without any sound device.
//! Created: 2026-11-18
//! Architecture: Each worker's caller factory waits on a test gate, so requests queue while the
//! worker is Starting; opening the gate makes the factory fail through the real open refusal.
//! Queued requests therefore end with their original owned storage and a typed terminal cause.

use crate::hex_h01_support::{
    BUFFER_FRAMES, FactoryEnd, Gate, STEREO, counting_waker, endpoint, float_worker, gated_worker,
    poll_once, request, unreachable_endpoint, wait,
};
use hex_toolkit::{
    AudioDeviceError, AudioPcmAccess, AudioPcmAudioTimestampType, AudioPcmDevice,
    AudioPcmDirection, AudioPcmError, AudioPcmFormat, AudioPcmMaskParameter, AudioPcmNativeMask,
    AudioPcmPointerMoveKind, AudioPcmPointerQuery, AudioPcmRefineRequest, AudioPcmRejection,
    AudioPcmSoftwareThresholds, AudioPcmStreamingCancellation, AudioPcmStreamingTermination,
    AudioPcmThreshold, AudioPcmTimestampClock, AudioPcmTimestampRequest, AudioPcmWorker,
    AudioPcmWorkerCompletionError, AudioPcmWorkerCreateError, AudioPcmWorkerDeviceFactoryError,
    AudioPcmWorkerError, AudioPcmWorkerRequest, AudioPcmWorkerState, AudioPcmWorkerStatus,
    MAX_AUDIO_CONTROL_EVENTS, MAX_AUDIO_PCM_CARD_INDEX, MAX_AUDIO_PCM_REQUESTS, MAX_PCM_FRAMES,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::Poll;

const SAMPLES: [f32; 4] = [0.25, -0.25, 0.5, -0.5];
const PERIOD: usize = 64;
const PACKED: [[u8; 3]; 2] = [[1, 2, 3], [0xfd, 0xfe, 0xff]];
const PADDED: [i32; 2] = [0x7f00_0001, -0x0100_0000];

fn status(state: AudioPcmWorkerState, queued: usize, running: usize) -> AudioPcmWorkerStatus {
    AudioPcmWorkerStatus {
        state,
        queued,
        running,
        outstanding: queued + running,
    }
}

fn rejection(result: Result<(), AudioPcmRejection>) -> String {
    format!("{:?}", result.expect_err("expected an admission rejection"))
}

fn valid_thresholds() -> AudioPcmSoftwareThresholds {
    AudioPcmSoftwareThresholds {
        avail_min_frames: PERIOD,
        start_threshold: AudioPcmThreshold::PointerBoundary,
        stop_threshold: AudioPcmThreshold::Frames(BUFFER_FRAMES),
    }
}

#[test]
fn worker_construction_validates_endpoint_and_configuration_without_running_the_factory() {
    let ran = Arc::new(AtomicBool::new(false));
    let factory = |flag: Arc<AtomicBool>| {
        move || {
            flag.store(true, Ordering::SeqCst);
            AudioPcmDevice::open(unreachable_endpoint(AudioPcmDirection::Playback))
        }
    };
    let mut bad_endpoint = endpoint(AudioPcmDirection::Playback);
    bad_endpoint.card_index = MAX_AUDIO_PCM_CARD_INDEX + 1;
    let configuration = request(AudioPcmFormat::FloatLe, &STEREO);
    let error = AudioPcmWorker::new(bad_endpoint, configuration.clone(), factory(ran.clone()))
        .err()
        .unwrap();
    match &error {
        AudioPcmWorkerCreateError::InvalidEndpoint {
            endpoint,
            configuration: returned,
        } => {
            assert_eq!(*endpoint, bad_endpoint);
            assert_eq!(*returned, configuration);
        }
        other => panic!("expected InvalidEndpoint, got {other:?}"),
    }
    assert!(error.to_string().contains("endpoint"));
    let mut zero_rate = configuration.clone();
    zero_rate.rate = 0;
    let error = AudioPcmWorker::new(
        endpoint(AudioPcmDirection::Playback),
        zero_rate.clone(),
        factory(ran.clone()),
    )
    .err()
    .unwrap();
    match &error {
        AudioPcmWorkerCreateError::InvalidConfiguration {
            configuration,
            source,
        } => {
            assert_eq!(*configuration, zero_rate);
            assert!(matches!(source, AudioPcmError::InvalidConfiguration));
        }
        other => panic!("expected InvalidConfiguration, got {other:?}"),
    }
    assert!(std::error::Error::source(&error).is_some());
    assert!(
        !ran.load(Ordering::SeqCst),
        "no factory runs for refused input"
    );
}

#[test]
fn worker_factory_refusal_fails_queued_requests_and_returns_their_original_buffers() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let worker = &gated.worker;
    assert_eq!(worker.status(), status(AudioPcmWorkerState::Starting, 0, 0));
    let mut write = worker
        .submit(AudioPcmWorkerRequest::WriteFloat(SAMPLES.to_vec()))
        .unwrap();
    let mut info = worker.submit(AudioPcmWorkerRequest::Info).unwrap();
    assert_eq!(worker.status(), status(AudioPcmWorkerState::Starting, 2, 0));
    let (wake, waker) = counting_waker();
    assert!(poll_once(&mut write, &waker).is_pending());
    gated.release();
    let mut completion = worker.completion();
    assert_eq!(
        wait(&mut completion),
        Ok(()),
        "failed initialization ends the thread"
    );
    assert_eq!(wake.count(), 1, "the registered waker is woken once");
    match wait(&mut write) {
        Err(AudioPcmWorkerError::InitializationFailed { request, source }) => {
            assert!(matches!(request, AudioPcmWorkerRequest::WriteFloat(ref v) if v == &SAMPLES));
            assert!(matches!(*source, AudioPcmError::InvalidEndpoint));
        }
        other => panic!("expected InitializationFailed, got {other:?}"),
    }
    let info_error = wait(&mut info).unwrap_err();
    assert!(info_error.to_string().contains("initialization failed"));
    assert!(std::error::Error::source(&info_error).is_some());
    assert!(matches!(
        info_error.into_request(),
        Some(AudioPcmWorkerRequest::Info)
    ));
    assert!(matches!(
        wait(&mut write),
        Err(AudioPcmWorkerError::AlreadyTaken)
    ));
    assert_eq!(worker.status(), status(AudioPcmWorkerState::Closed, 0, 0));
    assert!(gated.factory_ran.load(Ordering::SeqCst));

    let refused = worker
        .submit(AudioPcmWorkerRequest::WriteFloat(SAMPLES.to_vec()))
        .err()
        .unwrap();
    assert!(matches!(
        refused.reason(),
        AudioPcmRejection::InitializationFailed(_)
    ));
    let (request, _) = refused.into_parts();
    assert!(matches!(request, AudioPcmWorkerRequest::WriteFloat(ref v) if v == &SAMPLES));
    let mut closed = worker.admission_closed();
    assert!(matches!(
        wait(&mut closed),
        Ok(AudioPcmRejection::InitializationFailed(_))
    ));
    gated.finish();
}

#[test]
fn worker_admission_bounds_queued_plus_running_requests_at_eight() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let worker = &gated.worker;
    let mut futures: Vec<_> = (0..MAX_AUDIO_PCM_REQUESTS)
        .map(|_| worker.submit(AudioPcmWorkerRequest::Status).unwrap())
        .collect();
    assert_eq!(
        worker.status(),
        status(AudioPcmWorkerState::Starting, MAX_AUDIO_PCM_REQUESTS, 0)
    );
    let overflow = AudioPcmWorkerRequest::WriteFloat(SAMPLES.to_vec());
    assert!(
        worker.validate_request(&overflow).is_ok(),
        "validation reserves no slot"
    );
    let refused = worker.submit(overflow).err().unwrap();
    assert!(matches!(refused.reason(), AudioPcmRejection::Backpressure));
    assert!(matches!(refused.request(), AudioPcmWorkerRequest::WriteFloat(v) if v == &SAMPLES));

    assert!(futures[3].cancel());
    assert!(!futures[3].cancel());
    assert!(matches!(
        wait(&mut futures[3]),
        Err(AudioPcmWorkerError::Cancelled {
            request: AudioPcmWorkerRequest::Status
        })
    ));
    assert_eq!(worker.status().outstanding, MAX_AUDIO_PCM_REQUESTS - 1);
    let mut replacement = worker.submit(AudioPcmWorkerRequest::Prepare).unwrap();
    assert!(worker.submit(AudioPcmWorkerRequest::Start).is_err());
    drop(futures.pop());
    assert_eq!(
        worker.status().outstanding,
        MAX_AUDIO_PCM_REQUESTS - 1,
        "drop cancels queued"
    );
    worker.request_shutdown();
    assert!(matches!(
        wait(&mut replacement),
        Err(AudioPcmWorkerError::Cancelled {
            request: AudioPcmWorkerRequest::Prepare
        })
    ));
    gated.finish();
}

#[test]
fn worker_queued_cancellation_returns_the_unchanged_request_exactly_once() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let worker = &gated.worker;
    let mut future = worker
        .submit(AudioPcmWorkerRequest::WriteFloat(SAMPLES.to_vec()))
        .unwrap();
    let (wake, waker) = counting_waker();
    assert!(poll_once(&mut future, &waker).is_pending());
    assert!(future.cancel());
    assert_eq!(wake.count(), 1);
    assert!(!future.cancel(), "a second cancellation changes nothing");
    let error = wait(&mut future).unwrap_err();
    assert!(!error.control_write_effects_indeterminate());
    assert!(error.to_string().contains("cancelled before dispatch"));
    match error {
        AudioPcmWorkerError::Cancelled {
            request: AudioPcmWorkerRequest::WriteFloat(samples),
        } => assert_eq!(samples, SAMPLES),
        other => panic!("expected the cancelled buffer, got {other:?}"),
    }
    let repeated = wait(&mut future).unwrap_err();
    assert!(matches!(repeated, AudioPcmWorkerError::AlreadyTaken));
    assert!(repeated.into_request().is_none());
    assert_eq!(worker.status().outstanding, 0);

    let dropped = worker.submit(AudioPcmWorkerRequest::Drain).unwrap();
    assert_eq!(worker.status().queued, 1);
    drop(dropped);
    assert_eq!(worker.status(), status(AudioPcmWorkerState::Starting, 0, 0));
    gated.finish();
}

#[test]
fn worker_shutdown_cancels_queued_requests_and_keeps_the_first_closure_reason() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let worker = &gated.worker;
    let mut pause = worker.submit(AudioPcmWorkerRequest::Pause(true)).unwrap();
    let mut reset = worker.submit(AudioPcmWorkerRequest::ResetPosition).unwrap();
    let mut write = worker
        .submit(AudioPcmWorkerRequest::WriteFloat(SAMPLES.to_vec()))
        .unwrap();
    let mut closed = worker.admission_closed();
    let (wake, waker) = counting_waker();
    assert!(poll_once(&mut closed, &waker).is_pending());
    worker.request_shutdown();
    worker.request_shutdown();
    assert_eq!(wake.count(), 1);
    assert!(matches!(
        wait(&mut pause),
        Err(AudioPcmWorkerError::Cancelled {
            request: AudioPcmWorkerRequest::Pause(true)
        })
    ));
    assert!(matches!(
        wait(&mut reset),
        Err(AudioPcmWorkerError::Cancelled {
            request: AudioPcmWorkerRequest::ResetPosition
        })
    ));
    assert!(matches!(
        wait(&mut write),
        Err(AudioPcmWorkerError::Cancelled { request: AudioPcmWorkerRequest::WriteFloat(ref v) }) if v == &SAMPLES
    ));
    assert!(matches!(wait(&mut closed), Ok(AudioPcmRejection::Closed)));
    assert_eq!(worker.status(), status(AudioPcmWorkerState::Closed, 0, 0));
    let refused = worker.submit(AudioPcmWorkerRequest::Status).err().unwrap();
    assert!(matches!(refused.reason(), AudioPcmRejection::Closed));

    gated.release();
    let mut completion = worker.completion();
    assert_eq!(wait(&mut completion), Ok(()));
    let mut later = worker.admission_closed();
    assert!(
        matches!(wait(&mut later), Ok(AudioPcmRejection::Closed)),
        "factory refusal is later"
    );
    gated.finish();
}

#[test]
fn worker_last_owner_drop_detaches_and_fails_queued_requests_as_worker_dropped() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let weak = gated.worker.downgrade();
    let clone = gated.worker.clone();
    let mut queued = clone
        .submit(AudioPcmWorkerRequest::WriteFloat(SAMPLES.to_vec()))
        .unwrap();
    drop(clone);
    assert!(
        weak.upgrade().is_some(),
        "another owner keeps admission open"
    );
    let mut closed = weak.upgrade().unwrap().admission_closed();
    let gate = gated.gate;
    drop(gated.worker);
    assert!(weak.upgrade().is_none());
    match wait(&mut queued) {
        Err(AudioPcmWorkerError::WorkerDropped {
            request: AudioPcmWorkerRequest::WriteFloat(samples),
        }) => assert_eq!(samples, SAMPLES),
        other => panic!("expected WorkerDropped, got {other:?}"),
    }
    assert!(!queued.cancel(), "cancel after detachment is a no-op");
    assert!(matches!(wait(&mut closed), Ok(AudioPcmRejection::Closed)));
    assert!(
        AudioPcmWorkerError::WorkerDropped {
            request: AudioPcmWorkerRequest::Info
        }
        .to_string()
        .contains("owner dropped")
    );
    drop(gate);
}

#[test]
fn worker_completion_and_try_join_observe_thread_exit_only_after_it_returns() {
    let gated = float_worker(AudioPcmDirection::Capture);
    gated.await_factory();
    let worker = gated.worker.clone();
    assert_eq!(worker.try_join(), Ok(false));
    let mut first = worker.completion();
    let mut second = gated.worker.completion();
    let (wake, waker) = counting_waker();
    assert!(poll_once(&mut first, &waker).is_pending());
    assert!(poll_once(&mut second, &waker).is_pending());
    worker.request_shutdown();
    assert_eq!(
        worker.try_join(),
        Ok(false),
        "closed admission does not mean a finished thread"
    );
    gated.release();
    assert_eq!(wait(&mut first), Ok(()));
    assert!(wake.count() >= 1);
    assert_eq!(
        wait(&mut second),
        Ok(()),
        "every clone observes one shared join result"
    );
    assert_eq!(
        wait(&mut first),
        Err(AudioPcmWorkerCompletionError::AlreadyTaken)
    );
    assert_eq!(worker.try_join(), Ok(true));
    assert_eq!(gated.worker.try_join(), Ok(true));
    let mut late = worker.completion();
    assert_eq!(poll_once(&mut late, &waker), Poll::Ready(Ok(())));
    gated.finish();
}

#[test]
fn worker_factory_panic_is_contained_and_reported_without_a_thread_unwind() {
    let gated = gated_worker(
        AudioPcmDirection::Playback,
        AudioPcmFormat::FloatLe,
        AudioPcmAccess::RwInterleaved,
        &STEREO,
        FactoryEnd::Panic,
    );
    let worker = &gated.worker;
    let mut queued = worker
        .submit(AudioPcmWorkerRequest::WriteFloat(SAMPLES.to_vec()))
        .unwrap();
    gated.release();
    match wait(&mut queued) {
        Err(AudioPcmWorkerError::WorkerPanicked {
            request: AudioPcmWorkerRequest::WriteFloat(samples),
            dispatched,
        }) => {
            assert_eq!(samples, SAMPLES);
            assert!(!dispatched, "the request never reached the driver");
        }
        other => panic!("expected WorkerPanicked, got {other:?}"),
    }
    let refused = worker.submit(AudioPcmWorkerRequest::Info).err().unwrap();
    assert!(matches!(
        refused.reason(),
        AudioPcmRejection::WorkerPanicked
    ));
    let mut closed = worker.admission_closed();
    assert!(matches!(
        wait(&mut closed),
        Ok(AudioPcmRejection::WorkerPanicked)
    ));
    let mut completion = worker.completion();
    assert_eq!(
        wait(&mut completion),
        Ok(()),
        "the unwind stopped at the worker boundary"
    );
    gated.finish();
}

#[test]
fn worker_admission_closed_observers_wake_independently_of_thread_completion() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let worker = &gated.worker;
    gated.await_factory();
    let mut observers: Vec<_> = (0..3).map(|_| worker.admission_closed()).collect();
    let wakers: Vec<_> = (0..3).map(|_| counting_waker()).collect();
    for (observer, (_, waker)) in observers.iter_mut().zip(&wakers) {
        assert!(poll_once(observer, waker).is_pending());
    }
    drop(observers.remove(1));
    worker.request_shutdown();
    assert_eq!(
        worker.try_join(),
        Ok(false),
        "the factory thread is still blocked"
    );
    assert_eq!(wakers[0].0.count(), 1);
    assert_eq!(
        wakers[1].0.count(),
        0,
        "a dropped observer unregistered its waker"
    );
    assert_eq!(wakers[2].0.count(), 1);
    for observer in &mut observers {
        assert!(matches!(wait(observer), Ok(AudioPcmRejection::Closed)));
        assert!(wait(observer).is_err(), "the closure reason transfers once");
    }
    gated.finish();
}

#[test]
fn worker_validates_interleaved_sample_shapes_against_the_exact_session() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let worker = &gated.worker;
    let validate = |request| worker.validate_request(&request);
    use AudioPcmWorkerRequest as R;
    assert!(validate(R::WriteFloat(Vec::new())).is_ok());
    assert!(validate(R::WriteFloat(vec![0.0; MAX_PCM_FRAMES * 2])).is_ok());
    assert_eq!(
        rejection(validate(R::WriteFloat(vec![0.0; 3]))),
        "InvalidBuffer"
    );
    assert_eq!(
        rejection(validate(R::WriteFloat(vec![0.0; (MAX_PCM_FRAMES + 1) * 2]))),
        "InvalidBuffer"
    );
    assert_eq!(
        rejection(validate(R::WriteFloat(vec![0.5, f32::NAN]))),
        "InvalidSamples"
    );
    assert_eq!(
        rejection(validate(R::WriteFloat(vec![0.5, 1.5]))),
        "InvalidSamples"
    );
    assert_eq!(
        rejection(validate(R::ReadFloat(vec![0.0; 2]))),
        "WrongDirection"
    );
    assert_eq!(
        rejection(validate(R::WriteInteger(vec![0; 2]))),
        "WrongFormat"
    );
    assert_eq!(
        rejection(validate(R::WriteInteger32(vec![0; 2]))),
        "WrongFormat"
    );
    assert_eq!(
        rejection(validate(R::WritePacked24(vec![[0; 3]; 2]))),
        "WrongFormat"
    );
    assert_eq!(
        rejection(validate(R::WriteFloatPlanar(vec![vec![0.0]; 2]))),
        "WrongAccess"
    );

    let refused = worker
        .submit(R::WriteFloat(vec![0.5, f32::NAN]))
        .err()
        .unwrap();
    let (request, reason) = refused.into_parts();
    assert!(matches!(reason, AudioPcmRejection::InvalidSamples));
    match request {
        R::WriteFloat(samples) => {
            assert_eq!(samples[0], 0.5);
            assert!(
                samples[1].is_nan(),
                "the rejected vector is returned untouched"
            );
        }
        other => panic!("expected the original vector, got {other:?}"),
    }
    assert_eq!(worker.status().outstanding, 0);
    gated.finish();
}

#[test]
fn worker_planar_access_admits_only_equal_bounded_planes_and_keeps_them_owned() {
    let gated = gated_worker(
        AudioPcmDirection::Playback,
        AudioPcmFormat::FloatLe,
        AudioPcmAccess::RwNonInterleaved,
        &STEREO,
        FactoryEnd::Refuse,
    );
    let worker = &gated.worker;
    use AudioPcmWorkerRequest as R;
    let planes = vec![vec![0.5; 4], vec![-0.5; 4]];
    assert!(
        worker
            .validate_request(&R::WriteFloatPlanar(planes.clone()))
            .is_ok()
    );
    let check = |request: R, expected: &str| {
        assert_eq!(
            rejection(worker.validate_request(&request)),
            expected,
            "{request:?}"
        );
    };
    check(
        R::WriteFloatPlanar(vec![vec![0.5; 4], vec![0.5; 3]]),
        "InvalidBuffer",
    );
    check(R::WriteFloatPlanar(vec![vec![0.5; 4]]), "InvalidBuffer");
    check(R::WriteFloatPlanar(vec![vec![0.5; 4]; 3]), "InvalidBuffer");
    check(R::WriteFloatPlanar(Vec::new()), "InvalidBuffer");
    check(
        R::WriteFloatPlanar(vec![vec![0.0; MAX_PCM_FRAMES + 1]; 2]),
        "InvalidBuffer",
    );
    check(
        R::WriteFloatPlanar(vec![vec![0.5, f32::INFINITY]; 2]),
        "InvalidSamples",
    );
    check(R::WriteFloat(vec![0.0; 2]), "WrongAccess");
    check(R::ReadFloatPlanar(vec![vec![0.0]; 2]), "WrongDirection");
    check(R::WriteInteger32Planar(vec![vec![0]; 2]), "WrongFormat");

    let mut queued = worker.submit(R::WriteFloatPlanar(planes.clone())).unwrap();
    let mut streaming = worker
        .submit_streaming(R::WriteFloatPlanar(planes.clone()))
        .unwrap();
    assert_eq!(streaming.cancel(), AudioPcmStreamingCancellation::Queued);
    let failure = wait(&mut streaming).unwrap_err();
    assert_eq!(failure.progress.requested_frames, 4);
    assert_eq!(
        failure.progress.termination,
        AudioPcmStreamingTermination::Cancelled
    );
    worker.request_shutdown();
    match wait(&mut queued) {
        Err(AudioPcmWorkerError::Cancelled {
            request: R::WriteFloatPlanar(returned),
        }) => assert_eq!(returned, planes),
        other => panic!("expected the original planes, got {other:?}"),
    }
    gated.finish();
}

#[test]
fn worker_integer_formats_admit_exact_typed_vectors_and_return_them_bit_exact() {
    use AudioPcmWorkerRequest as R;
    let s32 = gated_worker(
        AudioPcmDirection::Playback,
        AudioPcmFormat::Signed32Le,
        AudioPcmAccess::RwInterleaved,
        &STEREO,
        FactoryEnd::Refuse,
    );
    let extremes = vec![i32::MIN, i32::MAX];
    assert!(
        s32.worker
            .validate_request(&R::WriteInteger32(extremes.clone()))
            .is_ok()
    );
    assert_eq!(
        rejection(s32.worker.validate_request(&R::ReadInteger32(vec![0; 2]))),
        "WrongDirection"
    );
    assert_eq!(
        rejection(s32.worker.validate_request(&R::WritePadded24(vec![0; 2]))),
        "WrongFormat"
    );
    assert_eq!(
        rejection(s32.worker.validate_request(&R::WriteInteger32(vec![0; 3]))),
        "InvalidBuffer"
    );
    let mut s32_write = s32
        .worker
        .submit(R::WriteInteger32(extremes.clone()))
        .unwrap();

    let packed = gated_worker(
        AudioPcmDirection::Capture,
        AudioPcmFormat::Signed24PackedLe,
        AudioPcmAccess::RwInterleaved,
        &STEREO,
        FactoryEnd::Refuse,
    );
    assert!(
        packed
            .worker
            .validate_request(&R::ReadPacked24(PACKED.to_vec()))
            .is_ok()
    );
    assert_eq!(
        rejection(
            packed
                .worker
                .validate_request(&R::WritePacked24(PACKED.to_vec()))
        ),
        "WrongDirection"
    );
    assert_eq!(
        rejection(packed.worker.validate_request(&R::ReadPadded24(vec![0; 2]))),
        "WrongFormat"
    );
    let mut packed_read = packed
        .worker
        .submit_streaming(R::ReadPacked24(PACKED.to_vec()))
        .unwrap();

    let padded = gated_worker(
        AudioPcmDirection::Playback,
        AudioPcmFormat::Signed24Le,
        AudioPcmAccess::RwInterleaved,
        &STEREO,
        FactoryEnd::Refuse,
    );
    assert!(
        padded
            .worker
            .validate_request(&R::WritePadded24(PADDED.to_vec()))
            .is_ok()
    );
    assert_eq!(
        rejection(
            padded
                .worker
                .validate_request(&R::WriteInteger32(PADDED.to_vec()))
        ),
        "WrongFormat"
    );
    let mut padded_write = padded
        .worker
        .submit_streaming(R::WritePadded24(PADDED.to_vec()))
        .unwrap();

    s32.release();
    match wait(&mut s32_write) {
        Err(AudioPcmWorkerError::InitializationFailed {
            request: R::WriteInteger32(returned),
            ..
        }) => assert_eq!(returned, extremes),
        other => panic!("expected the i32 vector, got {other:?}"),
    }
    packed.release();
    let failure = wait(&mut packed_read).unwrap_err();
    assert_eq!(
        failure.progress.termination,
        AudioPcmStreamingTermination::WorkerFailure
    );
    assert_eq!(
        (
            failure.progress.requested_frames,
            failure.progress.confirmed_frames
        ),
        (1, 0)
    );
    match failure.source {
        AudioPcmWorkerError::InitializationFailed {
            request: R::ReadPacked24(returned),
            ..
        } => assert_eq!(returned, PACKED),
        other => panic!("expected the packed arrays, got {other:?}"),
    }
    padded.worker.request_shutdown();
    let failure = wait(&mut padded_write).unwrap_err();
    assert_eq!(
        failure.progress.termination,
        AudioPcmStreamingTermination::Cancelled
    );
    match failure.source {
        AudioPcmWorkerError::Cancelled {
            request: R::WritePadded24(returned),
        } => assert_eq!(returned, PADDED, "opaque upper container bits survive"),
        other => panic!("expected the padded containers, got {other:?}"),
    }
    for gated in [s32, packed, padded] {
        gated.finish();
    }
}

#[test]
fn worker_pcm_only_sessions_refuse_control_requests_before_admission() {
    let gated = float_worker(AudioPcmDirection::Playback);
    use AudioPcmWorkerRequest as R;
    for request in [
        R::ControlCardInfo,
        R::ListControls,
        R::ListPcmEndpoints,
        R::SubscribeEvents(true),
        R::ReadEvents { limit: 1 },
    ] {
        assert_eq!(
            rejection(gated.worker.validate_request(&request)),
            "ControlsUnavailable"
        );
    }
    let refused = gated.worker.submit(R::ListControls).err().unwrap();
    assert!(matches!(
        refused.reason(),
        AudioPcmRejection::ControlsUnavailable
    ));
    assert!(matches!(refused.request(), R::ListControls));
    assert_eq!(gated.worker.status().queued, 0);
    gated.finish();
}

#[test]
fn paired_worker_admits_control_requests_and_reports_the_original_factory_failure() {
    use AudioPcmWorkerRequest as R;
    let gate = Arc::new(Gate::default());
    let factory_gate = gate.clone();
    let worker = AudioPcmWorker::new_with_controls(
        endpoint(AudioPcmDirection::Playback),
        request(AudioPcmFormat::FloatLe, &STEREO),
        move || {
            factory_gate.pass();
            Err(AudioPcmWorkerDeviceFactoryError::Control(
                AudioDeviceError::InvalidCardIndex,
            ))
        },
    )
    .unwrap();
    let guard = crate::hex_h01_support::GateGuard(gate);
    for request in [
        R::ControlCardInfo,
        R::ListControls,
        R::ListPcmEndpoints,
        R::SubscribeEvents(false),
        R::ReadEvents {
            limit: MAX_AUDIO_CONTROL_EVENTS,
        },
    ] {
        assert!(worker.validate_request(&request).is_ok(), "{request:?}");
    }
    for limit in [0, MAX_AUDIO_CONTROL_EVENTS + 1] {
        assert_eq!(
            rejection(worker.validate_request(&R::ReadEvents { limit })),
            "InvalidEventLimit"
        );
    }
    let mut list = worker.submit(R::ListControls).unwrap();
    let mut events = worker.submit(R::ReadEvents { limit: 4 }).unwrap();
    guard.release();
    match wait(&mut list) {
        Err(AudioPcmWorkerError::ControlInitializationFailed {
            request: R::ListControls,
            source,
        }) => assert!(matches!(*source, AudioDeviceError::InvalidCardIndex)),
        other => panic!("expected ControlInitializationFailed, got {other:?}"),
    }
    let error = wait(&mut events).unwrap_err();
    assert!(error.to_string().contains("control initialization failed"));
    assert!(matches!(
        error.into_request(),
        Some(R::ReadEvents { limit: 4 })
    ));
    let refused = worker.submit(R::Status).err().unwrap();
    assert!(matches!(
        refused.reason(),
        AudioPcmRejection::ControlInitializationFailed(_)
    ));
    let mut completion = worker.completion();
    assert_eq!(wait(&mut completion), Ok(()));

    let pcm_failure = AudioPcmWorker::new_with_controls_access_and_timestamps(
        endpoint(AudioPcmDirection::Capture),
        request(AudioPcmFormat::Signed16Le, &STEREO),
        AudioPcmAccess::RwNonInterleaved,
        AudioPcmTimestampClock::Monotonic,
        || {
            AudioPcmDevice::open(unreachable_endpoint(AudioPcmDirection::Capture))
                .map(|_| unreachable!("the out-of-range open is refused"))
                .map_err(AudioPcmWorkerDeviceFactoryError::Pcm)
        },
    )
    .unwrap();
    assert!(
        pcm_failure
            .validate_request(&R::ReadIntegerPlanar(vec![vec![0; 2]; 2]))
            .is_ok()
    );
    let mut closed = pcm_failure.admission_closed();
    assert!(matches!(
        wait(&mut closed),
        Ok(AudioPcmRejection::InitializationFailed(_))
    ));
    let mut completion = pcm_failure.completion();
    assert_eq!(wait(&mut completion), Ok(()));
}

#[test]
fn worker_scalar_requests_validate_against_the_session_and_keep_fifo_ownership() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let worker = &gated.worker;
    use AudioPcmWorkerRequest as R;
    let own = AudioPcmRefineRequest::new(endpoint(AudioPcmDirection::Playback));
    assert!(worker.validate_request(&R::RefineCapabilities(own)).is_ok());
    let foreign = AudioPcmRefineRequest::new(endpoint(AudioPcmDirection::Capture));
    assert_eq!(
        rejection(worker.validate_request(&R::RefineCapabilities(foreign))),
        "WrongEndpoint"
    );
    let mut empty_mask = own;
    empty_mask.parameters.set_mask(
        AudioPcmMaskParameter::Access,
        AudioPcmNativeMask::from_words([0; 8]),
    );
    assert_eq!(
        rejection(worker.validate_request(&R::RefineCapabilities(empty_mask))),
        "InvalidCapabilityQuery"
    );
    let pointer = |kind, frames| R::MoveApplicationPointer { kind, frames };
    let rewind = AudioPcmPointerMoveKind::RewindPlayback;
    assert_eq!(
        rejection(worker.validate_request(&pointer(AudioPcmPointerMoveKind::SkipCapture, 1))),
        "WrongDirection"
    );
    assert_eq!(
        rejection(worker.validate_request(&pointer(rewind, 0))),
        "InvalidBuffer"
    );
    assert_eq!(
        rejection(worker.validate_request(&pointer(rewind, BUFFER_FRAMES + 1))),
        "InvalidBuffer"
    );
    assert!(
        worker
            .validate_request(&pointer(rewind, BUFFER_FRAMES))
            .is_ok()
    );
    assert_eq!(
        rejection(worker.validate_request(&R::ChannelLayout(2))),
        "InvalidChannel"
    );
    assert!(worker.validate_request(&R::ChannelLayout(1)).is_ok());
    let mut thresholds = valid_thresholds();
    assert!(
        worker
            .validate_request(&R::SetSoftwareThresholds(thresholds))
            .is_ok()
    );
    for broken in [
        AudioPcmSoftwareThresholds {
            avail_min_frames: 0,
            ..thresholds
        },
        AudioPcmSoftwareThresholds {
            avail_min_frames: BUFFER_FRAMES + 1,
            ..thresholds
        },
        AudioPcmSoftwareThresholds {
            start_threshold: AudioPcmThreshold::Frames(BUFFER_FRAMES + 1),
            ..thresholds
        },
    ] {
        assert_eq!(
            rejection(worker.validate_request(&R::SetSoftwareThresholds(broken))),
            "InvalidSoftwareThresholds"
        );
    }
    thresholds.stop_threshold = AudioPcmThreshold::PointerBoundary;
    let timestamps = AudioPcmTimestampRequest {
        audio_type: AudioPcmAudioTimestampType::Dma,
        include_delay: false,
    };
    let mut futures = vec![
        worker.submit(R::Pause(true)).unwrap(),
        worker.submit(R::Pause(false)).unwrap(),
        worker.submit(R::ResetPosition).unwrap(),
        worker.submit(pointer(rewind, PERIOD)).unwrap(),
        worker.submit(R::SetSoftwareThresholds(thresholds)).unwrap(),
        worker
            .submit(R::QueryPointers(AudioPcmPointerQuery::RefreshHardware))
            .unwrap(),
        worker.submit(R::ChannelLayout(1)).unwrap(),
        worker.submit(R::StatusExt(timestamps)).unwrap(),
    ];
    worker.request_shutdown();
    let returned: Vec<_> = futures
        .iter_mut()
        .map(|future| match wait(future) {
            Err(AudioPcmWorkerError::Cancelled { request }) => request,
            other => panic!("expected cancellation, got {other:?}"),
        })
        .collect();
    assert!(matches!(returned[0], R::Pause(true)));
    assert!(matches!(returned[1], R::Pause(false)));
    assert!(matches!(returned[2], R::ResetPosition));
    assert!(matches!(
        returned[3],
        R::MoveApplicationPointer {
            kind: AudioPcmPointerMoveKind::RewindPlayback,
            frames: PERIOD
        }
    ));
    assert!(matches!(returned[4], R::SetSoftwareThresholds(value) if value == thresholds));
    assert!(matches!(
        returned[5],
        R::QueryPointers(AudioPcmPointerQuery::RefreshHardware)
    ));
    assert!(matches!(returned[6], R::ChannelLayout(1)));
    assert!(matches!(returned[7], R::StatusExt(value) if value == timestamps));
    gated.finish();
}

#[test]
fn streaming_admission_requires_typed_samples_and_queued_cancel_returns_storage() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let worker = &gated.worker;
    use AudioPcmWorkerRequest as R;
    for request in [R::Info, R::Status, R::Drain] {
        let refused = worker.submit_streaming(request).err().unwrap();
        assert!(matches!(
            refused.reason(),
            AudioPcmRejection::NotSampleRequest
        ));
    }
    let refused = worker
        .submit_streaming(R::WriteFloat(vec![0.0; 3]))
        .err()
        .unwrap();
    assert!(matches!(refused.reason(), AudioPcmRejection::InvalidBuffer));
    assert!(matches!(refused.request(), R::WriteFloat(v) if v.len() == 3));

    let mut future = worker
        .submit_streaming(R::WriteFloat(SAMPLES.to_vec()))
        .unwrap();
    assert_eq!(worker.status().queued, 1);
    let (wake, waker) = counting_waker();
    assert!(poll_once(&mut future, &waker).is_pending());
    assert_eq!(future.cancel(), AudioPcmStreamingCancellation::Queued);
    assert_eq!(
        future.cancel(),
        AudioPcmStreamingCancellation::AlreadyRequestedOrComplete
    );
    assert_eq!(wake.count(), 1);
    let failure = wait(&mut future).unwrap_err();
    assert_eq!(failure.progress.requested_frames, 2);
    assert_eq!(
        (
            failure.progress.confirmed_frames,
            failure.progress.validated_frames
        ),
        (0, 0)
    );
    assert_eq!(
        failure.progress.termination,
        AudioPcmStreamingTermination::Cancelled
    );
    match failure.source {
        AudioPcmWorkerError::Cancelled {
            request: R::WriteFloat(samples),
        } => assert_eq!(samples, SAMPLES),
        other => panic!("expected the original vector, got {other:?}"),
    }
    let again = wait(&mut future).unwrap_err();
    assert!(matches!(again.source, AudioPcmWorkerError::AlreadyTaken));
    assert_eq!(
        again.progress.termination,
        AudioPcmStreamingTermination::Cancelled
    );

    let dropped = worker
        .submit_streaming(R::WriteFloat(SAMPLES.to_vec()))
        .unwrap();
    drop(dropped);
    assert_eq!(
        worker.status().outstanding,
        0,
        "dropping a queued stream removes it"
    );
    gated.finish();
}
