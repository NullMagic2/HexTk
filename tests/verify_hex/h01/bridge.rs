//! Module: hex_toolkit.tests.verify_hex.h01.bridge
//! Purpose: Prove continuous ring bridges, mixer attachment, finite mixed playback and ongoing
//! ring playback up to the native boundary, including every owned recovery path.
//! Created: 2026-11-18
//! Architecture: Gated workers hold the lazy Info request in the queue, so stop, closure and
//! failure arrive while it is pending; a released gate fails Info through the real open
//! refusal. Ring endpoints, mixers, plans and converters come back in typed recoveries.

use crate::hex_h01_support::{
    FactoryEnd, GatedWorker, SAMPLE_RATE, STEREO, counting_waker, endpoint, float_worker,
    gated_worker, poll_once, wait,
};
use hex_toolkit::ChannelPosition::{FrontLeft, FrontRight};
use hex_toolkit::{
    AudioBackend, AudioCard, AudioCardId, AudioCommand, AudioController, AudioPcmAccess,
    AudioPcmBridgeCompletion, AudioPcmBridgeCreateReason, AudioPcmBridgeEndpoint,
    AudioPcmBridgeFailure, AudioPcmBridgeFailureCause, AudioPcmBridgeFuture,
    AudioPcmBridgeProcessingPlanReason, AudioPcmBridgeRampEnableError, AudioPcmBridgeRecovery,
    AudioPcmBridgeResampleEnableReason, AudioPcmBridgeStop, AudioPcmDirection, AudioPcmFormat,
    AudioPcmMixAlignment, AudioPcmMixOwnedInput, AudioPcmMixPlaybackCreateReason,
    AudioPcmMixPlaybackFault, AudioPcmMixPlaybackFuture, AudioPcmMixPlaybackNative,
    AudioPcmMixPlaybackOutcome, AudioPcmMixResampleReason, AudioPcmMixResampleTail,
    AudioPcmMixerBridge, AudioPcmMixerBridgeBinding, AudioPcmMixerBridgeError,
    AudioPcmMixerBridgeFault, AudioPcmMixerBridgeOutcome, AudioPcmRejection, AudioPcmRingPlayback,
    AudioPcmRingPlaybackCause, AudioPcmRingPlaybackCreateReason, AudioPcmRingPlaybackError,
    AudioPcmRingPlaybackEvent, AudioPcmRingPlaybackNotifiedCreateReason,
    AudioPcmRingPlaybackPlanError, AudioPcmRingPlaybackRecovery, AudioPcmWorkerError,
    AudioPcmWorkerRequest, AudioSelection, ChannelControl, ChannelPosition, MAX_PCM_RAMP_FRAMES,
    MainContext, PcmMixOutputPolicy, PcmMixSourcePlan, PcmMixer, PcmMixingError, PcmMixingPlan,
    PcmNotifiedConsumer, PcmNotifiedProducer, PcmProcessingPlan, PcmResampleConfig,
    PcmResampleOutput, PcmResampleState, PcmResampler, PcmRingMixError, PcmRingMixStep,
    PcmRingMixUnderrun, PcmRingMixer, PcmRoutingMatrix, PcmUnderflow, SoundMode, VirtualMixer,
    Volume, pcm_notified_stream, pcm_stream,
};

const RING_FRAMES: usize = 8;
const BATCH: usize = 4;
const RAMP: u64 = 16;
const HALF: f32 = 0.5;
const FRAMES: [f32; 6] = [0.25, -0.25, 0.5, -0.5, 0.75, -0.75];
const IDENTITY: [f64; 4] = [1.0, 0.0, 0.0, 1.0];
const SPLIT: [f64; 2] = [1.0, -1.0];
const MONO: [ChannelPosition; 1] = [hex_toolkit::ChannelPosition::FrontCenter];
const STEREO_CARD: AudioCardId = AudioCardId::new(1);
const SURROUND_CARD: AudioCardId = AudioCardId::new(2);
const MISSING_CARD: AudioCardId = AudioCardId::new(99);
const MIX_START: u64 = 480;
const DC_TOLERANCE: f32 = 1.0e-6;

type BridgeResult = Result<AudioPcmBridgeCompletion, AudioPcmBridgeFailure>;

fn completed(result: BridgeResult) -> AudioPcmBridgeCompletion {
    match result {
        Ok(completion) => completion,
        Err(failure) => panic!("expected bridge completion, got {failure:?}"),
    }
}

fn failed(result: BridgeResult) -> (AudioPcmBridgeFailureCause, AudioPcmBridgeRecovery) {
    match result {
        Err(AudioPcmBridgeFailure::Failed { cause, recovery }) => (cause, recovery),
        other => panic!("expected bridge failure, got {other:?}"),
    }
}

fn playback_ring(frames: usize) -> (PcmNotifiedProducer, AudioPcmBridgeEndpoint) {
    let (mut producer, consumer) = pcm_notified_stream(&STEREO, RING_FRAMES).unwrap();
    producer.push_interleaved(&FRAMES[..frames * 2]).unwrap();
    (producer, AudioPcmBridgeEndpoint::Playback(consumer))
}

fn into_consumer(endpoint: AudioPcmBridgeEndpoint) -> PcmNotifiedConsumer {
    match endpoint {
        AudioPcmBridgeEndpoint::Playback(consumer) => consumer,
        other => panic!("expected a playback endpoint, got {other:?}"),
    }
}

fn stereo_plan(master: Volume) -> PcmProcessingPlan {
    let control = |position| ChannelControl {
        position,
        volume: Volume::FULL,
        muted: false,
    };
    PcmProcessingPlan::new(master, &[control(FrontLeft), control(FrontRight)]).unwrap()
}

fn mix_source(input: &[ChannelPosition], coefficients: &[f64], gain: Volume) -> PcmMixSourcePlan {
    PcmMixSourcePlan {
        routing: PcmRoutingMatrix::new(input, &STEREO, coefficients).unwrap(),
        gain,
    }
}

fn mixer(policy: PcmMixOutputPolicy, max_frames: usize) -> PcmMixer {
    let half = Volume::new(HALF).unwrap();
    let sources = [
        mix_source(&STEREO, &IDENTITY, half),
        mix_source(&MONO, &SPLIT, Volume::FULL),
    ];
    PcmMixer::new(
        PcmMixingPlan::new(&STEREO, &sources, Volume::FULL, policy).unwrap(),
        max_frames,
    )
    .unwrap()
}

fn owned(
    channels: &[ChannelPosition],
    samples: &[f32],
    start: u64,
    rate: u32,
) -> AudioPcmMixOwnedInput {
    AudioPcmMixOwnedInput {
        channels: channels.to_vec(),
        samples: samples.to_vec(),
        start_frame: start,
        sample_rate: rate,
    }
}

fn mix_inputs() -> Vec<AudioPcmMixOwnedInput> {
    vec![
        owned(&STEREO, &[0.5, 0.25, -0.5, 1.0], MIX_START, SAMPLE_RATE),
        owned(&MONO, &[0.25, -0.5], MIX_START, SAMPLE_RATE),
    ]
}

fn alignment(frames: usize) -> AudioPcmMixAlignment {
    AudioPcmMixAlignment {
        start_frame: MIX_START,
        frames,
        sample_rate: SAMPLE_RATE,
    }
}

fn mix_outcome(future: &mut AudioPcmMixPlaybackFuture) -> AudioPcmMixPlaybackOutcome {
    wait(future).expect("one terminal outcome")
}

