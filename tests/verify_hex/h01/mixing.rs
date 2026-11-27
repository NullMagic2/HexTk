//! Module: hex_toolkit.tests.verify_hex.h01.mixing
//! Purpose: Prove routing matrices, mixing plans, the f64 block mixer and ongoing ring mixing.
//! Created: 2026-11-18
//! Architecture: Binary-fraction inputs and coefficients make every mixed sample exact. Ring
//! mixing consumes real pcm_stream consumers whose producers stay in the test, so partial
//! reads, closure, silence padding, failure retry and recovery are observed directly.

use hex_toolkit::ChannelPosition::{FrontCenter, FrontLeft, FrontRight};
use hex_toolkit::{
    ChannelPosition, MAX_PCM_FRAMES, MAX_PCM_MIX_STREAMS, MAX_PCM_ROUTING_GAIN, PcmConsumer,
    PcmMixInput, PcmMixOutputPolicy, PcmMixSourcePlan, PcmMixer, PcmMixingError, PcmMixingPlan,
    PcmProducer, PcmRingMixError, PcmRingMixStep, PcmRingMixUnderrun, PcmRingMixer, Volume,
    pcm_stream,
};

const STEREO: [ChannelPosition; 2] = [FrontLeft, FrontRight];
const MONO: [ChannelPosition; 1] = [FrontCenter];
const IDENTITY: [f64; 4] = [1.0, 0.0, 0.0, 1.0];
const CROSSFEED: [f64; 4] = [1.0, 0.5, 0.0, 1.0];
const SPLIT: [f64; 2] = [1.0, -1.0];
const HALF: f32 = 0.5;
const MARKER: f32 = 0.875;
const BLOCK: usize = 4;
const RING_CAPACITY: usize = 8;
const TINY_COEFFICIENT: f64 = 1.0e-10;

fn route(input: &[ChannelPosition], coefficients: &[f64]) -> hex_toolkit::PcmRoutingMatrix {
    hex_toolkit::PcmRoutingMatrix::new(input, &STEREO, coefficients).unwrap()
}

fn source(input: &[ChannelPosition], coefficients: &[f64], gain: Volume) -> PcmMixSourcePlan {
    PcmMixSourcePlan {
        routing: route(input, coefficients),
        gain,
    }
}

fn plan(sources: &[PcmMixSourcePlan], master: Volume, policy: PcmMixOutputPolicy) -> PcmMixingPlan {
    PcmMixingPlan::new(&STEREO, sources, master, policy).unwrap()
}

fn two_stereo_sources(policy: PcmMixOutputPolicy) -> PcmMixingPlan {
    plan(
        &[
            source(&STEREO, &IDENTITY, Volume::FULL),
            source(&STEREO, &IDENTITY, Volume::FULL),
        ],
        Volume::FULL,
        policy,
    )
}

fn rings(count: usize) -> (Vec<PcmProducer>, Vec<PcmConsumer>) {
    (0..count)
        .map(|_| pcm_stream(&STEREO, RING_CAPACITY).unwrap())
        .unzip()
}

fn ring_mixer(policy: PcmMixOutputPolicy) -> (Vec<PcmProducer>, PcmRingMixer) {
    let (producers, consumers) = rings(2);
    let mixer = PcmMixer::new(two_stereo_sources(policy), BLOCK).unwrap();
    (producers, PcmRingMixer::new(mixer, consumers).unwrap())
}

