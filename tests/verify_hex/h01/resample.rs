//! Module: hex_toolkit.tests.verify_hex.h01.resample
//! Purpose: Prove rational Blackman-sinc conversion admission, processing, history and finish.
//! Created: 2026-11-18
//! Architecture: Deterministic test signals run through PcmResampler with large and tiny
//! caller buffers. Output counts follow the documented geometry: output k is centred on
//! source k*source/destination, needs 32 frames of lookahead and the tail stops 31 frames
//! after the last real input frame.

use hex_toolkit::ChannelPosition::{FrontCenter, FrontLeft, FrontRight};
use hex_toolkit::{
    ChannelPosition, MAX_AUDIO_PCM_RATE, MAX_PCM_FRAMES, MAX_PCM_RESAMPLE_PHASES,
    MAX_PCM_RESAMPLE_RATIO, PCM_RESAMPLE_FILTER_TAPS, PcmResampleBlocked, PcmResampleConfig,
    PcmResampleError, PcmResampleOutput, PcmResampleRateChange, PcmResampleState, PcmResampler,
};

const MONO: [ChannelPosition; 1] = [FrontCenter];
const STEREO: [ChannelPosition; 2] = [FrontLeft, FrontRight];
const LOOKAHEAD: usize = 32;
const TAIL: usize = 31;
const DC_LEVEL: f32 = 0.5;
const DC_TOLERANCE: f32 = 1.0e-6;
const SQUARE_HALF_PERIOD: usize = 8;
const SIGNAL_STEP: usize = 37;
const SIGNAL_MODULUS: usize = 101;
const INPUT_CHUNK: usize = 7;
const OUTPUT_CHUNK: usize = 5;
const LOOP_GUARD: usize = 10_000;

fn config(source_rate: u32, destination_rate: u32, output: PcmResampleOutput) -> PcmResampleConfig {
    PcmResampleConfig {
        source_rate,
        destination_rate,
        output,
    }
}

fn mono(source_rate: u32, destination_rate: u32) -> PcmResampler {
    PcmResampler::new(
        config(
            source_rate,
            destination_rate,
            PcmResampleOutput::ClampNormalized,
        ),
        &MONO,
    )
    .unwrap()
}

fn signal(frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|index| (index * SIGNAL_STEP % SIGNAL_MODULUS) as f32 / SIGNAL_MODULUS as f32 - 0.5)
        .collect()
}

fn square(frames: usize) -> Vec<f32> {
    (0..frames)
        .map(|index| {
            if (index / SQUARE_HALF_PERIOD) % 2 == 0 {
                1.0
            } else {
                -1.0
            }
        })
        .collect()
}

/// Run a converter to Finished in one large call each, returning every output sample.
fn convert_all(converter: &mut PcmResampler, input: &[f32]) -> Vec<f32> {
    let channels = converter.channels().len();
    let mut output = vec![0.0; MAX_PCM_FRAMES * channels / 4];
    let progress = converter.process(input, &mut output).unwrap();
    assert_eq!(progress.input_consumed * channels, input.len());
    let mut produced = output[..progress.output_produced * channels].to_vec();
    let tail = converter.finish(&mut output).unwrap();
    assert_eq!(tail.blocked, PcmResampleBlocked::Finished);
    produced.extend_from_slice(&output[..tail.output_produced * channels]);
    produced
}

