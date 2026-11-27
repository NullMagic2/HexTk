//! Module: hex_toolkit.tests.verify_hex.a3.bridge_life
//! Purpose: Prove bridge lifecycle edges on native batches: admission closure and owner loss
//! while idle on the ring, a capture EOF whose converter tail publishes through real ring
//! backpressure, and a dropped bridge that cancels its active native batch.
//! Created: 2026-11-25
//! Architecture: Float bridges on fake endpoints; the test plays the ring consumer itself and
//! drives the worker clock, then checks the typed outcome, the fake's calls and the worker's
//! queue accounting.

use crate::fake_alsa::abi::{EAGAIN, PCM_READI, PCM_WRITEI};
use crate::fake_alsa::harness::{assert_clean_process, block_on, eventually};
use crate::hex_a3_support::{
    BUFFER, CHANNELS, PERIOD, RATE, RING_RATE, STEREO, converter, drive_with, finish, float_bytes,
    last_errno, pcm, poll_until, reply, running, signal, successes, tick,
};
use hex_toolkit::{
    AudioPcmBridgeEndpoint, AudioPcmBridgeFailure, AudioPcmBridgeFailureCause,
    AudioPcmBridgeFuture, AudioPcmBridgeStop, AudioPcmDirection, AudioPcmFormat, AudioPcmRejection,
    AudioPcmStreamingTermination, AudioPcmTransfer, AudioPcmWorkerReply, AudioPcmWorkerRequest,
    PcmResampleBlocked, PcmUnderflow, pcm_notified_stream,
};

const RING: usize = 64;
const SCRATCH_FRAMES: usize = 4_096;

#[test]
fn idle_bridges_observe_admission_closure_and_owner_loss_with_owned_endpoints() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let (mut producer, consumer) = pcm_notified_stream(&STEREO, RING).unwrap();
    producer.push_interleaved(&signal(PERIOD, 81)).unwrap();
    let mut bridge =
        AudioPcmBridgeFuture::new(&worker, AudioPcmBridgeEndpoint::Playback(consumer), PERIOD)
            .unwrap();
    assert!(poll_until(
        &mut bridge,
        || tick(&pcm),
        |bridge| bridge.progress().completed_batches == 1
    ));
    worker.request_shutdown();
    let Err(AudioPcmBridgeFailure::Failed { cause, recovery }) = drive_with(&mut bridge, || {})
    else {
        panic!("closure ends the idle bridge");
    };
    assert!(matches!(
        cause,
        AudioPcmBridgeFailureCause::AdmissionClosed(AudioPcmRejection::Closed)
    ));
    assert!(
        recovery.storage.is_none(),
        "no native batch was outstanding"
    );
    assert_eq!(recovery.progress.native_frames_confirmed, PERIOD as u64);
    assert_eq!(recovery.pending_frames, 0);
    assert_eq!(block_on(worker.completion()), Ok(()));
    drop(worker);
    let capture = crate::hex_a3_support::pcm(AudioPcmDirection::Capture);
    let worker = running(&capture, AudioPcmFormat::FloatLe, false);
    let (producer, _consumer) = pcm_notified_stream(&STEREO, RING).unwrap();
    let mut bridge =
        AudioPcmBridgeFuture::new(&worker, AudioPcmBridgeEndpoint::Capture(producer), PERIOD)
            .unwrap();
    assert!(poll_until(
        &mut bridge,
        || {},
        |_| last_errno(&capture, PCM_READI) == Some(Some(EAGAIN))
    ));
    drop(worker);
    let Err(AudioPcmBridgeFailure::Failed { cause, recovery }) = drive_with(&mut bridge, || {})
    else {
        panic!("owner loss ends the bridge");
    };
    assert!(
        matches!(cause, AudioPcmBridgeFailureCause::NativeBoundary),
        "{cause:?}"
    );
    let Some(hex_toolkit::AudioPcmBridgeStorage::NativeCompletion(native)) = recovery.storage
    else {
        panic!("the outstanding read returns");
    };
    assert_eq!(
        native.progress.termination,
        AudioPcmStreamingTermination::WorkerStopped
    );
    assert!(matches!(
        recovery.endpoint,
        AudioPcmBridgeEndpoint::Capture(_)
    ));
    assert!(
        eventually(|| !capture.is_open()),
        "the last owner's worker exits"
    );
    assert_clean_process();
}