#[test]
fn routing_matrix_validates_maps_shape_and_signed_bounded_coefficients() {
    use hex_toolkit::PcmRoutingMatrix as Matrix;
    assert_eq!(
        Matrix::new(&STEREO, &STEREO, &[1.0; 3]).err(),
        Some(PcmMixingError::InvalidMatrixShape)
    );
    for bad in [f64::NAN, f64::INFINITY, MAX_PCM_ROUTING_GAIN + 0.001, -1.5] {
        assert_eq!(
            Matrix::new(&MONO, &STEREO, &[0.5, bad]).err(),
            Some(PcmMixingError::InvalidCoefficient)
        );
    }
    assert_eq!(
        Matrix::new(&[], &STEREO, &[]).err(),
        Some(PcmMixingError::InvalidChannelMap)
    );
    assert_eq!(
        Matrix::new(&MONO, &[FrontLeft, FrontLeft], &[1.0, 1.0]).err(),
        Some(PcmMixingError::InvalidChannelMap)
    );
    let matrix = Matrix::new(&STEREO, &STEREO, &CROSSFEED).unwrap();
    assert_eq!(
        matrix.coefficient(0, 1),
        Some(0.5),
        "coefficients are destination-major"
    );
    assert_eq!(matrix.coefficient(1, 0), Some(0.0));
    assert_eq!(matrix.coefficient(2, 0), None);
    assert_eq!(matrix.coefficient(0, 2), None);
    assert_eq!(matrix.input_channels(), STEREO);
    assert!(matrix.matches_output_map(&STEREO));
    assert!(!matrix.matches_input_map(&[FrontRight, FrontLeft]));
    let signed = Matrix::new(&MONO, &STEREO, &SPLIT).unwrap();
    assert_eq!(signed.coefficient(1, 0), Some(-MAX_PCM_ROUTING_GAIN));
    assert_eq!(signed.clone(), signed);
}

#[test]
fn mixing_plan_bounds_sources_and_requires_one_common_output_order() {
    let many: Vec<_> = (0..=MAX_PCM_MIX_STREAMS)
        .map(|_| source(&MONO, &SPLIT, Volume::FULL))
        .collect();
    assert_eq!(
        PcmMixingPlan::new(
            &STEREO,
            &many,
            Volume::FULL,
            PcmMixOutputPolicy::ClampNormalized
        )
        .err(),
        Some(PcmMixingError::TooManyStreams)
    );
    let bounded = plan(
        &many[..MAX_PCM_MIX_STREAMS],
        Volume::FULL,
        PcmMixOutputPolicy::ClampNormalized,
    );
    assert_eq!(bounded.sources().len(), MAX_PCM_MIX_STREAMS);
    let reversed = PcmMixSourcePlan {
        routing: hex_toolkit::PcmRoutingMatrix::new(&MONO, &[FrontRight, FrontLeft], &SPLIT)
            .unwrap(),
        gain: Volume::FULL,
    };
    assert_eq!(
        PcmMixingPlan::new(
            &STEREO,
            &[reversed],
            Volume::FULL,
            PcmMixOutputPolicy::RejectClipping
        )
        .err(),
        Some(PcmMixingError::OutputMapMismatch)
    );
    assert_eq!(
        PcmMixingPlan::new(&[], &[], Volume::FULL, PcmMixOutputPolicy::RejectClipping).err(),
        Some(PcmMixingError::InvalidChannelMap)
    );
    let half = Volume::new(HALF).unwrap();
    let empty = plan(&[], half, PcmMixOutputPolicy::PreserveFinite);
    assert_eq!(empty.output_channels(), STEREO);
    assert_eq!(empty.master_volume(), half);
    assert_eq!(empty.output_policy(), PcmMixOutputPolicy::PreserveFinite);
    assert!(empty.matches_output_map(&STEREO));

    let mut mixer = PcmMixer::new(empty, BLOCK).unwrap();
    let mut output = [MARKER; 2 * BLOCK];
    mixer.process_into(&[], BLOCK, &mut output).unwrap();
    assert!(
        output.iter().all(|sample| sample.to_bits() == 0),
        "zero sources mix silence"
    );
}

#[test]
fn mixer_storage_capacity_and_same_map_plan_replacement_return_ownership() {
    let base = two_stereo_sources(PcmMixOutputPolicy::ClampNormalized);
    assert_eq!(
        PcmMixer::new(base.clone(), 0).err(),
        Some(PcmMixingError::InvalidCapacity)
    );
    assert_eq!(
        PcmMixer::new(base.clone(), MAX_PCM_FRAMES + 1).err(),
        Some(PcmMixingError::InvalidCapacity)
    );
    let mut mixer = PcmMixer::new(base, MAX_PCM_FRAMES).unwrap();
    assert_eq!(mixer.max_frames(), MAX_PCM_FRAMES);

    let replacement = plan(&[], Volume::SILENT, PcmMixOutputPolicy::RejectClipping);
    let previous = mixer.replace_plan(replacement).unwrap();
    assert_eq!(previous.sources().len(), 2);
    assert_eq!(mixer.plan().sources().len(), 0);
    let mono_out =
        PcmMixingPlan::new(&MONO, &[], Volume::FULL, PcmMixOutputPolicy::RejectClipping).unwrap();
    let error = mixer.replace_plan(mono_out).unwrap_err();
    assert_eq!(error.reason, PcmMixingError::OutputMapMismatch);
    assert_eq!(
        error.plan.output_channels(),
        MONO,
        "the rejected plan is returned"
    );
    assert_eq!(mixer.plan().master_volume(), Volume::SILENT);
    assert!(error.to_string().contains("OutputMapMismatch"));
}

