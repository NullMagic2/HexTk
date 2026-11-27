//! Module: hex_toolkit.tests.verify_hex.a3.streaming
//! Purpose: Prove readiness-driven worker streaming on fake endpoints: the Running preflight,
//! whole-frame suffix calls, cancellation and shutdown interrupts, native terminations,
//! confirmed versus validated accounting, every sample layout and owned planar dispatch.
//! Created: 2026-11-25
//! Architecture: Streaming futures are polled on the test thread while the worker blocks in
//! poll() on the fake readiness socket; the test moves the fake clock or injects state changes
//! and compares the worker's progress with the fake's call log and byte logs.

use crate::fake_alsa::abi::{EAGAIN, EINVAL, PCM_READI, PCM_STATUS, PCM_WRITEI, PCM_WRITEN};
use crate::fake_alsa::harness::{assert_clean_process, block_on, open_descriptors};
use crate::fake_alsa::{FakeFault, FakePcm, FakeRepeat};
use crate::hex_a3_support::{
    BUFFER, CHANNELS, PERIOD, drive, drive_with, finish, float_bytes, i32_bytes, last_errno, pcm,
    poll_until, reply, run, running, signal, successes, worker,
};
use hex_toolkit::{
    AudioPcmAccess, AudioPcmDirection, AudioPcmError, AudioPcmFormat, AudioPcmRejection,
    AudioPcmState, AudioPcmStreamingCancellation, AudioPcmStreamingTermination, AudioPcmTransfer,
    AudioPcmWorkerError, AudioPcmWorkerReply, AudioPcmWorkerRequest,
};

const STREAMED: usize = 3 * PERIOD;
const POISON_FRAME: usize = PERIOD + 7;
const PACKED_STEP: u8 = 3;
/// Distinct packed and padded words for the layout scenario.
const PACKED_CYCLE: usize = 7;
const PADDED_OFFSET: i32 = 64;

fn requested_frames(detail: &str) -> usize {
    detail
        .split(' ')
        .next()
        .and_then(|frames| frames.parse().ok())
        .expect("transfer detail")
}

/// Frames a logged transfer accepted, None when it failed.
fn accepted_frames(detail: &str) -> Option<usize> {
    detail
        .split("Ok(")
        .nth(1)
        .and_then(|rest| rest.split(')').next())
        .and_then(|frames| frames.parse().ok())
}

fn eagain_count(pcm: &FakePcm, command: u32) -> usize {
    pcm.calls()
        .iter()
        .filter(|call| call.command == command && call.errno == Some(EAGAIN))
        .count()
}

#[test]
fn streaming_needs_an_observed_running_state_and_never_starts_or_prepares() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = worker(&pcm, AudioPcmFormat::FloatLe, AudioPcmAccess::RwInterleaved);
    reply(&worker, AudioPcmWorkerRequest::Info);
    for prepare in [false, true] {
        if prepare {
            reply(&worker, AudioPcmWorkerRequest::Prepare);
        }
        let samples = signal(PERIOD, 1);
        let mark = pcm.calls().len();
        let failure = block_on(
            worker
                .submit_streaming(AudioPcmWorkerRequest::WriteFloat(samples.clone()))
                .unwrap(),
        )
        .unwrap_err();
        assert_eq!(
            failure.progress.termination,
            AudioPcmStreamingTermination::NativeBoundary
        );
        assert_eq!(failure.progress.confirmed_frames, 0);
        let expected = if prepare {
            AudioPcmState::Prepared
        } else {
            AudioPcmState::Setup
        };
        let AudioPcmWorkerError::Device { request, source } = failure.source else {
            panic!("device refusal");
        };
        assert!(matches!(source, AudioPcmError::InvalidState { state, .. } if state == expected));
        assert!(matches!(request, AudioPcmWorkerRequest::WriteFloat(buffer) if buffer == samples));
        let calls: Vec<u32> = pcm.calls()[mark..]
            .iter()
            .map(|call| call.command)
            .collect();
        assert_eq!(calls, [PCM_STATUS], "only the Running preflight ran");
    }
    let refused = worker
        .submit_streaming(AudioPcmWorkerRequest::Status)
        .map(drop)
        .unwrap_err();
    assert!(matches!(
        refused.reason(),
        AudioPcmRejection::NotSampleRequest
    ));
    run_started(&worker);
    let mut streaming = worker
        .submit_streaming(AudioPcmWorkerRequest::WriteFloat(signal(PERIOD, 2)))
        .unwrap();
    let completion = drive(&mut streaming, &pcm).unwrap();
    assert_eq!(
        completion.progress.termination,
        AudioPcmStreamingTermination::AllTransferred
    );
    finish(worker);
    assert_clean_process();
}

