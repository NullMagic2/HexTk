//! Module: hex_toolkit.tests.verify_hex.h01b.worker_life
//! Purpose: Prove PCM worker scalar, capability, control and paired-factory requests through
//! admission, queued cancellation, initialization failure, closure and completion observers.
//! Created: 2026-11-25
//! Architecture: Factories wait on a test gate so requests queue while the worker is Starting,
//! then fail through the real out-of-range open refusal (or a control-side refusal). Every
//! request returns its exact owned value; descriptor guards prove no sound node was opened.

use crate::hex_h01b_support::{
    BUFFER_FRAMES, FactoryEnd, PairedConstructor, PairedEnd, STEREO, assert_no_sound_node,
    counting_waker, endpoint, eventually, float_worker, gated_worker, paired_worker, poll_once,
    socket_descriptors, wait, worker_threads,
};
use hex_toolkit::{
    AudioPcmAccess, AudioPcmDirection, AudioPcmError, AudioPcmFormat, AudioPcmIntervalParameter,
    AudioPcmNativeInterval, AudioPcmPointerQuery, AudioPcmRefineRequest, AudioPcmRejection,
    AudioPcmSoftwareThresholds, AudioPcmThreshold, AudioPcmWorkerCompletionError,
    AudioPcmWorkerError, AudioPcmWorkerRequest, AudioPcmWorkerState, MAX_AUDIO_CONTROL_EVENTS,
    MAX_AUDIO_PCM_REQUESTS,
};
use std::sync::atomic::Ordering;
use std::task::Poll;

use AudioPcmWorkerRequest as R;

const SAMPLES: [f32; 4] = [0.25, -0.25, 0.5, -0.5];
const WORKER_SOCKETS: usize = 2;

fn rejection(result: Result<(), AudioPcmRejection>) -> String {
    format!("{:?}", result.expect_err("expected an admission rejection"))
}

fn refused(worker: &hex_toolkit::AudioPcmWorker, request: R) -> (R, AudioPcmRejection) {
    worker
        .submit(request)
        .err()
        .expect("expected a submission refusal")
        .into_parts()
}

fn init_failed(result: Result<hex_toolkit::AudioPcmWorkerReply, AudioPcmWorkerError>) -> R {
    match result {
        Err(AudioPcmWorkerError::InitializationFailed { request, source }) => {
            assert!(
                matches!(*source, AudioPcmError::InvalidEndpoint),
                "{source}"
            );
            request
        }
        other => panic!("expected InitializationFailed, got {other:?}"),
    }
}

fn cancelled(result: Result<hex_toolkit::AudioPcmWorkerReply, AudioPcmWorkerError>) -> R {
    match result {
        Err(AudioPcmWorkerError::Cancelled { request }) => request,
        other => panic!("expected Cancelled, got {other:?}"),
    }
}

/// A fixed-rate refinement query for the worker's own endpoint.
fn refine(direction: AudioPcmDirection) -> AudioPcmRefineRequest {
    let mut query = AudioPcmRefineRequest::new(endpoint(direction));
    query.parameters.set_interval(
        AudioPcmIntervalParameter::Rate,
        AudioPcmNativeInterval::exact_integer(crate::hex_h01b_support::SAMPLE_RATE),
    );
    query
}

#[test]
fn capability_queries_return_the_exact_query_through_cancel_failure_and_closure() {
    let gated = float_worker(AudioPcmDirection::Capture);
    let query = refine(AudioPcmDirection::Capture);
    let first = gated.worker.submit(R::RefineCapabilities(query)).unwrap();
    let mut second = gated.worker.submit(R::RefineCapabilities(query)).unwrap();
    assert_eq!(gated.worker.status().queued, 2);
    assert!(first.cancel(), "a queued query is withdrawn");
    assert!(!first.cancel(), "withdrawal happens once");
    let mut first = first;
    assert!(matches!(cancelled(wait(&mut first)), R::RefineCapabilities(back) if back == query));
    assert!(matches!(
        wait(&mut first),
        Err(AudioPcmWorkerError::AlreadyTaken)
    ));
    assert_eq!(
        gated.worker.status().queued,
        1,
        "only the withdrawn query left"
    );
    gated.await_factory();
    gated.release();
    assert!(matches!(init_failed(wait(&mut second)), R::RefineCapabilities(back) if back == query));
    let (request, reason) = refused(&gated.worker, R::RefineCapabilities(query));
    assert!(matches!(request, R::RefineCapabilities(back) if back == query));
    assert!(matches!(reason, AudioPcmRejection::InitializationFailed(_)));
    assert_eq!(gated.worker.status().state, AudioPcmWorkerState::Closed);
    gated.finish();
    assert_no_sound_node();
}

