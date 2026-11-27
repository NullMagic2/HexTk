//! Module: hex_toolkit.tests.verify_hex.h01b.process_life
//! Purpose: Prove the hardware-free PCM processing owners stay usable across their lifecycles:
//! static plans, gain ramps and previews, mixers, ring mixers, frame pools, channel-map
//! catalogs and the rational resampler, including use after every rejection.
//! Created: 2026-11-25
//! Architecture: Pure in-memory scenarios. Each owner is created, used, rejected, cloned or
//! forked, reused and dropped; assertions compare exact samples, bits and counters.

use crate::hex_h01b_support::STEREO;
use hex_toolkit::ChannelPosition::{FrontCenter, FrontLeft, FrontRight};
use hex_toolkit::{
    AudioChannelMapCatalog, AudioChannelMapError, AudioChannelMapKind, ChannelControl,
    ChannelPosition, MAX_AUDIO_CHANNEL_MAPS, PcmFramePool, PcmFramePoolError, PcmMixInput,
    PcmMixOutputPolicy, PcmMixSourcePlan, PcmMixer, PcmMixingError, PcmMixingPlan,
    PcmProcessingError, PcmProcessingPlan, PcmRampProcessor, PcmRampTransactionError,
    PcmResampleConfig, PcmResampleError, PcmResampleOutput, PcmResampleRateChange,
    PcmResampleState, PcmResampler, PcmRingMixError, PcmRingMixStep, PcmRingMixUnderrun,
    PcmRingMixer, PcmRoutingMatrix, PcmUnderflow, Volume, pcm_stream,
};

const MONO: [ChannelPosition; 1] = [FrontCenter];
const HALF: f32 = 0.5;
const RAMP: u64 = 4;
const RING_FRAMES: usize = 8;
const BLOCK: usize = 2;
const WORD_BYTES: u32 = 4;
const CONTAINER: u32 = 0;
const FL: u32 = 3;
const FR: u32 = 4;
const SOURCE_RATE: u32 = 24_000;
const DESTINATION_RATE: u32 = 48_000;

fn control(position: ChannelPosition, muted: bool) -> ChannelControl {
    ChannelControl {
        position,
        volume: Volume::FULL,
        muted,
    }
}

fn plan(master: f32, right_muted: bool) -> PcmProcessingPlan {
    PcmProcessingPlan::new(
        Volume::new(master).unwrap(),
        &[control(FrontLeft, false), control(FrontRight, right_muted)],
    )
    .unwrap()
}

fn bits(samples: &[f32]) -> Vec<u32> {
    samples.iter().map(|sample| sample.to_bits()).collect()
}

#[test]
fn processing_plans_reject_whole_buffers_untouched_and_stay_reusable_and_stateless() {
    let attenuated = plan(HALF, true);
    let mut broken = [0.5, 0.5, f32::NAN, 0.0];
    let before = bits(&broken);
    assert_eq!(
        attenuated.process_in_place(&mut broken),
        Err(PcmProcessingError::InvalidSample)
    );
    assert_eq!(
        bits(&broken),
        before,
        "a rejected request changes no sample"
    );
    let mut partial = [0.5, 0.5, 0.25];
    assert_eq!(
        attenuated.process_in_place(&mut partial),
        Err(PcmProcessingError::InvalidFrameShape)
    );
    assert_eq!(partial, [0.5, 0.5, 0.25]);
    let mut output = [9.0; 4];
    assert_eq!(
        attenuated.process_into(&[1.0, -1.0], &mut output),
        Err(PcmProcessingError::OutputLengthMismatch)
    );
    assert_eq!(
        output, [9.0; 4],
        "a rejected pair leaves the output untouched"
    );
    let input = [1.0, -1.0, -0.5, 0.25];
    for _ in 0..2 {
        let mut samples = input;
        assert_eq!(attenuated.process_in_place(&mut samples), Ok(2));
        assert_eq!(samples, [0.5, 0.0, -0.25, 0.0], "processing keeps no state");
        assert!(
            samples[1].is_sign_positive(),
            "a muted channel is positive zero"
        );
    }
    let forked = attenuated.clone();
    let mut copied = [0.0; 4];
    assert_eq!(forked.process_into(&input, &mut copied), Ok(2));
    assert_eq!(copied, [0.5, 0.0, -0.25, 0.0]);
    let unity = plan(1.0, false);
    let odd = [0.1, -0.0, f32::MIN_POSITIVE, -1.0];
    let mut kept = odd;
    unity.process_in_place(&mut kept).unwrap();
    assert_eq!(
        bits(&kept),
        bits(&odd),
        "unity gain preserves every bit, negative zero too"
    );
    drop(attenuated);
    let mut after_drop = input;
    forked.process_in_place(&mut after_drop).unwrap();
    assert_eq!(
        after_drop,
        [0.5, 0.0, -0.25, 0.0],
        "a clone outlives its original"
    );
}