#[test]
fn resample_admission_validates_maps_rates_ratio_and_phase_bank_before_use() {
    let clamp = PcmResampleOutput::ClampNormalized;
    let new = |source, destination, channels: &[ChannelPosition]| {
        PcmResampler::new(config(source, destination, clamp), channels).err()
    };
    assert_eq!(
        new(48_000, 48_000, &[]),
        Some(PcmResampleError::InvalidChannelMap)
    );
    assert_eq!(
        new(48_000, 48_000, &[FrontLeft, FrontLeft]),
        Some(PcmResampleError::InvalidChannelMap)
    );
    assert_eq!(new(0, 48_000, &MONO), Some(PcmResampleError::InvalidRate));
    assert_eq!(
        new(48_000, MAX_AUDIO_PCM_RATE + 1, &MONO),
        Some(PcmResampleError::InvalidRate)
    );
    let low = 6_000;
    assert_eq!(
        new(low, low * MAX_PCM_RESAMPLE_RATIO + 1, &MONO),
        Some(PcmResampleError::UnsupportedRatio)
    );
    assert_eq!(
        new(low * MAX_PCM_RESAMPLE_RATIO + 1, low, &MONO),
        Some(PcmResampleError::UnsupportedRatio)
    );
    assert_eq!(
        new(48_000, 48_001, &MONO),
        Some(PcmResampleError::TooManyPhases)
    );
    assert!(new(low, low * MAX_PCM_RESAMPLE_RATIO, &MONO).is_none());

    let reversed = [FrontRight, FrontLeft];
    let up = PcmResampler::new(config(44_100, 48_000, clamp), &reversed).unwrap();
    assert_eq!(up.channels(), reversed);
    assert_eq!(up.config(), config(44_100, 48_000, clamp));
    assert_eq!(up.state(), PcmResampleState::Open);
    assert_eq!((up.input_frames(), up.output_frames()), (0, 0));
    let info = up.filter_info();
    assert_eq!(info.taps, PCM_RESAMPLE_FILTER_TAPS);
    assert_eq!(info.phases, 160);
    assert!(info.phases <= MAX_PCM_RESAMPLE_PHASES);
    assert_eq!(info.cutoff_source_nyquist, 0.9);
    assert_eq!(info.lookahead_input_frames, LOOKAHEAD);
    assert_eq!(info.initial_padding_frames, TAIL);
    assert_eq!(info.tail_center_frames, TAIL);
    let phase = up.phase();
    assert_eq!(
        (phase.source_frame, phase.numerator, phase.denominator),
        (0, 0, 160)
    );

    let down = mono(48_000, 44_100);
    assert_eq!(down.filter_info().phases, 147);
    assert!((down.filter_info().cutoff_source_nyquist - 0.9 * 44_100.0 / 48_000.0).abs() < 1e-12);
}

#[test]
fn resample_preserves_unit_dc_gain_after_the_initial_history() {
    let mut converter = mono(24_000, 48_000);
    let input = vec![DC_LEVEL; 200];
    let mut output = vec![0.0; 512];
    let progress = converter.process(&input, &mut output).unwrap();
    assert_eq!(progress.input_consumed, 200);
    assert_eq!(
        progress.output_produced, 336,
        "output k needs source floor(k/2) + 32 loaded"
    );
    assert_eq!(progress.blocked, PcmResampleBlocked::Input);
    assert_eq!(progress.padding_frames_added, 0);
    for (index, sample) in output[2 * TAIL..336].iter().enumerate() {
        assert!(
            (sample - DC_LEVEL).abs() < DC_TOLERANCE,
            "output {index}: {sample}"
        );
    }
    assert_eq!(converter.input_frames(), 200);
    assert_eq!(converter.output_frames(), 336);
}

#[test]
fn resample_preflight_rejects_whole_requests_without_consuming_or_writing() {
    let mut converter = PcmResampler::new(
        config(44_100, 48_000, PcmResampleOutput::PreserveFinite),
        &STEREO,
    )
    .unwrap();
    let mut input = vec![0.25; 80];
    input[79] = f32::NAN;
    let mut output = vec![0.125; 80];
    assert_eq!(
        converter.process(&input, &mut output),
        Err(PcmResampleError::InvalidSample)
    );
    input[79] = 1.5;
    assert_eq!(
        converter.process(&input, &mut output),
        Err(PcmResampleError::InvalidSample)
    );
    assert_eq!(
        converter.process(&input[..3], &mut output),
        Err(PcmResampleError::InvalidFrameShape)
    );
    assert_eq!(
        converter.process(&input[..2], &mut output[..3]),
        Err(PcmResampleError::InvalidFrameShape)
    );
    let mut huge = vec![0.0; (MAX_PCM_FRAMES + 1) * 2];
    assert_eq!(
        converter.process(&input[..2], &mut huge),
        Err(PcmResampleError::BufferTooLarge)
    );
    assert_eq!(
        converter.finish(&mut output[..3]),
        Err(PcmResampleError::InvalidFrameShape)
    );
    assert!(output.iter().all(|sample| *sample == 0.125));
    assert_eq!(
        (converter.input_frames(), converter.output_frames()),
        (0, 0)
    );
    assert_eq!(converter.phase().source_frame, 0);
    assert_eq!(converter.state(), PcmResampleState::Open);

    let empty = converter.process(&input[..78], &mut []).unwrap();
    assert_eq!((empty.input_consumed, empty.output_produced), (0, 0));
    assert_eq!(empty.blocked, PcmResampleBlocked::Output);
}