#[test]
fn mixer_preflight_checks_every_input_including_muted_streams_before_output() {
    let muted = plan(
        &[
            source(&STEREO, &IDENTITY, Volume::FULL),
            source(&MONO, &SPLIT, Volume::SILENT),
        ],
        Volume::FULL,
        PcmMixOutputPolicy::ClampNormalized,
    );
    let mut mixer = PcmMixer::new(muted, 2).unwrap();
    let stereo = [0.25; 4];
    let mono = [0.5, f32::NAN];
    let mut output = [MARKER; 4];
    let mut check = |inputs: &[PcmMixInput<'_>], frames, output: &mut [f32], expected| {
        assert_eq!(mixer.process_into(inputs, frames, output), Err(expected));
        assert!(output.iter().all(|sample| *sample == MARKER));
    };
    let good = PcmMixInput {
        channels: &STEREO,
        samples: &stereo,
    };
    let bad_mono = PcmMixInput {
        channels: &MONO,
        samples: &mono,
    };
    check(
        &[good, bad_mono],
        2,
        &mut output,
        PcmMixingError::InvalidSample {
            stream: 1,
            sample: 1,
        },
    );
    check(&[good], 2, &mut output, PcmMixingError::InputCountMismatch);
    let wrong_map = PcmMixInput {
        channels: &[FrontRight, FrontLeft],
        samples: &stereo,
    };
    check(
        &[wrong_map, bad_mono],
        2,
        &mut output,
        PcmMixingError::InputMapMismatch { stream: 0 },
    );
    let odd = PcmMixInput {
        channels: &STEREO,
        samples: &stereo[..3],
    };
    check(
        &[odd, bad_mono],
        2,
        &mut output,
        PcmMixingError::InputFrameShape { stream: 0 },
    );
    let one_frame = PcmMixInput {
        channels: &MONO,
        samples: &mono[..1],
    };
    check(
        &[good, one_frame],
        2,
        &mut output,
        PcmMixingError::FrameCountMismatch { stream: 1 },
    );
    check(
        &[good, bad_mono],
        3,
        &mut output,
        PcmMixingError::BufferTooLarge,
    );
    check(
        &[good, bad_mono],
        2,
        &mut output[..3],
        PcmMixingError::OutputFrameShape,
    );
    check(
        &[good, bad_mono],
        2,
        &mut output[..2],
        PcmMixingError::OutputCapacity,
    );
}

#[test]
fn mixer_accumulates_routed_sources_with_source_and_master_attenuation() {
    let half = Volume::new(HALF).unwrap();
    let mixing = plan(
        &[
            source(&STEREO, &CROSSFEED, half),
            source(&MONO, &SPLIT, Volume::FULL),
        ],
        half,
        PcmMixOutputPolicy::RejectClipping,
    );
    let mut mixer = PcmMixer::new(mixing, BLOCK).unwrap();
    let stereo = [0.5, 0.25, -1.0, 1.0];
    let mono = [0.25, 0.0];
    let mut output = [MARKER; 6];
    let inputs = [
        PcmMixInput {
            channels: &STEREO,
            samples: &stereo,
        },
        PcmMixInput {
            channels: &MONO,
            samples: &mono,
        },
    ];
    mixer.process_into(&inputs, 2, &mut output).unwrap();
    assert_eq!(output[..4], [0.28125, -0.0625, -0.125, 0.25]);
    assert_eq!(
        output[4..],
        [MARKER; 2],
        "only the requested output prefix is written"
    );
    assert_eq!(
        stereo,
        [0.5, 0.25, -1.0, 1.0],
        "caller input stays unchanged"
    );

    let unmapped = plan(
        &[source(&MONO, &[1.0, 0.0], Volume::FULL)],
        Volume::FULL,
        PcmMixOutputPolicy::RejectClipping,
    );
    let mut upmix = PcmMixer::new(unmapped, BLOCK).unwrap();
    let mut output = [MARKER; 2];
    upmix
        .process_into(
            &[PcmMixInput {
                channels: &MONO,
                samples: &[-0.75],
            }],
            1,
            &mut output,
        )
        .unwrap();
    assert_eq!(output[0], -0.75);
    assert_eq!(
        output[1].to_bits(),
        0,
        "an output without routing edges stays silent"
    );
}