#[test]
fn ramp_previews_open_once_retire_by_prefix_and_never_cross_into_a_fork() {
    let mut ramp = PcmRampProcessor::new(plan(1.0, false));
    ramp.retarget(plan(1.0, true), RAMP).unwrap();
    let input = [1.0; 8];
    let mut output = [0.0; 8];
    assert!(matches!(
        ramp.preview_into(&[f32::INFINITY, 0.0], &mut [0.0; 2]),
        Err(PcmRampTransactionError::Processing(
            PcmProcessingError::InvalidSample
        ))
    ));
    assert!(
        !ramp.has_pending_preview(),
        "a rejected preview opens nothing"
    );
    assert_eq!(ramp.preview_into(&input, &mut output), Ok(4));
    assert_eq!(output, [1.0, 0.75, 1.0, 0.5, 1.0, 0.25, 1.0, 0.0]);
    assert_eq!(
        ramp.snapshot().completed_frames(),
        0,
        "a preview commits no progress"
    );
    assert_eq!(
        ramp.preview_into(&input, &mut output),
        Err(PcmRampTransactionError::Busy)
    );
    let fork = ramp.clone();
    assert!(
        !fork.has_pending_preview(),
        "a fork never inherits the preview"
    );
    let mut fork = fork;
    assert_eq!(
        fork.confirm_prefix(1),
        Err(PcmRampTransactionError::NoPreview)
    );
    assert_eq!(
        ramp.confirm_prefix(0),
        Err(PcmRampTransactionError::AlreadyConfirmed)
    );
    assert_eq!(
        ramp.confirm_prefix(5),
        Err(PcmRampTransactionError::PrefixTooLong)
    );
    ramp.confirm_prefix(2).unwrap();
    assert_eq!(
        ramp.confirm_prefix(1),
        Err(PcmRampTransactionError::OutOfOrderPrefix)
    );
    assert_eq!(
        ramp.finish_preview(),
        Err(PcmRampTransactionError::IncompletePrefix)
    );
    assert_eq!(ramp.abort_preview(), Ok(2));
    assert_eq!(
        ramp.abort_preview(),
        Err(PcmRampTransactionError::NoPreview)
    );
    assert_eq!(
        ramp.confirm_prefix(3),
        Err(PcmRampTransactionError::NoPreview)
    );
    assert_eq!(ramp.snapshot().completed_frames(), 2);
    assert_eq!(ramp.snapshot().current_gains(), [1.0, 0.5]);
    assert_eq!(
        fork.snapshot().completed_frames(),
        0,
        "the fork kept committed state"
    );
    let mut rest = [1.0; 4];
    assert_eq!(ramp.process_in_place(&mut rest), Ok(2));
    assert_eq!(rest, [1.0, 0.25, 1.0, 0.0]);
    assert!(
        rest[3].is_sign_positive(),
        "a finished mute ramp ends at positive zero"
    );
    assert!(!ramp.snapshot().is_active());
    let empty: [f32; 0] = [];
    assert_eq!(ramp.preview_into(&empty, &mut []), Ok(0));
    assert_eq!(
        ramp.finish_preview(),
        Ok(()),
        "an empty preview counts as complete"
    );
    let mut more = [1.0, 1.0];
    fork.process_in_place(&mut more).unwrap();
    assert_eq!(
        more,
        [1.0, 0.75],
        "the fork advances independently from its own state"
    );
}

fn source(input: &[ChannelPosition], coefficients: &[f64], gain: Volume) -> PcmMixSourcePlan {
    PcmMixSourcePlan {
        routing: PcmRoutingMatrix::new(input, &STEREO, coefficients).unwrap(),
        gain,
    }
}

fn mixing_plan(policy: PcmMixOutputPolicy, master: Volume) -> PcmMixingPlan {
    PcmMixingPlan::new(
        &STEREO,
        &[
            source(&STEREO, &[1.0, 0.0, 0.0, 1.0], Volume::FULL),
            source(&MONO, &[1.0, 1.0], Volume::new(HALF).unwrap()),
        ],
        master,
        policy,
    )
    .unwrap()
}