fn ring_mixer(policy: PcmMixOutputPolicy) -> (Vec<hex_toolkit::PcmProducer>, PcmRingMixer) {
    let (producers, consumers): (Vec<_>, Vec<_>) = (0..2)
        .map(|_| pcm_stream(&STEREO, RING_FRAMES).unwrap())
        .unzip();
    let sources = [
        mix_source(&STEREO, &IDENTITY, Volume::FULL),
        mix_source(&STEREO, &IDENTITY, Volume::FULL),
    ];
    let plan = PcmMixingPlan::new(&STEREO, &sources, Volume::FULL, policy).unwrap();
    let ring = PcmRingMixer::new(PcmMixer::new(plan, BATCH).unwrap(), consumers).unwrap();
    (producers, ring)
}

fn ring_alignment(frames: usize) -> AudioPcmMixAlignment {
    AudioPcmMixAlignment {
        start_frame: 0,
        frames,
        sample_rate: SAMPLE_RATE,
    }
}

fn finished(playback: &mut AudioPcmRingPlayback) -> AudioPcmRingPlaybackRecovery {
    let mut next = playback.next();
    match wait(&mut next) {
        Ok(AudioPcmRingPlaybackEvent::Finished(recovery)) => recovery,
        other => panic!("expected terminal recovery, got {other:?}"),
    }
}

fn controller(context: &MainContext) -> AudioController<VirtualMixer> {
    let mut backend = VirtualMixer::new(vec![
        AudioCard::new(STEREO_CARD, "Stereo", vec![SoundMode::Stereo]).unwrap(),
        AudioCard::new(
            SURROUND_CARD,
            "Surround",
            vec![SoundMode::Stereo, SoundMode::Surround51],
        )
        .unwrap(),
    ])
    .unwrap();
    backend
        .apply(AudioCommand::Select(AudioSelection {
            card: STEREO_CARD,
            mode: SoundMode::Stereo,
        }))
        .unwrap();
    AudioController::new(backend, context)
}

fn binding(card: AudioCardId, mode: SoundMode) -> AudioPcmMixerBridgeBinding {
    AudioPcmMixerBridgeBinding {
        selection: AudioSelection { card, mode },
        endpoint: endpoint(AudioPcmDirection::Playback),
    }
}

fn mixer_outcome(attached: &mut AudioPcmMixerBridge<VirtualMixer>) -> AudioPcmMixerBridgeOutcome {
    wait(attached).expect("one mixer bridge outcome")
}

#[test]
fn bridge_construction_rejects_invalid_batches_and_worker_shapes_returning_the_endpoint() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let (_producer, endpoint) = playback_ring(3);
    let reject = |endpoint, chunk, format, planar| {
        AudioPcmBridgeFuture::with_format(&gated.worker, endpoint, chunk, format, planar)
            .err()
            .expect("construction rejection")
    };
    let error = reject(endpoint, 0, AudioPcmFormat::FloatLe, false);
    assert!(matches!(
        error.reason,
        AudioPcmBridgeCreateReason::InvalidBatch
    ));
    assert!(error.to_string().contains("construction failed"));
    let error = reject(
        error.endpoint,
        RING_FRAMES + 1,
        AudioPcmFormat::FloatLe,
        false,
    );
    assert!(matches!(
        error.reason,
        AudioPcmBridgeCreateReason::InvalidBatch
    ));
    let error = reject(error.endpoint, BATCH, AudioPcmFormat::Signed16Le, false);
    assert!(matches!(
        error.reason,
        AudioPcmBridgeCreateReason::Worker(AudioPcmRejection::WrongFormat)
    ));
    let error = reject(error.endpoint, BATCH, AudioPcmFormat::FloatLe, true);
    assert!(matches!(
        error.reason,
        AudioPcmBridgeCreateReason::Worker(AudioPcmRejection::WrongAccess)
    ));
    assert_eq!(error.endpoint.direction(), AudioPcmDirection::Playback);
    assert_eq!(error.endpoint.channels(), STEREO);
    assert_eq!(error.endpoint.capacity_frames(), RING_FRAMES);
    let mut consumer = into_consumer(error.endpoint);
    let mut output = [0.0; 6];
    let read = consumer
        .pop_interleaved(&mut output, PcmUnderflow::LeaveUnfilled)
        .unwrap();
    assert_eq!(
        read.frames_read, 3,
        "rejected construction consumed nothing"
    );
    assert_eq!(output, FRAMES);

    let (capture_producer, _capture_consumer) = pcm_notified_stream(&STEREO, RING_FRAMES).unwrap();
    let error = reject(
        AudioPcmBridgeEndpoint::Capture(capture_producer),
        BATCH,
        AudioPcmFormat::FloatLe,
        false,
    );
    assert!(matches!(
        error.reason,
        AudioPcmBridgeCreateReason::Worker(AudioPcmRejection::WrongDirection)
    ));
    assert_eq!(error.endpoint.direction(), AudioPcmDirection::Capture);

    let (_producer, endpoint) = playback_ring(0);
    let bridge = AudioPcmBridgeFuture::new(&gated.worker, endpoint, BATCH).unwrap();
    assert_eq!(bridge.progress(), Default::default());
    assert!(bridge.processing_plan().is_none());
    assert!(bridge.resampler().is_none());
    assert!(bridge.ramp_snapshot().is_none());
    assert!(
        bridge.capture_input_end().is_none(),
        "playback bridges have no capture EOF"
    );
    assert_eq!(
        gated.worker.status().outstanding,
        0,
        "construction submits no native work"
    );
    drop(bridge);
    gated.finish();
}

#[test]
fn bridge_cancellation_while_info_is_queued_returns_the_original_endpoint_and_frames() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let (_producer, endpoint) = playback_ring(3);
    let mut bridge = AudioPcmBridgeFuture::new(&gated.worker, endpoint, 2).unwrap();
    let (wake, waker) = counting_waker();
    assert!(poll_once(&mut bridge, &waker).is_pending());
    assert_eq!(
        gated.worker.status().queued,
        1,
        "lazy Info is the only request"
    );
    let cancellation = bridge.cancellation();
    assert!(cancellation.cancel());
    assert!(!cancellation.cancel());
    assert_eq!(wake.count(), 1);
    let completion = completed(wait(&mut bridge));
    assert_eq!(completion.reason, AudioPcmBridgeStop::Cancelled);
    let recovery = completion.recovery;
    assert!(recovery.buffer.is_empty());
    assert_eq!(
        (recovery.pending_offset_frames, recovery.pending_frames),
        (0, 0)
    );
    assert!(recovery.storage.is_none());
    assert_eq!(recovery.progress, Default::default());
    assert!(recovery.plan.is_none() && recovery.ramp.is_none() && recovery.resampling.is_none());
    assert_eq!(
        gated.worker.status().outstanding,
        0,
        "queued Info was cancelled, not run"
    );
    let consumer = into_consumer(recovery.endpoint);
    assert_eq!(consumer.stats().frames_read, 0);
    assert!(matches!(
        wait(&mut bridge),
        Err(AudioPcmBridgeFailure::AlreadyTaken)
    ));
    assert!(
        !cancellation.cancel(),
        "a finished bridge ignores cancellation"
    );

    let (_producer, endpoint) = playback_ring(1);
    let mut dropped = AudioPcmBridgeFuture::new(&gated.worker, endpoint, 1).unwrap();
    assert!(poll_once(&mut dropped, &waker).is_pending());
    drop(dropped);
    assert_eq!(
        gated.worker.status().outstanding,
        0,
        "drop withdraws the queued Info"
    );
    gated.finish();
}

