//! Module: hex_toolkit.tests.verify_hex.a3.bridge_ramp
//! Purpose: Prove bridge gain ramps on real native batches: previews, confirmed-prefix commits,
//! retargeting at batch selection, retirement on partial transfers and capture publication.
//! Created: 2026-11-25
//! Architecture: Float bridges on fake endpoints with an installed plan and ramp; the clock and
//! xruns are driven from the test. Expected gains are recomputed with the documented linear
//! interpolation (start plus difference times completed over duration, exact at the end).

use crate::fake_alsa::abi::{EAGAIN, PCM_READI, PCM_WRITEI};
use crate::fake_alsa::harness::assert_clean_process;
use crate::hex_a3_support::{
    BUFFER, CHANNELS, PERIOD, STEREO, after_prefill, drive, drive_with, finish, float_bytes,
    floats, last_errno, pcm, plan, poll_until, running, signal, successes, tick,
};
use hex_toolkit::{
    AudioPcmBridgeCompletion, AudioPcmBridgeEndpoint, AudioPcmBridgeFailure,
    AudioPcmBridgeFailureCause, AudioPcmBridgeFuture, AudioPcmBridgeProcessingPlanReason,
    AudioPcmBridgeRecovery, AudioPcmBridgeStop, AudioPcmBridgeStorage, AudioPcmDirection,
    AudioPcmFormat, AudioPcmStreamingTermination, AudioPcmWorkerReply, PcmRampSnapshot,
    PcmUnderflow, pcm_notified_stream,
};

const RING: usize = 256;
const UNITY: f32 = 1.0;
const HALF: f32 = 0.5;
const QUARTER: f32 = 0.25;
const SHORT_RAMP: u64 = 128;
const LONG_RAMP: u64 = 256;
const PUSHED: usize = 192;
const FLOAT_BYTES: usize = 4;
const CAPTURE_RING: usize = 64;
const CAPTURE_BATCH: usize = 32;

/// Gain after completed of duration frames, as the ramp processor interpolates it.
fn ramp_gain(start: f64, target: f64, completed: u64, duration: u64) -> f64 {
    if completed >= duration {
        return target;
    }
    let fraction = completed as f64 / duration as f64;
    (start + (target - start) * fraction).clamp(start.min(target), start.max(target))
}

fn at_gain(sample: f32, gain: f64) -> f32 {
    if gain == 1.0 {
        sample
    } else {
        (f64::from(sample) * gain) as f32
    }
}

/// Raw frames rendered with the gain of their 1-based frame index along one ramp.
fn ramped(raw: &[f32], start: f64, target: f64, first: u64, duration: u64) -> Vec<f32> {
    raw.chunks_exact(CHANNELS)
        .enumerate()
        .flat_map(|(index, frame)| {
            let gain = ramp_gain(start, target, first + index as u64 + 1, duration);
            frame.iter().map(move |sample| at_gain(*sample, gain))
        })
        .collect()
}

fn completed(
    result: Result<AudioPcmBridgeCompletion, AudioPcmBridgeFailure>,
) -> AudioPcmBridgeCompletion {
    result.unwrap_or_else(|failure| panic!("expected completion, got {failure:?}"))
}

fn failed(
    result: Result<AudioPcmBridgeCompletion, AudioPcmBridgeFailure>,
) -> (AudioPcmBridgeFailureCause, AudioPcmBridgeRecovery) {
    match result {
        Err(AudioPcmBridgeFailure::Failed { cause, recovery }) => (cause, recovery),
        other => panic!("expected failure, got {other:?}"),
    }
}

fn snapshot(bridge: &AudioPcmBridgeFuture) -> PcmRampSnapshot {
    bridge.ramp_snapshot().expect("ramp installed")
}

fn ramp_bridge(
    worker: &hex_toolkit::AudioPcmWorker,
    endpoint: AudioPcmBridgeEndpoint,
    batch: usize,
    initial: f32,
    target: f32,
    duration: u64,
) -> AudioPcmBridgeFuture {
    let mut bridge = AudioPcmBridgeFuture::new(worker, endpoint, batch).unwrap();
    bridge.replace_processing_plan(Some(plan(initial))).unwrap();
    bridge.enable_ramp(duration).unwrap();
    bridge.replace_processing_plan(Some(plan(target))).unwrap();
    bridge
}

