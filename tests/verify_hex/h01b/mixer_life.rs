//! Module: hex_toolkit.tests.verify_hex.h01b.mixer_life
//! Purpose: Prove finite mixed playback, resampled mixes, ongoing ring playback and mixer
//! attachment through their pre-native lifecycles: lazy Info, stop and nudge handles,
//! rejections, closure and once-owned recovery of mixers, rings, inputs and converters.
//! Created: 2026-11-25
//! Architecture: Gated workers keep the lazy Info queued (or fail it through the real
//! out-of-range open refusal). No sample request is ever admitted; every outcome is checked for
//! the exact original owners it returns.

use crate::hex_h01b_support::{
    SAMPLE_RATE, STEREO, assert_no_sound_node, counting_waker, float_worker, poll_once, wait,
};
use hex_toolkit::ChannelPosition::FrontCenter;
use hex_toolkit::{
    AudioBackend, AudioCard, AudioCardId, AudioCommand, AudioController, AudioPcmBridgeEndpoint,
    AudioPcmBridgeFuture, AudioPcmBridgeStop, AudioPcmDirection, AudioPcmMixAlignment,
    AudioPcmMixOwnedInput, AudioPcmMixPlaybackCreateReason, AudioPcmMixPlaybackFault,
    AudioPcmMixPlaybackFuture, AudioPcmMixPlaybackNative, AudioPcmMixPlaybackOutcome,
    AudioPcmMixResampleReason, AudioPcmMixResampleTail, AudioPcmMixerBridge,
    AudioPcmMixerBridgeBinding, AudioPcmMixerBridgeError, AudioPcmMixerBridgeFault,
    AudioPcmRejection, AudioPcmRingPlayback, AudioPcmRingPlaybackCause, AudioPcmRingPlaybackError,
    AudioPcmRingPlaybackEvent, AudioPcmRingPlaybackPlanError, AudioPcmRingPlaybackRecovery,
    AudioPcmWorkerError, AudioPcmWorkerRequest, AudioSelection, ChannelPosition, MainContext,
    PcmMixOutputPolicy, PcmMixSourcePlan, PcmMixer, PcmMixingPlan, PcmResampleState,
    PcmRingMixUnderrun, PcmRingMixer, PcmRoutingMatrix, PcmUnderflow, SoundMode, VirtualMixer,
    Volume, pcm_notified_stream, pcm_stream,
};
use std::task::Poll;

const RING_FRAMES: usize = 8;
const BATCH: usize = 4;
const HALF: f32 = 0.5;
const QUARTER: f32 = 0.25;
const MONO: [ChannelPosition; 1] = [FrontCenter];
const IDENTITY: [f64; 4] = [1.0, 0.0, 0.0, 1.0];
const SPLIT: [f64; 2] = [1.0, -1.0];
const HALF_RATE: u32 = SAMPLE_RATE / 2;
const MIX_START: u64 = 960;
const STEREO_CARD: AudioCardId = AudioCardId::new(1);
const OTHER_CARD: AudioCardId = AudioCardId::new(2);
const STEREO_FRAMES: [f32; 8] = [0.5, 0.25, -0.5, 1.0, 0.125, -0.125, 0.0, 0.25];
const MONO_FRAMES: [f32; 4] = [0.25, -0.5, 0.125, 0.0];

fn source(input: &[ChannelPosition], coefficients: &[f64], gain: Volume) -> PcmMixSourcePlan {
    PcmMixSourcePlan {
        routing: PcmRoutingMatrix::new(input, &STEREO, coefficients).unwrap(),
        gain,
    }
}

fn mixing_plan(master: Volume) -> PcmMixingPlan {
    PcmMixingPlan::new(
        &STEREO,
        &[
            source(&STEREO, &IDENTITY, Volume::new(HALF).unwrap()),
            source(&MONO, &SPLIT, Volume::FULL),
        ],
        master,
        PcmMixOutputPolicy::ClampNormalized,
    )
    .unwrap()
}

