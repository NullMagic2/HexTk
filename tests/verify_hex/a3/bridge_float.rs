//! Module: hex_toolkit.tests.verify_hex.a3.bridge_float
//! Purpose: Prove the continuous FLOAT_LE ring bridge against the fake kernel: batch submission,
//! processing provenance, terminal suffix recovery, capture gating, EOF and lifecycle stops.
//! Created: 2026-11-25
//! Architecture: A worker on a fake endpoint is brought to Running explicitly; the bridge is
//! polled on the test thread while the fake clock advances one period at a time. Assertions
//! compare the fake's byte logs and call log with the bridge's progress and typed recovery.

use crate::fake_alsa::abi::{EAGAIN, PCM_READI, PCM_STATUS, PCM_WRITEI};
use crate::fake_alsa::harness::{assert_clean_process, eventually};
use crate::hex_a3_support::{
    BUFFER, CHANNELS, PERIOD, STEREO, SWAPPED, after_prefill, drive, drive_with, finish,
    float_bytes, floats, last_errno, pcm, plan, poll_once, poll_until, refused, running, signal,
    successes, tick,
};
use hex_toolkit::{
    AudioPcmBridgeCompletion, AudioPcmBridgeCreateReason, AudioPcmBridgeEndpoint,
    AudioPcmBridgeFailure, AudioPcmBridgeFailureCause, AudioPcmBridgeFuture, AudioPcmBridgeStop,
    AudioPcmBridgeStorage, AudioPcmDirection, AudioPcmError, AudioPcmFormat, AudioPcmRejection,
    AudioPcmStreamingTermination, AudioPcmTransfer, AudioPcmWorkerReply, PcmUnderflow, Volume,
    pcm_notified_stream,
};

const RING: usize = 256;
const BATCH: usize = 96;
const PUSHED: usize = 200;
const HALF: f32 = 0.5;
const CAPTURE_RING: usize = 128;
const CAPTURE_BATCH: usize = 64;
const FLOAT_BYTES: usize = 4;
const POISON_FRAME: usize = 10;

type BridgeResult = Result<AudioPcmBridgeCompletion, AudioPcmBridgeFailure>;

fn completed(result: BridgeResult) -> AudioPcmBridgeCompletion {
    result.unwrap_or_else(|failure| panic!("expected completion, got {failure:?}"))
}

fn failed(
    result: BridgeResult,
) -> (
    AudioPcmBridgeFailureCause,
    hex_toolkit::AudioPcmBridgeRecovery,
) {
    match result {
        Err(AudioPcmBridgeFailure::Failed { cause, recovery }) => (cause, recovery),
        other => panic!("expected failure, got {other:?}"),
    }
}

fn requested_frames(detail: &str) -> usize {
    detail
        .split(' ')
        .next()
        .and_then(|frames| frames.parse().ok())
        .expect("transfer detail starts with the requested frame count")
}

fn native_completion(
    storage: Option<AudioPcmBridgeStorage>,
) -> hex_toolkit::AudioPcmStreamingCompletion {
    match storage {
        Some(AudioPcmBridgeStorage::NativeCompletion(completion)) => completion,
        other => panic!("expected native completion storage, got {other:?}"),
    }
}