#[test]
fn playback_ramp_previews_each_batch_and_commits_only_accepted_frames() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let (mut producer, consumer) = pcm_notified_stream(&STEREO, RING).unwrap();
    let raw = signal(PUSHED, 7);
    producer.push_interleaved(&raw).unwrap();
    drop(producer);
    let mut bridge = ramp_bridge(
        &worker,
        AudioPcmBridgeEndpoint::Playback(consumer),
        PERIOD,
        UNITY,
        HALF,
        SHORT_RAMP,
    );
    assert!(poll_until(
        &mut bridge,
        || {},
        |_| last_errno(&pcm, PCM_WRITEI) == Some(Some(EAGAIN))
    ));
    let pending = snapshot(&bridge);
    assert_eq!(
        (pending.completed_frames(), pending.current_gains()),
        (0, &[1.0, 1.0][..]),
        "a previewed but unaccepted batch commits nothing"
    );
    assert_eq!(pending.target_plan().master_volume().value(), HALF);
    let completion = completed(drive(&mut bridge, &pcm));
    assert_eq!(
        completion.reason,
        AudioPcmBridgeStop::PlaybackProducerDrained
    );
    let expected = ramped(&raw, 1.0, f64::from(HALF), 0, SHORT_RAMP);
    assert_eq!(floats(&after_prefill(&pcm, FLOAT_BYTES)), expected);
    let ramp = completion.recovery.ramp.expect("ramp returns").snapshot();
    assert_eq!(ramp.completed_frames(), SHORT_RAMP);
    assert_eq!(ramp.start_gains(), &[1.0, 1.0]);
    assert_eq!(ramp.current_gains(), &[0.5, 0.5]);
    assert!(!ramp.is_active());
    assert_eq!(
        completion.recovery.progress.processing_frames,
        PUSHED as u64
    );
    finish(worker);
    assert_clean_process();
}

#[test]
fn playback_ramp_partial_xrun_retires_at_the_confirmed_prefix_without_rollback() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let (mut producer, consumer) = pcm_notified_stream(&STEREO, RING).unwrap();
    let raw = signal(2 * PERIOD, 9);
    producer.push_interleaved(&raw).unwrap();
    let mut bridge = ramp_bridge(
        &worker,
        AudioPcmBridgeEndpoint::Playback(consumer),
        2 * PERIOD,
        UNITY,
        QUARTER,
        LONG_RAMP,
    );
    assert!(poll_until(
        &mut bridge,
        || {},
        |_| last_errno(&pcm, PCM_WRITEI) == Some(Some(EAGAIN))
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
    let ramp = recovery.ramp.expect("ramp returns");
    assert!(!ramp.has_pending_preview(), "the preview was retired");
    let state = ramp.snapshot();
    let gain = ramp_gain(1.0, f64::from(QUARTER), PERIOD as u64, LONG_RAMP);
    assert_eq!(state.completed_frames(), PERIOD as u64);
    assert_eq!(state.current_gains(), &[gain, gain]);
    assert_eq!(recovery.buffer, raw, "raw batch survives");
    assert_eq!(
        (recovery.pending_offset_frames, recovery.pending_frames),
        (PERIOD, PERIOD)
    );
    let previewed = ramped(&raw, 1.0, f64::from(QUARTER), 0, LONG_RAMP);
    let Some(AudioPcmBridgeStorage::NativeCompletion(native)) = recovery.storage else {
        panic!("native storage");
    };
    let AudioPcmWorkerReply::FloatTransferred { buffer, .. } = native.reply else {
        panic!("float reply");
    };
    assert_eq!(buffer, previewed, "one preview served the whole batch");
    assert_eq!(
        floats(&after_prefill(&pcm, FLOAT_BYTES)),
        previewed[..PERIOD * CHANNELS],
        "accepted samples are never rewritten"
    );
    finish(worker);
    assert_clean_process();
}

#[test]
fn identical_targets_keep_ramp_progress_and_changed_targets_restart_from_confirmed_gains() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let (mut producer, consumer) = pcm_notified_stream(&STEREO, RING).unwrap();
    let mut bridge = ramp_bridge(
        &worker,
        AudioPcmBridgeEndpoint::Playback(consumer),
        PERIOD,
        UNITY,
        QUARTER,
        LONG_RAMP,
    );
    let mut batch = |bridge: &mut AudioPcmBridgeFuture, count: u64| {
        producer.push_interleaved(&signal(PERIOD, 0)).unwrap();
        assert!(poll_until(
            bridge,
            || tick(&pcm),
            |bridge| bridge.progress().completed_batches == count
        ));
    };
    batch(&mut bridge, 1);
    assert_eq!(snapshot(&bridge).completed_frames(), PERIOD as u64);
    bridge.replace_processing_plan(Some(plan(QUARTER))).unwrap();
    batch(&mut bridge, 2);
    let held = snapshot(&bridge);
    assert_eq!(
        held.completed_frames(),
        2 * PERIOD as u64,
        "equal target keeps progress"
    );
    assert_eq!(held.start_gains(), &[1.0, 1.0]);
    let reached = ramp_gain(1.0, f64::from(QUARTER), 2 * PERIOD as u64, LONG_RAMP);
    assert_eq!(held.current_gains(), &[reached, reached]);
    bridge.replace_processing_plan(Some(plan(UNITY))).unwrap();
    batch(&mut bridge, 3);
    let restarted = snapshot(&bridge);
    assert_eq!(
        restarted.start_gains(),
        &[reached, reached],
        "retarget from confirmed gains"
    );
    assert_eq!(restarted.completed_frames(), PERIOD as u64);
    assert_eq!(restarted.target_plan().master_volume().value(), UNITY);
    let error = bridge.replace_processing_plan(None).unwrap_err();
    assert_eq!(
        error.reason,
        AudioPcmBridgeProcessingPlanReason::RampRequiresPlan
    );
    assert_eq!(
        bridge.processing_plan().unwrap().master_volume().value(),
        UNITY
    );
    bridge.cancellation().cancel();
    let completion = completed(drive_with(&mut bridge, || {}));
    assert_eq!(completion.reason, AudioPcmBridgeStop::Cancelled);
    assert_eq!(completion.recovery.progress.completed_batches, 3);
    finish(worker);
    assert_clean_process();
}