#[test]
fn mixer_output_policies_reject_clamp_or_preserve_and_normalize_rounded_zero() {
    let loud = [0.25, 0.25, 1.0, 0.0];
    let inputs = [
        PcmMixInput {
            channels: &STEREO,
            samples: &loud,
        },
        PcmMixInput {
            channels: &STEREO,
            samples: &loud,
        },
    ];
    let mut reject =
        PcmMixer::new(two_stereo_sources(PcmMixOutputPolicy::RejectClipping), 2).unwrap();
    let mut output = [MARKER; 4];
    assert_eq!(
        reject.process_into(&inputs, 2, &mut output),
        Err(PcmMixingError::Clipping {
            frame: 1,
            channel: 0
        })
    );
    assert_eq!(output, [MARKER; 4]);
    let mut clamp =
        PcmMixer::new(two_stereo_sources(PcmMixOutputPolicy::ClampNormalized), 2).unwrap();
    clamp.process_into(&inputs, 2, &mut output).unwrap();
    assert_eq!(output, [0.5, 0.5, 1.0, 0.0]);
    let mut preserve =
        PcmMixer::new(two_stereo_sources(PcmMixOutputPolicy::PreserveFinite), 2).unwrap();
    preserve.process_into(&inputs, 2, &mut output).unwrap();
    assert_eq!(output, [0.5, 0.5, 2.0, 0.0]);

    let tiny = plan(
        &[source(&MONO, &[TINY_COEFFICIENT, 1.0], Volume::FULL)],
        Volume::FULL,
        PcmMixOutputPolicy::ClampNormalized,
    );
    let mut underflow = PcmMixer::new(tiny, 1).unwrap();
    let negative_tiny = -f32::from_bits(1);
    underflow
        .process_into(
            &[PcmMixInput {
                channels: &MONO,
                samples: &[negative_tiny],
            }],
            1,
            &mut output,
        )
        .unwrap();
    assert_eq!(
        output[0].to_bits(),
        0,
        "a negative value rounding to zero publishes positive zero"
    );
    assert_eq!(output[1], negative_tiny);
}

#[test]
fn ring_mixer_admission_returns_original_rings_and_mixer_before_consumption() {
    let (mut producers, consumers) = rings(1);
    producers[0].push_interleaved(&[0.5, 0.5]).unwrap();
    let mixer = PcmMixer::new(
        two_stereo_sources(PcmMixOutputPolicy::ClampNormalized),
        BLOCK,
    )
    .unwrap();
    let error = PcmRingMixer::new(mixer, consumers).err().unwrap();
    assert_eq!(
        error.reason,
        PcmRingMixError::Mixing(PcmMixingError::InputCountMismatch)
    );
    assert_eq!(error.sources.len(), 1);
    assert_eq!(error.sources[0].readiness().frames_available, 1);
    assert_eq!(error.mixer.max_frames(), BLOCK);
    assert!(format!("{error:?}").contains("InputCountMismatch"));

    let (_keep, mut consumers) = rings(1);
    let (_reversed_producer, reversed) =
        pcm_stream(&[FrontRight, FrontLeft], RING_CAPACITY).unwrap();
    consumers.push(reversed);
    let error = PcmRingMixer::new(error.mixer, consumers).err().unwrap();
    assert_eq!(
        error.reason,
        PcmRingMixError::Mixing(PcmMixingError::InputMapMismatch { stream: 1 })
    );
    let (_producers, consumers) = rings(2);
    let ring = PcmRingMixer::new(error.mixer, consumers).unwrap();
    assert_eq!(ring.max_frames(), BLOCK);
    assert!(ring.progress().is_none());
    assert!(ring.source_samples(0).is_none());
    assert!(ring.source_readiness(2).is_none());
    assert_eq!(ring.plan().sources().len(), 2);
}