#[test]
fn playback_bridge_submits_bounded_batches_and_drains_on_producer_closure() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let (mut producer, consumer) = pcm_notified_stream(&STEREO, RING).unwrap();
    let samples = signal(PUSHED, 0);
    assert_eq!(producer.push_interleaved(&samples), Ok(PUSHED));
    drop(producer);
    let mut bridge =
        AudioPcmBridgeFuture::new(&worker, AudioPcmBridgeEndpoint::Playback(consumer), BATCH)
            .unwrap();
    pcm.clear_calls();
    let mut most_outstanding = 0;
    let completion = completed(drive_with(&mut bridge, || {
        most_outstanding = most_outstanding.max(worker.status().outstanding);
        tick(&pcm);
    }));
    assert_eq!(
        completion.reason,
        AudioPcmBridgeStop::PlaybackProducerDrained
    );
    assert!(most_outstanding <= 1, "one native request at a time");
    let progress = completion.recovery.progress;
    let batches = PUSHED.div_ceil(BATCH) as u64;
    assert_eq!(
        (
            progress.playback_frames_dequeued,
            progress.native_frames_confirmed,
            progress.native_frames_validated,
            progress.completed_batches,
            progress.processing_frames,
            progress.capture_frames_published
        ),
        (PUSHED as u64, PUSHED as u64, PUSHED as u64, batches, 0, 0)
    );
    assert_eq!(floats(&after_prefill(&pcm, FLOAT_BYTES)), samples);
    let calls = pcm.calls();
    assert!(
        calls
            .iter()
            .filter(|call| call.command == PCM_WRITEI)
            .all(|call| requested_frames(&call.detail) <= BATCH),
        "no native request exceeds one batch"
    );
    assert_eq!(
        calls
            .iter()
            .filter(|call| call.command == PCM_STATUS)
            .count() as u64,
        batches,
        "each batch starts with its own Running preflight"
    );
    assert!(completion.recovery.storage.is_none());
    assert_eq!(completion.recovery.pending_frames, 0);
    assert!(completion.recovery.plan.is_none());
    let AudioPcmBridgeEndpoint::Playback(consumer) = completion.recovery.endpoint else {
        panic!("playback endpoint returns");
    };
    assert_eq!(consumer.stats().frames_read, PUSHED as u64);
    assert!(matches!(
        poll_once(&mut bridge),
        std::task::Poll::Ready(Err(AudioPcmBridgeFailure::AlreadyTaken))
    ));
    finish(worker);
    assert_clean_process();
}

#[test]
fn playback_plan_attenuates_each_batch_once_and_counts_processed_frames() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let (mut producer, consumer) = pcm_notified_stream(&STEREO, RING).unwrap();
    let samples = signal(PUSHED, 3);
    producer.push_interleaved(&samples).unwrap();
    drop(producer);
    let mut bridge =
        AudioPcmBridgeFuture::new(&worker, AudioPcmBridgeEndpoint::Playback(consumer), BATCH)
            .unwrap();
    assert!(
        bridge
            .replace_processing_plan(Some(plan(HALF)))
            .unwrap()
            .is_none()
    );
    let completion = completed(drive(&mut bridge, &pcm));
    let expected: Vec<f32> = samples.iter().map(|sample| sample * HALF).collect();
    assert_eq!(floats(&after_prefill(&pcm, FLOAT_BYTES)), expected);
    let progress = completion.recovery.progress;
    assert_eq!(progress.processing_frames, PUSHED as u64);
    assert_eq!(progress.native_frames_confirmed, PUSHED as u64);
    assert_eq!(
        completion.recovery.plan.unwrap().master_volume(),
        Volume::new(HALF).unwrap()
    );
    finish(worker);
    assert_clean_process();
}

#[test]
fn playback_xrun_mid_batch_keeps_raw_samples_and_the_unaccepted_suffix() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let (mut producer, consumer) = pcm_notified_stream(&STEREO, RING).unwrap();
    let samples = signal(BATCH, 1);
    producer.push_interleaved(&samples).unwrap();
    let mut bridge =
        AudioPcmBridgeFuture::new(&worker, AudioPcmBridgeEndpoint::Playback(consumer), BATCH)
            .unwrap();
    bridge.replace_processing_plan(Some(plan(HALF))).unwrap();
    assert!(poll_until(
        &mut bridge,
        || {},
        |_| last_errno(&pcm, PCM_WRITEI) == Some(Some(EAGAIN)) && successes(&pcm, PCM_WRITEI) == 1
    ));
    pcm.advance(PERIOD as u64);
    assert!(poll_until(
        &mut bridge,
        || {},
        |_| successes(&pcm, PCM_WRITEI) == 2
    ));
    pcm.force_xrun().unwrap();
    let (cause, recovery) = failed(drive_with(&mut bridge, || {}));
    assert!(matches!(cause, AudioPcmBridgeFailureCause::NativeBoundary));
    assert_eq!(
        recovery.buffer, samples,
        "raw dequeued samples, never the processed copy"
    );
    assert_eq!(
        (recovery.pending_offset_frames, recovery.pending_frames),
        (PERIOD, BATCH - PERIOD)
    );
    assert_eq!(recovery.progress.processing_frames, BATCH as u64);
    assert_eq!(recovery.progress.native_frames_confirmed, PERIOD as u64);
    assert!(recovery.plan.is_some(), "the selected plan returns");
    let native = native_completion(recovery.storage);
    assert_eq!(native.progress.confirmed_frames, PERIOD);
    assert_eq!(
        native.progress.termination,
        AudioPcmStreamingTermination::NativeBoundary
    );
    let AudioPcmWorkerReply::FloatTransferred {
        buffer, outcome, ..
    } = native.reply
    else {
        panic!("float reply");
    };
    assert_eq!(outcome.unwrap(), AudioPcmTransfer::Xrun);
    let processed: Vec<f32> = samples.iter().map(|sample| sample * HALF).collect();
    assert_eq!(
        buffer, processed,
        "the native request carried processed samples"
    );
    assert_eq!(
        floats(&after_prefill(&pcm, FLOAT_BYTES)),
        processed[..PERIOD * CHANNELS]
    );
    finish(worker);
    assert_clean_process();
}

