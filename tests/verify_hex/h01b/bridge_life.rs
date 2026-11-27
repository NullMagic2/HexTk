//! Module: hex_toolkit.tests.verify_hex.h01b.bridge_life
//! Purpose: Prove the continuous PCM bridge's pre-native lifecycle: capture ramps, plan
//! revisions, converter admission for integer formats and terminal recovery of every owner.
//! Created: 2026-11-25
//! Architecture: Gated workers hold the lazy Info request in the queue (or fail it through the
//! real out-of-range open refusal), so stop, closure and failure arrive before any native
//! sample request. Rings, plans, ramp processors and converters return in typed recoveries.

use crate::hex_h01b_support::{
    FactoryEnd, SAMPLE_RATE, STEREO, assert_no_sound_node, counting_waker, float_worker,
    gated_worker, poll_once, wait,
};
use hex_toolkit::ChannelPosition::{FrontCenter, FrontLeft, FrontRight};
use hex_toolkit::{
    AudioPcmAccess, AudioPcmBridgeCompletion, AudioPcmBridgeEndpoint, AudioPcmBridgeFailure,
    AudioPcmBridgeFailureCause, AudioPcmBridgeFuture, AudioPcmBridgeProcessingPlanReason,
    AudioPcmBridgeRampEnableError, AudioPcmBridgeRecovery, AudioPcmBridgeResampleEnableReason,
    AudioPcmBridgeStop, AudioPcmDirection, AudioPcmFormat, AudioPcmWorkerError,
    AudioPcmWorkerRequest, ChannelControl, ChannelPosition, MAX_PCM_RAMP_FRAMES,
    PcmNotifiedConsumer, PcmProcessingPlan, PcmResampleConfig, PcmResampleOutput, PcmResampleState,
    PcmResampler, PcmUnderflow, Volume, pcm_notified_stream,
};

const RING_FRAMES: usize = 8;
const BATCH: usize = 4;
const RAMP: u64 = 32;
const HALF: f32 = 0.5;
const QUARTER: f32 = 0.25;
const FRAMES: [f32; 6] = [0.25, -0.25, 0.5, -0.5, 0.75, -0.75];
const MONO: [ChannelPosition; 1] = [FrontCenter];
const CONVERTER_SOURCE_RATE: u32 = 44_100;

type BridgeResult = Result<AudioPcmBridgeCompletion, AudioPcmBridgeFailure>;

fn completed(result: BridgeResult) -> AudioPcmBridgeCompletion {
    match result {
        Ok(completion) => completion,
        Err(failure) => panic!("expected bridge completion, got {failure:?}"),
    }
}

fn plan(master: f32) -> PcmProcessingPlan {
    let control = |position| ChannelControl {
        position,
        volume: Volume::FULL,
        muted: false,
    };
    PcmProcessingPlan::new(
        Volume::new(master).unwrap(),
        &[control(FrontLeft), control(FrontRight)],
    )
    .unwrap()
}

fn converter(output: PcmResampleOutput, channels: &[ChannelPosition]) -> PcmResampler {
    PcmResampler::new(
        PcmResampleConfig {
            source_rate: CONVERTER_SOURCE_RATE,
            destination_rate: SAMPLE_RATE,
            output,
        },
        channels,
    )
    .unwrap()
}

fn assert_untouched_recovery(recovery: &AudioPcmBridgeRecovery) {
    assert!(
        recovery.buffer.is_empty(),
        "no ring or native sample was staged"
    );
    assert_eq!(
        (recovery.pending_offset_frames, recovery.pending_frames),
        (0, 0)
    );
    assert!(
        recovery.storage.is_none(),
        "no native sample request existed"
    );
    assert_eq!(recovery.progress, Default::default());
}