/// Prefill one silent buffer and start an already prepared playback worker.
fn run_started(worker: &hex_toolkit::AudioPcmWorker) {
    reply(
        worker,
        AudioPcmWorkerRequest::WriteFloat(vec![0.0; BUFFER * CHANNELS]),
    );
    assert!(matches!(
        reply(worker, AudioPcmWorkerRequest::Start),
        AudioPcmWorkerReply::Started
    ));
}

#[test]
fn suffix_calls_advance_once_per_confirmed_count_and_stop_on_ready_eagain() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let samples = signal(STREAMED, 3);
    let mark = pcm.calls().len();
    let mut streaming = worker
        .submit_streaming(AudioPcmWorkerRequest::WriteFloat(samples.clone()))
        .unwrap();
    let completion = drive(&mut streaming, &pcm).unwrap();
    assert_eq!(completion.progress.confirmed_frames, STREAMED);
    assert_eq!(completion.progress.validated_frames, STREAMED);
    let writes: Vec<(usize, Option<usize>)> = pcm.calls()[mark..]
        .iter()
        .filter(|call| call.command == PCM_WRITEI)
        .map(|call| {
            (
                requested_frames(&call.detail),
                accepted_frames(&call.detail),
            )
        })
        .collect();
    let mut remaining = STREAMED;
    for (index, (requested, accepted)) in writes.iter().enumerate() {
        assert_eq!(
            *requested, remaining,
            "each call submits exactly the unconfirmed suffix"
        );
        match accepted {
            Some(frames) => remaining -= frames,
            None => assert!(
                writes.get(index + 1).is_none_or(|(_, next)| next.is_some()),
                "a would-block call is followed by a readiness wait, never a spin"
            ),
        }
    }
    assert_eq!(remaining, 0);
    let AudioPcmWorkerReply::FloatTransferred {
        buffer, outcome, ..
    } = completion.reply
    else {
        panic!("float reply");
    };
    assert_eq!(buffer, samples, "the full original vector returns");
    assert_eq!(
        outcome.unwrap(),
        AudioPcmTransfer::Frames {
            frames: PERIOD,
            requested_frames: PERIOD
        },
        "the reply carries only the last suffix result"
    );
    let blocked_before = eagain_count(&pcm, PCM_WRITEI);
    let mut streaming = worker
        .submit_streaming(AudioPcmWorkerRequest::WriteFloat(signal(PERIOD, 4)))
        .unwrap();
    assert!(poll_until(
        &mut streaming,
        || {},
        |_| eagain_count(&pcm, PCM_WRITEI) == blocked_before + 1
    ));
    pcm.inject(PCM_WRITEI, FakeFault::Errno(EAGAIN), FakeRepeat::Once);
    pcm.advance(PERIOD as u64);
    let completion = drive_with(&mut streaming, || {}).unwrap();
    assert_eq!(
        completion.progress.termination,
        AudioPcmStreamingTermination::NoProgressAfterReadiness,
        "a ready descriptor that transfers nothing ends the request instead of spinning"
    );
    assert_eq!(completion.progress.confirmed_frames, 0);
    finish(worker);
    assert_clean_process();
}