#[test]
fn bridge_initialization_failure_ends_with_the_worker_cause_and_an_untouched_ring() {
    for direction in [AudioPcmDirection::Playback, AudioPcmDirection::Capture] {
        let gated = float_worker(direction);
        let (mut producer, consumer) = pcm_notified_stream(&STEREO, RING_FRAMES).unwrap();
        let endpoint = match direction {
            AudioPcmDirection::Playback => {
                producer.push_interleaved(&FRAMES).unwrap();
                AudioPcmBridgeEndpoint::Playback(consumer)
            }
            AudioPcmDirection::Capture => AudioPcmBridgeEndpoint::Capture(producer),
        };
        let mut bridge = AudioPcmBridgeFuture::new(&gated.worker, endpoint, BATCH).unwrap();
        assert_eq!(
            bridge.capture_input_end().is_some(),
            direction == AudioPcmDirection::Capture
        );
        let (_, waker) = counting_waker();
        assert!(
            poll_once(&mut bridge, &waker).is_pending(),
            "Info queues before the refusal"
        );
        gated.release();
        let (cause, recovery) = failed(wait(&mut bridge));
        assert!(
            matches!(
                cause,
                AudioPcmBridgeFailureCause::Worker(AudioPcmWorkerError::InitializationFailed {
                    request: AudioPcmWorkerRequest::Info,
                    ..
                })
            ),
            "{cause:?}"
        );
        assert_eq!(recovery.endpoint.direction(), direction);
        assert_eq!(recovery.progress, Default::default());
        if let AudioPcmBridgeEndpoint::Playback(consumer) = recovery.endpoint {
            assert_eq!(
                consumer.stats().frames_read,
                0,
                "no playback frame was dequeued"
            );
        }
        gated.finish();
    }
}

#[test]
fn bridge_worker_loss_or_closed_admission_fails_before_any_native_request() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let (_producer, endpoint) = playback_ring(2);
    let mut orphan = AudioPcmBridgeFuture::new(&gated.worker, endpoint, BATCH).unwrap();
    drop(gated);
    let (cause, recovery) = failed(wait(&mut orphan));
    assert!(matches!(cause, AudioPcmBridgeFailureCause::WorkerClosed));
    assert_eq!(into_consumer(recovery.endpoint).stats().frames_read, 0);

    let gated = float_worker(AudioPcmDirection::Playback);
    let (_producer, endpoint) = playback_ring(2);
    let mut closed = AudioPcmBridgeFuture::new(&gated.worker, endpoint, BATCH).unwrap();
    gated.worker.request_shutdown();
    let (cause, _recovery) = failed(wait(&mut closed));
    match cause {
        AudioPcmBridgeFailureCause::InitialAdmission(error) => {
            assert!(matches!(error.reason(), AudioPcmRejection::Closed));
            assert!(matches!(error.request(), AudioPcmWorkerRequest::Info));
        }
        other => panic!("expected InitialAdmission, got {other:?}"),
    }
    gated.finish();
}

#[test]
fn bridge_capture_end_before_the_first_poll_completes_without_native_admission() {
    let gated = float_worker(AudioPcmDirection::Capture);
    let (producer, mut consumer) = pcm_notified_stream(&STEREO, RING_FRAMES).unwrap();
    let mut bridge = AudioPcmBridgeFuture::new(
        &gated.worker,
        AudioPcmBridgeEndpoint::Capture(producer),
        BATCH,
    )
    .unwrap();
    let end = bridge.capture_input_end().unwrap();
    let clone = end.clone();
    assert!(end.finish());
    assert!(!clone.finish(), "EOF latches once");
    let completion = completed(wait(&mut bridge));
    assert_eq!(completion.reason, AudioPcmBridgeStop::CaptureInputEnded);
    assert_eq!(
        gated.worker.status().outstanding,
        0,
        "no Info or read was admitted"
    );
    assert!(bridge.capture_input_end().is_none());
    match completion.recovery.endpoint {
        AudioPcmBridgeEndpoint::Capture(mut producer) => {
            producer.push_interleaved(&FRAMES[..2]).unwrap();
        }
        other => panic!("expected the capture producer, got {other:?}"),
    }
    let mut output = [0.0; 2];
    let read = consumer
        .pop_interleaved(&mut output, PcmUnderflow::LeaveUnfilled)
        .unwrap();
    assert_eq!((read.frames_read, output), (1, [0.25, -0.25]));
    gated.finish();
}

#[test]
fn bridge_capture_consumer_closure_wakes_and_cancels_the_queued_info() {
    let gated = float_worker(AudioPcmDirection::Capture);
    let (producer, consumer) = pcm_notified_stream(&STEREO, RING_FRAMES).unwrap();
    let mut bridge = AudioPcmBridgeFuture::new(
        &gated.worker,
        AudioPcmBridgeEndpoint::Capture(producer),
        BATCH,
    )
    .unwrap();
    let (wake, waker) = counting_waker();
    assert!(poll_once(&mut bridge, &waker).is_pending());
    assert_eq!(gated.worker.status().queued, 1);
    drop(consumer);
    assert!(wake.count() >= 1, "consumer closure wakes the bridge");
    let completion = completed(wait(&mut bridge));
    assert_eq!(completion.reason, AudioPcmBridgeStop::CaptureConsumerClosed);
    assert_eq!(
        completion.recovery.endpoint.direction(),
        AudioPcmDirection::Capture
    );
    assert_eq!(gated.worker.status().outstanding, 0);
    gated.finish();
}

#[test]
fn bridge_plan_and_ramp_installation_validate_before_the_first_poll() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let (_producer, endpoint) = playback_ring(2);
    let mut bridge = AudioPcmBridgeFuture::new(&gated.worker, endpoint, BATCH).unwrap();
    let reversed = PcmProcessingPlan::new(
        Volume::FULL,
        &[
            ChannelControl {
                position: FrontRight,
                volume: Volume::FULL,
                muted: false,
            },
            ChannelControl {
                position: FrontLeft,
                volume: Volume::FULL,
                muted: false,
            },
        ],
    )
    .unwrap();
    let error = bridge.replace_processing_plan(Some(reversed)).unwrap_err();
    assert_eq!(
        error.reason,
        AudioPcmBridgeProcessingPlanReason::ChannelMapMismatch
    );
    assert!(error.requested.is_some(), "the rejected plan is returned");
    assert_eq!(
        bridge.enable_ramp(RAMP),
        Err(AudioPcmBridgeRampEnableError::PlanRequired)
    );
    let half = Volume::new(HALF).unwrap();
    assert!(
        bridge
            .replace_processing_plan(Some(stereo_plan(half)))
            .unwrap()
            .is_none()
    );
    assert_eq!(bridge.processing_plan().unwrap().master_volume(), half);
    assert_eq!(
        bridge.enable_ramp(MAX_PCM_RAMP_FRAMES + 1),
        Err(AudioPcmBridgeRampEnableError::DurationTooLong)
    );
    bridge.enable_ramp(RAMP).unwrap();
    assert_eq!(
        bridge.enable_ramp(RAMP),
        Err(AudioPcmBridgeRampEnableError::AlreadyEnabled)
    );
    let snapshot = bridge.ramp_snapshot().unwrap();
    assert_eq!(snapshot.current_gains(), [0.5, 0.5]);
    assert!(!snapshot.is_active());
    let error = bridge.replace_processing_plan(None).unwrap_err();
    assert_eq!(
        error.reason,
        AudioPcmBridgeProcessingPlanReason::RampRequiresPlan
    );
    let previous = bridge
        .replace_processing_plan(Some(stereo_plan(Volume::FULL)))
        .unwrap();
    assert_eq!(previous.unwrap().master_volume(), half);

    let (_, waker) = counting_waker();
    assert!(poll_once(&mut bridge, &waker).is_pending());
    assert_eq!(
        bridge.enable_ramp(RAMP),
        Err(AudioPcmBridgeRampEnableError::AlreadyPolled)
    );
    bridge.cancellation().cancel();
    let recovery = completed(wait(&mut bridge)).recovery;
    assert_eq!(recovery.plan.unwrap().master_volume(), Volume::FULL);
    let ramp = recovery.ramp.unwrap();
    assert!(!ramp.has_pending_preview());
    assert_eq!(
        ramp.snapshot().current_gains(),
        [0.5, 0.5],
        "no batch changed the gains"
    );
    let error = bridge
        .replace_processing_plan(Some(stereo_plan(half)))
        .unwrap_err();
    assert_eq!(error.reason, AudioPcmBridgeProcessingPlanReason::Finished);
    assert!(error.to_string().contains("Finished"));
    gated.finish();
}