fn mixer() -> PcmMixer {
    PcmMixer::new(mixing_plan(Volume::FULL), RING_FRAMES).unwrap()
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

fn inputs(frames: usize) -> Vec<AudioPcmMixOwnedInput> {
    vec![
        owned(
            &STEREO,
            &STEREO_FRAMES[..frames * 2],
            MIX_START,
            SAMPLE_RATE,
        ),
        owned(&MONO, &MONO_FRAMES[..frames], MIX_START, SAMPLE_RATE),
    ]
}

fn alignment(frames: usize) -> AudioPcmMixAlignment {
    AudioPcmMixAlignment {
        start_frame: MIX_START,
        frames,
        sample_rate: SAMPLE_RATE,
    }
}

fn outcome(future: &mut AudioPcmMixPlaybackFuture) -> AudioPcmMixPlaybackOutcome {
    wait(future).expect("one mixed-playback outcome")
}

/// Expected mix of the fixture: half of the stereo source plus the split mono source.
fn expected_mix(frames: usize) -> Vec<f32> {
    (0..frames)
        .flat_map(|frame| {
            let mono = MONO_FRAMES[frame];
            [
                STEREO_FRAMES[frame * 2] * HALF + mono,
                STEREO_FRAMES[frame * 2 + 1] * HALF - mono,
            ]
        })
        .collect()
}

#[test]
fn mix_playback_stop_handle_wakes_once_and_lazy_info_is_admitted_only_on_poll() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let mut future =
        AudioPcmMixPlaybackFuture::new(&gated.worker, mixer(), alignment(2), inputs(2)).unwrap();
    assert_eq!(
        gated.worker.status().outstanding,
        0,
        "construction submits no Info"
    );
    let stop = future.cancellation();
    let (wake, waker) = counting_waker();
    assert!(poll_once(&mut future, &waker).is_pending());
    assert_eq!(
        gated.worker.status().queued,
        1,
        "the first poll admits the lazy Info"
    );
    assert!(stop.cancel(), "the first stop is a new request");
    assert_eq!(wake.count(), 1, "the registered waker is woken once");
    assert!(!stop.cancel());
    assert!(!stop.clone().cancel(), "clones share one latched request");
    assert_eq!(wake.count(), 1, "repeated stops do not wake again");
    let result = outcome(&mut future);
    assert!(matches!(
        result.fault,
        Some(AudioPcmMixPlaybackFault::Cancelled)
    ));
    assert!(result.stop_requested);
    assert!(matches!(
        result.info,
        Some(Err(AudioPcmWorkerError::Cancelled {
            request: AudioPcmWorkerRequest::Info
        }))
    ));
    assert!(matches!(
        result.native,
        AudioPcmMixPlaybackNative::NotSubmitted
    ));
    assert_eq!(result.unsubmitted_output.unwrap(), expected_mix(2));
    assert_eq!(
        gated.worker.status().outstanding,
        0,
        "the queued Info was withdrawn"
    );
    assert!(!stop.cancel(), "a finished mix ignores stop");
    assert!(matches!(
        poll_once(&mut future, &waker),
        Poll::Ready(Err(hex_toolkit::AudioPcmMixPlaybackError::AlreadyTaken))
    ));

    let mut dropped =
        AudioPcmMixPlaybackFuture::new(&gated.worker, result.mixer, alignment(2), result.inputs)
            .unwrap();
    assert!(poll_once(&mut dropped, &waker).is_pending());
    assert_eq!(gated.worker.status().queued, 1);
    drop(dropped);
    assert_eq!(
        gated.worker.status().outstanding,
        0,
        "drop withdraws the queued Info"
    );
    gated.finish();
    assert_no_sound_node();
}