#[test]
fn capture_ramp_commits_gain_only_for_whole_published_batches() {
    let pcm = pcm(AudioPcmDirection::Capture);
    let raw = signal(BUFFER, 11);
    pcm.push_capture(&float_bytes(&raw));
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let (producer, mut consumer) = pcm_notified_stream(&STEREO, CAPTURE_RING).unwrap();
    let mut bridge = ramp_bridge(
        &worker,
        AudioPcmBridgeEndpoint::Capture(producer),
        CAPTURE_BATCH,
        UNITY,
        HALF,
        SHORT_RAMP,
    );
    pcm.advance(BUFFER as u64 / 2);
    assert!(poll_until(
        &mut bridge,
        || {},
        |bridge| bridge.progress().capture_frames_published == CAPTURE_RING as u64
    ));
    assert_eq!(snapshot(&bridge).completed_frames(), CAPTURE_RING as u64);
    assert_eq!(successes(&pcm, PCM_READI), CAPTURE_RING / CAPTURE_BATCH);
    let mut output = vec![0.0; CAPTURE_RING * CHANNELS];
    let first = consumer
        .pop_interleaved(&mut output, PcmUnderflow::LeaveUnfilled)
        .unwrap();
    assert_eq!(first.frames_read, CAPTURE_RING);
    let mut received = output.clone();
    assert!(poll_until(
        &mut bridge,
        || {},
        |bridge| bridge.progress().capture_frames_published == 2 * CAPTURE_RING as u64
    ));
    assert_eq!(snapshot(&bridge).completed_frames(), SHORT_RAMP);
    assert_eq!(snapshot(&bridge).current_gains(), &[0.5, 0.5]);
    let second = consumer
        .pop_interleaved(&mut output, PcmUnderflow::LeaveUnfilled)
        .unwrap();
    assert_eq!(second.frames_read, CAPTURE_RING);
    received.extend_from_slice(&output);
    let expected = ramped(
        &raw[..BUFFER / 2 * CHANNELS],
        1.0,
        f64::from(HALF),
        0,
        SHORT_RAMP,
    );
    assert_eq!(received, expected);
    bridge.cancellation().cancel();
    let completion = completed(drive_with(&mut bridge, || {}));
    assert_eq!(completion.reason, AudioPcmBridgeStop::Cancelled);
    finish(worker);
    assert_clean_process();
}