#[test]
fn ring_mixer_wait_for_all_retains_partial_prefixes_until_every_source_is_complete() {
    let (mut producers, mut ring) = ring_mixer(PcmMixOutputPolicy::ClampNormalized);
    producers[0]
        .push_interleaved(&[0.25, -0.25, 0.5, -0.5])
        .unwrap();
    let mut output = [MARKER; 4];
    let progress = match ring.process_into(2, PcmRingMixUnderrun::WaitForAll, &mut output) {
        Ok(PcmRingMixStep::Pending(progress)) => progress,
        other => panic!("expected a pending block, got {other:?}"),
    };
    assert!(progress.pending);
    assert_eq!(progress.frames_requested, 2);
    assert_eq!(progress.sources()[0].frames_read, 2);
    assert_eq!(progress.sources()[1].frames_read, 0);
    assert_eq!(output, [MARKER; 4]);
    assert_eq!(ring.source_samples(0).unwrap(), [0.25, -0.25, 0.5, -0.5]);
    assert_eq!(ring.source_samples(1).unwrap().len(), 0);
    assert_eq!(
        ring.source_readiness(0).unwrap().frames_available,
        0,
        "staged frames excluded"
    );

    assert_eq!(
        ring.process_into(3, PcmRingMixUnderrun::WaitForAll, &mut [0.0; 6]),
        Err(PcmRingMixError::PendingRequestMismatch)
    );
    assert_eq!(
        ring.process_into(2, PcmRingMixUnderrun::SilenceMissing, &mut output),
        Err(PcmRingMixError::PendingRequestMismatch)
    );
    producers[1].push_interleaved(&[0.25, 0.25]).unwrap();
    assert!(matches!(
        ring.process_into(2, PcmRingMixUnderrun::WaitForAll, &mut output),
        Ok(PcmRingMixStep::Pending(_))
    ));
    producers[1].push_interleaved(&[0.125, 0.125]).unwrap();
    let mixed = match ring.process_into(2, PcmRingMixUnderrun::WaitForAll, &mut output) {
        Ok(PcmRingMixStep::Mixed(progress)) => progress,
        other => panic!("expected a mixed block, got {other:?}"),
    };
    assert!(!mixed.pending);
    assert_eq!(output, [0.5, 0.0, 0.625, -0.375]);
    assert_eq!(mixed.sources()[0].frames_consumed_total, 2);
    assert_eq!(mixed.sources()[1].frames_consumed_total, 2);
    assert_eq!(
        ring.progress().unwrap(),
        mixed,
        "the mixed block stays visible"
    );
}

#[test]
fn ring_mixer_reports_closed_incomplete_sources_without_consuming_more_on_retry() {
    let (mut producers, mut ring) = ring_mixer(PcmMixOutputPolicy::ClampNormalized);
    producers[0].push_interleaved(&[0.25; 4]).unwrap();
    producers[1].push_interleaved(&[0.5, 0.5]).unwrap();
    drop(producers.pop());
    let mut output = [MARKER; 4];
    assert_eq!(
        ring.process_into(2, PcmRingMixUnderrun::WaitForAll, &mut output),
        Err(PcmRingMixError::ClosedIncomplete { stream: 1 })
    );
    producers[0].push_interleaved(&[0.75, 0.75]).unwrap();
    assert_eq!(
        ring.process_into(2, PcmRingMixUnderrun::WaitForAll, &mut output),
        Err(PcmRingMixError::ClosedIncomplete { stream: 1 })
    );
    assert_eq!(ring.source_readiness(0).unwrap().frames_available, 1);
    let progress = ring.progress().unwrap();
    assert!(progress.pending);
    assert!(progress.sources()[1].producer_closed);
    assert_eq!(progress.sources()[1].frames_read, 1);
    assert_eq!(output, [MARKER; 4]);
    assert_eq!(ring.source_samples(1).unwrap(), [0.5, 0.5]);
}