#[test]
fn mix_playback_mixers_and_inputs_survive_rejection_failure_and_closed_admission() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let mut skewed = inputs(2);
    skewed[1].start_frame += 1;
    let error = AudioPcmMixPlaybackFuture::new(&gated.worker, mixer(), alignment(2), skewed)
        .err()
        .expect("misaligned source");
    assert!(matches!(
        error.reason,
        AudioPcmMixPlaybackCreateReason::AlignmentMismatch { stream: 1 }
    ));
    let mut repaired = error.inputs;
    repaired[1].start_frame -= 1;
    let mut future =
        AudioPcmMixPlaybackFuture::new(&gated.worker, error.mixer, alignment(2), repaired).unwrap();
    let (_, waker) = counting_waker();
    assert!(poll_once(&mut future, &waker).is_pending());
    gated.await_factory();
    gated.release();
    let failed = outcome(&mut future);
    assert!(matches!(
        failed.fault,
        Some(AudioPcmMixPlaybackFault::InfoFailed)
    ));
    assert!(!failed.stop_requested);
    assert!(matches!(
        failed.info,
        Some(Err(AudioPcmWorkerError::InitializationFailed {
            request: AudioPcmWorkerRequest::Info,
            ..
        }))
    ));
    assert_eq!(
        failed.unsubmitted_output.as_deref(),
        Some(&expected_mix(2)[..])
    );
    assert_eq!(
        failed.inputs[0].samples,
        &STEREO_FRAMES[..4],
        "inputs stay unchanged"
    );

    let mut late =
        AudioPcmMixPlaybackFuture::new(&gated.worker, failed.mixer, alignment(4), inputs(4))
            .unwrap();
    let refused = outcome(&mut late);
    assert!(matches!(
        refused.fault,
        Some(AudioPcmMixPlaybackFault::InfoRejected)
    ));
    let rejection = refused
        .info_rejection
        .expect("the Info rejection is retained");
    assert!(matches!(rejection.request(), AudioPcmWorkerRequest::Info));
    assert!(matches!(
        rejection.reason(),
        AudioPcmRejection::InitializationFailed(_)
    ));
    assert!(refused.info.is_none());
    assert_eq!(refused.unsubmitted_output.unwrap(), expected_mix(4));
    let mut reused = refused.mixer;
    let mut output = vec![0.0; 8];
    let borrowed: Vec<_> = refused
        .inputs
        .iter()
        .map(|input| hex_toolkit::PcmMixInput {
            channels: &input.channels,
            samples: &input.samples,
        })
        .collect();
    reused.process_into(&borrowed, 4, &mut output).unwrap();
    assert_eq!(
        output,
        expected_mix(4),
        "the returned mixer processes identically"
    );
    gated.finish();
    assert_no_sound_node();
}