#[test]
fn resample_history_makes_chunked_backpressure_identical_to_one_shot_conversion() {
    let input = signal(300);
    let mut one_shot = mono(44_100, 48_000);
    let expected = convert_all(&mut one_shot, &input);

    let mut chunked = mono(44_100, 48_000);
    let mut offset = 0;
    let mut produced = Vec::new();
    for _ in 0..LOOP_GUARD {
        let end = (offset + INPUT_CHUNK).min(input.len());
        let mut buffer = [0.0; OUTPUT_CHUNK];
        let progress = chunked.process(&input[offset..end], &mut buffer).unwrap();
        offset += progress.input_consumed;
        produced.extend_from_slice(&buffer[..progress.output_produced]);
        if progress.blocked == PcmResampleBlocked::Input && offset == input.len() {
            break;
        }
    }
    assert_eq!(offset, input.len());
    for _ in 0..LOOP_GUARD {
        let mut buffer = [0.0; OUTPUT_CHUNK];
        let progress = chunked.finish(&mut buffer).unwrap();
        produced.extend_from_slice(&buffer[..progress.output_produced]);
        if progress.blocked == PcmResampleBlocked::Finished {
            break;
        }
    }
    assert_eq!(produced.len(), expected.len());
    let bits = |samples: &[f32]| {
        samples
            .iter()
            .map(|sample| sample.to_bits())
            .collect::<Vec<_>>()
    };
    assert_eq!(bits(&produced), bits(&expected));
    assert_eq!(chunked.input_frames(), one_shot.input_frames());
    assert_eq!(chunked.output_frames(), one_shot.output_frames());
}

#[test]
fn resample_phase_advances_by_exact_reduced_rational_steps() {
    let mut converter = mono(48_000, 32_000);
    assert_eq!(converter.filter_info().phases, 2);
    let input = signal(100);
    let mut output = [0.0; 5];
    let progress = converter.process(&input, &mut output).unwrap();
    assert_eq!(progress.output_produced, 5);
    assert_eq!(progress.blocked, PcmResampleBlocked::Output);
    assert_eq!(
        progress.input_consumed,
        6 + LOOKAHEAD + 1,
        "only frames needed so far load"
    );
    let phase = converter.phase();
    assert_eq!(
        (phase.source_frame, phase.numerator, phase.denominator),
        (7, 1, 2)
    );
    let resumed = converter
        .process(&input[progress.input_consumed..], &mut output)
        .unwrap();
    assert_eq!(resumed.output_produced, 5);
    let phase = converter.phase();
    assert_eq!((phase.source_frame, phase.numerator), (15, 0));
    assert_eq!(converter.output_frames(), 10);
}

#[test]
fn resample_finish_seals_input_and_emits_a_bounded_zero_padded_tail() {
    let input = signal(10);
    let mut sealed = mono(24_000, 48_000);
    let mut output = vec![0.0; 256];
    let progress = sealed.process(&input, &mut output).unwrap();
    assert_eq!((progress.input_consumed, progress.output_produced), (10, 0));
    let tail = sealed.finish(&mut output).unwrap();
    assert_eq!(tail.output_produced, (10 + TAIL) * 2);
    assert_eq!(tail.padding_frames_added, 63);
    assert_eq!(tail.input_consumed, 0);
    assert_eq!(tail.blocked, PcmResampleBlocked::Finished);
    assert_eq!(sealed.state(), PcmResampleState::Finished);
    assert_eq!(
        sealed.input_frames(),
        10,
        "padding never counts as real input"
    );
    let expected = output[..tail.output_produced].to_vec();

    let mut stepped = mono(24_000, 48_000);
    stepped.process(&input, &mut output).unwrap();
    let mut collected = Vec::new();
    let mut small = [0.0; 30];
    let first = stepped.finish(&mut small).unwrap();
    assert_eq!(
        (first.output_produced, first.blocked),
        (30, PcmResampleBlocked::Output)
    );
    assert_eq!(stepped.state(), PcmResampleState::Flushing);
    collected.extend_from_slice(&small);
    assert_eq!(
        stepped.process(&input, &mut output),
        Err(PcmResampleError::InputSealed)
    );
    for expected_count in [30, 22, 0] {
        let next = stepped.finish(&mut small).unwrap();
        assert_eq!(next.output_produced, expected_count);
        collected.extend_from_slice(&small[..next.output_produced]);
    }
    assert_eq!(stepped.state(), PcmResampleState::Finished);
    assert_eq!(collected, expected);

    let mut empty = mono(24_000, 48_000);
    let done = empty.finish(&mut output).unwrap();
    assert_eq!(
        (done.output_produced, done.blocked),
        (0, PcmResampleBlocked::Finished)
    );
    assert_eq!(empty.output_frames(), 0);
}