#[test]
fn status_drain_and_resume_requests_are_always_admissible_and_keep_fifo_ownership() {
    for direction in [AudioPcmDirection::Playback, AudioPcmDirection::Capture] {
        let gated = float_worker(direction);
        let worker = &gated.worker;
        for request in [R::Status, R::Drain, R::Resume, R::Delay] {
            assert!(worker.validate_request(&request).is_ok(), "{request:?}");
        }
        let mut futures: Vec<_> = [R::Status, R::Drain, R::Resume, R::Status]
            .into_iter()
            .map(|request| worker.submit(request).unwrap())
            .collect();
        assert!(futures[1].cancel(), "the queued Drain is withdrawn");
        assert!(matches!(cancelled(wait(&mut futures[1])), R::Drain));
        worker.request_shutdown();
        let order: Vec<_> = [0, 2, 3]
            .into_iter()
            .map(|index| cancelled(wait(&mut futures[index])))
            .collect();
        assert!(matches!(
            order.as_slice(),
            [R::Status, R::Resume, R::Status]
        ));
        let (request, reason) = refused(worker, R::Resume);
        assert!(matches!(request, R::Resume));
        assert!(matches!(reason, AudioPcmRejection::Closed));
        gated.finish();
    }
    assert_no_sound_node();
}

#[test]
fn pause_pointer_query_and_reset_admission_ends_at_backpressure_and_closure() {
    let gated = float_worker(AudioPcmDirection::Capture);
    let worker = &gated.worker;
    let scalar = [
        R::Pause(true),
        R::Pause(false),
        R::QueryPointers(AudioPcmPointerQuery::Cached),
        R::QueryPointers(AudioPcmPointerQuery::RefreshHardware),
        R::ResetPosition,
    ];
    for request in &scalar {
        assert!(worker.validate_request(request).is_ok(), "{request:?}");
    }
    let mut futures = Vec::new();
    for index in 0..MAX_AUDIO_PCM_REQUESTS {
        let request = match index % 3 {
            0 => R::Pause(index % 2 == 0),
            1 => R::QueryPointers(AudioPcmPointerQuery::Cached),
            _ => R::ResetPosition,
        };
        futures.push(worker.submit(request).unwrap());
    }
    for request in scalar {
        let (back, reason) = refused(worker, request);
        assert!(
            matches!(reason, AudioPcmRejection::Backpressure),
            "{back:?}"
        );
        assert!(matches!(
            back,
            R::Pause(_) | R::QueryPointers(_) | R::ResetPosition
        ));
    }
    let (back, _) = refused(
        worker,
        R::QueryPointers(AudioPcmPointerQuery::RefreshHardware),
    );
    assert!(matches!(
        back,
        R::QueryPointers(AudioPcmPointerQuery::RefreshHardware)
    ));
    assert_eq!(worker.status().outstanding, MAX_AUDIO_PCM_REQUESTS);
    gated.await_factory();
    gated.release();
    for (index, future) in futures.iter_mut().enumerate() {
        let back = init_failed(wait(future));
        match index % 3 {
            0 => assert!(matches!(back, R::Pause(paused) if paused == (index % 2 == 0))),
            1 => assert!(matches!(
                back,
                R::QueryPointers(AudioPcmPointerQuery::Cached)
            )),
            _ => assert!(matches!(back, R::ResetPosition)),
        }
    }
    let (back, reason) = refused(worker, R::Pause(true));
    assert!(matches!(back, R::Pause(true)));
    assert!(matches!(reason, AudioPcmRejection::InitializationFailed(_)));
    gated.finish();
    assert_no_sound_node();
}

