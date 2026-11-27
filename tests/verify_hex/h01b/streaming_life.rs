//! Module: hex_toolkit.tests.verify_hex.h01b.streaming_life
//! Purpose: Prove readiness-streaming futures for every typed sample vector before dispatch:
//! frame accounting, queued cancellation, shutdown, factory failure, drop and once-only results.
//! Created: 2026-11-25
//! Architecture: Gated workers keep each streaming request queued; cancellation, shutdown or the
//! real out-of-range open refusal then ends it. Results must return the complete original
//! vector with Unexecuted-derived terminations and zero confirmed or validated frames.

use crate::hex_h01b_support::{FactoryEnd, STEREO, assert_no_sound_node, gated_worker, wait};
use hex_toolkit::{
    AudioPcmAccess, AudioPcmDirection, AudioPcmFormat, AudioPcmRejection,
    AudioPcmStreamingCancellation, AudioPcmStreamingFailure, AudioPcmStreamingTermination,
    AudioPcmWorkerError, AudioPcmWorkerRequest,
};

use AudioPcmWorkerRequest as R;

const PACKED: [[u8; 3]; 4] = [
    [1, 2, 3],
    [0xfd, 0xfe, 0xff],
    [0, 0, 0x80],
    [0xff, 0xff, 0x7f],
];
const PADDED: [i32; 4] = [0x7f00_0001, -0x0100_0000, 0x0080_0000, -1];
const SIGNED32: [i32; 6] = [i32::MIN, i32::MAX, 0, -1, 1, 0x1234_5678];

fn failure(
    result: Result<hex_toolkit::AudioPcmStreamingCompletion, AudioPcmStreamingFailure>,
) -> AudioPcmStreamingFailure {
    match result {
        Err(failure) => failure,
        Ok(completion) => panic!("no stream was opened, got {completion:?}"),
    }
}

/// One typed request per streaming contract, with its worker format, access and frame count.
fn cases() -> Vec<(AudioPcmDirection, AudioPcmFormat, AudioPcmAccess, R, usize)> {
    vec![
        (
            AudioPcmDirection::Playback,
            AudioPcmFormat::Signed32Le,
            AudioPcmAccess::RwInterleaved,
            R::WriteInteger32(SIGNED32.to_vec()),
            3,
        ),
        (
            AudioPcmDirection::Capture,
            AudioPcmFormat::Signed32Le,
            AudioPcmAccess::RwInterleaved,
            R::ReadInteger32(SIGNED32.to_vec()),
            3,
        ),
        (
            AudioPcmDirection::Playback,
            AudioPcmFormat::Signed24PackedLe,
            AudioPcmAccess::RwInterleaved,
            R::WritePacked24(PACKED.to_vec()),
            2,
        ),
        (
            AudioPcmDirection::Capture,
            AudioPcmFormat::Signed24Le,
            AudioPcmAccess::RwInterleaved,
            R::ReadPadded24(PADDED.to_vec()),
            2,
        ),
        (
            AudioPcmDirection::Playback,
            AudioPcmFormat::FloatLe,
            AudioPcmAccess::RwNonInterleaved,
            R::WriteFloatPlanar(vec![vec![0.5, -0.5, 0.25], vec![-1.0, 1.0, 0.0]]),
            3,
        ),
        (
            AudioPcmDirection::Capture,
            AudioPcmFormat::Signed24PackedLe,
            AudioPcmAccess::RwNonInterleaved,
            R::ReadPacked24Planar(vec![PACKED[..2].to_vec(), PACKED[2..].to_vec()]),
            2,
        ),
    ]
}

/// The request's samples as text, so any typed vector can be compared after a round trip.
fn shown(request: &R) -> String {
    format!("{request:?}")
}

