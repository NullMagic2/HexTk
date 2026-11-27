//! Module: hex_toolkit.tests.verify_hex.h01.process
//! Purpose: Prove gain/mute plans, atomic buffer validation, gain ramps and ramp previews.
//! Created: 2026-11-18
//! Architecture: Exact power-of-two gains make every expected sample representable, so the
//! scenarios compare sample bits. Ramps run through ordinary processing, previews and
//! cumulative prefix confirmation on caller buffers only.

use hex_toolkit::ChannelPosition::{FrontCenter, FrontLeft, FrontRight};
use hex_toolkit::{
    ChannelControl, ChannelPosition, MAX_PCM_FRAMES, MAX_PCM_RAMP_FRAMES, PcmProcessingError,
    PcmProcessingPlan, PcmRampProcessor, PcmRampRetargetError, PcmRampTransactionError, Volume,
};

const HALF: f32 = 0.5;
const QUARTER: f64 = 0.25;
const RAMP_FRAMES: u64 = 4;
const UNIT_FRAME: [f32; 2] = [1.0, 1.0];
const RAMP_GAINS: [f32; 4] = [0.75, 0.5, 0.25, 0.0];
const SUBNORMAL: f32 = 1.0e-40;
const MARKER: f32 = 0.125;

fn control(position: ChannelPosition, volume: Volume, muted: bool) -> ChannelControl {
    ChannelControl {
        position,
        volume,
        muted,
    }
}

fn stereo_plan(master: Volume) -> PcmProcessingPlan {
    PcmProcessingPlan::new(
        master,
        &[
            control(FrontLeft, Volume::FULL, false),
            control(FrontRight, Volume::FULL, false),
        ],
    )
    .unwrap()
}

fn unit_frames(count: usize) -> Vec<f32> {
    UNIT_FRAME.repeat(count)
}

fn ramp_down() -> PcmRampProcessor {
    let mut processor = PcmRampProcessor::new(stereo_plan(Volume::FULL));
    processor
        .retarget(stereo_plan(Volume::SILENT), RAMP_FRAMES)
        .unwrap();
    processor
}

#[test]
fn plan_keeps_named_channel_order_and_answers_exact_map_queries() {
    let half = Volume::new(HALF).unwrap();
    let controls = [
        control(FrontRight, half, false),
        control(FrontLeft, Volume::FULL, true),
    ];
    let plan = PcmProcessingPlan::new(half, &controls).unwrap();
    assert_eq!(plan.master_volume(), half);
    assert_eq!(plan.channel_controls(), controls);
    assert!(plan.matches_channel_map(&[FrontRight, FrontLeft]));
    assert!(!plan.matches_channel_map(&[FrontLeft, FrontRight]));
    assert!(!plan.matches_channel_map(&[FrontRight]));
    assert!(!plan.matches_channel_map(&[FrontRight, FrontLeft, FrontCenter]));

    assert_eq!(
        PcmProcessingPlan::new(half, &[]).err(),
        Some(PcmProcessingError::InvalidChannelMap)
    );
    let duplicate = [
        control(FrontLeft, half, false),
        control(FrontLeft, half, true),
    ];
    assert_eq!(
        PcmProcessingPlan::new(half, &duplicate).err(),
        Some(PcmProcessingError::InvalidChannelMap)
    );
    let copy = plan.clone();
    drop(plan);
    assert_eq!(copy.channel_controls(), controls);
}

#[test]
fn plan_attenuation_multiplies_master_and_channel_with_unity_bits_and_positive_zero_mute() {
    let half = Volume::new(HALF).unwrap();
    let controls = [
        control(FrontLeft, half, false),
        control(FrontRight, Volume::FULL, true),
        control(FrontCenter, Volume::SILENT, false),
    ];
    let plan = PcmProcessingPlan::new(half, &controls).unwrap();
    let input = [0.8, -0.5, -0.25, -1.0, 1.0, -0.125];
    let mut output = [MARKER; 6];
    assert_eq!(plan.process_into(&input, &mut output), Ok(2));
    assert_eq!(output[0], (f64::from(0.8_f32) * QUARTER) as f32);
    assert_eq!(output[3], -0.25);
    for silent in [1, 2, 4, 5] {
        assert_eq!(
            output[silent].to_bits(),
            0,
            "mute and zero gain give positive zero"
        );
    }

    let unity = stereo_plan(Volume::FULL);
    let mut samples = [-0.0, SUBNORMAL, -1.0, 1.0];
    assert_eq!(unity.process_in_place(&mut samples), Ok(2));
    assert_eq!(samples[0].to_bits(), (-0.0_f32).to_bits());
    assert_eq!(samples[1].to_bits(), SUBNORMAL.to_bits());
    assert_eq!(samples[2..], [-1.0, 1.0]);
}