#[test]
fn resampled_mix_rejections_keep_completed_conversions_and_success_keeps_provenance() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let resampled = |samples: &[f32], start: u64| {
        vec![
            owned(&STEREO, &STEREO_FRAMES[..8], MIX_START, SAMPLE_RATE),
            owned(&MONO, samples, start, HALF_RATE),
        ]
    };
    let create = |mixer, frames, inputs, tail| {
        AudioPcmMixPlaybackFuture::new_resampled(
            &gated.worker,
            mixer,
            alignment(frames),
            inputs,
            tail,
        )
    };
    let error = create(
        mixer(),
        RING_FRAMES + 1,
        resampled(&MONO_FRAMES, MIX_START / 2),
        AudioPcmMixResampleTail::RetainOutputSuffix,
    )
    .err()
    .unwrap();
    assert!(matches!(
        error.playback.reason,
        AudioPcmMixPlaybackCreateReason::Resampling(AudioPcmMixResampleReason::Destination)
    ));
    assert!(error.resampling.sources.is_empty());
    let error = create(
        error.playback.mixer,
        4,
        resampled(&MONO_FRAMES, MIX_START / 2 + 1),
        AudioPcmMixResampleTail::RetainOutputSuffix,
    )
    .err()
    .unwrap();
    assert!(matches!(
        error.playback.reason,
        AudioPcmMixPlaybackCreateReason::Resampling(AudioPcmMixResampleReason::Origin {
            stream: 1
        })
    ));
    assert!(
        error.resampling.sources.is_empty(),
        "origins validate before conversion"
    );
    let error = create(
        error.playback.mixer,
        4,
        resampled(&[0.25, 1.5, 0.0, 0.0], MIX_START / 2),
        AudioPcmMixResampleTail::RetainOutputSuffix,
    )
    .err()
    .unwrap();
    assert!(matches!(
        error.playback.reason,
        AudioPcmMixPlaybackCreateReason::Resampling(AudioPcmMixResampleReason::Source {
            stream: 1
        })
    ));
    let error = create(
        error.playback.mixer,
        4,
        resampled(&MONO_FRAMES, MIX_START / 2),
        AudioPcmMixResampleTail::RequireExactOutput,
    )
    .err()
    .unwrap();
    assert!(matches!(
        error.playback.reason,
        AudioPcmMixPlaybackCreateReason::Resampling(AudioPcmMixResampleReason::Length {
            stream: 1
        })
    ));
    let recovery = &error.resampling;
    assert_eq!(recovery.tail, AudioPcmMixResampleTail::RequireExactOutput);
    assert_eq!(recovery.original_inputs[1].samples, MONO_FRAMES);
    assert_eq!(
        recovery.sources.len(),
        2,
        "the failing source holds its attempt"
    );
    assert_eq!(
        (
            recovery.sources[0].produced_frames,
            recovery.sources[0].selected_frames
        ),
        (4, 4),
        "the completed equal-rate source stays owned"
    );
    let attempt = &recovery.sources[1];
    assert_eq!((attempt.produced_frames, attempt.selected_frames), (0, 0));
    assert_eq!(
        attempt
            .converter
            .as_ref()
            .map(|converter| converter.state()),
        Some(PcmResampleState::Open),
        "the rejected conversion never ran"
    );
    assert_eq!(
        error.playback.inputs.len(),
        1,
        "only the completed source was selected"
    );
    assert_eq!(gated.worker.status().outstanding, 0);

    let mut future = create(
        error.playback.mixer,
        4,
        resampled(&MONO_FRAMES, MIX_START / 2),
        AudioPcmMixResampleTail::RetainOutputSuffix,
    )
    .unwrap();
    future.cancellation().cancel();
    let finished = outcome(&mut future);
    assert!(matches!(
        finished.fault,
        Some(AudioPcmMixPlaybackFault::Cancelled)
    ));
    let recovery = finished.resampling.expect("conversion provenance returns");
    assert_eq!(recovery.tail, AudioPcmMixResampleTail::RetainOutputSuffix);
    assert_eq!(recovery.original_inputs[0].samples, STEREO_FRAMES);
    assert_eq!(recovery.original_inputs[1].samples, MONO_FRAMES);
    let equal = &recovery.sources[0];
    assert!(
        equal.converter.is_none() && equal.filter_info().is_none(),
        "equal rates bypass"
    );
    assert_eq!((equal.produced_frames, equal.selected_frames), (4, 4));
    assert_eq!(equal.converted_samples, STEREO_FRAMES);
    let converted = &recovery.sources[1];
    let converter = converted
        .converter
        .as_ref()
        .expect("differing rates convert");
    assert_eq!(converter.state(), PcmResampleState::Finished);
    assert_eq!(converted.input_consumed, MONO_FRAMES.len());
    assert!(
        converted.padding_frames_added > 0,
        "the finite tail is padded explicitly"
    );
    assert!(converted.produced_frames > 4, "the tail suffix is retained");
    assert_eq!(converted.converted_samples.len(), converted.produced_frames);
    assert_eq!(converted.selected_frames, 4);
    assert_eq!(converted.clipped_samples, 0);
    assert!(converted.filter_info().is_some());
    assert_eq!(finished.inputs.len(), 2);
    assert_eq!(finished.inputs[1].samples, converted.converted_samples[..4]);
    assert_eq!(finished.inputs[1].sample_rate, SAMPLE_RATE);
    assert_eq!(finished.unsubmitted_output.as_ref().map(Vec::len), Some(8));
    assert!(wait(&mut future).is_err(), "the outcome transfers once");
    gated.finish();
    assert_no_sound_node();
}

fn ring_parts() -> (Vec<hex_toolkit::PcmProducer>, PcmRingMixer) {
    let (producers, consumers): (Vec<_>, Vec<_>) = [&STEREO[..], &MONO[..]]
        .into_iter()
        .map(|channels| pcm_stream(channels, RING_FRAMES).unwrap())
        .unzip();
    let ring = PcmRingMixer::new(
        PcmMixer::new(mixing_plan(Volume::FULL), BATCH).unwrap(),
        consumers,
    )
    .unwrap();
    (producers, ring)
}