#[test]
fn capture_bridge_publishes_validated_prefixes_and_ring_capacity_gates_reads() {
    let pcm = pcm(AudioPcmDirection::Capture);
    let source = signal(BUFFER, 2);
    pcm.push_capture(&float_bytes(&source));
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let (producer, mut consumer) = pcm_notified_stream(&STEREO, CAPTURE_RING).unwrap();
    let mut bridge = AudioPcmBridgeFuture::new(
        &worker,
        AudioPcmBridgeEndpoint::Capture(producer),
        CAPTURE_BATCH,
    )
    .unwrap();
    pcm.advance(CAPTURE_RING as u64);
    assert!(poll_until(
        &mut bridge,
        || {},
        |bridge| successes(&pcm, PCM_READI) == 2
            && bridge.progress().capture_frames_published == CAPTURE_RING as u64
    ));
    pcm.advance(CAPTURE_BATCH as u64);
    assert!(poll_once(&mut bridge).is_pending());
    assert!(poll_once(&mut bridge).is_pending());
    assert_eq!(
        successes(&pcm, PCM_READI),
        2,
        "a full ring admits no further native read"
    );
    let mut output = vec![0.0; CAPTURE_RING * CHANNELS];
    let read = consumer
        .pop_interleaved(&mut output, PcmUnderflow::LeaveUnfilled)
        .unwrap();
    assert_eq!(read.frames_read, CAPTURE_RING);
    assert_eq!(output, source[..CAPTURE_RING * CHANNELS]);
    assert!(poll_until(
        &mut bridge,
        || {},
        |_| last_errno(&pcm, PCM_READI) == Some(Some(EAGAIN))
    ));
    assert_eq!(
        bridge.progress().capture_frames_published,
        (CAPTURE_RING + CAPTURE_BATCH) as u64
    );
    drop(consumer);
    let completion = completed(drive_with(&mut bridge, || {}));
    assert_eq!(completion.reason, AudioPcmBridgeStop::CaptureConsumerClosed);
    let native = native_completion(completion.recovery.storage);
    assert_eq!(
        native.progress.termination,
        AudioPcmStreamingTermination::Cancelled,
        "closure cancelled the waiting batch"
    );
    assert_eq!(native.progress.confirmed_frames, 0);
    assert!(matches!(
        completion.recovery.endpoint,
        AudioPcmBridgeEndpoint::Capture(_)
    ));
    finish(worker);
    assert_clean_process();
}