#[test]
fn bridge_resampling_admission_requires_a_fresh_exact_clamped_converter() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let (_producer, endpoint) = playback_ring(2);
    let mut bridge = AudioPcmBridgeFuture::new(&gated.worker, endpoint, BATCH).unwrap();
    let converter = |output, channels: &[ChannelPosition]| {
        let config = PcmResampleConfig {
            source_rate: SAMPLE_RATE / 2,
            destination_rate: SAMPLE_RATE,
            output,
        };
        PcmResampler::new(config, channels).unwrap()
    };
    let clamp = PcmResampleOutput::ClampNormalized;
    let error = bridge
        .enable_resampling(converter(clamp, &MONO))
        .unwrap_err();
    assert_eq!(
        error.reason,
        AudioPcmBridgeResampleEnableReason::ChannelMapMismatch
    );
    assert_eq!(
        error.converter.channels(),
        MONO,
        "the converter is returned"
    );
    let error = bridge
        .enable_resampling(converter(PcmResampleOutput::PreserveFinite, &STEREO))
        .unwrap_err();
    assert_eq!(
        error.reason,
        AudioPcmBridgeResampleEnableReason::ClampRequired
    );
    let mut used = converter(clamp, &STEREO);
    used.process(&[0.0; 4], &mut [0.0; 4]).unwrap();
    let error = bridge.enable_resampling(used).unwrap_err();
    assert_eq!(
        error.reason,
        AudioPcmBridgeResampleEnableReason::ConverterAlreadyUsed
    );
    assert!(error.to_string().contains("ConverterAlreadyUsed"));
    bridge.enable_resampling(converter(clamp, &STEREO)).unwrap();
    assert_eq!(
        bridge.resampler().unwrap().config().source_rate,
        SAMPLE_RATE / 2
    );
    let error = bridge
        .enable_resampling(converter(clamp, &STEREO))
        .unwrap_err();
    assert_eq!(
        error.reason,
        AudioPcmBridgeResampleEnableReason::AlreadyEnabled
    );

    let (_, waker) = counting_waker();
    assert!(poll_once(&mut bridge, &waker).is_pending());
    let error = bridge
        .enable_resampling(converter(clamp, &STEREO))
        .unwrap_err();
    assert_eq!(
        error.reason,
        AudioPcmBridgeResampleEnableReason::AlreadyPolled
    );
    bridge.cancellation().cancel();
    let recovery = completed(wait(&mut bridge)).recovery;
    let resampling = recovery.resampling.unwrap();
    assert_eq!(resampling.converter.state(), PcmResampleState::Open);
    assert_eq!(resampling.converter.input_frames(), 0);
    assert_eq!(
        (
            resampling.side_offset_frames,
            resampling.side_pending_frames
        ),
        (0, 0)
    );
    assert!(!resampling.input_closed);
    gated.finish();
}

#[test]
fn bridge_integer_and_planar_formats_admit_only_matching_sessions() {
    let cases = [
        (
            AudioPcmDirection::Capture,
            AudioPcmFormat::Signed16Le,
            AudioPcmAccess::RwInterleaved,
        ),
        (
            AudioPcmDirection::Playback,
            AudioPcmFormat::Signed16Le,
            AudioPcmAccess::RwInterleaved,
        ),
        (
            AudioPcmDirection::Capture,
            AudioPcmFormat::Signed16Le,
            AudioPcmAccess::RwNonInterleaved,
        ),
        (
            AudioPcmDirection::Playback,
            AudioPcmFormat::Signed24PackedLe,
            AudioPcmAccess::RwNonInterleaved,
        ),
        (
            AudioPcmDirection::Capture,
            AudioPcmFormat::Signed32Le,
            AudioPcmAccess::RwInterleaved,
        ),
        (
            AudioPcmDirection::Playback,
            AudioPcmFormat::Signed32Le,
            AudioPcmAccess::RwNonInterleaved,
        ),
        (
            AudioPcmDirection::Playback,
            AudioPcmFormat::Signed24PackedLe,
            AudioPcmAccess::RwInterleaved,
        ),
        (
            AudioPcmDirection::Capture,
            AudioPcmFormat::Signed24Le,
            AudioPcmAccess::RwNonInterleaved,
        ),
        (
            AudioPcmDirection::Playback,
            AudioPcmFormat::FloatLe,
            AudioPcmAccess::RwNonInterleaved,
        ),
    ];
    for (direction, format, access) in cases {
        let gated: GatedWorker =
            gated_worker(direction, format, access, &STEREO, FactoryEnd::Refuse);
        let planar = access == AudioPcmAccess::RwNonInterleaved;
        let (mut producer, consumer) = pcm_notified_stream(&STEREO, RING_FRAMES).unwrap();
        let (ring, observer, _held) = if direction == AudioPcmDirection::Capture {
            (
                AudioPcmBridgeEndpoint::Capture(producer),
                Some(consumer),
                None,
            )
        } else {
            producer.push_interleaved(&FRAMES[..4]).unwrap();
            (
                AudioPcmBridgeEndpoint::Playback(consumer),
                None,
                Some(producer),
            )
        };
        let error = AudioPcmBridgeFuture::with_format(&gated.worker, ring, BATCH, format, !planar)
            .err()
            .expect("access mismatch");
        assert!(
            matches!(
                error.reason,
                AudioPcmBridgeCreateReason::Worker(AudioPcmRejection::WrongAccess)
            ),
            "{format:?} {access:?}"
        );
        let mut bridge =
            AudioPcmBridgeFuture::with_format(&gated.worker, error.endpoint, BATCH, format, planar)
                .unwrap();
        let (_, waker) = counting_waker();
        assert!(poll_once(&mut bridge, &waker).is_pending());
        gated.release();
        let (cause, recovery) = failed(wait(&mut bridge));
        assert!(
            matches!(
                cause,
                AudioPcmBridgeFailureCause::Worker(
                    AudioPcmWorkerError::InitializationFailed { .. }
                )
            ),
            "{format:?}: {cause:?}"
        );
        assert_eq!(recovery.progress.capture_frames_published, 0);
        assert!(recovery.buffer.is_empty(), "no native sample was decoded");
        match (observer, recovery.endpoint) {
            (Some(mut consumer), AudioPcmBridgeEndpoint::Capture(_)) => {
                let mut output = [0.0; 2];
                let read = consumer.pop_interleaved(&mut output, PcmUnderflow::LeaveUnfilled);
                assert_eq!(
                    read.unwrap().frames_read,
                    0,
                    "nothing was published to the ring"
                );
            }
            (None, AudioPcmBridgeEndpoint::Playback(consumer)) => {
                assert_eq!(consumer.stats().frames_read, 0, "nothing was dequeued");
            }
            (_, endpoint) => panic!("unexpected recovered endpoint {endpoint:?}"),
        }
        gated.finish();
    }
}