#[test]
fn queued_streaming_cancellation_returns_each_typed_vector_with_unexecuted_counts() {
    for (direction, format, access, request, frames) in cases() {
        let gated = gated_worker(direction, format, access, &STEREO, FactoryEnd::Refuse);
        let expected = shown(&request);
        let mut future = gated.worker.submit_streaming(request).unwrap();
        assert_eq!(gated.worker.status().queued, 1, "{expected}");
        assert_eq!(future.cancel(), AudioPcmStreamingCancellation::Queued);
        assert_eq!(
            future.cancel(),
            AudioPcmStreamingCancellation::AlreadyRequestedOrComplete,
            "cancellation latches once"
        );
        assert_eq!(
            gated.worker.status().outstanding,
            0,
            "the queued request was withdrawn"
        );
        let ended = failure(wait(&mut future));
        assert_eq!(ended.progress.requested_frames, frames, "{expected}");
        assert_eq!(
            (
                ended.progress.confirmed_frames,
                ended.progress.validated_frames
            ),
            (0, 0),
            "{expected}: no native call ran"
        );
        assert_eq!(
            ended.progress.termination,
            AudioPcmStreamingTermination::Cancelled
        );
        match ended.source {
            AudioPcmWorkerError::Cancelled { request } => {
                assert_eq!(
                    shown(&request),
                    expected,
                    "the full original vector returns"
                )
            }
            other => panic!("expected the queued cancellation, got {other:?}"),
        }
        let again = failure(wait(&mut future));
        assert!(matches!(again.source, AudioPcmWorkerError::AlreadyTaken));
        assert_eq!(
            again.progress, ended.progress,
            "the progress snapshot is stable"
        );
        assert_eq!(
            future.cancel(),
            AudioPcmStreamingCancellation::AlreadyRequestedOrComplete
        );
        gated.finish();
    }
    assert_no_sound_node();
}

#[test]
fn streaming_shutdown_failure_and_drop_keep_full_vectors_and_name_the_cause() {
    for (direction, format, access, request, frames) in cases() {
        let gated = gated_worker(direction, format, access, &STEREO, FactoryEnd::Refuse);
        let expected = shown(&request);
        let mut failed = gated.worker.submit_streaming(request).unwrap();
        let empty = match direction {
            AudioPcmDirection::Playback => R::WriteInteger32(Vec::new()),
            AudioPcmDirection::Capture => R::ReadInteger32(Vec::new()),
        };
        let dropped = gated.worker.submit_streaming(empty);
        if format == AudioPcmFormat::Signed32Le {
            let dropped = dropped.expect("a zero-frame typed vector is admitted");
            assert_eq!(gated.worker.status().queued, 2);
            drop(dropped);
            assert_eq!(
                gated.worker.status().queued,
                1,
                "dropping withdraws the request"
            );
        } else {
            let (back, reason) = dropped.err().unwrap().into_parts();
            assert!(
                matches!(reason, AudioPcmRejection::WrongFormat),
                "{reason:?}"
            );
            assert!(shown(&back).contains("Integer32"));
        }
        gated.await_factory();
        gated.release();
        let ended = failure(wait(&mut failed));
        assert_eq!(ended.progress.requested_frames, frames);
        assert_eq!(ended.progress.confirmed_frames, 0);
        assert_eq!(
            ended.progress.termination,
            AudioPcmStreamingTermination::WorkerFailure,
            "{expected}"
        );
        match ended.source {
            AudioPcmWorkerError::InitializationFailed { request, .. } => {
                assert_eq!(shown(&request), expected)
            }
            other => panic!("expected the initialization failure, got {other:?}"),
        }
        assert_eq!(
            failed.cancel(),
            AudioPcmStreamingCancellation::AlreadyRequestedOrComplete
        );
        gated.finish();
    }

    let gated = gated_worker(
        AudioPcmDirection::Capture,
        AudioPcmFormat::Signed32Le,
        AudioPcmAccess::RwInterleaved,
        &STEREO,
        FactoryEnd::Refuse,
    );
    let (back, reason) = gated
        .worker
        .submit_streaming(R::ReadInteger32(vec![7; 3]))
        .err()
        .unwrap()
        .into_parts();
    assert!(
        matches!(reason, AudioPcmRejection::InvalidBuffer),
        "partial frames refuse"
    );
    assert!(matches!(back, R::ReadInteger32(samples) if samples == [7; 3]));
    let (back, reason) = gated
        .worker
        .submit_streaming(R::Delay)
        .err()
        .unwrap()
        .into_parts();
    assert!(matches!(reason, AudioPcmRejection::NotSampleRequest));
    assert!(matches!(back, R::Delay));
    let mut shut = gated
        .worker
        .submit_streaming(R::ReadInteger32(SIGNED32.to_vec()))
        .unwrap();
    gated.worker.request_shutdown();
    let ended = failure(wait(&mut shut));
    assert_eq!(
        ended.progress.termination,
        AudioPcmStreamingTermination::Cancelled
    );
    assert!(matches!(
        ended.source,
        AudioPcmWorkerError::Cancelled { request: R::ReadInteger32(samples) } if samples == SIGNED32
    ));
    let (_, reason) = gated
        .worker
        .submit_streaming(R::ReadInteger32(SIGNED32.to_vec()))
        .err()
        .unwrap()
        .into_parts();
    assert!(matches!(reason, AudioPcmRejection::Closed));
    gated.finish();
    assert_no_sound_node();
}
