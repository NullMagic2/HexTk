//! Module: hex_toolkit.tests.verify_hex.a3.mixer
//! Purpose: Prove the PCM mixer adapters against native playback on the fake kernel: finite
//! mixed and resampled playback, ongoing ring-mixer blocks with buffer return and plan swaps,
//! notified-source readiness and capacity, and controller-driven bridge plans.
//! Created: 2026-11-25
//! Architecture: Expected native samples come from an independent PcmMixer fed the same inputs
//! (mixing is deterministic), so the fake's byte log is compared exactly. The mixer bridge runs
//! with a VirtualMixer controller on a MainContext iterated by the test.

use crate::fake_alsa::abi::{EAGAIN, PCM_WRITEI};
use crate::fake_alsa::harness::assert_clean_process;
use crate::hex_a3_support::{
    BUFFER, CHANNELS, PERIOD, RATE, RING_RATE, STEREO, drive, drive_with, finish, floats,
    last_errno, pcm, poll_once, poll_until, running, signal, successes, tick,
};
use hex_toolkit::ChannelPosition::FrontCenter;
use hex_toolkit::{
    AudioBackend, AudioCard, AudioCardId, AudioCommand, AudioController, AudioPcmBridgeEndpoint,
    AudioPcmBridgeFuture, AudioPcmBridgeStop, AudioPcmDirection, AudioPcmFormat,
    AudioPcmMixAlignment, AudioPcmMixOwnedInput, AudioPcmMixPlaybackCreateReason,
    AudioPcmMixPlaybackFault, AudioPcmMixPlaybackFuture, AudioPcmMixPlaybackNative,
    AudioPcmMixResampleReason, AudioPcmMixResampleTail, AudioPcmMixerBridge,
    AudioPcmMixerBridgeBinding, AudioPcmRingPlayback, AudioPcmRingPlaybackCause,
    AudioPcmRingPlaybackError, AudioPcmRingPlaybackEvent, AudioPcmStreamingTermination,
    AudioPcmTransfer, AudioPcmWorker, AudioPcmWorkerReply, AudioSelection, ChannelPosition,
    MainContext, PcmMixInput, PcmMixOutputPolicy, PcmMixSourcePlan, PcmMixer, PcmMixingPlan,
    PcmRingMixUnderrun, PcmRingMixer, PcmRoutingMatrix, PcmUnderflow, SoundMode, VirtualMixer,
    Volume, pcm_notified_stream, pcm_stream,
};
use std::task::Poll;

const MONO: [ChannelPosition; 1] = [FrontCenter];
const IDENTITY: [f64; 4] = [1.0, 0.0, 0.0, 1.0];
const SPLIT: [f64; 2] = [1.0, -1.0];
const HALF: f32 = 0.5;
const QUARTER: f32 = 0.25;
const MIX_FRAMES: usize = 2 * PERIOD;
const MIX_START: u64 = 960;
const RESAMPLED_SOURCE_FRAMES: usize = 441;
const RESAMPLED_FRAMES: usize = 480;
const BLOCK: usize = PERIOD;
const RING_FRAMES: usize = 4 * PERIOD;
const CARD_ID: AudioCardId = AudioCardId::new(1);
/// f32 rounding of one gain multiplication stays far below this relative error.
const GAIN_TOLERANCE: f64 = 1e-6;

fn routing(input: &[ChannelPosition], coefficients: &[f64], gain: f32) -> PcmMixSourcePlan {
    PcmMixSourcePlan {
        routing: PcmRoutingMatrix::new(input, &STEREO, coefficients).unwrap(),
        gain: Volume::new(gain).unwrap(),
    }
}

fn mixing_plan(master: f32) -> PcmMixingPlan {
    PcmMixingPlan::new(
        &STEREO,
        &[
            routing(&STEREO, &IDENTITY, HALF),
            routing(&MONO, &SPLIT, 1.0),
        ],
        Volume::new(master).unwrap(),
        PcmMixOutputPolicy::ClampNormalized,
    )
    .unwrap()
}