#[test]
fn software_thresholds_fit_the_worker_buffer_at_every_edge_before_admission() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let worker = &gated.worker;
    let base = AudioPcmSoftwareThresholds {
        avail_min_frames: 1,
        start_threshold: AudioPcmThreshold::Frames(0),
        stop_threshold: AudioPcmThreshold::Frames(BUFFER_FRAMES),
    };
    let accepted = [
        base,
        AudioPcmSoftwareThresholds {
            avail_min_frames: BUFFER_FRAMES,
            start_threshold: AudioPcmThreshold::PointerBoundary,
            stop_threshold: AudioPcmThreshold::PointerBoundary,
        },
        AudioPcmSoftwareThresholds {
            start_threshold: AudioPcmThreshold::Frames(BUFFER_FRAMES),
            stop_threshold: AudioPcmThreshold::Frames(0),
            ..base
        },
    ];
    for thresholds in accepted {
        assert!(
            worker
                .validate_request(&R::SetSoftwareThresholds(thresholds))
                .is_ok(),
            "{thresholds:?}"
        );
    }
    let refused_values = [
        AudioPcmSoftwareThresholds {
            avail_min_frames: 0,
            ..base
        },
        AudioPcmSoftwareThresholds {
            avail_min_frames: BUFFER_FRAMES + 1,
            ..base
        },
        AudioPcmSoftwareThresholds {
            start_threshold: AudioPcmThreshold::Frames(BUFFER_FRAMES + 1),
            ..base
        },
        AudioPcmSoftwareThresholds {
            stop_threshold: AudioPcmThreshold::Frames(BUFFER_FRAMES + 1),
            ..base
        },
        AudioPcmSoftwareThresholds {
            avail_min_frames: usize::MAX,
            start_threshold: AudioPcmThreshold::Frames(usize::MAX),
            stop_threshold: AudioPcmThreshold::PointerBoundary,
        },
    ];
    for thresholds in refused_values {
        let (back, reason) = refused(worker, R::SetSoftwareThresholds(thresholds));
        assert!(matches!(
            reason,
            AudioPcmRejection::InvalidSoftwareThresholds
        ));
        assert!(matches!(back, R::SetSoftwareThresholds(value) if value == thresholds));
    }
    assert_eq!(worker.status().outstanding, 0, "refusals reserve nothing");
    let queued = worker.submit(R::SetSoftwareThresholds(base)).unwrap();
    assert!(queued.cancel());
    let mut queued = queued;
    assert!(
        matches!(cancelled(wait(&mut queued)), R::SetSoftwareThresholds(value) if value == base)
    );
    worker.request_shutdown();
    let (back, reason) = refused(worker, R::SetSoftwareThresholds(base));
    assert!(matches!(reason, AudioPcmRejection::Closed));
    assert!(matches!(back, R::SetSoftwareThresholds(value) if value == base));
    gated.finish();
}

#[test]
fn request_futures_transfer_once_and_withdraw_queued_work_when_dropped() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let worker = &gated.worker;
    let dropped = worker.submit(R::WriteFloat(SAMPLES.to_vec())).unwrap();
    let mut kept = worker.submit(R::Status).unwrap();
    let (wake, waker) = counting_waker();
    assert!(poll_once(&mut kept, &waker).is_pending());
    assert_eq!(worker.status().queued, 2);
    drop(dropped);
    assert_eq!(
        worker.status().queued,
        1,
        "dropping a queued future withdraws it"
    );
    assert_eq!(wake.count(), 0, "withdrawing another future wakes nobody");
    gated.await_factory();
    gated.release();
    assert!(
        eventually(|| wake.count() >= 1),
        "the terminal result wakes the registered waker"
    );
    assert!(matches!(init_failed(wait(&mut kept)), R::Status));
    assert!(matches!(
        wait(&mut kept),
        Err(AudioPcmWorkerError::AlreadyTaken)
    ));
    assert!(
        !kept.cancel(),
        "a finished future has nothing queued to cancel"
    );
    let error = AudioPcmWorkerError::AlreadyTaken;
    assert!(error.into_request().is_none());
    assert!(!AudioPcmWorkerError::AlreadyTaken.control_write_effects_indeterminate());
    gated.finish();
}

