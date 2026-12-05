//! Module: hex_toolkit.tests.verify_hex.ab.ramp_identity
//! Purpose: Prove PcmRampProcessor preview tickets: foreign (including clone and original) and
//! stale tickets are refused without changing committed progress.
//! Created: 2026-12-04
//! Architecture: Pure processing on a stereo plan; no device, worker or native call.

use hex_toolkit::ChannelPosition::{FrontLeft, FrontRight};
use hex_toolkit::{
    ChannelControl, PcmProcessingPlan, PcmRampProcessor, PcmRampTransactionError, Volume,
};

const FRAMES: usize = 4;
const RAMP_FRAMES: u64 = 8;
const HALF: f32 = 0.5;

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

#[test]
fn ramp_tickets_refuse_foreign_and_stale_transactions_without_touching_progress() {
    let mut processor = PcmRampProcessor::new(plan(1.0));
    processor.retarget(plan(HALF), RAMP_FRAMES).unwrap();
    let input = [HALF; FRAMES * 2];
    let mut output = [0.0; FRAMES * 2];
    let (first, frames) = processor.preview_ticketed(&input, &mut output).unwrap();
    assert_eq!(frames, FRAMES);
    let mut fork = processor.clone();
    let mut fork_output = [0.0; FRAMES * 2];
    let (forked, _) = fork.preview_ticketed(&input, &mut fork_output).unwrap();
    assert_ne!(forked, first, "a clone takes a fresh identity");
    assert_eq!(
        processor.confirm_prefix_for(forked, 1),
        Err(PcmRampTransactionError::ForeignTransaction)
    );
    assert_eq!(
        fork.confirm_prefix_for(first, 1),
        Err(PcmRampTransactionError::ForeignTransaction)
    );
    let committed = processor.snapshot().current_gains().to_vec();
    processor.confirm_prefix_for(first, 2).unwrap();
    assert_eq!(processor.abort_preview_for(first), Ok(2));
    let (second, _) = processor.preview_ticketed(&input, &mut output).unwrap();
    assert_ne!(second, first);
    let before = processor.snapshot().current_gains().to_vec();
    for refused in [
        processor.confirm_prefix_for(first, FRAMES),
        processor.finish_preview_for(first),
        processor.abort_preview_for(first).map(drop),
    ] {
        assert_eq!(refused, Err(PcmRampTransactionError::StaleTransaction));
    }
    assert_eq!(
        processor.snapshot().current_gains(),
        before.as_slice(),
        "stale confirmations change nothing"
    );
    assert_ne!(
        before, committed,
        "the earlier confirmed prefix stayed committed"
    );
    assert!(processor.has_pending_preview());
    processor.confirm_prefix_for(second, FRAMES).unwrap();
    processor.finish_preview_for(second).unwrap();
    assert_eq!(
        processor.finish_preview_for(second),
        Err(PcmRampTransactionError::StaleTransaction),
        "a retired ticket cannot replay"
    );
    processor.preview_into(&input, &mut output).unwrap();
    assert_eq!(
        processor.abort_preview_for(second),
        Err(PcmRampTransactionError::StaleTransaction),
        "untracked previews still take a new sequence"
    );
    processor.abort_preview().unwrap();
}