fn mono(frames: usize, seed: usize) -> Vec<f32> {
    signal(frames, seed)
        .iter()
        .step_by(CHANNELS)
        .map(|value| value * QUARTER)
        .collect()
}

/// The deterministic mix of stereo and mono under plan, from an independent mixer.
fn reference(plan: PcmMixingPlan, stereo: &[f32], mono: &[f32]) -> Vec<f32> {
    let frames = mono.len();
    let mut mixer = PcmMixer::new(plan, frames).unwrap();
    let mut output = vec![0.0; frames * CHANNELS];
    mixer
        .process_into(
            &[
                PcmMixInput {
                    channels: &STEREO,
                    samples: stereo,
                },
                PcmMixInput {
                    channels: &MONO,
                    samples: mono,
                },
            ],
            frames,
            &mut output,
        )
        .unwrap();
    output
}

fn owned(
    channels: &[ChannelPosition],
    samples: Vec<f32>,
    start: u64,
    rate: u32,
) -> AudioPcmMixOwnedInput {
    AudioPcmMixOwnedInput {
        channels: channels.to_vec(),
        samples,
        start_frame: start,
        sample_rate: rate,
    }
}

fn after_prefill(pcm: &crate::fake_alsa::FakePcm) -> Vec<f32> {
    floats(&pcm.written()[BUFFER * CHANNELS * 4..])
}

fn finite_mix(worker: &AudioPcmWorker, rate: u32) -> (AudioPcmMixPlaybackFuture, Vec<f32>) {
    let stereo = signal(MIX_FRAMES, 61);
    let mono = mono(MIX_FRAMES, 62);
    let expected = reference(mixing_plan(1.0), &stereo, &mono);
    let future = AudioPcmMixPlaybackFuture::new(
        worker,
        PcmMixer::new(mixing_plan(1.0), MIX_FRAMES).unwrap(),
        AudioPcmMixAlignment {
            start_frame: MIX_START,
            frames: MIX_FRAMES,
            sample_rate: rate,
        },
        vec![
            owned(&STEREO, stereo, MIX_START, rate),
            owned(&MONO, mono, MIX_START, rate),
        ],
    )
    .unwrap();
    (future, expected)
}

#[test]
fn finite_mixed_playback_checks_the_native_association_then_plays_one_mixed_vector() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let (mut future, expected) = finite_mix(&worker, RATE);
    assert_eq!(
        worker.status().outstanding,
        0,
        "construction submits nothing"
    );
    let outcome = drive(&mut future, &pcm).unwrap();
    assert!(outcome.fault.is_none());
    assert!(matches!(
        outcome.info,
        Some(Ok(AudioPcmWorkerReply::Info { .. }))
    ));
    assert!(outcome.unsubmitted_output.is_none());
    let AudioPcmMixPlaybackNative::Finished(Ok(completion)) = outcome.native else {
        panic!("native playback finished");
    };
    assert_eq!(
        completion.progress.termination,
        AudioPcmStreamingTermination::AllTransferred
    );
    assert_eq!(completion.progress.confirmed_frames, MIX_FRAMES);
    let AudioPcmWorkerReply::FloatTransferred { buffer, .. } = completion.reply else {
        panic!("float reply");
    };
    assert_eq!(
        buffer, expected,
        "the one original mixed vector moved into native work"
    );
    assert_eq!(after_prefill(&pcm), expected);
    assert_eq!(outcome.inputs.len(), 2, "inputs return");
    assert_eq!(outcome.mixer.plan().sources().len(), 2);
    finish(worker);
    assert_clean_process();
}