#[test]
fn mixer_bridge_binding_validates_the_complete_logical_selection() {
    let context = MainContext::new();
    let controller = controller(&context);
    let gated = float_worker(AudioPcmDirection::Playback);
    let bridge = bridge_with_ring(&gated);
    let mut wrong_endpoint = binding(STEREO_CARD, SoundMode::Stereo);
    wrong_endpoint.endpoint.device_index = 0;
    let error = AudioPcmMixerBridge::bind(&controller, bridge, wrong_endpoint)
        .err()
        .unwrap();
    assert!(matches!(
        error.fault,
        AudioPcmMixerBridgeFault::NativeEndpointMismatch { observed } if observed == endpoint(AudioPcmDirection::Playback)
    ));
    assert_eq!(error.binding, wrong_endpoint);
    assert!(error.to_string().contains("NativeEndpointMismatch"));
    let error = AudioPcmMixerBridge::bind(
        &controller,
        error.bridge,
        binding(MISSING_CARD, SoundMode::Stereo),
    )
    .err()
    .unwrap();
    assert!(matches!(error.fault, AudioPcmMixerBridgeFault::CardMissing));
    let error = AudioPcmMixerBridge::bind(
        &controller,
        error.bridge,
        binding(SURROUND_CARD, SoundMode::Stereo),
    )
    .err()
    .unwrap();
    assert!(matches!(
        error.fault,
        AudioPcmMixerBridgeFault::SelectionChanged {
            observed: Some(AudioSelection {
                card: STEREO_CARD,
                ..
            })
        }
    ));
    let error = AudioPcmMixerBridge::bind(
        &controller,
        error.bridge,
        binding(STEREO_CARD, SoundMode::Surround51),
    )
    .err()
    .unwrap();
    assert!(matches!(
        error.fault,
        AudioPcmMixerBridgeFault::ChannelMapMismatch
    ));

    let (_wide_producer, wide) =
        pcm_notified_stream(SoundMode::Surround51.channels(), RING_FRAMES).unwrap();
    let surround =
        AudioPcmBridgeFuture::new(&gated.worker, AudioPcmBridgeEndpoint::Playback(wide), BATCH)
            .unwrap();
    let error = AudioPcmMixerBridge::bind(
        &controller,
        surround,
        binding(STEREO_CARD, SoundMode::Surround51),
    )
    .err()
    .unwrap();
    assert!(matches!(
        error.fault,
        AudioPcmMixerBridgeFault::UnsupportedMode
    ));

    let mut attached = AudioPcmMixerBridge::bind(
        &controller,
        bridge_with_ring(&gated),
        binding(STEREO_CARD, SoundMode::Stereo),
    )
    .unwrap();
    attached.cancellation().unwrap().cancel();
    let outcome = mixer_outcome(&mut attached);
    assert!(outcome.fault.is_none());
    let completion = completed(outcome.bridge);
    assert_eq!(completion.reason, AudioPcmBridgeStop::Cancelled);
    let plan = completion
        .recovery
        .plan
        .expect("bind installed the initial plan");
    assert_eq!(plan.master_volume(), Volume::FULL);
    assert!(plan.matches_channel_map(&STEREO));
    assert_eq!(gated.worker.status().outstanding, 0);
    assert!(attached.cancellation().is_none());
    assert!(matches!(
        wait(&mut attached),
        Err(AudioPcmMixerBridgeError::AlreadyTaken)
    ));
    gated.finish();
}

fn bridge_with_ring(gated: &GatedWorker) -> AudioPcmBridgeFuture {
    let (producer, endpoint) = playback_ring(0);
    drop(producer);
    AudioPcmBridgeFuture::new(&gated.worker, endpoint, BATCH).unwrap()
}

#[test]
fn mixer_bridge_refreshes_plans_and_latches_source_faults_with_cancellation() {
    let context = MainContext::new();
    let controller = controller(&context);
    let gated = float_worker(AudioPcmDirection::Playback);
    let stereo = binding(STEREO_CARD, SoundMode::Stereo);

    let mut attached =
        AudioPcmMixerBridge::bind(&controller, bridge_with_ring(&gated), stereo).unwrap();
    let half = Volume::new(HALF).unwrap();
    let volume = controller.request(AudioCommand::SetGlobalVolume(half));
    context.iteration().unwrap();
    drop(volume);
    attached.cancellation().unwrap().cancel();
    let outcome = mixer_outcome(&mut attached);
    assert!(outcome.fault.is_none());
    let plan = completed(outcome.bridge).recovery.plan.unwrap();
    assert_eq!(
        plan.master_volume(),
        half,
        "the latest complete plan was selected"
    );

    let mut attached =
        AudioPcmMixerBridge::bind(&controller, bridge_with_ring(&gated), stereo).unwrap();
    let (wake, waker) = counting_waker();
    assert!(poll_once(&mut attached, &waker).is_pending());
    assert_eq!(gated.worker.status().queued, 1);
    let select = controller.request(AudioCommand::Select(AudioSelection {
        card: SURROUND_CARD,
        mode: SoundMode::Stereo,
    }));
    context.iteration().unwrap();
    drop(select);
    assert!(wake.count() >= 1, "the change callback woke the attachment");
    let outcome = mixer_outcome(&mut attached);
    assert!(matches!(
        outcome.fault,
        Some(AudioPcmMixerBridgeFault::SelectionChanged {
            observed: Some(AudioSelection {
                card: SURROUND_CARD,
                ..
            })
        })
    ));
    assert_eq!(
        completed(outcome.bridge).reason,
        AudioPcmBridgeStop::Cancelled
    );
    assert_eq!(gated.worker.status().outstanding, 0);

    let surround = binding(SURROUND_CARD, SoundMode::Stereo);
    let mut attached =
        AudioPcmMixerBridge::bind(&controller, bridge_with_ring(&gated), surround).unwrap();
    drop(controller);
    let outcome = mixer_outcome(&mut attached);
    assert!(matches!(
        outcome.fault,
        Some(AudioPcmMixerBridgeFault::ControllerDropped)
    ));
    assert_eq!(outcome.binding, surround);
    assert_eq!(
        completed(outcome.bridge).reason,
        AudioPcmBridgeStop::Cancelled
    );
    gated.finish();
}

#[test]
fn mix_playback_constructor_mixes_once_and_stop_returns_every_owner() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let mut future = AudioPcmMixPlaybackFuture::new(
        &gated.worker,
        mixer(PcmMixOutputPolicy::ClampNormalized, BATCH),
        alignment(2),
        mix_inputs(),
    )
    .unwrap();
    assert_eq!(
        gated.worker.status().outstanding,
        0,
        "construction mixes without native work"
    );
    let stop = future.cancellation();
    assert!(stop.cancel());
    assert!(!stop.cancel());
    let outcome = mix_outcome(&mut future);
    assert!(matches!(
        outcome.fault,
        Some(AudioPcmMixPlaybackFault::Cancelled)
    ));
    assert!(outcome.stop_requested);
    assert!(matches!(
        outcome.native,
        AudioPcmMixPlaybackNative::NotSubmitted
    ));
    assert_eq!(
        outcome.unsubmitted_output.as_deref(),
        Some(&[0.5, -0.125, -0.75, 1.0][..])
    );
    assert_eq!(outcome.inputs.len(), 2);
    assert_eq!(
        outcome.inputs[0].samples,
        [0.5, 0.25, -0.5, 1.0],
        "inputs stay unchanged"
    );
    assert_eq!(outcome.inputs[1].samples, [0.25, -0.5]);
    assert_eq!(outcome.alignment, alignment(2));
    assert_eq!(outcome.mixer.max_frames(), BATCH);
    assert!(
        outcome.info.is_none() && outcome.info_rejection.is_none() && outcome.resampling.is_none()
    );
    assert!(format!("{outcome:?}").contains("NotSubmitted"));
    assert!(wait(&mut future).is_err(), "the outcome transfers once");
    assert!(!stop.cancel());
    gated.finish();
}