fn ring_alignment() -> AudioPcmMixAlignment {
    AudioPcmMixAlignment {
        start_frame: 0,
        frames: BATCH,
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

#[test]
fn ring_playback_controls_nudge_only_registered_waiters_and_end_input_before_any_block() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let (mut producers, ring) = ring_parts();
    producers[0].push_interleaved(&STEREO_FRAMES).unwrap();
    let mut playback = AudioPcmRingPlayback::new(
        &gated.worker,
        ring,
        ring_alignment(),
        PcmRingMixUnderrun::WaitForAll,
    )
    .unwrap();
    assert!(
        playback.source_progress().is_none(),
        "construction consumes no source"
    );
    assert!(playback.source_samples(0).is_none());
    assert!(playback.info().is_none());
    assert_eq!(gated.worker.status().outstanding, 0);
    let control = playback.control();
    assert!(
        !control.nudge(),
        "nothing is registered before the first poll"
    );
    let (wake, waker) = counting_waker();
    let mut next = playback.next();
    assert!(poll_once(&mut next, &waker).is_pending());
    drop(next);
    assert_eq!(gated.worker.status().queued, 1, "the lazy Info is queued");
    assert!(control.nudge(), "a registered waiter is woken");
    assert_eq!(wake.count(), 1);
    assert!(!control.nudge(), "the waiter is consumed by one nudge");
    match playback.replace_plan(mixing_plan(Volume::new(HALF).unwrap())) {
        Err(AudioPcmRingPlaybackPlanError::State { plan, cause }) => {
            assert_eq!(cause, AudioPcmRingPlaybackError::NotBetweenBlocks);
            assert_eq!(plan.master_volume(), Volume::new(HALF).unwrap());
        }
        other => panic!("expected a state refusal, got {other:?}"),
    }
    let error = playback
        .continue_with_buffer(vec![0.0; BATCH * 2])
        .unwrap_err();
    assert_eq!(error.reason, AudioPcmRingPlaybackError::NotBetweenBlocks);
    assert_eq!(
        error.buffer.len(),
        BATCH * 2,
        "the offered buffer is returned"
    );
    assert!(control.end_input());
    assert!(!control.end_input(), "input end latches once");
    let recovery = finished(&mut playback);
    assert!(matches!(
        recovery.cause,
        AudioPcmRingPlaybackCause::InputEnded
    ));
    assert!(recovery.input_end_requested && !recovery.stop_requested);
    assert_eq!(recovery.delivered_blocks, 0);
    assert!(matches!(
        recovery.native,
        AudioPcmMixPlaybackNative::NotSubmitted
    ));
    assert_eq!(
        recovery.unsubmitted_output.as_deref(),
        Some(&[0.0; BATCH * 2][..])
    );
    assert!(!recovery.unsubmitted_output_mixed, "no block was mixed");
    assert!(recovery.mixer.progress.is_none());
    assert_eq!(recovery.alignment, ring_alignment());
    assert!(recovery.notified_sources.is_none());
    let mut parts = recovery.mixer;
    let mut staged = [0.0; 8];
    let read = parts.sources[0]
        .pop_interleaved(&mut staged, PcmUnderflow::LeaveUnfilled)
        .unwrap();
    assert_eq!(
        (read.frames_read, staged),
        (4, STEREO_FRAMES),
        "no source frame was consumed"
    );
    assert_eq!(gated.worker.status().outstanding, 0);
    assert!(
        !control.stop() && !control.nudge(),
        "a finished playback ignores its controls"
    );
    let mut next = playback.next();
    assert!(matches!(
        wait(&mut next),
        Err(AudioPcmRingPlaybackError::AlreadyTaken)
    ));
    match playback.replace_plan(mixing_plan(Volume::FULL)) {
        Err(AudioPcmRingPlaybackPlanError::State { cause, .. }) => {
            assert_eq!(cause, AudioPcmRingPlaybackError::NotBetweenBlocks)
        }
        other => panic!("expected a state refusal, got {other:?}"),
    }
    assert!(playback.continue_with_buffer(Vec::new()).is_err());
    gated.finish();
    assert_no_sound_node();
}

#[test]
fn ring_playback_owner_loss_keeps_the_closure_reason_and_the_failed_info() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let (_producers, ring) = ring_parts();
    let mut playback = AudioPcmRingPlayback::new(
        &gated.worker,
        ring,
        ring_alignment(),
        PcmRingMixUnderrun::SilenceMissing,
    )
    .unwrap();
    let (wake, waker) = counting_waker();
    let mut next = playback.next();
    assert!(poll_once(&mut next, &waker).is_pending());
    drop(next);
    let gate = gated.gate;
    drop(gated.worker);
    assert!(wake.count() >= 1, "owner loss wakes the parked playback");
    let recovery = finished(&mut playback);
    assert!(
        matches!(
            recovery.cause,
            AudioPcmRingPlaybackCause::InfoFailed | AudioPcmRingPlaybackCause::AdmissionClosed
        ),
        "{:?}",
        recovery.cause
    );
    assert!(matches!(
        recovery.admission_closed,
        Some(AudioPcmRejection::Closed)
    ));
    assert!(matches!(
        recovery.info,
        Some(Err(AudioPcmWorkerError::WorkerDropped {
            request: AudioPcmWorkerRequest::Info
        }))
    ));
    assert!(recovery.info_rejection.is_none());
    assert_eq!(recovery.mixer.sources.len(), 2);
    assert_eq!(recovery.delivered_blocks, 0);
    gate.release();
    assert_no_sound_node();
}