#[test]
fn plan_validates_whole_requests_before_touching_caller_buffers() {
    let plan = stereo_plan(Volume::new(HALF).unwrap());
    let mut samples = [0.5, 0.5, 0.25, f32::NAN];
    assert_eq!(
        plan.process_in_place(&mut samples),
        Err(PcmProcessingError::InvalidSample)
    );
    assert_eq!(samples[..3], [0.5, 0.5, 0.25]);
    let mut loud = [0.5, 1.5];
    assert_eq!(
        plan.process_in_place(&mut loud),
        Err(PcmProcessingError::InvalidSample)
    );
    assert_eq!(loud, [0.5, 1.5]);
    let mut odd = [0.5; 3];
    assert_eq!(
        plan.process_in_place(&mut odd),
        Err(PcmProcessingError::InvalidFrameShape)
    );
    assert_eq!(odd, [0.5; 3]);
    let mut huge = vec![0.5; (MAX_PCM_FRAMES + 1) * 2];
    assert_eq!(
        plan.process_in_place(&mut huge),
        Err(PcmProcessingError::BufferTooLarge)
    );
    assert!(huge.iter().all(|sample| *sample == 0.5));

    let input = [0.5, -0.5];
    let mut short = [MARKER];
    assert_eq!(
        plan.process_into(&input, &mut short),
        Err(PcmProcessingError::OutputLengthMismatch)
    );
    assert_eq!(short, [MARKER]);
    let mut output = [MARKER; 2];
    assert_eq!(
        plan.process_into(&[0.5, f32::INFINITY], &mut output),
        Err(PcmProcessingError::InvalidSample)
    );
    assert_eq!(output, [MARKER; 2]);
    let mut empty: [f32; 0] = [];
    assert_eq!(plan.process_in_place(&mut empty), Ok(0));
    assert_eq!(plan.process_into(&input, &mut output), Ok(1));
    assert_eq!(output, [0.25, -0.25]);
}

#[test]
fn ramp_state_starts_inactive_at_plan_gains_and_snapshots_are_owned_copies() {
    let half = Volume::new(HALF).unwrap();
    let processor = PcmRampProcessor::new(stereo_plan(half));
    let snapshot = processor.snapshot();
    assert_eq!(snapshot.start_gains(), [0.5, 0.5]);
    assert_eq!(snapshot.current_gains(), [0.5, 0.5]);
    assert_eq!(snapshot.duration_frames(), 0);
    assert_eq!(snapshot.completed_frames(), 0);
    assert_eq!(snapshot.remaining_frames(), 0);
    assert!(!snapshot.is_active());
    assert_eq!(snapshot.target_plan().master_volume(), half);
    assert!(processor.matches_channel_map(&[FrontLeft, FrontRight]));
    assert!(!processor.matches_channel_map(&[FrontRight, FrontLeft]));

    let mut processor = processor;
    processor
        .retarget(stereo_plan(Volume::SILENT), RAMP_FRAMES)
        .unwrap();
    assert_eq!(
        snapshot.current_gains(),
        [0.5, 0.5],
        "earlier snapshots never change"
    );
    let active = processor.snapshot();
    assert!(active.is_active());
    assert_eq!(active.start_gains(), [0.5, 0.5]);
    assert_eq!(active.remaining_frames(), RAMP_FRAMES);
    assert_eq!(active.target_plan().master_volume(), Volume::SILENT);
}