#[test]
fn completion_futures_resolve_once_without_keeping_the_worker_owner_alive() {
    let gated = float_worker(AudioPcmDirection::Playback);
    gated.await_factory();
    let mut pending = gated.worker.submit(R::Prepare).unwrap();
    let mut early = gated.worker.completion();
    let mut late = gated.worker.completion();
    let (early_wake, early_waker) = counting_waker();
    let (late_wake, late_waker) = counting_waker();
    assert!(poll_once(&mut early, &early_waker).is_pending());
    assert!(poll_once(&mut late, &late_waker).is_pending());
    drop(early);
    let weak = gated.worker.downgrade();
    let factory_ran = gated.factory_ran.clone();
    let gate = gated.gate;
    drop(gated.worker);
    assert!(
        weak.upgrade().is_none(),
        "completion futures hold no admission owner"
    );
    match wait(&mut pending) {
        Err(AudioPcmWorkerError::WorkerDropped {
            request: R::Prepare,
        }) => {}
        other => panic!("expected WorkerDropped, got {other:?}"),
    }
    assert!(factory_ran.load(Ordering::SeqCst));
    gate.release();
    assert!(
        eventually(|| late_wake.count() >= 1),
        "thread exit wakes the remaining waiter"
    );
    assert_eq!(wait(&mut late), Ok(()));
    assert_eq!(
        wait(&mut late),
        Err(AudioPcmWorkerCompletionError::AlreadyTaken)
    );
    assert_eq!(
        early_wake.count(),
        0,
        "a dropped completion future's waiter is not woken"
    );
    assert!(eventually(|| worker_threads() == 0));
    assert_no_sound_node();
}

#[test]
fn completion_observers_share_one_join_and_try_join_reports_only_finished_threads() {
    let gated = float_worker(AudioPcmDirection::Capture);
    gated.await_factory();
    let worker = gated.worker.clone();
    let mut observers: Vec<_> = (0..3).map(|_| worker.completion()).collect();
    let (wake, waker) = counting_waker();
    for observer in &mut observers {
        assert!(poll_once(observer, &waker).is_pending());
    }
    assert_eq!(worker.try_join(), Ok(false), "a live thread is not joined");
    worker.request_shutdown();
    gated.release();
    assert!(eventually(|| wake.count() >= 1));
    let mut results = Vec::new();
    for observer in &mut observers {
        results.push(wait(observer));
    }
    assert_eq!(results, [Ok(()), Ok(()), Ok(())]);
    assert_eq!(
        worker.try_join(),
        Ok(true),
        "the stable join result is shared"
    );
    assert_eq!(worker.try_join(), Ok(true));
    let mut after = worker.completion();
    assert_eq!(poll_once(&mut after, &waker), Poll::Ready(Ok(())));
    assert_eq!(
        poll_once(&mut after, &waker),
        Poll::Ready(Err(AudioPcmWorkerCompletionError::AlreadyTaken))
    );
    gated.finish();
}

#[test]
fn paired_factories_run_once_on_the_worker_thread_and_report_their_own_side() {
    let cases = [
        (PairedConstructor::Controls, PairedEnd::Pcm),
        (PairedConstructor::ControlsAndAccess, PairedEnd::Control),
        (
            PairedConstructor::ControlsAccessAndTimestamps,
            PairedEnd::Pcm,
        ),
        (PairedConstructor::Controls, PairedEnd::Control),
    ];
    for (constructor, end) in cases {
        let paired = paired_worker(
            constructor,
            AudioPcmDirection::Playback,
            AudioPcmFormat::FloatLe,
            end,
        );
        let worker = &paired.worker;
        assert_eq!(worker.status().state, AudioPcmWorkerState::Starting);
        let mut listed = worker.submit(R::ListControls).unwrap();
        let mut status = worker.submit(R::Status).unwrap();
        paired.await_factory();
        assert_eq!(
            paired.factory_thread.lock().unwrap().as_deref(),
            Some("hex-toolkit-pcm-device"),
            "{constructor:?}: the factory runs on the worker thread"
        );
        paired.gate.release();
        for (future, expected) in [(&mut listed, "ListControls"), (&mut status, "Status")] {
            let error = wait(future).unwrap_err();
            match (&error, end) {
                (AudioPcmWorkerError::InitializationFailed { source, .. }, PairedEnd::Pcm) => {
                    assert!(matches!(**source, AudioPcmError::InvalidEndpoint));
                }
                (AudioPcmWorkerError::ControlInitializationFailed { .. }, PairedEnd::Control) => {}
                other => panic!("{constructor:?}/{end:?}: unexpected {other:?}"),
            }
            assert!(!error.control_write_effects_indeterminate());
            assert_eq!(format!("{:?}", error.into_request().unwrap()), expected);
        }
        let (_, reason) = refused(worker, R::ControlCardInfo);
        let expected = match end {
            PairedEnd::Pcm => "InitializationFailed",
            PairedEnd::Control => "ControlInitializationFailed",
        };
        assert!(format!("{reason:?}").starts_with(expected), "{reason:?}");
        let mut completion = worker.completion();
        assert_eq!(wait(&mut completion), Ok(()));
        assert_eq!(
            paired.calls.load(Ordering::SeqCst),
            1,
            "the factory runs once"
        );
    }
    assert_no_sound_node();
}