#[test]
fn notified_ring_playback_returns_its_wrappers_and_drop_publishes_consumer_death() {
    let gated = float_worker(AudioPcmDirection::Playback);
    let notified = |count: usize| {
        let (producers, consumers): (Vec<_>, Vec<_>) = [&STEREO[..], &MONO[..]][..count]
            .iter()
            .map(|channels| pcm_notified_stream(channels, RING_FRAMES).unwrap())
            .unzip();
        (producers, consumers)
    };
    let (mut producers, consumers) = notified(2);
    producers[0].push_interleaved(&STEREO_FRAMES).unwrap();
    let mut playback = AudioPcmRingPlayback::new_notified(
        &gated.worker,
        PcmMixer::new(mixing_plan(Volume::FULL), BATCH).unwrap(),
        consumers,
        ring_alignment(),
        PcmRingMixUnderrun::WaitForAll,
    )
    .unwrap();
    assert!(playback.source_progress().is_none());
    assert_eq!(producers[0].writable_frames(), Ok(RING_FRAMES - 4));
    assert!(playback.control().stop());
    let recovery = finished(&mut playback);
    assert!(matches!(
        recovery.cause,
        AudioPcmRingPlaybackCause::Cancelled
    ));
    assert!(
        recovery.mixer.sources.is_empty(),
        "raw parts are empty; wrappers return"
    );
    let mut wrappers = recovery.notified_sources.expect("notified wrappers return");
    assert_eq!(wrappers.len(), 2);
    assert_eq!(wrappers[0].channels(), STEREO);
    assert_eq!(wrappers[1].channels(), MONO);
    let mut staged = [0.0; 8];
    let read = wrappers[0]
        .pop_interleaved(&mut staged, PcmUnderflow::LeaveUnfilled)
        .unwrap();
    assert_eq!((read.frames_read, staged), (4, STEREO_FRAMES));

    let (mut producers, consumers) = notified(2);
    producers[1].push_interleaved(&[0.0; RING_FRAMES]).unwrap();
    let playback = AudioPcmRingPlayback::new_notified(
        &gated.worker,
        PcmMixer::new(mixing_plan(Volume::FULL), BATCH).unwrap(),
        consumers,
        ring_alignment(),
        PcmRingMixUnderrun::WaitForAll,
    )
    .unwrap();
    let (wake, waker) = counting_waker();
    let mut context = std::task::Context::from_waker(&waker);
    assert!(
        producers[1].poll_writable(&mut context, 1).is_pending(),
        "the ring is full"
    );
    drop(playback);
    assert_eq!(
        wake.count(),
        1,
        "dropping the playback wakes the parked producer"
    );
    assert_eq!(
        producers[1].writable_frames(),
        Err(hex_toolkit::PcmStreamError::ConsumerClosed),
        "consumer death is visible to the woken producer"
    );
    assert_eq!(
        producers[0].writable_frames(),
        Err(hex_toolkit::PcmStreamError::ConsumerClosed)
    );
    gated.finish();
    assert_no_sound_node();
}