#[test]
fn mix_playback_constructor_rejections_return_the_mixer_and_original_inputs() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let capture = float_worker(AudioPcmDirection::Capture);
    let clamp = PcmMixOutputPolicy::ClampNormalized;
    let reject = |worker: &GatedWorker, mixer, alignment, inputs| {
        AudioPcmMixPlaybackFuture::new(&worker.worker, mixer, alignment, inputs)
            .err()
            .expect("constructor rejection")
    };
    let mut zero_rate = alignment(2);
    zero_rate.sample_rate = 0;
    let error = reject(&gated, mixer(clamp, BATCH), zero_rate, mix_inputs());
    assert!(matches!(
        error.reason,
        AudioPcmMixPlaybackCreateReason::InvalidAlignment
    ));
    assert_eq!(error.inputs.len(), 2);
    assert!(error.to_string().contains("InvalidAlignment"));
    let mut overflow = alignment(2);
    overflow.start_frame = u64::MAX;
    let error = reject(&gated, error.mixer, overflow, mix_inputs());
    assert!(matches!(
        error.reason,
        AudioPcmMixPlaybackCreateReason::InvalidAlignment
    ));
    let mut one = mix_inputs();
    one.pop();
    let error = reject(&gated, error.mixer, alignment(2), one);
    assert!(matches!(
        error.reason,
        AudioPcmMixPlaybackCreateReason::InputCount
    ));
    let error = reject(
        &gated,
        mixer(PcmMixOutputPolicy::PreserveFinite, BATCH),
        alignment(2),
        mix_inputs(),
    );
    assert!(matches!(
        error.reason,
        AudioPcmMixPlaybackCreateReason::UnnormalizedPolicy
    ));
    let mut shifted = mix_inputs();
    shifted[1].start_frame += 1;
    let error = reject(&gated, mixer(clamp, BATCH), alignment(2), shifted);
    assert!(matches!(
        error.reason,
        AudioPcmMixPlaybackCreateReason::AlignmentMismatch { stream: 1 }
    ));
    assert_eq!(error.inputs[1].start_frame, MIX_START + 1);
    let error = reject(&capture, error.mixer, alignment(2), mix_inputs());
    assert!(matches!(
        error.reason,
        AudioPcmMixPlaybackCreateReason::Worker(AudioPcmRejection::WrongDirection)
    ));
    let mut short = mix_inputs();
    short[0].samples.truncate(2);
    let error = reject(&gated, error.mixer, alignment(2), short);
    assert!(matches!(
        error.reason,
        AudioPcmMixPlaybackCreateReason::Mixing(PcmMixingError::FrameCountMismatch { stream: 0 })
    ));
    assert_eq!(
        error.mixer.max_frames(),
        BATCH,
        "the same mixer survives every rejection"
    );
    assert_eq!(gated.worker.status().outstanding, 0);
    gated.finish();
    capture.finish();
}

#[test]
fn mix_playback_reports_info_failure_stop_worker_loss_and_closed_admission() {
    let clamp = PcmMixOutputPolicy::ClampNormalized;
    let create = |gated: &GatedWorker| {
        AudioPcmMixPlaybackFuture::new(
            &gated.worker,
            mixer(clamp, BATCH),
            alignment(2),
            mix_inputs(),
        )
        .unwrap()
    };
    let gated = float_worker(AudioPcmDirection::Playback);
    let mut future = create(&gated);
    let (_, waker) = counting_waker();
    assert!(
        poll_once(&mut future, &waker).is_pending(),
        "Info is queued before the refusal"
    );
    gated.release();
    let outcome = mix_outcome(&mut future);
    assert!(matches!(
        outcome.fault,
        Some(AudioPcmMixPlaybackFault::InfoFailed)
    ));
    assert!(matches!(
        outcome.info,
        Some(Err(AudioPcmWorkerError::InitializationFailed {
            request: AudioPcmWorkerRequest::Info,
            ..
        }))
    ));
    assert!(!outcome.stop_requested);
    assert_eq!(
        outcome.unsubmitted_output.unwrap().len(),
        4,
        "the mixed vector stays owned"
    );
    gated.finish();

    let gated = float_worker(AudioPcmDirection::Playback);
    let mut future = create(&gated);
    let (wake, waker) = counting_waker();
    assert!(poll_once(&mut future, &waker).is_pending());
    assert_eq!(gated.worker.status().queued, 1);
    future.cancellation().cancel();
    assert_eq!(wake.count(), 1);
    let outcome = mix_outcome(&mut future);
    assert!(
        matches!(outcome.fault, Some(AudioPcmMixPlaybackFault::Cancelled)),
        "a stop that withdrew the queued Info is reported as the stop: {:?}",
        outcome.fault
    );
    assert!(matches!(
        outcome.info,
        Some(Err(AudioPcmWorkerError::Cancelled {
            request: AudioPcmWorkerRequest::Info
        }))
    ));
    assert_eq!(gated.worker.status().outstanding, 0);
    gated.worker.request_shutdown();
    let mut closed = create(&gated);
    let outcome = mix_outcome(&mut closed);
    assert!(matches!(
        outcome.fault,
        Some(AudioPcmMixPlaybackFault::InfoRejected)
    ));
    assert!(matches!(
        outcome.info_rejection.unwrap().reason(),
        AudioPcmRejection::Closed
    ));
    gated.finish();

    let gated = float_worker(AudioPcmDirection::Playback);
    let mut orphan = create(&gated);
    drop(gated);
    let outcome = mix_outcome(&mut orphan);
    assert!(matches!(
        outcome.fault,
        Some(AudioPcmMixPlaybackFault::WorkerUnavailable)
    ));
    assert_eq!(outcome.inputs.len(), 2);
}