#[test]
fn mixers_keep_plans_and_scratch_across_rejections_replacements_and_repeated_blocks() {
    let mut mixer = PcmMixer::new(
        mixing_plan(PcmMixOutputPolicy::RejectClipping, Volume::FULL),
        BLOCK,
    )
    .unwrap();
    let stereo = [0.75, -0.75, 0.25, 0.0];
    let mono = [1.0, -0.5];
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
    let mut output = [7.0; 6];
    assert_eq!(
        mixer.process_into(&inputs, BLOCK, &mut output),
        Err(PcmMixingError::Clipping {
            frame: 0,
            channel: 0
        })
    );
    assert_eq!(output, [7.0; 6], "a clipping block publishes nothing");
    assert_eq!(
        mixer.process_into(&inputs[..1], BLOCK, &mut output),
        Err(PcmMixingError::InputCountMismatch)
    );
    let mismatch = PcmMixingPlan::new(
        &MONO,
        &[source_to(&STEREO, &MONO), source_to(&MONO, &MONO)],
        Volume::FULL,
        PcmMixOutputPolicy::ClampNormalized,
    )
    .unwrap();
    let rejected = mixer.replace_plan(mismatch).unwrap_err();
    assert_eq!(rejected.reason, PcmMixingError::OutputMapMismatch);
    assert_eq!(
        rejected.plan.output_channels(),
        MONO,
        "the rejected plan is returned"
    );
    assert_eq!(
        mixer.plan().output_policy(),
        PcmMixOutputPolicy::RejectClipping
    );
    let previous = mixer
        .replace_plan(mixing_plan(
            PcmMixOutputPolicy::ClampNormalized,
            Volume::FULL,
        ))
        .unwrap();
    assert_eq!(previous.output_policy(), PcmMixOutputPolicy::RejectClipping);
    for _ in 0..2 {
        let mut block = [7.0; 6];
        mixer.process_into(&inputs, BLOCK, &mut block).unwrap();
        assert_eq!(
            block,
            [1.0, -0.25, 0.0, -0.25, 7.0, 7.0],
            "clamped prefix only; scratch never leaks between blocks"
        );
    }
    let previous = mixer
        .replace_plan(mixing_plan(
            PcmMixOutputPolicy::PreserveFinite,
            Volume::FULL,
        ))
        .unwrap();
    assert_eq!(
        previous.output_policy(),
        PcmMixOutputPolicy::ClampNormalized
    );
    let mut block = [0.0; 4];
    mixer.process_into(&inputs, BLOCK, &mut block).unwrap();
    assert_eq!(block, [1.25, -0.25, 0.0, -0.25]);
    let muted = mixer
        .replace_plan(mixing_plan(
            PcmMixOutputPolicy::PreserveFinite,
            Volume::SILENT,
        ))
        .unwrap();
    assert_eq!(muted.sources().len(), 2);
    mixer.process_into(&inputs, BLOCK, &mut block).unwrap();
    assert!(
        block.iter().all(|sample| sample.to_bits() == 0),
        "rounded zeros are positive"
    );
    assert_eq!(mixer.max_frames(), BLOCK);
    let matrix = PcmRoutingMatrix::new(&MONO, &STEREO, &[1.0, -1.0]).unwrap();
    let copy = matrix.clone();
    drop(matrix);
    assert_eq!(
        copy.coefficient(1, 0),
        Some(-1.0),
        "signed coefficients survive a copy"
    );
    assert_eq!(
        (copy.coefficient(2, 0), copy.coefficient(0, 1)),
        (None, None)
    );
    assert!(copy.matches_input_map(&MONO) && copy.matches_output_map(&STEREO));
}

fn source_to(input: &[ChannelPosition], output: &[ChannelPosition]) -> PcmMixSourcePlan {
    let coefficients = vec![1.0; input.len() * output.len()];
    PcmMixSourcePlan {
        routing: PcmRoutingMatrix::new(input, output, &coefficients).unwrap(),
        gain: Volume::FULL,
    }
}