fn controller(context: &MainContext) -> AudioController<VirtualMixer> {
    let mut backend = VirtualMixer::new(vec![
        AudioCard::new(STEREO_CARD, "Stereo", vec![SoundMode::Stereo]).unwrap(),
        AudioCard::new(OTHER_CARD, "Other", vec![SoundMode::Stereo]).unwrap(),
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

#[test]
fn mixer_attachment_coalesces_changes_keeps_the_first_fault_and_transfers_once() {
    let context = MainContext::new();
    let controller = controller(&context);
    let gated = float_worker(AudioPcmDirection::Playback);
    let (producer, consumer) = pcm_notified_stream(&STEREO, RING_FRAMES).unwrap();
    drop(producer);
    let bridge = AudioPcmBridgeFuture::new(
        &gated.worker,
        AudioPcmBridgeEndpoint::Playback(consumer),
        BATCH,
    )
    .unwrap();
    let binding = AudioPcmMixerBridgeBinding {
        selection: AudioSelection {
            card: STEREO_CARD,
            mode: SoundMode::Stereo,
        },
        endpoint: crate::hex_h01b_support::endpoint(AudioPcmDirection::Playback),
    };
    let mut attached = AudioPcmMixerBridge::bind(&controller, bridge, binding).unwrap();
    let (wake, waker) = counting_waker();
    assert!(poll_once(&mut attached, &waker).is_pending());
    for volume in [HALF, QUARTER, HALF * QUARTER] {
        let change =
            controller.request(AudioCommand::SetGlobalVolume(Volume::new(volume).unwrap()));
        context.iteration().unwrap();
        drop(change);
    }
    assert_eq!(
        wake.count(),
        1,
        "several changes before the next poll wake once"
    );
    assert!(
        poll_once(&mut attached, &waker).is_pending(),
        "the refresh keeps Info pending"
    );
    let select = controller.request(AudioCommand::Select(AudioSelection {
        card: OTHER_CARD,
        mode: SoundMode::Stereo,
    }));
    context.iteration().unwrap();
    drop(select);
    assert_eq!(
        wake.count(),
        2,
        "the selection change wakes the re-registered waiter"
    );
    drop(controller);
    let outcome = wait(&mut attached).expect("one attachment outcome");
    assert!(
        matches!(
            outcome.fault,
            Some(AudioPcmMixerBridgeFault::SelectionChanged {
                observed: Some(AudioSelection {
                    card: OTHER_CARD,
                    ..
                })
            })
        ),
        "the first fault wins over the later controller drop: {:?}",
        outcome.fault
    );
    assert_eq!(outcome.binding, binding);
    let completion = outcome.bridge.expect("the bridge stopped by cancellation");
    assert_eq!(completion.reason, AudioPcmBridgeStop::Cancelled);
    assert_eq!(
        completion.recovery.plan.unwrap().master_volume(),
        Volume::new(HALF * QUARTER).unwrap(),
        "the latest valid plan before the fault was scheduled"
    );
    assert_eq!(completion.recovery.progress, Default::default());
    assert!(
        attached.cancellation().is_none(),
        "terminal resources transferred"
    );
    assert!(matches!(
        poll_once(&mut attached, &waker),
        Poll::Ready(Err(AudioPcmMixerBridgeError::AlreadyTaken))
    ));
    assert_eq!(gated.worker.status().outstanding, 0);
    gated.finish();
    assert_no_sound_node();
}