#[test]
fn mix_resampled_preflight_converts_differing_rates_and_bypasses_equal_rates() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let clamp = PcmMixOutputPolicy::ClampNormalized;
    let identity = || {
        let sources = [
            mix_source(&STEREO, &IDENTITY, Volume::FULL),
            mix_source(&STEREO, &IDENTITY, Volume::FULL),
        ];
        PcmMixer::new(
            PcmMixingPlan::new(&STEREO, &sources, Volume::FULL, clamp).unwrap(),
            256,
        )
        .unwrap()
    };
    let low_rate = SAMPLE_RATE / 2;
    let inputs = |low_start: u64, high_start: u64| {
        vec![
            owned(&STEREO, &[0.25; 200], low_start, low_rate),
            owned(&STEREO, &[0.125; 400], high_start, SAMPLE_RATE),
        ]
    };
    let destination = |start_frame, frames| AudioPcmMixAlignment {
        start_frame,
        frames,
        sample_rate: SAMPLE_RATE,
    };
    let tail = AudioPcmMixResampleTail::RetainOutputSuffix;
    let mut future = AudioPcmMixPlaybackFuture::new_resampled(
        &gated.worker,
        identity(),
        destination(100, 128),
        inputs(50, 100),
        tail,
    )
    .unwrap();
    future.cancellation().cancel();
    let outcome = mix_outcome(&mut future);
    let recovery = outcome.resampling.expect("conversion provenance");
    assert_eq!(recovery.tail, tail);
    assert_eq!(
        recovery.original_inputs[0].samples.len(),
        200,
        "originals are retained"
    );
    let converted = &recovery.sources[0];
    assert_eq!(
        converted.converter.as_ref().unwrap().state(),
        PcmResampleState::Finished
    );
    assert_eq!(converted.input_consumed, 100);
    assert_eq!(converted.produced_frames, (100 + 31) * 2);
    assert_eq!(converted.selected_frames, 128);
    assert!(converted.padding_frames_added > 0);
    assert_eq!(converted.filter_info().unwrap().phases, 2);
    let bypass = &recovery.sources[1];
    assert!(bypass.converter.is_none() && bypass.filter_info().is_none());
    assert_eq!(
        bypass.converted_samples,
        recovery.original_inputs[1].samples
    );
    assert_eq!((bypass.produced_frames, bypass.selected_frames), (200, 128));
    assert_eq!(outcome.inputs[0].start_frame, 100);
    assert_eq!(outcome.inputs[0].sample_rate, SAMPLE_RATE);
    assert_eq!(outcome.inputs[0].samples.len(), 256);
    let mixed = outcome.unsubmitted_output.unwrap();
    assert!((mixed[200] - 0.375).abs() < DC_TOLERANCE && (mixed[201] - 0.375).abs() < DC_TOLERANCE);

    let reason = |inputs, alignment, tail| {
        let error = AudioPcmMixPlaybackFuture::new_resampled(
            &gated.worker,
            identity(),
            alignment,
            inputs,
            tail,
        )
        .err()
        .expect("preparation rejection");
        assert_eq!(error.resampling.original_inputs.len(), 2);
        match error.playback.reason {
            AudioPcmMixPlaybackCreateReason::Resampling(reason) => reason,
            other => panic!("expected a resampling reason, got {other:?}"),
        }
    };
    use AudioPcmMixResampleReason as Reason;
    let exact = AudioPcmMixResampleTail::RequireExactOutput;
    assert_eq!(
        reason(inputs(50, 100), destination(100, 128), exact),
        Reason::Length { stream: 0 }
    );
    assert_eq!(
        reason(inputs(51, 100), destination(100, 128), tail),
        Reason::Origin { stream: 0 }
    );
    let mut reversed = inputs(50, 100);
    reversed[1].channels.reverse();
    assert_eq!(
        reason(reversed, destination(100, 128), tail),
        Reason::ChannelMap { stream: 1 }
    );
    let mut invalid = inputs(50, 100);
    invalid[0].samples[7] = f32::NAN;
    assert_eq!(
        reason(invalid, destination(100, 128), tail),
        Reason::Source { stream: 0 }
    );
    assert_eq!(
        reason(inputs(50, 100), destination(100, 257), tail),
        Reason::Destination
    );
    let mut single = inputs(50, 100);
    single.pop();
    let error = AudioPcmMixPlaybackFuture::new_resampled(
        &gated.worker,
        identity(),
        destination(100, 128),
        single,
        tail,
    )
    .err()
    .unwrap();
    assert!(matches!(
        error.playback.reason,
        AudioPcmMixPlaybackCreateReason::Resampling(Reason::Capacity)
    ));
    gated.finish();
}

#[test]
fn ring_playback_constructor_rejections_preserve_the_ongoing_mixer() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let capture = float_worker(AudioPcmDirection::Capture);
    let underrun = PcmRingMixUnderrun::WaitForAll;
    let reject = |worker: &GatedWorker, ring, alignment| {
        AudioPcmRingPlayback::new(&worker.worker, ring, alignment, underrun)
            .err()
            .expect("ring playback rejection")
    };
    let (mut producers, ring) = ring_mixer(PcmMixOutputPolicy::ClampNormalized);
    let error = reject(&gated, ring, ring_alignment(0));
    assert!(matches!(
        error.reason,
        AudioPcmRingPlaybackCreateReason::Alignment
    ));
    assert_eq!(error.underrun, underrun);
    let error = reject(&gated, error.mixer, ring_alignment(BATCH + 1));
    assert!(matches!(
        error.reason,
        AudioPcmRingPlaybackCreateReason::Alignment
    ));
    let mut zero_rate = ring_alignment(BATCH);
    zero_rate.sample_rate = 0;
    let error = reject(&gated, error.mixer, zero_rate);
    assert!(matches!(
        error.reason,
        AudioPcmRingPlaybackCreateReason::Alignment
    ));
    let error = reject(&capture, error.mixer, ring_alignment(BATCH));
    assert!(matches!(
        error.reason,
        AudioPcmRingPlaybackCreateReason::Worker(AudioPcmRejection::WrongDirection)
    ));
    assert!(error.to_string().contains("WrongDirection"));
    let mut ring = error.mixer;
    producers[0].push_interleaved(&FRAMES[..2]).unwrap();
    let mut output = [0.0; 4];
    assert!(matches!(
        ring.process_into(2, underrun, &mut output),
        Ok(PcmRingMixStep::Pending(_))
    ));
    let error = reject(&gated, ring, ring_alignment(2));
    assert!(matches!(
        error.reason,
        AudioPcmRingPlaybackCreateReason::PendingBlock
    ));
    assert!(
        error.mixer.progress().unwrap().pending,
        "the pending block is preserved"
    );
    assert_eq!(error.mixer.source_samples(0).unwrap(), &FRAMES[..2]);

    let (_producers, preserve) = ring_mixer(PcmMixOutputPolicy::PreserveFinite);
    let error = reject(&gated, preserve, ring_alignment(BATCH));
    assert!(matches!(
        error.reason,
        AudioPcmRingPlaybackCreateReason::UnnormalizedPolicy
    ));
    gated.finish();
    capture.finish();
}

#[test]
fn ring_playback_stop_before_the_first_poll_finishes_without_native_work() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let (_producers, ring) = ring_mixer(PcmMixOutputPolicy::ClampNormalized);
    let mut playback = AudioPcmRingPlayback::new(
        &gated.worker,
        ring,
        ring_alignment(2),
        PcmRingMixUnderrun::WaitForAll,
    )
    .unwrap();
    assert!(playback.source_progress().is_none());
    assert!(playback.info().is_none());
    let control = playback.control();
    assert!(!control.nudge(), "no waker is registered before polling");
    assert!(control.stop());
    assert!(!control.stop());
    let recovery = finished(&mut playback);
    assert!(matches!(
        recovery.cause,
        AudioPcmRingPlaybackCause::Cancelled
    ));
    assert!(matches!(
        recovery.native,
        AudioPcmMixPlaybackNative::NotSubmitted
    ));
    assert!(recovery.stop_requested && !recovery.input_end_requested);
    assert_eq!(recovery.delivered_blocks, 0);
    assert_eq!(recovery.unsubmitted_output.as_ref().unwrap().len(), 4);
    assert!(!recovery.unsubmitted_output_mixed, "no block was mixed");
    assert_eq!(recovery.mixer.sources.len(), 2);
    assert!(recovery.info.is_none() && recovery.notified_sources.is_none());
    assert_eq!(recovery.alignment, ring_alignment(2));
    assert_eq!(gated.worker.status().outstanding, 0);
    assert!(format!("{recovery:?}").contains("Cancelled"));

    let mut next = playback.next();
    assert!(matches!(
        wait(&mut next),
        Err(AudioPcmRingPlaybackError::AlreadyTaken)
    ));
    assert!(!control.stop() && !control.end_input() && !control.nudge());
    let error = playback.continue_with_buffer(vec![0.0; 4]).unwrap_err();
    assert_eq!(error.reason, AudioPcmRingPlaybackError::NotBetweenBlocks);
    assert_eq!(error.buffer.len(), 4);
    let plan = PcmMixingPlan::new(
        &STEREO,
        &[],
        Volume::FULL,
        PcmMixOutputPolicy::ClampNormalized,
    )
    .unwrap();
    assert!(matches!(
        playback.replace_plan(plan),
        Err(AudioPcmRingPlaybackPlanError::State {
            cause: AudioPcmRingPlaybackError::NotBetweenBlocks,
            ..
        })
    ));
    gated.finish();
}