#[test]
fn cancel_and_shutdown_wake_the_wait_while_committed_prefixes_stay_committed() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let baseline = open_descriptors();
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let samples = signal(2 * PERIOD, 5);
    let mut streaming = worker
        .submit_streaming(AudioPcmWorkerRequest::WriteFloat(samples.clone()))
        .unwrap();
    let queued = worker
        .submit_streaming(AudioPcmWorkerRequest::WriteFloat(signal(PERIOD, 6)))
        .unwrap();
    assert!(poll_until(
        &mut streaming,
        || {},
        |_| last_errno(&pcm, PCM_WRITEI) == Some(Some(EAGAIN))
    ));
    pcm.advance(PERIOD as u64);
    assert!(poll_until(
        &mut streaming,
        || {},
        |_| successes(&pcm, PCM_WRITEI) == 2
    ));
    assert_eq!(queued.cancel(), AudioPcmStreamingCancellation::Queued);
    let queued_failure = block_on(queued).unwrap_err();
    assert_eq!(
        queued_failure.progress.termination,
        AudioPcmStreamingTermination::Cancelled
    );
    assert!(matches!(
        queued_failure.source,
        AudioPcmWorkerError::Cancelled { .. }
    ));
    assert_eq!(
        streaming.cancel(),
        AudioPcmStreamingCancellation::StopRequested
    );
    assert_eq!(
        streaming.cancel(),
        AudioPcmStreamingCancellation::AlreadyRequestedOrComplete
    );
    let completion = drive_with(&mut streaming, || {}).unwrap();
    assert_eq!(
        completion.progress.termination,
        AudioPcmStreamingTermination::Cancelled
    );
    assert_eq!(
        completion.progress.confirmed_frames, PERIOD,
        "the prefix stays committed"
    );
    let written = &pcm.written()[BUFFER * CHANNELS * 4..];
    assert_eq!(written, float_bytes(&samples[..PERIOD * CHANNELS]));
    let mut stopped = worker
        .submit_streaming(AudioPcmWorkerRequest::WriteFloat(signal(PERIOD, 7)))
        .unwrap();
    assert!(poll_until(
        &mut stopped,
        || {},
        |_| eagain_count(&pcm, PCM_WRITEI) == 2
    ));
    worker.request_shutdown();
    let completion = drive_with(&mut stopped, || {}).unwrap();
    assert_eq!(
        completion.progress.termination,
        AudioPcmStreamingTermination::WorkerStopped
    );
    assert_eq!(block_on(worker.completion()), Ok(()));
    drop(worker);
    assert!(crate::fake_alsa::harness::eventually(|| !pcm.is_open()));
    assert_eq!(
        open_descriptors(),
        baseline,
        "interrupt sockets and readiness ends released"
    );
    assert_clean_process();
}

#[test]
fn native_boundaries_end_streaming_with_their_original_causes() {
    type Change = fn(&FakePcm);
    let cases: [(Change, AudioPcmTransfer); 3] = [
        (|pcm| pcm.force_xrun().unwrap(), AudioPcmTransfer::Xrun),
        (|pcm| pcm.suspend().unwrap(), AudioPcmTransfer::Suspended),
        (|pcm| pcm.disconnect(), AudioPcmTransfer::Disconnected),
    ];
    for (change, expected) in cases {
        let pcm = pcm(AudioPcmDirection::Playback);
        let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
        let mut streaming = worker
            .submit_streaming(AudioPcmWorkerRequest::WriteFloat(signal(2 * PERIOD, 8)))
            .unwrap();
        assert!(poll_until(
            &mut streaming,
            || {},
            |_| last_errno(&pcm, PCM_WRITEI) == Some(Some(EAGAIN))
        ));
        pcm.advance(PERIOD as u64);
        assert!(poll_until(
            &mut streaming,
            || {},
            |_| successes(&pcm, PCM_WRITEI) == 2
        ));
        change(&pcm);
        let completion = drive_with(&mut streaming, || {}).unwrap();
        assert_eq!(
            completion.progress.termination,
            AudioPcmStreamingTermination::NativeBoundary
        );
        assert_eq!(completion.progress.confirmed_frames, PERIOD);
        let AudioPcmWorkerReply::FloatTransferred { outcome, .. } = completion.reply else {
            panic!("float reply");
        };
        assert_eq!(outcome.unwrap(), expected, "no hidden recovery");
        finish(worker);
    }
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    pcm.advance(PERIOD as u64);
    pcm.inject(PCM_WRITEI, FakeFault::Errno(EINVAL), FakeRepeat::Once);
    let completion = block_on(
        worker
            .submit_streaming(AudioPcmWorkerRequest::WriteFloat(signal(PERIOD, 9)))
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        completion.progress.termination,
        AudioPcmStreamingTermination::NativeBoundary
    );
    let AudioPcmWorkerReply::FloatTransferred { outcome, .. } = completion.reply else {
        panic!("float reply");
    };
    assert!(matches!(
        outcome,
        Err(AudioPcmError::TransferIndeterminate { source }) if source.raw_os_error() == Some(EINVAL)
    ));
    finish(worker);
    assert_clean_process();
}