#[test]
fn ring_mixer_silence_missing_pads_once_with_separate_real_and_synthetic_counts() {
    let (mut producers, mut ring) = ring_mixer(PcmMixOutputPolicy::ClampNormalized);
    producers[0].push_interleaved(&[0.5, -0.5]).unwrap();
    let mut output = [MARKER; 4];
    let progress = match ring.process_into(2, PcmRingMixUnderrun::SilenceMissing, &mut output) {
        Ok(PcmRingMixStep::Mixed(progress)) => progress,
        other => panic!("expected a padded mix, got {other:?}"),
    };
    assert_eq!(output, [0.5, -0.5, 0.0, 0.0]);
    let (first, second) = (progress.sources()[0], progress.sources()[1]);
    assert_eq!((first.frames_read, first.frames_silenced), (1, 1));
    assert_eq!((second.frames_read, second.frames_silenced), (0, 2));
    assert_eq!(
        first.frames_consumed_total, 1,
        "synthetic frames are never consumed input"
    );

    producers[1].push_interleaved(&[0.25, 0.25]).unwrap();
    let next = match ring.process_into(1, PcmRingMixUnderrun::SilenceMissing, &mut output) {
        Ok(PcmRingMixStep::Mixed(progress)) => progress,
        other => panic!("expected a second mix, got {other:?}"),
    };
    assert_eq!(output[..2], [0.25, 0.25]);
    assert_eq!(next.sources()[0].frames_consumed_total, 1);
    assert_eq!(next.sources()[1].frames_consumed_total, 1);
    assert_eq!(next.sources()[0].frames_silenced, 1);
}

#[test]
fn ring_mixer_publication_failure_retries_staged_inputs_after_plan_replacement() {
    let (mut producers, mut ring) = ring_mixer(PcmMixOutputPolicy::RejectClipping);
    producers[0].push_interleaved(&[1.0, 1.0]).unwrap();
    producers[1].push_interleaved(&[1.0, 0.0]).unwrap();
    let mut output = [MARKER; 2];
    assert_eq!(
        ring.process_into(1, PcmRingMixUnderrun::WaitForAll, &mut output),
        Err(PcmRingMixError::Mixing(PcmMixingError::Clipping {
            frame: 0,
            channel: 0
        }))
    );
    assert_eq!(output, [MARKER; 2]);
    assert!(ring.progress().unwrap().pending);
    producers[0].push_interleaved(&[0.5, 0.5]).unwrap();

    let wrong_count = plan(
        &[source(&STEREO, &IDENTITY, Volume::FULL)],
        Volume::FULL,
        PcmMixOutputPolicy::ClampNormalized,
    );
    let rejected = ring.replace_plan(wrong_count).unwrap_err();
    assert_eq!(rejected.reason, PcmMixingError::InputCountMismatch);
    assert_eq!(rejected.plan.sources().len(), 1);
    let previous = ring
        .replace_plan(two_stereo_sources(PcmMixOutputPolicy::ClampNormalized))
        .unwrap();
    assert_eq!(previous.output_policy(), PcmMixOutputPolicy::RejectClipping);
    assert!(matches!(
        ring.process_into(1, PcmRingMixUnderrun::WaitForAll, &mut output),
        Ok(PcmRingMixStep::Mixed(_))
    ));
    assert_eq!(output, [1.0, 1.0]);
    assert_eq!(
        ring.source_readiness(0).unwrap().frames_available,
        1,
        "retry rereads nothing"
    );
}

#[test]
fn ring_mixer_parts_recovery_returns_advanced_consumers_without_rollback() {
    let (mut producers, mut ring) = ring_mixer(PcmMixOutputPolicy::ClampNormalized);
    producers[0]
        .push_interleaved(&[0.25, 0.25, 0.5, 0.5])
        .unwrap();
    let mut output = [MARKER; 4];
    assert!(matches!(
        ring.process_into(2, PcmRingMixUnderrun::WaitForAll, &mut output),
        Ok(PcmRingMixStep::Pending(_))
    ));
    let mut parts = ring.into_parts();
    assert_eq!(parts.sources.len(), 2);
    assert_eq!(parts.staging.len(), 2);
    assert_eq!(parts.staging[0][..4], [0.25, 0.25, 0.5, 0.5]);
    assert_eq!(parts.staging[0].len(), BLOCK * 2);
    assert!(parts.progress.unwrap().pending);
    assert_eq!(parts.mixer.max_frames(), BLOCK);
    assert_eq!(parts.sources[0].readiness().frames_available, 0);
    producers[0].push_interleaved(&[0.75, 0.75]).unwrap();
    let mut next = [0.0; 2];
    let read = parts.sources[0]
        .pop_interleaved(&mut next, hex_toolkit::PcmUnderflow::LeaveUnfilled)
        .unwrap();
    assert_eq!(read.frames_read, 1);
    assert_eq!(next, [0.75, 0.75], "consumed frames are never replayed");
}