#[test]
fn finite_mixed_playback_keeps_mismatch_partial_and_cancelled_native_outcomes() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let (mut mismatched, expected) = finite_mix(&worker, RING_RATE);
    let mark = pcm.calls().len();
    let outcome = drive_with(&mut mismatched, || {}).unwrap();
    assert!(matches!(
        outcome.fault,
        Some(AudioPcmMixPlaybackFault::NativeConfigurationMismatch)
    ));
    assert!(matches!(
        outcome.native,
        AudioPcmMixPlaybackNative::NotSubmitted
    ));
    assert_eq!(
        outcome.unsubmitted_output.as_deref(),
        Some(expected.as_slice())
    );
    assert_eq!(pcm.calls().len(), mark, "refused before any sample request");
    let (mut partial, expected) = finite_mix(&worker, RATE);
    assert!(poll_until(
        &mut partial,
        || {},
        |_| last_errno(&pcm, PCM_WRITEI) == Some(Some(EAGAIN))
    ));
    pcm.advance(PERIOD as u64);
    assert!(poll_until(
        &mut partial,
        || {},
        |_| successes(&pcm, PCM_WRITEI) == 2
    ));
    pcm.force_xrun().unwrap();
    let outcome = drive_with(&mut partial, || {}).unwrap();
    assert!(
        outcome.fault.is_none(),
        "a native boundary is not a local fault"
    );
    let AudioPcmMixPlaybackNative::Finished(Ok(completion)) = outcome.native else {
        panic!("native outcome");
    };
    assert_eq!(
        completion.progress.termination,
        AudioPcmStreamingTermination::NativeBoundary
    );
    assert_eq!(completion.progress.confirmed_frames, PERIOD);
    let AudioPcmWorkerReply::FloatTransferred {
        buffer,
        outcome: last,
        ..
    } = completion.reply
    else {
        panic!("float reply");
    };
    assert_eq!(last.unwrap(), AudioPcmTransfer::Xrun);
    assert_eq!(
        buffer, expected,
        "accepted prefix and rejected suffix stay in one vector"
    );
    crate::hex_a3_support::run(&worker, AudioPcmFormat::FloatLe, false);
    let (mut cancelled, _) = finite_mix(&worker, RATE);
    let control = cancelled.cancellation();
    assert!(poll_until(
        &mut cancelled,
        || {},
        |_| {
            pcm.calls()
                .iter()
                .filter(|call| call.command == PCM_WRITEI && call.errno == Some(EAGAIN))
                .count()
                == 2
        }
    ));
    assert!(control.cancel());
    assert!(!control.cancel());
    let outcome = drive_with(&mut cancelled, || {}).unwrap();
    assert!(outcome.stop_requested);
    assert!(matches!(
        outcome.fault,
        Some(AudioPcmMixPlaybackFault::Cancelled)
    ));
    let AudioPcmMixPlaybackNative::Finished(Ok(completion)) = outcome.native else {
        panic!("native outcome");
    };
    assert_eq!(
        completion.progress.termination,
        AudioPcmStreamingTermination::Cancelled
    );
    let refused = AudioPcmMixPlaybackFuture::new(
        &worker,
        PcmMixer::new(mixing_plan(1.0), MIX_FRAMES).unwrap(),
        AudioPcmMixAlignment {
            start_frame: MIX_START,
            frames: MIX_FRAMES,
            sample_rate: RATE,
        },
        vec![owned(&STEREO, signal(MIX_FRAMES, 0), MIX_START, RATE)],
    );
    let Err(error) = refused else {
        panic!("input count refused");
    };
    assert!(matches!(
        error.reason,
        AudioPcmMixPlaybackCreateReason::InputCount
    ));
    assert_eq!(error.inputs.len(), 1, "inputs return with the refusal");
    finish(worker);
    assert_clean_process();
}