#[test]
fn capture_eof_publishes_the_converter_tail_through_ring_backpressure() {
    let pcm = pcm(AudioPcmDirection::Capture);
    let raw = signal(BUFFER, 83);
    pcm.push_capture(&float_bytes(&raw));
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let (producer, mut consumer) = pcm_notified_stream(&STEREO, RING).unwrap();
    let mut bridge =
        AudioPcmBridgeFuture::new(&worker, AudioPcmBridgeEndpoint::Capture(producer), RING)
            .unwrap();
    bridge
        .enable_resampling(converter(RATE, RING_RATE))
        .unwrap();
    let end = bridge.capture_input_end().unwrap();
    pcm.advance(2 * PERIOD as u64);
    assert!(poll_until(
        &mut bridge,
        || {},
        |_| successes(&pcm, PCM_READI) == 2
    ));
    assert!(end.finish());
    let mut received = Vec::new();
    let mut scratch = vec![0.0; RING * CHANNELS];
    let completion = drive_with(&mut bridge, || {
        let read = consumer
            .pop_interleaved(&mut scratch, PcmUnderflow::LeaveUnfilled)
            .unwrap();
        received.extend_from_slice(&scratch[..read.frames_read * CHANNELS]);
    })
    .expect("EOF completion");
    let read = consumer
        .pop_interleaved(&mut scratch, PcmUnderflow::LeaveUnfilled)
        .unwrap();
    received.extend_from_slice(&scratch[..read.frames_read * CHANNELS]);
    assert_eq!(completion.reason, AudioPcmBridgeStop::CaptureInputEnded);
    let resampling = completion.recovery.resampling.expect("converter returns");
    assert!(resampling.input_closed);
    assert_eq!(
        resampling.side_pending_frames, 0,
        "the whole tail was published"
    );
    let mut expected_converter = converter(RATE, RING_RATE);
    let mut output = vec![0.0; SCRATCH_FRAMES * CHANNELS];
    let mut expected = Vec::new();
    let mut offset = 0;
    let input = &raw[..2 * PERIOD * CHANNELS];
    loop {
        let progress = expected_converter
            .process(&input[offset * CHANNELS..], &mut output)
            .unwrap();
        expected.extend_from_slice(&output[..progress.output_produced * CHANNELS]);
        offset += progress.input_consumed;
        if progress.blocked == PcmResampleBlocked::Input && offset * CHANNELS == input.len() {
            break;
        }
    }
    loop {
        let progress = expected_converter.finish(&mut output).unwrap();
        expected.extend_from_slice(&output[..progress.output_produced * CHANNELS]);
        if progress.blocked == PcmResampleBlocked::Finished {
            break;
        }
    }
    assert!(
        expected.len() > RING * CHANNELS,
        "more than one ring of output had to wait"
    );
    assert_eq!(received, expected, "every converted frame once, in order");
    assert_eq!(
        completion.recovery.progress.capture_frames_published,
        (expected.len() / CHANNELS) as u64
    );
    finish(worker);
    assert_clean_process();
}

#[test]
fn dropping_a_bridge_cancels_its_native_batch_and_leaves_the_worker_usable() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let (mut producer, consumer) = pcm_notified_stream(&STEREO, RING).unwrap();
    producer.push_interleaved(&signal(PERIOD, 85)).unwrap();
    let mut bridge =
        AudioPcmBridgeFuture::new(&worker, AudioPcmBridgeEndpoint::Playback(consumer), PERIOD)
            .unwrap();
    assert!(poll_until(
        &mut bridge,
        || {},
        |_| last_errno(&pcm, PCM_WRITEI) == Some(Some(EAGAIN))
    ));
    assert_eq!(worker.status().running, 1);
    drop(bridge);
    assert!(
        eventually(|| worker.status().outstanding == 0),
        "the batch was withdrawn"
    );
    let writes = successes(&pcm, PCM_WRITEI);
    pcm.advance(PERIOD as u64);
    let reply = reply(
        &worker,
        AudioPcmWorkerRequest::WriteFloat(signal(PERIOD, 86)),
    );
    let AudioPcmWorkerReply::FloatTransferred { outcome, .. } = reply else {
        panic!("float reply");
    };
    assert_eq!(
        outcome.unwrap(),
        AudioPcmTransfer::Frames {
            frames: PERIOD,
            requested_frames: PERIOD
        },
        "the freed space went to the next request, not the dropped batch"
    );
    assert_eq!(successes(&pcm, PCM_WRITEI), writes + 1);
    assert!(
        producer.writable_frames().is_err(),
        "the dropped bridge released its consumer"
    );
    finish(worker);
    assert_clean_process();
}