#[test]
fn capture_end_cancels_the_waiting_read_and_publishes_its_prefix_once() {
    let pcm = pcm(AudioPcmDirection::Capture);
    let source = signal(BUFFER, 4);
    pcm.push_capture(&float_bytes(&source));
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let (producer, mut consumer) = pcm_notified_stream(&STEREO, RING).unwrap();
    let mut bridge =
        AudioPcmBridgeFuture::new(&worker, AudioPcmBridgeEndpoint::Capture(producer), BATCH)
            .unwrap();
    let end = bridge.capture_input_end().expect("capture EOF control");
    pcm.advance(PERIOD as u64);
    assert!(poll_until(
        &mut bridge,
        || {},
        |_| successes(&pcm, PCM_READI) == 1
    ));
    assert!(end.finish(), "first EOF request");
    assert!(!end.finish(), "EOF latches once");
    let completion = completed(drive_with(&mut bridge, || {}));
    assert_eq!(completion.reason, AudioPcmBridgeStop::CaptureInputEnded);
    assert_eq!(
        completion.recovery.progress.capture_frames_published,
        PERIOD as u64
    );
    assert_eq!(
        completion.recovery.progress.native_frames_validated,
        PERIOD as u64
    );
    assert!(
        bridge.capture_input_end().is_none(),
        "finished bridge has no EOF control"
    );
    let mut output = vec![0.0; RING * CHANNELS];
    let read = consumer
        .pop_interleaved(&mut output, PcmUnderflow::LeaveUnfilled)
        .unwrap();
    assert_eq!(read.frames_read, PERIOD);
    assert_eq!(output[..PERIOD * CHANNELS], source[..PERIOD * CHANNELS]);
    assert_eq!(successes(&pcm, PCM_READI), 1, "no reread after EOF");
    finish(worker);
    assert_clean_process();
}

#[test]
fn capture_invalid_float_content_stops_with_the_validated_prefix_processed_once() {
    let pcm = pcm(AudioPcmDirection::Capture);
    let mut source = signal(BUFFER, 5);
    source[(PERIOD + POISON_FRAME) * CHANNELS] = f32::NAN;
    pcm.push_capture(&float_bytes(&source));
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let (producer, consumer) = pcm_notified_stream(&STEREO, RING).unwrap();
    let mut bridge = AudioPcmBridgeFuture::new(
        &worker,
        AudioPcmBridgeEndpoint::Capture(producer),
        2 * PERIOD,
    )
    .unwrap();
    bridge.replace_processing_plan(Some(plan(HALF))).unwrap();
    let (cause, recovery) = failed(drive(&mut bridge, &pcm));
    assert!(matches!(cause, AudioPcmBridgeFailureCause::NativeBoundary));
    assert_eq!(recovery.progress.native_frames_confirmed, 2 * PERIOD as u64);
    assert_eq!(recovery.progress.native_frames_validated, PERIOD as u64);
    assert_eq!(recovery.progress.capture_frames_published, 0);
    assert_eq!(recovery.progress.processing_frames, PERIOD as u64);
    assert_eq!(
        recovery.buffer,
        source[..PERIOD * CHANNELS],
        "only the validated prefix, decoded and unprocessed"
    );
    assert_eq!(
        (recovery.pending_offset_frames, recovery.pending_frames),
        (0, PERIOD)
    );
    let native = native_completion(recovery.storage);
    let AudioPcmWorkerReply::FloatTransferred {
        buffer, outcome, ..
    } = native.reply
    else {
        panic!("float capture reply");
    };
    assert!(matches!(
        outcome,
        Err(AudioPcmError::InvalidCapturedSamples { frames_transferred }) if frames_transferred == PERIOD
    ));
    assert!(
        buffer[(PERIOD + POISON_FRAME) * CHANNELS].is_nan(),
        "the original native storage keeps the invalid suffix"
    );
    assert_eq!(consumer.stats().frames_read, 0);
    finish(worker);
    assert_clean_process();
}