#[test]
fn ring_mixer_readiness_excludes_staged_frames_and_parts_keep_advanced_cursors() {
    let (mut stereo_producer, stereo_consumer) = pcm_stream(&STEREO, RING_FRAMES).unwrap();
    let (mut mono_producer, mono_consumer) = pcm_stream(&MONO, RING_FRAMES).unwrap();
    let mixer = PcmMixer::new(
        mixing_plan(PcmMixOutputPolicy::ClampNormalized, Volume::FULL),
        BLOCK,
    )
    .unwrap();
    let mut ring = PcmRingMixer::new(mixer, vec![stereo_consumer, mono_consumer]).unwrap();
    stereo_producer
        .push_interleaved(&[0.5, 0.5, 0.25, 0.25, 0.125, 0.125])
        .unwrap();
    mono_producer.push_interleaved(&[0.5]).unwrap();
    assert_eq!(ring.source_readiness(0).unwrap().frames_available, 3);
    assert!(
        ring.source_readiness(2).is_none(),
        "an invalid index has no readiness"
    );
    assert!(
        ring.source_samples(0).is_none(),
        "nothing is staged before a block"
    );
    let mut output = [9.0; 4];
    assert!(matches!(
        ring.process_into(BLOCK + 1, PcmRingMixUnderrun::WaitForAll, &mut [0.0; 6]),
        Err(PcmRingMixError::Mixing(PcmMixingError::BufferTooLarge))
    ));
    assert!(matches!(
        ring.process_into(BLOCK, PcmRingMixUnderrun::WaitForAll, &mut [0.0; 2]),
        Err(PcmRingMixError::Mixing(PcmMixingError::OutputCapacity))
    ));
    assert_eq!(
        ring.source_readiness(0).unwrap().frames_available,
        3,
        "rejections consume nothing"
    );
    match ring.process_into(BLOCK, PcmRingMixUnderrun::WaitForAll, &mut output) {
        Ok(PcmRingMixStep::Pending(progress)) => {
            assert_eq!(progress.sources()[0].frames_read, BLOCK);
            assert_eq!(progress.sources()[1].frames_read, 1);
        }
        other => panic!("expected a pending block, got {other:?}"),
    }
    assert_eq!(output, [9.0; 4], "a pending block publishes nothing");
    assert_eq!(
        ring.source_readiness(0).unwrap().frames_available,
        1,
        "staged frames no longer count as available"
    );
    assert_eq!(ring.source_samples(0), Some(&[0.5, 0.5, 0.25, 0.25][..]));
    assert_eq!(ring.source_samples(1), Some(&[0.5][..]));
    assert_eq!(
        ring.process_into(1, PcmRingMixUnderrun::WaitForAll, &mut output),
        Err(PcmRingMixError::PendingRequestMismatch)
    );
    let parts = ring.into_parts();
    let progress = parts.progress.expect("the pending block is reported");
    assert!(progress.pending);
    assert_eq!(parts.staging[0][..4], [0.5, 0.5, 0.25, 0.25]);
    let mut consumers = parts.sources;
    let mut rest = [0.0; 2];
    let read = consumers[0]
        .pop_interleaved(&mut rest, PcmUnderflow::LeaveUnfilled)
        .unwrap();
    assert_eq!(
        (read.frames_read, rest),
        (1, [0.125, 0.125]),
        "cursors are not rolled back"
    );
    assert_eq!(parts.mixer.max_frames(), BLOCK);
}

#[test]
fn frame_pools_recycle_their_exact_storage_and_leases_outlive_the_pool() {
    let pool = PcmFramePool::new(&STEREO, 2, RING_FRAMES).unwrap();
    assert_eq!(pool.available_blocks(), 2);
    let mut first = pool.acquire(RING_FRAMES).unwrap();
    let address = first.samples().unwrap().as_ptr();
    first.samples_mut().unwrap()[0] = HALF;
    assert!(first.recycle().is_ok());
    assert_eq!(pool.available_blocks(), 2);
    let mut reacquired: Vec<_> = (0..2).map(|_| pool.acquire(1).unwrap()).collect();
    assert!(
        reacquired
            .iter()
            .any(|lease| lease.samples().unwrap().as_ptr() == address),
        "the recycled block is the original storage"
    );
    assert_eq!(pool.acquire(1).err(), Some(PcmFramePoolError::Unavailable));
    let kept = reacquired.pop().unwrap();
    drop(reacquired);
    assert_eq!(pool.available_blocks(), 1);
    drop(pool);
    assert_eq!(
        kept.samples().unwrap().len(),
        STEREO.len(),
        "storage outlives the pool"
    );
    assert_eq!(kept.channels(), STEREO);
    assert!(
        kept.recycle().is_ok(),
        "releasing into a dropped pool is safe"
    );
    assert_eq!(
        PcmFramePool::new(&[FrontLeft, FrontLeft], 1, 1).err(),
        Some(PcmFramePoolError::InvalidChannelMap)
    );
}

fn record(kind: u32, payload: &[u32]) -> Vec<u32> {
    let mut words = vec![kind, payload.len() as u32 * WORD_BYTES];
    words.extend_from_slice(payload);
    words
}