#[test]
fn ramp_retarget_validates_map_and_duration_and_keeps_state_on_rejection() {
    let mut processor = ramp_down();
    let mut frame = unit_frames(1);
    processor.process_in_place(&mut frame).unwrap();
    let before = processor.snapshot();

    let reversed = PcmProcessingPlan::new(
        Volume::FULL,
        &[
            control(FrontRight, Volume::FULL, false),
            control(FrontLeft, Volume::FULL, false),
        ],
    )
    .unwrap();
    assert_eq!(
        processor.retarget(reversed, RAMP_FRAMES),
        Err(PcmRampRetargetError::ChannelMapMismatch)
    );
    assert_eq!(
        processor.retarget(stereo_plan(Volume::FULL), MAX_PCM_RAMP_FRAMES + 1),
        Err(PcmRampRetargetError::DurationTooLong)
    );
    let after = processor.snapshot();
    assert_eq!(after.current_gains(), before.current_gains());
    assert_eq!(after.completed_frames(), 1);
    assert_eq!(after.target_plan().master_volume(), Volume::SILENT);

    processor
        .retarget(stereo_plan(Volume::FULL), MAX_PCM_RAMP_FRAMES)
        .unwrap();
    assert_eq!(processor.snapshot().duration_frames(), MAX_PCM_RAMP_FRAMES);
    processor.retarget(stereo_plan(Volume::SILENT), 0).unwrap();
    let immediate = processor.snapshot();
    assert_eq!(immediate.current_gains(), [0.0, 0.0]);
    assert!(!immediate.is_active());
    let mut frame = unit_frames(1);
    processor.process_in_place(&mut frame).unwrap();
    assert_eq!(frame, [0.0, 0.0]);
}

#[test]
fn ramp_progress_is_exact_per_frame_across_chunks_and_retargets_from_last_gain() {
    let mut whole = ramp_down();
    let mut samples = unit_frames(6);
    assert_eq!(whole.process_in_place(&mut samples), Ok(6));
    for (frame, gain) in RAMP_GAINS.iter().enumerate() {
        assert_eq!(samples[frame * 2..frame * 2 + 2], [*gain, *gain]);
    }
    assert_eq!(samples[8..], [0.0; 4]);
    let done = whole.snapshot();
    assert_eq!(
        done.completed_frames(),
        RAMP_FRAMES,
        "ramp frames stop at the duration"
    );
    assert!(!done.is_active());
    assert_eq!(done.current_gains(), [0.0, 0.0]);

    let mut chunked = ramp_down();
    let mut collected = Vec::new();
    for _ in 0..RAMP_FRAMES {
        let input = unit_frames(1);
        let mut output = [MARKER; 2];
        chunked.process_into(&input, &mut output).unwrap();
        collected.extend_from_slice(&output);
    }
    assert_eq!(collected, samples[..8].to_vec());

    let mut halfway = ramp_down();
    let mut two = unit_frames(2);
    halfway.process_in_place(&mut two).unwrap();
    assert_eq!(halfway.snapshot().current_gains(), [0.5, 0.5]);
    halfway.retarget(stereo_plan(Volume::FULL), 2).unwrap();
    assert_eq!(halfway.snapshot().start_gains(), [0.5, 0.5]);
    let mut rise = unit_frames(2);
    halfway.process_in_place(&mut rise).unwrap();
    assert_eq!(rise, [0.75, 0.75, 1.0, 1.0]);
}

#[test]
fn ramp_preflight_rejects_invalid_input_before_any_sample_or_progress_change() {
    let mut processor = ramp_down();
    let mut samples = unit_frames(3);
    samples[5] = f32::NAN;
    assert_eq!(
        processor.process_in_place(&mut samples),
        Err(PcmProcessingError::InvalidSample)
    );
    assert!(samples[..5].iter().all(|sample| *sample == 1.0));
    assert_eq!(processor.snapshot().completed_frames(), 0);
    let mut odd = [1.0; 3];
    assert_eq!(
        processor.process_in_place(&mut odd),
        Err(PcmProcessingError::InvalidFrameShape)
    );
    let mut output = [MARKER; 4];
    assert_eq!(
        processor.process_into(&unit_frames(1), &mut output),
        Err(PcmProcessingError::OutputLengthMismatch)
    );
    assert_eq!(output, [MARKER; 4]);
    assert_eq!(processor.snapshot().completed_frames(), 0);
    let mut good = unit_frames(1);
    processor.process_in_place(&mut good).unwrap();
    assert_eq!(good, [0.75, 0.75]);
}