#[test]
fn capture_ramp_admission_validates_before_polling_and_closure_returns_unadvanced_gains() {
    let gated = float_worker(AudioPcmDirection::Capture);
    let (producer, consumer) = pcm_notified_stream(&STEREO, RING_FRAMES).unwrap();
    let mut bridge = AudioPcmBridgeFuture::new(
        &gated.worker,
        AudioPcmBridgeEndpoint::Capture(producer),
        BATCH,
    )
    .unwrap();
    assert_eq!(
        bridge.enable_ramp(RAMP),
        Err(AudioPcmBridgeRampEnableError::PlanRequired)
    );
    assert!(bridge.ramp_snapshot().is_none());
    assert!(
        bridge
            .replace_processing_plan(Some(plan(HALF)))
            .unwrap()
            .is_none()
    );
    assert_eq!(
        bridge.enable_ramp(MAX_PCM_RAMP_FRAMES + 1),
        Err(AudioPcmBridgeRampEnableError::DurationTooLong)
    );
    assert!(
        bridge.ramp_snapshot().is_none(),
        "a rejected ramp installs nothing"
    );
    bridge.enable_ramp(MAX_PCM_RAMP_FRAMES).unwrap();
    assert_eq!(
        bridge.enable_ramp(RAMP),
        Err(AudioPcmBridgeRampEnableError::AlreadyEnabled)
    );
    let snapshot = bridge.ramp_snapshot().unwrap();
    assert_eq!(snapshot.current_gains(), [0.5, 0.5]);
    assert!(
        !snapshot.is_active(),
        "installation alone starts no transition"
    );
    let error = bridge.replace_processing_plan(None).unwrap_err();
    assert_eq!(
        error.reason,
        AudioPcmBridgeProcessingPlanReason::RampRequiresPlan
    );
    assert!(
        error.requested.is_none(),
        "the bypass request is returned as given"
    );
    assert_eq!(
        bridge.processing_plan().unwrap().master_volume(),
        Volume::new(HALF).unwrap()
    );
    let previous = bridge.replace_processing_plan(Some(plan(QUARTER))).unwrap();
    assert_eq!(
        previous.unwrap().master_volume(),
        Volume::new(HALF).unwrap()
    );
    assert_eq!(
        bridge.ramp_snapshot().unwrap().current_gains(),
        [0.5, 0.5],
        "a scheduled target does not move committed gains before a batch"
    );

    let (wake, waker) = counting_waker();
    assert!(poll_once(&mut bridge, &waker).is_pending());
    assert_eq!(
        gated.worker.status().queued,
        1,
        "only the lazy Info is queued"
    );
    assert_eq!(
        bridge.enable_ramp(RAMP),
        Err(AudioPcmBridgeRampEnableError::AlreadyPolled)
    );
    assert!(bridge.capture_input_end().is_some());
    drop(consumer);
    assert!(
        wake.count() >= 1,
        "consumer closure wakes the capture bridge"
    );
    let completion = completed(wait(&mut bridge));
    assert_eq!(completion.reason, AudioPcmBridgeStop::CaptureConsumerClosed);
    let recovery = completion.recovery;
    assert_untouched_recovery(&recovery);
    assert_eq!(recovery.endpoint.direction(), AudioPcmDirection::Capture);
    assert_eq!(
        recovery.plan.unwrap().master_volume(),
        Volume::new(QUARTER).unwrap(),
        "the scheduled plan is returned"
    );
    let ramp = recovery.ramp.unwrap();
    assert!(!ramp.has_pending_preview());
    assert_eq!(
        ramp.snapshot().current_gains(),
        [0.5, 0.5],
        "no publication means zero ramp advance"
    );
    assert_eq!(
        gated.worker.status().outstanding,
        0,
        "the queued Info was withdrawn"
    );
    let error = bridge
        .replace_processing_plan(Some(plan(HALF)))
        .unwrap_err();
    assert_eq!(error.reason, AudioPcmBridgeProcessingPlanReason::Finished);
    assert_eq!(
        error.requested.unwrap().master_volume(),
        Volume::new(HALF).unwrap()
    );
    assert!(bridge.capture_input_end().is_none());
    assert!(
        !bridge.cancellation().cancel(),
        "a finished bridge ignores cancellation"
    );
    gated.finish();
    assert_no_sound_node();
}