#[test]
fn ring_playback_info_outcomes_end_with_one_owned_recovery() {
    let underrun = PcmRingMixUnderrun::WaitForAll;
    let (_, waker) = counting_waker();

    let gated = float_worker(AudioPcmDirection::Playback);
    let (_producers, ring) = ring_mixer(PcmMixOutputPolicy::ClampNormalized);
    let mut playback =
        AudioPcmRingPlayback::new(&gated.worker, ring, ring_alignment(2), underrun).unwrap();
    assert!(poll_once(&mut playback.next(), &waker).is_pending());
    gated.release();
    let recovery = finished(&mut playback);
    assert!(
        matches!(recovery.cause, AudioPcmRingPlaybackCause::AdmissionClosed),
        "{:?}",
        recovery.cause
    );
    assert!(matches!(
        recovery.admission_closed,
        Some(AudioPcmRejection::InitializationFailed(_))
    ));
    assert!(matches!(
        recovery.info,
        Some(Err(AudioPcmWorkerError::InitializationFailed {
            request: AudioPcmWorkerRequest::Info,
            ..
        }))
    ));
    gated.finish();

    let gated = float_worker(AudioPcmDirection::Playback);
    let (_producers, ring) = ring_mixer(PcmMixOutputPolicy::ClampNormalized);
    let mut playback =
        AudioPcmRingPlayback::new(&gated.worker, ring, ring_alignment(2), underrun).unwrap();
    assert!(poll_once(&mut playback.next(), &waker).is_pending());
    assert!(playback.control().end_input());
    let recovery = finished(&mut playback);
    assert!(matches!(
        recovery.cause,
        AudioPcmRingPlaybackCause::InputEnded
    ));
    assert!(recovery.input_end_requested && !recovery.stop_requested);
    assert!(matches!(
        recovery.info,
        Some(Err(AudioPcmWorkerError::Cancelled { .. }))
    ));
    assert_eq!(
        gated.worker.status().outstanding,
        0,
        "the queued Info was withdrawn"
    );

    let (_producers, ring) = ring_mixer(PcmMixOutputPolicy::ClampNormalized);
    let mut playback =
        AudioPcmRingPlayback::new(&gated.worker, ring, ring_alignment(2), underrun).unwrap();
    assert!(poll_once(&mut playback.next(), &waker).is_pending());
    gated.worker.request_shutdown();
    let recovery = finished(&mut playback);
    assert!(matches!(
        recovery.cause,
        AudioPcmRingPlaybackCause::AdmissionClosed
    ));
    assert!(matches!(
        recovery.admission_closed,
        Some(AudioPcmRejection::Closed)
    ));
    gated.finish();
}

#[test]
fn ring_playback_notified_sources_survive_stop_and_constructor_rejection() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let underrun = PcmRingMixUnderrun::WaitForAll;
    let notified = || -> (Vec<PcmNotifiedProducer>, Vec<PcmNotifiedConsumer>) {
        (0..2)
            .map(|_| pcm_notified_stream(&STEREO, RING_FRAMES).unwrap())
            .unzip()
    };
    let plan = || {
        let sources = [
            mix_source(&STEREO, &IDENTITY, Volume::FULL),
            mix_source(&STEREO, &IDENTITY, Volume::FULL),
        ];
        PcmMixer::new(
            PcmMixingPlan::new(
                &STEREO,
                &sources,
                Volume::FULL,
                PcmMixOutputPolicy::ClampNormalized,
            )
            .unwrap(),
            BATCH,
        )
        .unwrap()
    };

    let (mut producers, mut consumers) = notified();
    producers[0].push_interleaved(&FRAMES[..2]).unwrap();
    let (_wrong_producer, wrong) =
        pcm_notified_stream(&[FrontRight, FrontLeft], RING_FRAMES).unwrap();
    consumers[1] = wrong;
    let error = AudioPcmRingPlayback::new_notified(
        &gated.worker,
        plan(),
        consumers,
        ring_alignment(2),
        underrun,
    )
    .err()
    .unwrap();
    assert!(matches!(
        error.reason,
        AudioPcmRingPlaybackNotifiedCreateReason::Mixing(PcmRingMixError::Mixing(
            PcmMixingError::InputMapMismatch { stream: 1 }
        ))
    ));
    assert_eq!(error.sources.len(), 2);
    assert_eq!(error.sources[1].channels(), [FrontRight, FrontLeft]);
    let (_, consumers) = notified();
    let error = AudioPcmRingPlayback::new_notified(
        &gated.worker,
        error.mixer,
        consumers,
        ring_alignment(0),
        underrun,
    )
    .err()
    .unwrap();
    assert!(matches!(
        error.reason,
        AudioPcmRingPlaybackNotifiedCreateReason::Playback(
            AudioPcmRingPlaybackCreateReason::Alignment
        )
    ));
    assert_eq!(error.sources.len(), 2, "every notified wrapper is restored");

    let (mut producers, consumers) = notified();
    producers[0].push_interleaved(&FRAMES[..4]).unwrap();
    let mut playback = AudioPcmRingPlayback::new_notified(
        &gated.worker,
        plan(),
        consumers,
        ring_alignment(2),
        underrun,
    )
    .unwrap();
    let (wake, waker) = counting_waker();
    assert!(poll_once(&mut playback.next(), &waker).is_pending());
    assert!(playback.control().stop());
    assert_eq!(wake.count(), 1);
    let recovery = finished(&mut playback);
    assert!(matches!(
        recovery.cause,
        AudioPcmRingPlaybackCause::Cancelled
    ));
    assert!(matches!(
        recovery.info,
        Some(Err(AudioPcmWorkerError::Cancelled { .. }))
    ));
    assert!(
        recovery.mixer.sources.is_empty(),
        "consumers moved back to their notified wrappers"
    );
    let mut sources = recovery
        .notified_sources
        .expect("restored notified consumers");
    assert_eq!(sources.len(), 2);
    let mut output = [0.0; 4];
    let read = sources[0]
        .pop_interleaved(&mut output, PcmUnderflow::LeaveUnfilled)
        .unwrap();
    assert_eq!(
        (read.frames_read, output),
        (2, [0.25, -0.25, 0.5, -0.5]),
        "no source was consumed"
    );
    let (readable, readable_waker) = counting_waker();
    let mut context = std::task::Context::from_waker(&readable_waker);
    let mut one = [0.0; 2];
    assert!(
        sources[1]
            .poll_pop_interleaved(&mut context, &mut one)
            .is_pending()
    );
    producers[1].push_interleaved(&FRAMES[..2]).unwrap();
    assert_eq!(
        readable.count(),
        1,
        "restored wrappers keep their notification pairing"
    );
    gated.finish();
}