#[test]
fn resample_overshoot_is_preserved_or_explicitly_clamped_and_counted() {
    let input = square(200);
    let mut clamp = mono(24_000, 48_000);
    let clamped = convert_all(&mut clamp, &input);
    assert!(clamped.iter().all(|sample| (-1.0..=1.0).contains(sample)));
    let mut clamp_count = mono(24_000, 48_000);
    let mut output = vec![0.0; 1024];
    let counted = clamp_count.process(&input, &mut output).unwrap();
    assert!(
        counted.clipped_samples > 0,
        "sinc overshoot at square edges must be clipped"
    );

    let mut preserve = PcmResampler::new(
        config(24_000, 48_000, PcmResampleOutput::PreserveFinite),
        &MONO,
    )
    .unwrap();
    let progress = preserve.process(&input, &mut output).unwrap();
    assert_eq!(progress.clipped_samples, 0);
    let produced = &output[..progress.output_produced];
    assert!(produced.iter().all(|sample| sample.is_finite()));
    assert!(
        produced.iter().any(|sample| sample.abs() > 1.0),
        "overshoot stays visible"
    );
}

#[test]
fn resample_rate_changes_require_drain_or_explicitly_discard_history() {
    let mut converter = mono(24_000, 48_000);
    converter.process(&signal(50), &mut vec![0.0; 200]).unwrap();
    let new_config = config(48_000, 44_100, PcmResampleOutput::ClampNormalized);
    assert_eq!(
        converter.change_rates(new_config, PcmResampleRateChange::RequireFinished),
        Err(PcmResampleError::TransitionRequiresDrain)
    );
    let invalid = config(0, 44_100, PcmResampleOutput::ClampNormalized);
    assert_eq!(
        converter.change_rates(invalid, PcmResampleRateChange::DiscardHistory),
        Err(PcmResampleError::InvalidRate)
    );
    assert_eq!(
        converter.input_frames(),
        50,
        "rejections keep the current converter"
    );
    assert_eq!(converter.config().source_rate, 24_000);

    converter
        .change_rates(new_config, PcmResampleRateChange::DiscardHistory)
        .unwrap();
    assert_eq!(converter.config(), new_config);
    assert_eq!(
        (converter.input_frames(), converter.output_frames()),
        (0, 0)
    );
    assert_eq!(converter.state(), PcmResampleState::Open);
    assert_eq!(converter.filter_info().phases, 147);

    let mut drained = mono(24_000, 48_000);
    convert_all(&mut drained, &signal(20));
    drained
        .change_rates(new_config, PcmResampleRateChange::RequireFinished)
        .unwrap();
    assert_eq!(drained.state(), PcmResampleState::Open);
}

#[test]
fn resample_channels_keep_independent_history_in_interleaved_order() {
    let mut converter = PcmResampler::new(
        config(24_000, 48_000, PcmResampleOutput::PreserveFinite),
        &STEREO,
    )
    .unwrap();
    let frames = 120;
    let wave = square(frames);
    let input: Vec<f32> = wave.iter().flat_map(|sample| [*sample, 0.0]).collect();
    let output = convert_all(&mut converter, &input);
    assert_eq!(output.len() % 2, 0);
    assert!(
        output.chunks_exact(2).all(|frame| frame[1] == 0.0),
        "silent channel stays silent"
    );
    assert!(output.chunks_exact(2).any(|frame| frame[0].abs() > 0.5));

    let mut constant = PcmResampler::new(
        config(24_000, 48_000, PcmResampleOutput::ClampNormalized),
        &STEREO,
    )
    .unwrap();
    let input: Vec<f32> = wave.iter().flat_map(|sample| [*sample, DC_LEVEL]).collect();
    let mut output = vec![0.0; 1024];
    let progress = constant.process(&input, &mut output).unwrap();
    for frame in output[2 * 2 * TAIL..progress.output_produced * 2].chunks_exact(2) {
        assert!((frame[1] - DC_LEVEL).abs() < DC_TOLERANCE);
    }
}

#[test]
fn resample_maximum_decimation_keeps_bounded_history_and_unit_gain() {
    let mut converter = mono(
        MAX_AUDIO_PCM_RATE,
        MAX_AUDIO_PCM_RATE / MAX_PCM_RESAMPLE_RATIO,
    );
    assert_eq!(converter.filter_info().phases, 1);
    let input = vec![0.25; 1000];
    let mut output = vec![0.0; 256];
    let progress = converter.process(&input, &mut output).unwrap();
    assert_eq!(
        progress.output_produced, 121,
        "output k needs source 8k + 32 loaded"
    );
    assert_eq!(progress.input_consumed, 1000);
    for sample in &output[4..121] {
        assert!((sample - 0.25).abs() < DC_TOLERANCE);
    }
    let tail = converter.finish(&mut output).unwrap();
    assert_eq!(tail.blocked, PcmResampleBlocked::Finished);
    assert_eq!(converter.output_frames(), (1000 + TAIL as u64).div_ceil(8));
}