#[test]
fn resampled_mixes_convert_sources_then_use_the_same_native_playback_path() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let alignment = AudioPcmMixAlignment {
        start_frame: 0,
        frames: RESAMPLED_FRAMES,
        sample_rate: RATE,
    };
    let inputs = || {
        vec![
            owned(&STEREO, signal(RESAMPLED_SOURCE_FRAMES, 63), 0, RING_RATE),
            owned(&MONO, mono(RESAMPLED_SOURCE_FRAMES, 64), 0, RING_RATE),
        ]
    };
    let exact = AudioPcmMixPlaybackFuture::new_resampled(
        &worker,
        PcmMixer::new(mixing_plan(1.0), RESAMPLED_FRAMES).unwrap(),
        alignment,
        inputs(),
        AudioPcmMixResampleTail::RequireExactOutput,
    );
    let Err(error) = exact else {
        panic!("a converter tail longer than the block is refused under the exact policy");
    };
    assert!(matches!(
        error.playback.reason,
        AudioPcmMixPlaybackCreateReason::Resampling(AudioPcmMixResampleReason::Length { .. })
    ));
    assert_eq!(error.resampling.original_inputs.len(), 2);
    assert_eq!(worker.status().outstanding, 0);
    let mut future = AudioPcmMixPlaybackFuture::new_resampled(
        &worker,
        PcmMixer::new(mixing_plan(1.0), RESAMPLED_FRAMES).unwrap(),
        alignment,
        inputs(),
        AudioPcmMixResampleTail::RetainOutputSuffix,
    )
    .unwrap();
    let outcome = drive(&mut future, &pcm).unwrap();
    assert!(outcome.fault.is_none());
    let AudioPcmMixPlaybackNative::Finished(Ok(completion)) = outcome.native else {
        panic!("native outcome");
    };
    assert_eq!(completion.progress.confirmed_frames, RESAMPLED_FRAMES);
    let resampling = outcome.resampling.expect("conversion provenance returns");
    assert_eq!(resampling.original_inputs.len(), 2);
    assert_eq!(resampling.sources.len(), 2);
    assert!(
        resampling
            .sources
            .iter()
            .all(|source| source.converter.is_some())
    );
    assert_eq!(
        outcome.inputs[0].samples.len(),
        RESAMPLED_FRAMES * CHANNELS,
        "aligned prefix"
    );
    let expected = reference(
        mixing_plan(1.0),
        &outcome.inputs[0].samples,
        &outcome.inputs[1].samples,
    );
    assert_eq!(after_prefill(&pcm), expected);
    let mut cancelled = AudioPcmMixPlaybackFuture::new_resampled(
        &worker,
        PcmMixer::new(mixing_plan(1.0), RESAMPLED_FRAMES).unwrap(),
        alignment,
        inputs(),
        AudioPcmMixResampleTail::RetainOutputSuffix,
    )
    .unwrap();
    assert!(cancelled.cancellation().cancel());
    let outcome = drive_with(&mut cancelled, || {}).unwrap();
    assert!(matches!(
        outcome.fault,
        Some(AudioPcmMixPlaybackFault::Cancelled)
    ));
    assert!(matches!(
        outcome.native,
        AudioPcmMixPlaybackNative::NotSubmitted
    ));
    assert!(
        outcome.unsubmitted_output.is_some(),
        "the converted mix stays owned"
    );
    assert_eq!(outcome.resampling.expect("provenance").sources.len(), 2);
    finish(worker);
    assert_clean_process();
}

fn raw_rings() -> (Vec<hex_toolkit::PcmProducer>, PcmRingMixer) {
    let (producers, consumers): (Vec<_>, Vec<_>) = [&STEREO[..], &MONO[..]]
        .into_iter()
        .map(|channels| pcm_stream(channels, RING_FRAMES).unwrap())
        .unzip();
    let ring =
        PcmRingMixer::new(PcmMixer::new(mixing_plan(1.0), BLOCK).unwrap(), consumers).unwrap();
    (producers, ring)
}

fn block_alignment() -> AudioPcmMixAlignment {
    AudioPcmMixAlignment {
        start_frame: 0,
        frames: BLOCK,
        sample_rate: RATE,
    }
}