#[test]
fn capture_ramps_return_their_processor_on_failure_end_of_input_and_immediate_gain() {
    for scenario in ["failure", "end", "immediate"] {
        let gated = float_worker(AudioPcmDirection::Capture);
        let (producer, _consumer) = pcm_notified_stream(&STEREO, RING_FRAMES).unwrap();
        let mut bridge = AudioPcmBridgeFuture::new(
            &gated.worker,
            AudioPcmBridgeEndpoint::Capture(producer),
            BATCH,
        )
        .unwrap();
        bridge.replace_processing_plan(Some(plan(HALF))).unwrap();
        let duration = if scenario == "immediate" { 0 } else { RAMP };
        bridge.enable_ramp(duration).unwrap();
        let (_, waker) = counting_waker();
        let recovery = match scenario {
            "failure" => {
                assert!(poll_once(&mut bridge, &waker).is_pending());
                gated.await_factory();
                gated.release();
                match wait(&mut bridge) {
                    Err(AudioPcmBridgeFailure::Failed {
                        cause:
                            AudioPcmBridgeFailureCause::Worker(
                                AudioPcmWorkerError::InitializationFailed {
                                    request: AudioPcmWorkerRequest::Info,
                                    ..
                                },
                            ),
                        recovery,
                    }) => recovery,
                    other => panic!("expected the Info failure, got {other:?}"),
                }
            }
            "end" => {
                assert!(bridge.capture_input_end().unwrap().finish());
                let completion = completed(wait(&mut bridge));
                assert_eq!(completion.reason, AudioPcmBridgeStop::CaptureInputEnded);
                completion.recovery
            }
            _ => {
                assert!(poll_once(&mut bridge, &waker).is_pending());
                assert!(bridge.cancellation().cancel());
                let completion = completed(wait(&mut bridge));
                assert_eq!(completion.reason, AudioPcmBridgeStop::Cancelled);
                completion.recovery
            }
        };
        assert_untouched_recovery(&recovery);
        let ramp = recovery.ramp.expect("the ramp processor is returned");
        assert!(!ramp.has_pending_preview(), "{scenario}");
        assert_eq!(ramp.snapshot().current_gains(), [0.5, 0.5], "{scenario}");
        assert_eq!(ramp.snapshot().completed_frames(), 0, "{scenario}");
        assert!(matches!(
            wait(&mut bridge),
            Err(AudioPcmBridgeFailure::AlreadyTaken)
        ));
        gated.finish();
    }
    assert_no_sound_node();
}

#[test]
fn a_capture_bridge_whose_consumer_closed_first_ends_without_admitting_info() {
    let gated = float_worker(AudioPcmDirection::Capture);
    let (producer, consumer) = pcm_notified_stream(&STEREO, RING_FRAMES).unwrap();
    let mut bridge = AudioPcmBridgeFuture::new(
        &gated.worker,
        AudioPcmBridgeEndpoint::Capture(producer),
        BATCH,
    )
    .unwrap();
    bridge.replace_processing_plan(Some(plan(HALF))).unwrap();
    drop(consumer);
    let completion = completed(wait(&mut bridge));
    assert_eq!(completion.reason, AudioPcmBridgeStop::CaptureConsumerClosed);
    assert_untouched_recovery(&completion.recovery);
    assert_eq!(
        gated.worker.status().outstanding,
        0,
        "no Info was admitted for a closed capture ring"
    );
    assert_eq!(
        completion.recovery.plan.unwrap().master_volume(),
        Volume::new(HALF).unwrap()
    );
    match completion.recovery.endpoint {
        AudioPcmBridgeEndpoint::Capture(producer) => {
            assert_eq!(producer.stats().frames_published, 0);
        }
        other => panic!("expected the capture producer, got {other:?}"),
    }
    gated.finish();
}

#[test]
fn playback_plan_revisions_before_and_during_info_return_the_last_scheduled_plan() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let (mut producer, consumer) = pcm_notified_stream(&STEREO, RING_FRAMES).unwrap();
    producer.push_interleaved(&FRAMES).unwrap();
    let mut bridge = AudioPcmBridgeFuture::new(
        &gated.worker,
        AudioPcmBridgeEndpoint::Playback(consumer),
        BATCH,
    )
    .unwrap();
    assert!(
        bridge
            .replace_processing_plan(Some(plan(HALF)))
            .unwrap()
            .is_none()
    );
    let (_, waker) = counting_waker();
    assert!(poll_once(&mut bridge, &waker).is_pending());
    let previous = bridge.replace_processing_plan(None).unwrap();
    assert_eq!(
        previous.unwrap().master_volume(),
        Volume::new(HALF).unwrap()
    );
    assert!(
        bridge.processing_plan().is_none(),
        "bypass is a valid revision without ramps"
    );
    assert!(
        bridge
            .replace_processing_plan(Some(plan(QUARTER)))
            .unwrap()
            .is_none()
    );
    let mono = PcmProcessingPlan::new(
        Volume::FULL,
        &[ChannelControl {
            position: FrontCenter,
            volume: Volume::FULL,
            muted: false,
        }],
    )
    .unwrap();
    let error = bridge.replace_processing_plan(Some(mono)).unwrap_err();
    assert_eq!(
        error.reason,
        AudioPcmBridgeProcessingPlanReason::ChannelMapMismatch
    );
    assert_eq!(error.requested.unwrap().channel_controls().len(), 1);
    assert_eq!(
        bridge.processing_plan().unwrap().master_volume(),
        Volume::new(QUARTER).unwrap(),
        "a rejected revision keeps the scheduled plan"
    );
    gated.await_factory();
    gated.release();
    let recovery = match wait(&mut bridge) {
        Err(AudioPcmBridgeFailure::Failed {
            cause: AudioPcmBridgeFailureCause::Worker(_),
            recovery,
        }) => recovery,
        other => panic!("expected the Info failure, got {other:?}"),
    };
    assert_untouched_recovery(&recovery);
    assert_eq!(
        recovery.plan.unwrap().master_volume(),
        Volume::new(QUARTER).unwrap()
    );
    assert!(recovery.ramp.is_none() && recovery.resampling.is_none());
    let mut consumer: PcmNotifiedConsumer = match recovery.endpoint {
        AudioPcmBridgeEndpoint::Playback(consumer) => consumer,
        other => panic!("expected the playback consumer, got {other:?}"),
    };
    let mut output = [0.0; 6];
    let read = consumer
        .pop_interleaved(&mut output, PcmUnderflow::LeaveUnfilled)
        .unwrap();
    assert_eq!(
        (read.frames_read, output),
        (3, FRAMES),
        "every raw frame is intact"
    );
    gated.finish();
    assert_no_sound_node();
}