#[test]
fn paired_discovery_and_event_requests_keep_ownership_while_pcm_only_workers_refuse() {
    let plain = float_worker(AudioPcmDirection::Capture);
    for request in [
        R::ListPcmEndpoints,
        R::ControlCardInfo,
        R::SubscribeEvents(true),
        R::ReadEvents { limit: 1 },
    ] {
        let (back, reason) = refused(&plain.worker, request);
        assert!(matches!(reason, AudioPcmRejection::ControlsUnavailable));
        assert!(matches!(
            back,
            R::ListPcmEndpoints
                | R::ControlCardInfo
                | R::SubscribeEvents(true)
                | R::ReadEvents { limit: 1 }
        ));
    }
    assert_eq!(plain.worker.status().outstanding, 0);
    plain.finish();

    let paired = paired_worker(
        PairedConstructor::Controls,
        AudioPcmDirection::Capture,
        AudioPcmFormat::FloatLe,
        PairedEnd::Control,
    );
    let worker = &paired.worker;
    let (back, reason) = refused(worker, R::ReadEvents { limit: 0 });
    assert!(matches!(reason, AudioPcmRejection::InvalidEventLimit));
    assert!(matches!(back, R::ReadEvents { limit: 0 }));
    let discovery = worker.submit(R::ListPcmEndpoints).unwrap();
    let mut subscribe = worker.submit(R::SubscribeEvents(false)).unwrap();
    let mut read = worker
        .submit(R::ReadEvents {
            limit: MAX_AUDIO_CONTROL_EVENTS,
        })
        .unwrap();
    let mut listed = worker.submit(R::ListControls).unwrap();
    assert!(discovery.cancel());
    let mut discovery = discovery;
    assert!(matches!(
        cancelled(wait(&mut discovery)),
        R::ListPcmEndpoints
    ));
    paired.gate.release();
    for (future, expected) in [
        (&mut subscribe, "SubscribeEvents(false)"),
        (&mut read, "ReadEvents { limit: 32 }"),
        (&mut listed, "ListControls"),
    ] {
        match wait(future) {
            Err(AudioPcmWorkerError::ControlInitializationFailed { request, .. }) => {
                let shown = format!("{request:?}");
                if expected.starts_with("ReadEvents") {
                    assert_eq!(
                        shown,
                        format!("ReadEvents {{ limit: {MAX_AUDIO_CONTROL_EVENTS} }}")
                    );
                } else {
                    assert_eq!(shown, expected);
                }
            }
            other => panic!("expected ControlInitializationFailed, got {other:?}"),
        }
    }
    let (back, reason) = refused(worker, R::ListPcmEndpoints);
    assert!(matches!(back, R::ListPcmEndpoints));
    assert!(matches!(
        reason,
        AudioPcmRejection::ControlInitializationFailed(_)
    ));
    let mut completion = worker.completion();
    assert_eq!(wait(&mut completion), Ok(()));
    assert_no_sound_node();
}