#[test]
fn cancelled_capture_preview_aborts_with_zero_gain_advance_and_keeps_raw_prefix() {
    let pcm = pcm(AudioPcmDirection::Capture);
    let raw = signal(BUFFER, 12);
    pcm.push_capture(&float_bytes(&raw));
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let (producer, consumer) = pcm_notified_stream(&STEREO, RING).unwrap();
    let mut bridge = ramp_bridge(
        &worker,
        AudioPcmBridgeEndpoint::Capture(producer),
        2 * PERIOD,
        UNITY,
        QUARTER,
        SHORT_RAMP,
    );
    pcm.advance(PERIOD as u64);
    assert!(poll_until(
        &mut bridge,
        || {},
        |_| successes(&pcm, PCM_READI) == 1
    ));
    assert!(bridge.cancellation().cancel());
    let completion = completed(drive_with(&mut bridge, || {}));
    assert_eq!(completion.reason, AudioPcmBridgeStop::Cancelled);
    let recovery = completion.recovery;
    let ramp = recovery.ramp.expect("ramp returns");
    assert!(!ramp.has_pending_preview());
    assert_eq!(
        ramp.snapshot().completed_frames(),
        0,
        "nothing was published"
    );
    assert_eq!(ramp.snapshot().current_gains(), &[1.0, 1.0]);
    assert_eq!(recovery.progress.capture_frames_published, 0);
    assert_eq!(recovery.progress.processing_frames, PERIOD as u64);
    assert_eq!(
        recovery.buffer,
        raw[..PERIOD * CHANNELS],
        "raw decoded prefix"
    );
    assert_eq!(
        (recovery.pending_offset_frames, recovery.pending_frames),
        (0, PERIOD)
    );
    let Some(AudioPcmBridgeStorage::NativeCompletion(native)) = recovery.storage else {
        panic!("native storage");
    };
    assert_eq!(
        native.progress.termination,
        AudioPcmStreamingTermination::Cancelled
    );
    assert_eq!(native.progress.confirmed_frames, PERIOD);
    assert_eq!(consumer.stats().frames_read, 0);
    finish(worker);
    assert_clean_process();
}

#[test]
fn capture_batches_keep_their_selected_target_while_a_replacement_waits() {
    let pcm = pcm(AudioPcmDirection::Capture);
    let raw = signal(BUFFER, 13);
    pcm.push_capture(&float_bytes(&raw));
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let (producer, mut consumer) = pcm_notified_stream(&STEREO, RING).unwrap();
    let mut bridge = ramp_bridge(
        &worker,
        AudioPcmBridgeEndpoint::Capture(producer),
        PERIOD,
        UNITY,
        UNITY,
        SHORT_RAMP,
    );
    pcm.advance(PERIOD as u64);
    assert!(poll_until(
        &mut bridge,
        || {},
        |_| last_errno(&pcm, PCM_READI) == Some(Some(EAGAIN)) && successes(&pcm, PCM_READI) == 1
    ));
    bridge.replace_processing_plan(Some(plan(HALF))).unwrap();
    pcm.advance(PERIOD as u64);
    assert!(poll_until(
        &mut bridge,
        || {},
        |bridge| bridge.progress().capture_frames_published == 2 * PERIOD as u64
    ));
    let state = snapshot(&bridge);
    assert_eq!(state.target_plan().master_volume().value(), UNITY);
    assert_eq!(
        state.current_gains(),
        &[1.0, 1.0],
        "the waiting batch kept its target"
    );
    pcm.advance(PERIOD as u64);
    assert!(poll_until(
        &mut bridge,
        || {},
        |bridge| bridge.progress().capture_frames_published == 3 * PERIOD as u64
    ));
    let state = snapshot(&bridge);
    assert_eq!(state.start_gains(), &[1.0, 1.0]);
    assert_eq!(state.completed_frames(), PERIOD as u64);
    let mut output = vec![0.0; 3 * PERIOD * CHANNELS];
    let read = consumer
        .pop_interleaved(&mut output, PcmUnderflow::LeaveUnfilled)
        .unwrap();
    assert_eq!(read.frames_read, 3 * PERIOD);
    assert_eq!(
        output[..2 * PERIOD * CHANNELS],
        raw[..2 * PERIOD * CHANNELS]
    );
    let third = ramped(
        &raw[2 * PERIOD * CHANNELS..3 * PERIOD * CHANNELS],
        1.0,
        f64::from(HALF),
        0,
        SHORT_RAMP,
    );
    assert_eq!(output[2 * PERIOD * CHANNELS..], third);
    bridge.cancellation().cancel();
    let _ = drive(&mut bridge, &pcm);
    finish(worker);
    assert_clean_process();
}