#[test]
fn ring_playback_delivers_full_blocks_and_mixes_new_ones_only_after_buffer_return() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let (mut producers, ring) = raw_rings();
    let stereo = signal(3 * BLOCK, 65);
    let mono = mono(3 * BLOCK, 66);
    producers[0].push_interleaved(&stereo).unwrap();
    producers[1].push_interleaved(&mono).unwrap();
    let mut playback = AudioPcmRingPlayback::new(
        &worker,
        ring,
        block_alignment(),
        PcmRingMixUnderrun::WaitForAll,
    )
    .unwrap();
    let block = |range: std::ops::Range<usize>, master: f32| {
        reference(
            mixing_plan(master),
            &stereo[range.start * CHANNELS..range.end * CHANNELS],
            &mono[range.clone()],
        )
    };
    let mut next = playback.next();
    let AudioPcmRingPlaybackEvent::Block(first) = drive(&mut next, &pcm).unwrap() else {
        panic!("first block");
    };
    drop(next);
    assert_eq!(first.alignment, block_alignment());
    assert_eq!(
        first.native.progress.termination,
        AudioPcmStreamingTermination::AllTransferred
    );
    assert_eq!(first.mixing.frames_requested, BLOCK);
    let AudioPcmWorkerReply::FloatTransferred { buffer, .. } = first.native.reply else {
        panic!("float reply");
    };
    assert_eq!(buffer, block(0..BLOCK, 1.0));
    let mut next = playback.next();
    assert!(matches!(
        poll_once(&mut next),
        Poll::Ready(Err(AudioPcmRingPlaybackError::BufferRequired))
    ));
    drop(next);
    let rejected = playback.continue_with_buffer(vec![0.0; BLOCK]).unwrap_err();
    assert_eq!(rejected.reason, AudioPcmRingPlaybackError::BufferShape);
    let rejected = playback
        .continue_with_buffer(vec![2.0; BLOCK * CHANNELS])
        .unwrap_err();
    assert_eq!(rejected.reason, AudioPcmRingPlaybackError::InvalidSample);
    let previous = playback.replace_plan(mixing_plan(HALF)).unwrap();
    assert_eq!(previous.master_volume(), Volume::FULL);
    playback.continue_with_buffer(buffer).unwrap();
    let mut next = playback.next();
    let AudioPcmRingPlaybackEvent::Block(second) = drive(&mut next, &pcm).unwrap() else {
        panic!("second block");
    };
    drop(next);
    assert_eq!(
        second.alignment.start_frame, BLOCK as u64,
        "the interval advanced"
    );
    let AudioPcmWorkerReply::FloatTransferred { buffer, .. } = second.native.reply else {
        panic!("float reply");
    };
    assert_eq!(
        buffer,
        block(BLOCK..2 * BLOCK, HALF),
        "the new plan applies from this block"
    );
    let mut expected = block(0..BLOCK, 1.0);
    expected.extend(block(BLOCK..2 * BLOCK, HALF));
    assert_eq!(after_prefill(&pcm), expected, "no block was replayed");
    playback.continue_with_buffer(buffer).unwrap();
    assert!(playback.control().end_input());
    let mut next = playback.next();
    let AudioPcmRingPlaybackEvent::Finished(recovery) = drive(&mut next, &pcm).unwrap() else {
        panic!("terminal recovery");
    };
    assert!(matches!(
        recovery.cause,
        AudioPcmRingPlaybackCause::InputEnded
    ));
    assert_eq!(recovery.delivered_blocks, 2);
    assert!(matches!(
        recovery.native,
        AudioPcmMixPlaybackNative::NotSubmitted
    ));
    let mut parts = recovery.mixer;
    let mut rest = vec![0.0; BLOCK * CHANNELS];
    let read = parts.sources[0]
        .pop_interleaved(&mut rest, PcmUnderflow::LeaveUnfilled)
        .unwrap();
    assert_eq!(
        read.frames_read, BLOCK,
        "the third block's sources were never consumed"
    );
    finish(worker);
    assert_clean_process();
}