#[test]
fn channel_map_catalogs_are_owned_repeatable_and_unaffected_by_failed_parses() {
    let fixed = AudioChannelMapKind::Fixed.tlv_type();
    let paired = AudioChannelMapKind::Paired.tlv_type();
    let mut words = record(
        CONTAINER,
        &[record(fixed, &[FL, FR]), record(paired, &[FL, FR, FL])].concat(),
    );
    let catalog = AudioChannelMapCatalog::from_tlv(&words).unwrap();
    let again = AudioChannelMapCatalog::from_tlv(&words).unwrap();
    assert_eq!(catalog, again, "parsing is repeatable");
    words.fill(0);
    assert_eq!(catalog.maps().len(), 2, "the catalog owns its declarations");
    assert_eq!(catalog.maps()[1].kind(), AudioChannelMapKind::Paired);
    assert_eq!(
        catalog.maps()[1].channel_count(),
        3,
        "odd paired forms are retained"
    );
    let raws: Vec<u32> = catalog.maps()[0]
        .positions()
        .iter()
        .map(|p| p.raw())
        .collect();
    assert_eq!(raws, [FL, FR]);
    let copy = catalog.clone();
    drop(catalog);
    assert_eq!(copy, again);
    let many: Vec<Vec<u32>> = (0..=MAX_AUDIO_CHANNEL_MAPS)
        .map(|_| record(fixed, &[FL]))
        .collect();
    let too_many = record(CONTAINER, &many.concat());
    assert!(matches!(
        AudioChannelMapCatalog::from_tlv(&too_many),
        Err(AudioChannelMapError::TooManyMaps { .. })
    ));
    let at_limit = record(CONTAINER, &many[..MAX_AUDIO_CHANNEL_MAPS].concat());
    assert_eq!(
        AudioChannelMapCatalog::from_tlv(&at_limit)
            .unwrap()
            .maps()
            .len(),
        MAX_AUDIO_CHANNEL_MAPS
    );
    assert_eq!(
        copy.maps()[0].positions().len(),
        2,
        "failures never touch earlier catalogs"
    );
}

#[test]
fn resamplers_seal_on_finish_refuse_late_input_and_restart_only_explicitly() {
    let config = PcmResampleConfig {
        source_rate: SOURCE_RATE,
        destination_rate: DESTINATION_RATE,
        output: PcmResampleOutput::ClampNormalized,
    };
    let mut converter = PcmResampler::new(config, &MONO).unwrap();
    let mut output = [0.0; 16];
    let progress = converter.process(&[0.5, -0.5, 0.25], &mut output).unwrap();
    assert_eq!(progress.input_consumed, 3);
    assert_eq!(converter.input_frames(), 3);
    assert_eq!(
        converter.process(&[2.0], &mut output),
        Err(PcmResampleError::InvalidSample)
    );
    assert_eq!(
        converter.input_frames(),
        3,
        "a rejected request consumes nothing"
    );
    assert_eq!(
        converter.change_rates(config, PcmResampleRateChange::RequireFinished),
        Err(PcmResampleError::TransitionRequiresDrain)
    );
    let mut tail = vec![0.0; 256];
    while converter.state() != PcmResampleState::Finished {
        converter.finish(&mut tail).unwrap();
    }
    let produced = converter.output_frames();
    let mut untouched = [3.0; 4];
    assert_eq!(
        converter.process(&[0.0], &mut untouched),
        Err(PcmResampleError::InputSealed)
    );
    assert_eq!(
        untouched, [3.0; 4],
        "sealed input leaves the output untouched"
    );
    let again = converter.finish(&mut tail).unwrap();
    assert_eq!(
        again.output_produced, 0,
        "a finished converter emits nothing more"
    );
    assert_eq!(converter.output_frames(), produced);
    converter
        .change_rates(config, PcmResampleRateChange::RequireFinished)
        .unwrap();
    assert_eq!(converter.state(), PcmResampleState::Open);
    assert_eq!(
        (converter.input_frames(), converter.output_frames()),
        (0, 0)
    );
    converter.process(&[0.5; 4], &mut output).unwrap();
    converter
        .change_rates(config, PcmResampleRateChange::DiscardHistory)
        .unwrap();
    assert_eq!(
        converter.input_frames(),
        0,
        "discarding history restarts explicitly"
    );
    let mut empty = PcmResampler::new(config, &MONO).unwrap();
    assert_eq!(empty.finish(&mut tail).unwrap().output_produced, 0);
    assert_eq!(
        empty.state(),
        PcmResampleState::Finished,
        "empty input finishes at once"
    );
}