#[test]
fn cancellation_shutdown_and_closed_admission_end_bridges_with_owned_diagnostics() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let (mut producer, consumer) = pcm_notified_stream(&STEREO, RING).unwrap();
    producer.push_interleaved(&signal(BATCH, 0)).unwrap();
    let mut bridge =
        AudioPcmBridgeFuture::new(&worker, AudioPcmBridgeEndpoint::Playback(consumer), BATCH)
            .unwrap();
    let cancellation = bridge.cancellation();
    assert!(poll_until(
        &mut bridge,
        || {},
        |_| last_errno(&pcm, PCM_WRITEI) == Some(Some(EAGAIN)) && successes(&pcm, PCM_WRITEI) == 1
    ));
    assert!(cancellation.cancel());
    assert!(!cancellation.cancel());
    let completion = completed(drive_with(&mut bridge, || {}));
    assert_eq!(completion.reason, AudioPcmBridgeStop::Cancelled);
    assert_eq!(
        (
            completion.recovery.pending_offset_frames,
            completion.recovery.pending_frames
        ),
        (0, BATCH)
    );
    let native = native_completion(completion.recovery.storage);
    assert_eq!(
        native.progress.termination,
        AudioPcmStreamingTermination::Cancelled
    );
    let AudioPcmBridgeEndpoint::Playback(consumer) = completion.recovery.endpoint else {
        panic!("playback endpoint");
    };
    let mut second =
        AudioPcmBridgeFuture::new(&worker, AudioPcmBridgeEndpoint::Playback(consumer), BATCH)
            .unwrap();
    producer.push_interleaved(&signal(BATCH, 0)).unwrap();
    assert!(poll_until(
        &mut second,
        || {},
        |_| {
            pcm.calls()
                .iter()
                .filter(|call| call.command == PCM_WRITEI && call.errno == Some(EAGAIN))
                .count()
                == 2
        }
    ));
    worker.request_shutdown();
    let (cause, recovery) = failed(drive_with(&mut second, || {}));
    assert!(matches!(cause, AudioPcmBridgeFailureCause::NativeBoundary));
    let native = native_completion(recovery.storage);
    assert_eq!(
        native.progress.termination,
        AudioPcmStreamingTermination::WorkerStopped
    );
    let AudioPcmBridgeEndpoint::Playback(consumer) = recovery.endpoint else {
        panic!("playback endpoint");
    };
    let mut third =
        AudioPcmBridgeFuture::new(&worker, AudioPcmBridgeEndpoint::Playback(consumer), BATCH)
            .unwrap();
    let (cause, recovery) = failed(drive_with(&mut third, || {}));
    assert!(matches!(
        cause,
        AudioPcmBridgeFailureCause::InitialAdmission(ref error)
            if matches!(error.reason(), AudioPcmRejection::Closed)
    ));
    assert!(recovery.storage.is_none());
    assert_eq!(recovery.progress, Default::default());
    assert!(eventually(|| worker.try_join() == Ok(true)));
    assert_clean_process();
}

#[test]
fn mismatched_native_configuration_refuses_before_any_ring_or_sample_access() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let (mut producer, consumer) = pcm_notified_stream(&SWAPPED, RING).unwrap();
    producer.push_interleaved(&signal(BATCH, 0)).unwrap();
    let mut bridge =
        AudioPcmBridgeFuture::new(&worker, AudioPcmBridgeEndpoint::Playback(consumer), BATCH)
            .unwrap();
    pcm.clear_calls();
    let (cause, recovery) = failed(drive_with(&mut bridge, || {}));
    assert!(matches!(
        cause,
        AudioPcmBridgeFailureCause::ConfigurationMismatch
    ));
    assert!(pcm.calls().is_empty(), "Info is cached; no native call ran");
    let AudioPcmBridgeEndpoint::Playback(consumer) = recovery.endpoint else {
        panic!("playback endpoint");
    };
    assert_eq!(consumer.stats().frames_read, 0, "the ring was never read");
    let rejection = refused(AudioPcmBridgeFuture::with_format(
        &worker,
        AudioPcmBridgeEndpoint::Playback(consumer),
        BATCH,
        AudioPcmFormat::Signed16Le,
        false,
    ));
    assert!(matches!(
        rejection.reason,
        AudioPcmBridgeCreateReason::Worker(AudioPcmRejection::WrongFormat)
    ));
    let rejection = refused(AudioPcmBridgeFuture::with_format(
        &worker,
        rejection.endpoint,
        BATCH,
        AudioPcmFormat::FloatLe,
        true,
    ));
    assert!(matches!(
        rejection.reason,
        AudioPcmBridgeCreateReason::Worker(AudioPcmRejection::WrongAccess)
    ));
    let rejection = refused(AudioPcmBridgeFuture::new(
        &worker,
        rejection.endpoint,
        RING + 1,
    ));
    assert!(matches!(
        rejection.reason,
        AudioPcmBridgeCreateReason::InvalidBatch
    ));
    assert!(
        pcm.calls().is_empty(),
        "construction refusals reach no native call"
    );
    finish(worker);
    assert_clean_process();
}