#[test]
fn capture_accounting_separates_confirmed_frames_from_the_validated_prefix() {
    let pcm = pcm(AudioPcmDirection::Capture);
    let mut source = signal(BUFFER, 10);
    source[POISON_FRAME * CHANNELS] = f32::NAN;
    pcm.push_capture(&float_bytes(&source));
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let mut streaming = worker
        .submit_streaming(AudioPcmWorkerRequest::ReadFloat(vec![
            0.0;
            STREAMED * CHANNELS
        ]))
        .unwrap();
    let completion = drive(&mut streaming, &pcm).unwrap();
    assert_eq!(
        completion.progress.termination,
        AudioPcmStreamingTermination::NativeBoundary
    );
    assert_eq!(completion.progress.requested_frames, STREAMED);
    assert_eq!(completion.progress.confirmed_frames, 2 * PERIOD);
    assert_eq!(completion.progress.validated_frames, PERIOD);
    let AudioPcmWorkerReply::FloatTransferred {
        buffer, outcome, ..
    } = completion.reply
    else {
        panic!("float reply");
    };
    assert_eq!(
        buffer.len(),
        STREAMED * CHANNELS,
        "the full original vector returns"
    );
    assert_eq!(buffer[..PERIOD * CHANNELS], source[..PERIOD * CHANNELS]);
    assert!(
        buffer[POISON_FRAME * CHANNELS].is_nan(),
        "the invalid block is kept as read"
    );
    assert!(matches!(
        outcome,
        Err(AudioPcmError::InvalidCapturedSamples { frames_transferred }) if frames_transferred == PERIOD
    ));
    finish(worker);
    assert_clean_process();
}