#[test]
fn ring_playback_partial_native_block_ends_with_original_storage_and_no_block_event() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let (mut producers, ring) = raw_rings();
    let stereo = signal(BLOCK, 67);
    let mono = mono(BLOCK, 68);
    producers[0].push_interleaved(&stereo).unwrap();
    producers[1].push_interleaved(&mono).unwrap();
    let mut playback = AudioPcmRingPlayback::new(
        &worker,
        ring,
        block_alignment(),
        PcmRingMixUnderrun::WaitForAll,
    )
    .unwrap();
    let mut next = playback.next();
    assert!(poll_until(
        &mut next,
        || {},
        |_| last_errno(&pcm, PCM_WRITEI) == Some(Some(EAGAIN))
    ));
    pcm.inject(
        PCM_WRITEI,
        crate::fake_alsa::FakeFault::ShortTransfer(BLOCK / 2),
        crate::fake_alsa::FakeRepeat::Once,
    );
    pcm.advance(PERIOD as u64);
    assert!(poll_until(
        &mut next,
        || {},
        |_| successes(&pcm, PCM_WRITEI) == 2
    ));
    pcm.force_xrun().unwrap();
    let AudioPcmRingPlaybackEvent::Finished(recovery) = drive_with(&mut next, || {}).unwrap()
    else {
        panic!("partial blocks end the playback");
    };
    assert!(matches!(
        recovery.cause,
        AudioPcmRingPlaybackCause::NativeIncomplete
    ));
    assert_eq!(recovery.delivered_blocks, 0);
    let AudioPcmMixPlaybackNative::Finished(Ok(completion)) = recovery.native else {
        panic!("native outcome");
    };
    assert_eq!(completion.progress.confirmed_frames, BLOCK / 2);
    let AudioPcmWorkerReply::FloatTransferred { buffer, .. } = completion.reply else {
        panic!("float reply");
    };
    assert_eq!(buffer, reference(mixing_plan(1.0), &stereo, &mono));
    assert_eq!(
        recovery.mixer.staging[0], stereo,
        "staged source originals survive"
    );
    finish(worker);
    assert_clean_process();
}

#[test]
fn notified_sources_wake_ring_playback_and_consumption_wakes_their_producers() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let (mut stereo_producer, stereo_consumer) = pcm_notified_stream(&STEREO, BLOCK).unwrap();
    let (mut mono_producer, mono_consumer) = pcm_notified_stream(&MONO, BLOCK).unwrap();
    let mut playback = AudioPcmRingPlayback::new_notified(
        &worker,
        PcmMixer::new(mixing_plan(1.0), BLOCK).unwrap(),
        vec![stereo_consumer, mono_consumer],
        block_alignment(),
        PcmRingMixUnderrun::WaitForAll,
    )
    .unwrap();
    let stereo = signal(BLOCK, 69);
    let mono = mono(BLOCK, 70);
    stereo_producer.push_interleaved(&stereo).unwrap();
    // Register the capacity waiter while nothing can have consumed the full ring yet: the
    // playback has not been polled, so its lazy Info and source collection have not started.
    let woken = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let capacity_waker = std::task::Waker::from(std::sync::Arc::new(CountWake(woken.clone())));
    let mut context = std::task::Context::from_waker(&capacity_waker);
    assert!(
        stereo_producer
            .poll_writable(&mut context, BLOCK)
            .is_pending(),
        "the ring is full"
    );
    let mut next = playback.next();
    assert!(
        poll_once(&mut next).is_pending(),
        "an incomplete source is not available data"
    );
    assert!(poll_once(&mut next).is_pending());
    mono_producer.push_interleaved(&mono).unwrap();
    let AudioPcmRingPlaybackEvent::Block(block) = drive(&mut next, &pcm).unwrap() else {
        panic!("block after the last source published");
    };
    drop(next);
    let AudioPcmWorkerReply::FloatTransferred { buffer, .. } = block.native.reply else {
        panic!("float reply");
    };
    assert_eq!(buffer, reference(mixing_plan(1.0), &stereo, &mono));
    assert!(
        woken.load(std::sync::atomic::Ordering::SeqCst) >= 1,
        "consumption woke the producer"
    );
    assert!(
        stereo_producer
            .poll_writable(&mut context, BLOCK)
            .is_ready()
    );
    playback.continue_with_buffer(buffer).unwrap();
    playback.control().stop();
    let mut next = playback.next();
    let AudioPcmRingPlaybackEvent::Finished(recovery) = drive(&mut next, &pcm).unwrap() else {
        panic!("terminal recovery");
    };
    assert!(matches!(
        recovery.cause,
        AudioPcmRingPlaybackCause::Cancelled
    ));
    assert_eq!(
        recovery.notified_sources.map(|sources| sources.len()),
        Some(2)
    );
    finish(worker);
    assert_clean_process();
}