#[test]
fn integer_bridges_admit_only_fresh_clamped_exact_map_converters_and_return_them_unused() {
    let cases = [
        (AudioPcmFormat::Signed16Le, AudioPcmDirection::Playback),
        (AudioPcmFormat::Signed16Le, AudioPcmDirection::Capture),
        (AudioPcmFormat::Signed32Le, AudioPcmDirection::Playback),
        (AudioPcmFormat::Signed32Le, AudioPcmDirection::Capture),
        (
            AudioPcmFormat::Signed24PackedLe,
            AudioPcmDirection::Playback,
        ),
        (AudioPcmFormat::Signed24PackedLe, AudioPcmDirection::Capture),
    ];
    let clamp = PcmResampleOutput::ClampNormalized;
    for (format, direction) in cases {
        let gated = gated_worker(
            direction,
            format,
            AudioPcmAccess::RwInterleaved,
            &STEREO,
            FactoryEnd::Refuse,
        );
        let (mut producer, consumer) = pcm_notified_stream(&STEREO, RING_FRAMES).unwrap();
        let (endpoint, _keep_producer, _keep_consumer) = match direction {
            AudioPcmDirection::Playback => {
                producer.push_interleaved(&FRAMES[..4]).unwrap();
                (
                    AudioPcmBridgeEndpoint::Playback(consumer),
                    Some(producer),
                    None,
                )
            }
            AudioPcmDirection::Capture => (
                AudioPcmBridgeEndpoint::Capture(producer),
                None,
                Some(consumer),
            ),
        };
        let mut bridge =
            AudioPcmBridgeFuture::with_format(&gated.worker, endpoint, BATCH, format, false)
                .unwrap();
        let reasons = [
            (
                converter(clamp, &MONO),
                AudioPcmBridgeResampleEnableReason::ChannelMapMismatch,
            ),
            (
                converter(PcmResampleOutput::PreserveFinite, &STEREO),
                AudioPcmBridgeResampleEnableReason::ClampRequired,
            ),
        ];
        for (candidate, reason) in reasons {
            let error = bridge.enable_resampling(candidate).unwrap_err();
            assert_eq!(error.reason, reason, "{format:?} {direction:?}");
        }
        let mut used = converter(clamp, &STEREO);
        used.process(&[0.0; 4], &mut [0.0; 4]).unwrap();
        let error = bridge.enable_resampling(used).unwrap_err();
        assert_eq!(
            error.reason,
            AudioPcmBridgeResampleEnableReason::ConverterAlreadyUsed
        );
        assert_eq!(
            error.converter.input_frames(),
            2,
            "the used converter is returned as is"
        );
        assert!(bridge.resampler().is_none(), "rejections install nothing");
        bridge.enable_resampling(converter(clamp, &STEREO)).unwrap();
        let installed = bridge.resampler().unwrap();
        assert_eq!(installed.config().source_rate, CONVERTER_SOURCE_RATE);
        assert_eq!(installed.channels(), STEREO);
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
        assert!(bridge.cancellation().cancel());
        let completion = completed(wait(&mut bridge));
        assert_eq!(completion.reason, AudioPcmBridgeStop::Cancelled);
        assert_untouched_recovery(&completion.recovery);
        let resampling = completion
            .recovery
            .resampling
            .expect("the converter returns");
        assert_eq!(resampling.converter.state(), PcmResampleState::Open);
        assert_eq!(
            (
                resampling.converter.input_frames(),
                resampling.converter.output_frames()
            ),
            (0, 0),
            "{format:?} {direction:?}: no conversion ran"
        );
        assert!(resampling.side_buffer.is_empty());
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
    assert_no_sound_node();
}

#[test]
fn capture_end_during_queued_info_is_latched_once_and_unrelated_info_errors_still_fail() {
    let gated = float_worker(AudioPcmDirection::Capture);
    let (producer, mut consumer) = pcm_notified_stream(&STEREO, RING_FRAMES).unwrap();
    let mut bridge = AudioPcmBridgeFuture::new(
        &gated.worker,
        AudioPcmBridgeEndpoint::Capture(producer),
        BATCH,
    )
    .unwrap();
    let (wake, waker) = counting_waker();
    assert!(poll_once(&mut bridge, &waker).is_pending());
    let end = bridge.capture_input_end().unwrap();
    assert!(end.finish(), "the first EOF request is new");
    assert!(!end.clone().finish(), "EOF latches once");
    assert_eq!(wake.count(), 1, "the EOF request wakes the bridge once");
    assert!(
        poll_once(&mut bridge, &waker).is_pending(),
        "Info is not withdrawn by EOF"
    );
    assert_eq!(gated.worker.status().queued, 1);
    gated.await_factory();
    gated.release();
    match wait(&mut bridge) {
        Err(AudioPcmBridgeFailure::Failed {
            cause:
                AudioPcmBridgeFailureCause::Worker(AudioPcmWorkerError::InitializationFailed {
                    request: AudioPcmWorkerRequest::Info,
                    ..
                }),
            recovery,
        }) => {
            assert_untouched_recovery(&recovery);
            assert_eq!(recovery.endpoint.direction(), AudioPcmDirection::Capture);
        }
        other => panic!("an unrelated Info error stays a failure, got {other:?}"),
    }
    assert!(!end.finish(), "a finished bridge ignores EOF");
    let mut output = [0.0; 2];
    let read = consumer
        .pop_interleaved(&mut output, PcmUnderflow::LeaveUnfilled)
        .unwrap();
    assert_eq!(read.frames_read, 0, "nothing was published");
    gated.finish();
    assert_no_sound_node();
}

#[test]
fn default_and_planar_bridges_gate_access_before_touching_the_ring() {
    for (access, planar) in [
        (AudioPcmAccess::RwInterleaved, false),
        (AudioPcmAccess::MmapInterleaved, false),
        (AudioPcmAccess::RwNonInterleaved, true),
    ] {
        let gated = gated_worker(
            AudioPcmDirection::Playback,
            AudioPcmFormat::FloatLe,
            access,
            &STEREO,
            FactoryEnd::Refuse,
        );
        let (mut producer, consumer) = pcm_notified_stream(&STEREO, RING_FRAMES).unwrap();
        producer.push_interleaved(&FRAMES).unwrap();
        let endpoint = AudioPcmBridgeEndpoint::Playback(consumer);
        let error = AudioPcmBridgeFuture::with_format(
            &gated.worker,
            endpoint,
            BATCH,
            AudioPcmFormat::FloatLe,
            !planar,
        )
        .err()
        .expect("the other access mode is refused");
        assert!(
            matches!(
                error.reason,
                hex_toolkit::AudioPcmBridgeCreateReason::Worker(
                    hex_toolkit::AudioPcmRejection::WrongAccess
                )
            ),
            "{access:?}"
        );
        let mut bridge = if planar {
            AudioPcmBridgeFuture::with_format(
                &gated.worker,
                error.endpoint,
                BATCH,
                AudioPcmFormat::FloatLe,
                true,
            )
            .unwrap()
        } else {
            AudioPcmBridgeFuture::new(&gated.worker, error.endpoint, BATCH).unwrap()
        };
        assert_eq!(
            gated.worker.status().outstanding,
            0,
            "construction submits nothing"
        );
        let (_, waker) = counting_waker();
        assert!(poll_once(&mut bridge, &waker).is_pending());
        gated.await_factory();
        gated.release();
        let recovery = match wait(&mut bridge) {
            Err(AudioPcmBridgeFailure::Failed { recovery, .. }) => recovery,
            other => panic!("expected the Info failure, got {other:?}"),
        };
        assert_untouched_recovery(&recovery);
        match recovery.endpoint {
            AudioPcmBridgeEndpoint::Playback(consumer) => {
                assert_eq!(
                    consumer.stats().frames_read,
                    0,
                    "{access:?}: no frame consumed"
                )
            }
            other => panic!("expected the playback consumer, got {other:?}"),
        }
        gated.finish();
    }
    assert_no_sound_node();
}