#[test]
fn ramp_samples_keep_unity_bits_and_finish_muted_targets_at_positive_zero() {
    let mut processor = PcmRampProcessor::new(stereo_plan(Volume::FULL));
    let muted = PcmProcessingPlan::new(
        Volume::FULL,
        &[
            control(FrontLeft, Volume::FULL, true),
            control(FrontRight, Volume::FULL, false),
        ],
    )
    .unwrap();
    let mut unity = [-0.0, SUBNORMAL];
    processor.process_in_place(&mut unity).unwrap();
    assert_eq!(unity[0].to_bits(), (-0.0_f32).to_bits());
    assert_eq!(unity[1].to_bits(), SUBNORMAL.to_bits());

    processor.retarget(muted, 2).unwrap();
    let mut samples = [-1.0, -1.0, -1.0, -1.0, -1.0, -1.0];
    assert_eq!(processor.process_in_place(&mut samples), Ok(3));
    assert_eq!(samples[0], -0.5);
    assert_eq!(samples[1], -1.0);
    assert_eq!(
        samples[2].to_bits(),
        0,
        "the final ramp frame installs the exact muted target"
    );
    assert_eq!(samples[4].to_bits(), 0);
    assert_eq!(samples[5], -1.0);
    assert_eq!(processor.snapshot().current_gains(), [0.0, 1.0]);
}

#[test]
fn ramp_preview_renders_once_without_committing_and_blocks_other_work() {
    let mut processor = ramp_down();
    let input = unit_frames(4);
    let mut preview = [MARKER; 8];
    assert_eq!(processor.preview_into(&input, &mut preview), Ok(4));
    for (frame, gain) in RAMP_GAINS.iter().enumerate() {
        assert_eq!(preview[frame * 2..frame * 2 + 2], [*gain, *gain]);
    }
    assert!(processor.has_pending_preview());
    let committed = processor.snapshot();
    assert_eq!(committed.completed_frames(), 0);
    assert_eq!(committed.current_gains(), [1.0, 1.0]);

    let mut blocked = unit_frames(1);
    assert_eq!(
        processor.process_in_place(&mut blocked),
        Err(PcmProcessingError::RampTransactionPending)
    );
    assert_eq!(blocked, unit_frames(1));
    let mut output = [MARKER; 2];
    assert_eq!(
        processor.process_into(&unit_frames(1), &mut output),
        Err(PcmProcessingError::RampTransactionPending)
    );
    assert_eq!(
        processor.retarget(stereo_plan(Volume::FULL), 1),
        Err(PcmRampRetargetError::TransactionPending)
    );
    assert_eq!(
        processor.preview_into(&input, &mut preview),
        Err(PcmRampTransactionError::Busy)
    );
    assert_eq!(
        processor.snapshot().target_plan().master_volume(),
        Volume::SILENT
    );
}

#[test]
fn ramp_prefix_confirmation_reconstructs_exact_cumulative_gain_state() {
    let mut processor = ramp_down();
    let input = unit_frames(4);
    let mut preview = [MARKER; 8];
    processor.preview_into(&input, &mut preview).unwrap();
    assert_eq!(
        processor.confirm_prefix(0),
        Err(PcmRampTransactionError::AlreadyConfirmed)
    );
    processor.confirm_prefix(1).unwrap();
    assert_eq!(processor.snapshot().current_gains(), [0.75, 0.75]);
    processor.confirm_prefix(3).unwrap();

    let mut reference = ramp_down();
    let mut three = unit_frames(3);
    reference.process_in_place(&mut three).unwrap();
    let confirmed = processor.snapshot();
    assert_eq!(
        confirmed.current_gains(),
        reference.snapshot().current_gains()
    );
    assert_eq!(confirmed.completed_frames(), 3);

    assert_eq!(
        processor.confirm_prefix(3),
        Err(PcmRampTransactionError::AlreadyConfirmed)
    );
    assert_eq!(
        processor.confirm_prefix(2),
        Err(PcmRampTransactionError::OutOfOrderPrefix)
    );
    assert_eq!(
        processor.confirm_prefix(5),
        Err(PcmRampTransactionError::PrefixTooLong)
    );
    assert_eq!(
        processor.finish_preview(),
        Err(PcmRampTransactionError::IncompletePrefix)
    );
    assert_eq!(
        processor.snapshot().completed_frames(),
        3,
        "rejections change nothing"
    );
    processor.confirm_prefix(4).unwrap();
    processor.finish_preview().unwrap();
    assert!(!processor.has_pending_preview());
    assert_eq!(processor.snapshot().current_gains(), [0.0, 0.0]);
    assert_eq!(
        processor.finish_preview(),
        Err(PcmRampTransactionError::NoPreview)
    );
}