#[test]
fn access_selection_at_construction_decides_which_sample_shapes_are_admitted() {
    let interleaved = gated_worker(
        AudioPcmDirection::Playback,
        AudioPcmFormat::FloatLe,
        AudioPcmAccess::MmapInterleaved,
        &STEREO,
        FactoryEnd::Refuse,
    );
    assert!(
        interleaved
            .worker
            .validate_request(&R::WriteFloat(SAMPLES.to_vec()))
            .is_ok()
    );
    assert_eq!(
        rejection(
            interleaved
                .worker
                .validate_request(&R::WriteFloatPlanar(vec![vec![0.0; 2]; 2]))
        ),
        "WrongAccess"
    );
    interleaved.finish();

    let paired = paired_worker(
        PairedConstructor::ControlsAndAccess,
        AudioPcmDirection::Playback,
        AudioPcmFormat::Signed16Le,
        PairedEnd::Pcm,
    );
    assert!(
        paired
            .worker
            .validate_request(&R::WriteIntegerPlanar(vec![vec![0; 3]; 2]))
            .is_ok(),
        "the paired access constructor negotiates noninterleaved access"
    );
    assert_eq!(
        rejection(paired.worker.validate_request(&R::WriteInteger(vec![0; 4]))),
        "WrongAccess"
    );
    assert_eq!(
        rejection(
            paired
                .worker
                .validate_request(&R::WriteIntegerPlanar(vec![vec![0; 3], vec![0; 2]]))
        ),
        "InvalidBuffer"
    );
    let planes = vec![vec![1_i16, -2, 3], vec![-4, 5, -6]];
    let mut queued = paired
        .worker
        .submit(R::WriteIntegerPlanar(planes.clone()))
        .unwrap();
    paired.gate.release();
    match wait(&mut queued) {
        Err(AudioPcmWorkerError::InitializationFailed {
            request: R::WriteIntegerPlanar(back),
            ..
        }) => assert_eq!(back, planes, "planes return unflattened"),
        other => panic!("expected InitializationFailed, got {other:?}"),
    }
    let mut completion = paired.worker.completion();
    assert_eq!(wait(&mut completion), Ok(()));

    let timestamps = paired_worker(
        PairedConstructor::ControlsAccessAndTimestamps,
        AudioPcmDirection::Capture,
        AudioPcmFormat::Signed32Le,
        PairedEnd::Pcm,
    );
    assert!(
        timestamps
            .worker
            .validate_request(&R::ReadInteger32(vec![0; 4]))
            .is_ok(),
        "mmap-interleaved access admits interleaved transfers"
    );
    assert_eq!(
        rejection(
            timestamps
                .worker
                .validate_request(&R::ReadInteger32Planar(vec![vec![0; 2]; 2]))
        ),
        "WrongAccess"
    );
    timestamps.worker.request_shutdown();
    timestamps.gate.release();
    let mut completion = timestamps.worker.completion();
    assert_eq!(wait(&mut completion), Ok(()));
    assert_no_sound_node();
}

#[test]
fn worker_interrupt_sockets_live_exactly_as_long_as_the_worker() {
    assert!(eventually(|| worker_threads() == 0), "no leftover worker");
    let before = socket_descriptors();
    let gated = float_worker(AudioPcmDirection::Playback);
    let first: Vec<_> = socket_descriptors().difference(&before).cloned().collect();
    assert_eq!(
        first.len(),
        WORKER_SOCKETS,
        "one interrupt socket pair per worker"
    );
    let second = float_worker(AudioPcmDirection::Capture);
    let both = socket_descriptors();
    let own: Vec<_> = both
        .difference(&before)
        .filter(|socket| !first.contains(socket))
        .cloned()
        .collect();
    assert_eq!(own.len(), WORKER_SOCKETS);
    let weak = second.worker.downgrade();
    second.finish();
    assert!(weak.upgrade().is_none());
    assert!(
        eventually(|| socket_descriptors().is_disjoint(&own.iter().cloned().collect())),
        "a joined worker without owners closes both interrupt descriptors"
    );
    assert!(
        first
            .iter()
            .all(|socket| socket_descriptors().contains(socket))
    );
    gated.await_factory();
    gated.release();
    let mut closed = gated.worker.admission_closed();
    assert!(matches!(
        wait(&mut closed),
        Ok(AudioPcmRejection::InitializationFailed(_))
    ));
    assert!(
        first
            .iter()
            .all(|socket| socket_descriptors().contains(socket)),
        "a failed but owned worker keeps its sockets"
    );
    gated.finish();
    assert!(eventually(
        || socket_descriptors().is_disjoint(&first.iter().cloned().collect())
    ));
    assert!(eventually(|| worker_threads() == 0));
    assert_no_sound_node();
}