struct CountWake(std::sync::Arc<std::sync::atomic::AtomicUsize>);

impl std::task::Wake for CountWake {
    fn wake(self: std::sync::Arc<Self>) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[test]
fn mixer_bridge_installs_controller_plans_at_batch_boundaries_of_actual_playback() {
    let context = MainContext::new();
    let mut backend = VirtualMixer::new(vec![
        AudioCard::new(CARD_ID, "Fake", vec![SoundMode::Stereo]).unwrap(),
    ])
    .unwrap();
    let selection = AudioSelection {
        card: CARD_ID,
        mode: SoundMode::Stereo,
    };
    backend.apply(AudioCommand::Select(selection)).unwrap();
    let controller = AudioController::new(backend, &context);
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let (mut producer, consumer) = pcm_notified_stream(&STEREO, RING_FRAMES).unwrap();
    let raw = signal(2 * BLOCK, 71);
    producer.push_interleaved(&raw[..BLOCK * CHANNELS]).unwrap();
    let bridge =
        AudioPcmBridgeFuture::new(&worker, AudioPcmBridgeEndpoint::Playback(consumer), BLOCK)
            .unwrap();
    let binding = AudioPcmMixerBridgeBinding {
        selection,
        endpoint: pcm.endpoint(),
    };
    let mut attached = AudioPcmMixerBridge::bind(&controller, bridge, binding).unwrap();
    assert!(poll_until(
        &mut attached,
        || tick(&pcm),
        |_| { pcm.written().len() == (BUFFER + BLOCK) * CHANNELS * 4 }
    ));
    let change = controller.request(AudioCommand::SetGlobalVolume(Volume::new(HALF).unwrap()));
    context.iteration().unwrap();
    drop(change);
    producer.push_interleaved(&raw[BLOCK * CHANNELS..]).unwrap();
    drop(producer);
    let outcome = drive(&mut attached, &pcm).unwrap();
    assert!(outcome.fault.is_none());
    assert_eq!(outcome.binding, binding);
    let completion = outcome.bridge.expect("bridge completion");
    assert_eq!(
        completion.reason,
        AudioPcmBridgeStop::PlaybackProducerDrained
    );
    let progress = completion.recovery.progress;
    assert_eq!(progress.native_frames_confirmed, 2 * BLOCK as u64);
    assert_eq!(
        progress.processing_frames,
        2 * BLOCK as u64,
        "every batch ran a plan once"
    );
    let written = after_prefill(&pcm);
    let gains = |range: std::ops::Range<usize>| -> Vec<f64> {
        written[range.clone()]
            .iter()
            .zip(&raw[range])
            .filter(|(_, raw)| raw.abs() > 0.0)
            .map(|(native, raw)| f64::from(*native) / f64::from(*raw))
            .collect()
    };
    let first = gains(0..BLOCK * CHANNELS);
    let second = gains(BLOCK * CHANNELS..2 * BLOCK * CHANNELS);
    let first_gain = first[0];
    assert!(
        first
            .iter()
            .all(|gain| (gain - first_gain).abs() < GAIN_TOLERANCE),
        "one plan per batch"
    );
    assert!(
        second
            .iter()
            .all(|gain| (gain - first_gain * f64::from(HALF)).abs() < GAIN_TOLERANCE),
        "the halved master applies from the next batch"
    );
    assert_eq!(
        completion.recovery.plan.unwrap().master_volume(),
        Volume::new(HALF).unwrap()
    );
    assert!(attached.cancellation().is_none());
    finish(worker);
    assert_clean_process();
}

#[test]
fn mixer_bridge_selection_change_cancels_the_active_native_batch_with_the_first_fault() {
    let context = MainContext::new();
    let other = AudioCardId::new(2);
    let mut backend = VirtualMixer::new(vec![
        AudioCard::new(CARD_ID, "Fake", vec![SoundMode::Stereo]).unwrap(),
        AudioCard::new(other, "Other", vec![SoundMode::Stereo]).unwrap(),
    ])
    .unwrap();
    let selection = AudioSelection {
        card: CARD_ID,
        mode: SoundMode::Stereo,
    };
    backend.apply(AudioCommand::Select(selection)).unwrap();
    let controller = AudioController::new(backend, &context);
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = running(&pcm, AudioPcmFormat::FloatLe, false);
    let (mut producer, consumer) = pcm_notified_stream(&STEREO, RING_FRAMES).unwrap();
    producer.push_interleaved(&signal(BLOCK, 73)).unwrap();
    let bridge =
        AudioPcmBridgeFuture::new(&worker, AudioPcmBridgeEndpoint::Playback(consumer), BLOCK)
            .unwrap();
    let binding = AudioPcmMixerBridgeBinding {
        selection,
        endpoint: pcm.endpoint(),
    };
    let mut attached = AudioPcmMixerBridge::bind(&controller, bridge, binding).unwrap();
    assert!(poll_until(
        &mut attached,
        || {},
        |_| last_errno(&pcm, PCM_WRITEI) == Some(Some(EAGAIN))
    ));
    let change = controller.request(AudioCommand::Select(AudioSelection {
        card: other,
        mode: SoundMode::Stereo,
    }));
    context.iteration().unwrap();
    drop(change);
    let volume = controller.request(AudioCommand::SetGlobalVolume(Volume::new(QUARTER).unwrap()));
    context.iteration().unwrap();
    drop(volume);
    let outcome = drive_with(&mut attached, || {}).unwrap();
    assert!(
        matches!(
            outcome.fault,
            Some(hex_toolkit::AudioPcmMixerBridgeFault::SelectionChanged { observed: Some(AudioSelection { card, .. }) })
                if card == other
        ),
        "{:?}",
        outcome.fault
    );
    let completion = outcome.bridge.expect("cancelled bridge completion");
    assert_eq!(completion.reason, AudioPcmBridgeStop::Cancelled);
    let progress = completion.recovery.progress;
    assert_eq!(
        (progress.completed_batches, progress.native_frames_confirmed),
        (1, 0)
    );
    assert_eq!(
        progress.processing_frames, BLOCK as u64,
        "logical faults leave native counts alone"
    );
    assert_eq!(
        completion.recovery.plan.unwrap().master_volume(),
        Volume::FULL,
        "no plan from after the fault was installed"
    );
    let Some(hex_toolkit::AudioPcmBridgeStorage::NativeCompletion(native)) =
        completion.recovery.storage
    else {
        panic!("the active batch returns");
    };
    assert_eq!(
        native.progress.termination,
        AudioPcmStreamingTermination::Cancelled
    );
    assert_eq!(
        pcm.written().len(),
        BUFFER * CHANNELS * 4,
        "nothing beyond the prefill"
    );
    finish(worker);
    assert_clean_process();
}