#[test]
fn every_sample_layout_streams_whole_frame_suffixes_of_its_original_storage() {
    use AudioPcmWorkerRequest as R;
    let frames = 2 * PERIOD;
    let s32: Vec<i32> = (0..frames * CHANNELS)
        .map(|index| (index as i32) << 8)
        .collect();
    let packed: Vec<[u8; 3]> = (0..frames * CHANNELS)
        .map(|index| [index as u8, PACKED_STEP, (index % PACKED_CYCLE) as u8])
        .collect();
    let padded: Vec<i32> = (0..frames * CHANNELS)
        .map(|index| index as i32 - PADDED_OFFSET)
        .collect();
    let planar: Vec<Vec<i16>> = (0..CHANNELS)
        .map(|channel| {
            (0..frames)
                .map(|frame| (frame * 2 + channel) as i16)
                .collect()
        })
        .collect();
    let cases: Vec<(AudioPcmFormat, bool, R, Vec<u8>)> = vec![
        (
            AudioPcmFormat::Signed32Le,
            false,
            R::WriteInteger32(s32.clone()),
            i32_bytes(&s32),
        ),
        (
            AudioPcmFormat::Signed24PackedLe,
            false,
            R::WritePacked24(packed.clone()),
            packed.iter().flatten().copied().collect(),
        ),
        (
            AudioPcmFormat::Signed24Le,
            false,
            R::WritePadded24(padded.clone()),
            i32_bytes(&padded),
        ),
        (
            AudioPcmFormat::Signed16Le,
            true,
            R::WriteIntegerPlanar(planar.clone()),
            (0..frames)
                .flat_map(|frame| {
                    planar
                        .iter()
                        .flat_map(move |plane| plane[frame].to_le_bytes())
                })
                .collect(),
        ),
    ];
    for (format, planar_access, request, expected) in cases {
        let pcm = pcm(AudioPcmDirection::Playback);
        let worker = running(&pcm, format, planar_access);
        let prefill = pcm.written().len();
        let mut streaming = worker.submit_streaming(request).unwrap();
        let completion = drive(&mut streaming, &pcm).unwrap();
        assert_eq!(
            completion.progress.termination,
            AudioPcmStreamingTermination::AllTransferred,
            "{format:?}"
        );
        assert_eq!(completion.progress.confirmed_frames, frames);
        assert_eq!(pcm.written()[prefill..], expected, "{format:?}");
        let command = if planar_access {
            PCM_WRITEN
        } else {
            PCM_WRITEI
        };
        assert!(
            successes(&pcm, command) > 2,
            "{format:?}: several suffix calls"
        );
        finish(worker);
    }
    let capture = pcm(AudioPcmDirection::Capture);
    capture.push_capture(&i32_bytes(&s32));
    let worker = running(&capture, AudioPcmFormat::Signed32Le, false);
    let mut streaming = worker
        .submit_streaming(R::ReadInteger32(vec![0; frames * CHANNELS]))
        .unwrap();
    let completion = drive(&mut streaming, &capture).unwrap();
    let AudioPcmWorkerReply::Integer32Transferred { buffer, .. } = completion.reply else {
        panic!("i32 capture reply");
    };
    assert_eq!(buffer, s32);
    assert!(successes(&capture, PCM_READI) >= 2);
    finish(worker);
    assert_clean_process();
}

#[test]
fn owned_planar_requests_dispatch_their_planes_without_flattening() {
    use AudioPcmWorkerRequest as R;
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = crate::hex_a3_support::worker(
        &pcm,
        AudioPcmFormat::Signed32Le,
        AudioPcmAccess::RwNonInterleaved,
    );
    run(&worker, AudioPcmFormat::Signed32Le, true);
    pcm.advance(PERIOD as u64);
    let planes = vec![vec![1i32, -2, 3], vec![-4i32, 5, -6]];
    let mark = pcm.written().len();
    let AudioPcmWorkerReply::Integer32PlanarTransferred {
        planes: returned,
        outcome,
        direction,
    } = reply(&worker, R::WriteInteger32Planar(planes.clone()))
    else {
        panic!("planar reply");
    };
    assert_eq!(direction, AudioPcmDirection::Playback);
    assert_eq!(returned, planes, "the original planes return unchanged");
    assert_eq!(
        outcome.unwrap(),
        AudioPcmTransfer::Frames {
            frames: 3,
            requested_frames: 3
        }
    );
    assert_eq!(pcm.written()[mark..], i32_bytes(&[1, -4, -2, 5, 3, -6]));
    let refused = worker
        .submit(R::WriteInteger32Planar(vec![vec![1, 2], vec![3]]))
        .map(drop)
        .unwrap_err();
    assert!(matches!(refused.reason(), AudioPcmRejection::InvalidBuffer));
    let (request, _) = refused.into_parts();
    assert!(
        matches!(request, R::WriteInteger32Planar(planes) if planes == vec![vec![1, 2], vec![3]])
    );
    let refused = worker
        .submit(R::WriteInteger32(vec![0; CHANNELS]))
        .map(drop)
        .unwrap_err();
    assert!(matches!(refused.reason(), AudioPcmRejection::WrongAccess));
    worker.request_shutdown();
    let refused = worker
        .submit(R::WriteInteger32Planar(planes.clone()))
        .map(drop)
        .unwrap_err();
    assert!(matches!(refused.reason(), AudioPcmRejection::Closed));
    assert_eq!(block_on(worker.completion()), Ok(()));
    assert_clean_process();
}