#[test]
fn ramp_preview_retirement_keeps_committed_progress_and_rejects_bad_previews() {
    let mut processor = ramp_down();
    assert_eq!(
        processor.confirm_prefix(1),
        Err(PcmRampTransactionError::NoPreview)
    );
    assert_eq!(
        processor.abort_preview(),
        Err(PcmRampTransactionError::NoPreview)
    );
    let mut output = [MARKER; 4];
    let mut bad = unit_frames(2);
    bad[1] = 2.0;
    assert_eq!(
        processor.preview_into(&bad, &mut output),
        Err(PcmRampTransactionError::Processing(
            PcmProcessingError::InvalidSample
        ))
    );
    let mut short = [MARKER; 2];
    assert_eq!(
        processor.preview_into(&unit_frames(2), &mut short),
        Err(PcmRampTransactionError::Processing(
            PcmProcessingError::OutputLengthMismatch
        ))
    );
    assert!(!processor.has_pending_preview());
    assert_eq!(output, [MARKER; 4]);

    processor
        .preview_into(&unit_frames(2), &mut output)
        .unwrap();
    processor.confirm_prefix(1).unwrap();
    assert_eq!(processor.abort_preview(), Ok(1));
    let state = processor.snapshot();
    assert_eq!(
        state.completed_frames(),
        1,
        "abort never rolls back confirmed frames"
    );
    assert_eq!(state.current_gains(), [0.75, 0.75]);

    let mut empty_out: [f32; 0] = [];
    assert_eq!(processor.preview_into(&[], &mut empty_out), Ok(0));
    assert_eq!(processor.finish_preview(), Ok(()));
    let mut next = unit_frames(1);
    processor.process_in_place(&mut next).unwrap();
    assert_eq!(next, [0.5, 0.5]);
}

#[test]
fn ramp_clone_forks_committed_state_without_the_outstanding_preview() {
    let mut original = ramp_down();
    let mut preview = [MARKER; 4];
    original
        .preview_into(&unit_frames(2), &mut preview)
        .unwrap();
    original.confirm_prefix(1).unwrap();
    let mut fork = original.clone();
    assert!(original.has_pending_preview());
    assert!(
        !fork.has_pending_preview(),
        "a fork cannot confirm the original's transaction"
    );
    assert_eq!(fork.snapshot().completed_frames(), 1);
    assert_eq!(
        fork.confirm_prefix(2),
        Err(PcmRampTransactionError::NoPreview)
    );
    let mut frame = unit_frames(1);
    fork.process_in_place(&mut frame).unwrap();
    assert_eq!(frame, [0.5, 0.5]);
    assert_eq!(original.snapshot().completed_frames(), 1);
    original.confirm_prefix(2).unwrap();
    original.finish_preview().unwrap();
    assert_eq!(original.snapshot().completed_frames(), 2);
}

#[test]
fn ramp_accounting_separates_processed_frames_from_ramp_advanced_frames() {
    let mut processor = PcmRampProcessor::new(stereo_plan(Volume::FULL));
    processor
        .retarget(stereo_plan(Volume::new(HALF).unwrap()), 2)
        .unwrap();
    let mut samples = unit_frames(5);
    assert_eq!(processor.process_in_place(&mut samples), Ok(5));
    let state = processor.snapshot();
    assert_eq!(state.completed_frames(), 2);
    assert_eq!(state.duration_frames(), 2);
    assert_eq!(
        samples,
        [0.75, 0.75, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5, 0.5]
    );
    let mut empty: [f32; 0] = [];
    assert_eq!(processor.process_in_place(&mut empty), Ok(0));
    assert_eq!(processor.snapshot().completed_frames(), 2);
}
