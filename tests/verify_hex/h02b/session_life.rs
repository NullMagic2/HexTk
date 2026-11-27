//! Module: hex_toolkit.tests.verify_hex.h02b.session_life
//! Purpose: Prove the audio-session paths reachable without a PCM device: paired opening keeps
//! distinct PCM, control and panic causes, a dropped pending opening retires its worker, and
//! session PCM failures return the exact original request storage.
//! Created: 2026-11-25
//! Architecture: Opening factories wait on a gate and return typed refusals (or panic); they
//! never call an open path. A configured AudioSession needs a real PCM descriptor, so every
//! scenario stops at setup failure or works on failure values built from real worker errors.

use crate::hex_h01_support::{Gate, GateGuard, PERIOD_FRAMES, STEREO, endpoint, request};
use crate::hex_h01b_support::socket_descriptors;
use crate::hex_h02b_support::{
    assert_no_foreign_socket, assert_no_sound_node, counting_waker, eventually, poll_once, wait,
    worker_threads,
};
use hex_toolkit::{
    AudioDeviceError, AudioPcmAccess, AudioPcmDirection, AudioPcmError, AudioPcmFormat,
    AudioPcmRejection, AudioPcmTimestampClock, AudioPcmWorker, AudioPcmWorkerDeviceFactoryError,
    AudioPcmWorkerError, AudioPcmWorkerRequest, AudioSessionError, AudioSessionPcmFailure,
    AudioSessionProposal,
};
use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const SCRIPTED_PANIC: &str = "hex2-h02 scripted paired factory panic";
const PLAYBACK_SAMPLE: f32 = 0.25;

#[derive(Clone, Copy, Debug)]
enum FactoryEnd {
    Pcm,
    Control,
    Panic,
}

fn proposal(timestamps: bool) -> AudioSessionProposal {
    let proposal = AudioSessionProposal::new(
        endpoint(AudioPcmDirection::Playback),
        request(AudioPcmFormat::FloatLe, &STEREO),
    )
    .unwrap();
    if timestamps {
        proposal.with_timestamps(AudioPcmTimestampClock::MonotonicRaw)
    } else {
        proposal
    }
}

fn samples() -> Vec<f32> {
    vec![PLAYBACK_SAMPLE; PERIOD_FRAMES * STEREO.len()]
}

fn written_samples(request: Option<AudioPcmWorkerRequest>) -> Vec<f32> {
    match request {
        Some(AudioPcmWorkerRequest::WriteFloat(samples)) => samples,
        other => panic!("expected the original WriteFloat request, got {other:?}"),
    }
}

#[test]
fn paired_opening_keeps_distinct_pcm_control_and_panic_causes_without_a_session() {
    for timestamps in [false, true] {
        for end in [FactoryEnd::Pcm, FactoryEnd::Control, FactoryEnd::Panic] {
            let gate = Arc::new(Gate::default());
            let factory_gate = gate.clone();
            let _guard = GateGuard(gate.clone());
            let mut opening = proposal(timestamps).open_with_controls(move || {
                factory_gate.pass();
                match end {
                    FactoryEnd::Pcm => Err(AudioPcmWorkerDeviceFactoryError::Pcm(
                        AudioPcmError::IdentityChanged,
                    )),
                    FactoryEnd::Control => Err(AudioPcmWorkerDeviceFactoryError::Control(
                        AudioDeviceError::ChannelMapAssociationMismatch,
                    )),
                    FactoryEnd::Panic => panic!("{SCRIPTED_PANIC}"),
                }
            });
            let (_, waker) = counting_waker();
            assert!(poll_once(&mut opening, &waker).is_pending());
            gate.open();
            let error = match wait(&mut opening) {
                Err(AudioSessionError::PcmWorker(error)) => error,
                Err(other) => panic!("{end:?}: expected a worker failure, got {other:?}"),
                Ok(_) => panic!("{end:?}: a refused paired factory produced a session"),
            };
            match (&error, end) {
                (
                    AudioPcmWorkerError::InitializationFailed { request, source },
                    FactoryEnd::Pcm,
                ) => {
                    assert!(matches!(request, AudioPcmWorkerRequest::Info));
                    assert!(matches!(**source, AudioPcmError::IdentityChanged));
                }
                (
                    AudioPcmWorkerError::ControlInitializationFailed { request, source },
                    FactoryEnd::Control,
                ) => {
                    assert!(matches!(request, AudioPcmWorkerRequest::Info));
                    assert!(matches!(
                        **source,
                        AudioDeviceError::ChannelMapAssociationMismatch
                    ));
                }
                (
                    AudioPcmWorkerError::WorkerPanicked {
                        request,
                        dispatched,
                    },
                    FactoryEnd::Panic,
                ) => {
                    assert!(matches!(request, AudioPcmWorkerRequest::Info));
                    assert!(!dispatched, "the setup request never reached a driver");
                }
                (other, end) => panic!("{end:?}: unexpected worker failure {other:?}"),
            }
            assert!(matches!(
                wait(&mut opening),
                Err(AudioSessionError::AlreadyTaken)
            ));
        }
    }
    assert_no_sound_node();
}

#[test]
fn dropping_a_pending_paired_opening_retires_its_worker_without_descriptors() {
    let threads = worker_threads();
    let sockets = socket_descriptors();
    let gate = Arc::new(Gate::default());
    let entered = Arc::new(AtomicBool::new(false));
    let (factory_gate, flag) = (gate.clone(), entered.clone());
    let guard = GateGuard(gate);
    let mut opening = proposal(false).open_with_controls(move || {
        flag.store(true, Ordering::SeqCst);
        factory_gate.pass();
        Err(AudioPcmWorkerDeviceFactoryError::Control(
            AudioDeviceError::InvalidCardIndex,
        ))
    });
    let (_, waker) = counting_waker();
    assert!(poll_once(&mut opening, &waker).is_pending());
    assert!(
        eventually(|| entered.load(Ordering::SeqCst)),
        "the paired factory never started"
    );
    // Dropping the opening drops the only worker owner while the factory still runs.
    drop(opening);
    guard.release();
    assert!(
        eventually(|| worker_threads() <= threads),
        "the paired worker thread outlived its dropped opening"
    );
    assert!(
        eventually(|| socket_descriptors().is_subset(&sockets)),
        "the worker's descriptors outlived it"
    );
    assert_no_sound_node();
    assert_no_foreign_socket();
}

#[test]
fn session_pcm_failures_return_the_exact_original_request_storage() {
    let gate = Arc::new(Gate::default());
    let factory_gate = gate.clone();
    let guard = GateGuard(gate);
    let worker = AudioPcmWorker::new_with_access(
        endpoint(AudioPcmDirection::Playback),
        request(AudioPcmFormat::FloatLe, &STEREO),
        AudioPcmAccess::RwInterleaved,
        move || {
            factory_gate.pass();
            Err(AudioPcmError::InvalidEndpoint)
        },
    )
    .unwrap();
    // The pure preflight a session runs first refuses capture on a playback worker.
    let capture = AudioPcmWorkerRequest::ReadFloat(samples());
    let reason = worker.validate_request(&capture).unwrap_err();
    assert!(matches!(reason, AudioPcmRejection::WrongDirection));
    let preflight = AudioSessionPcmFailure::Preflight {
        request: capture,
        reason,
    };
    assert!(preflight.to_string().contains("preflight"));
    assert!(preflight.source().is_none());
    match preflight.into_request() {
        Some(AudioPcmWorkerRequest::ReadFloat(buffer)) => assert_eq!(buffer, samples()),
        other => panic!("expected the original ReadFloat request, got {other:?}"),
    }
    let cancelled = AudioSessionPcmFailure::CancelledBeforeAdmission {
        request: AudioPcmWorkerRequest::WriteFloat(samples()),
    };
    assert_eq!(written_samples(cancelled.into_request()), samples());
    // A queued write fails with the factory refusal and still owns its samples.
    let mut queued = worker
        .submit(AudioPcmWorkerRequest::WriteFloat(samples()))
        .unwrap();
    guard.release();
    let failed = AudioSessionPcmFailure::Worker(wait(&mut queued).unwrap_err());
    assert!(failed.source().is_some());
    assert!(failed.to_string().contains("worker failed"));
    assert_eq!(written_samples(failed.into_request()), samples());
    // Admission after the failure returns the request unexecuted.
    let refused = worker
        .submit(AudioPcmWorkerRequest::WriteFloat(samples()))
        .err()
        .expect("a failed worker admitted a write");
    assert!(matches!(
        refused.reason(),
        AudioPcmRejection::InitializationFailed(_)
    ));
    let submission = AudioSessionPcmFailure::Submission(refused);
    assert!(submission.to_string().contains("admission rejected"));
    assert_eq!(written_samples(submission.into_request()), samples());
    assert!(
        AudioSessionPcmFailure::AlreadyTaken
            .into_request()
            .is_none()
    );
    assert_no_sound_node();
}
