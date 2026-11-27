//! Module: hex_toolkit.tests.frame_pacing
//! Purpose: Verify caller-clock pacing using independent anchored timestamp fixtures.
//! Created: 2026-10-05
//! Architecture: Independent caller timestamps check rational cadence, lifecycle and latency
//! policy without clocks, sleeping or GPU work.

use hex_toolkit::{FrameCadence, FrameFeedback, FramePacer, FramePacingConfig,
    FramePacingError, FramePacingMetrics, LatencySummary,
    NANOSECONDS_PER_SECOND, PacingDecision};

const INTERVAL_NS: u64 = 10;
const ANCHOR_NS: u64 = 100;
const LEAD_NS: u64 = 2;
const LATENCY_WINDOW: usize = 3;
const RATE_60_HZ: u32 = 60;
const FRACTIONAL_RATE_NUMERATOR: u32 = 60_000;
const FRACTIONAL_RATE_DENOMINATOR: u32 = 1_001;

fn config() -> FramePacingConfig {
    FramePacingConfig::new(FrameCadence::from_interval_ns(INTERVAL_NS).unwrap(), LEAD_NS, LATENCY_WINDOW).unwrap()
}

fn pacer() -> FramePacer { FramePacer::new(config(), ANCHOR_NS).unwrap() }

fn ready(pacer: &mut FramePacer, now_ns: u64) -> hex_toolkit::FrameOpportunity {
    match pacer.request(now_ns).unwrap() {
        PacingDecision::Ready(frame) => frame,
        other => panic!("expected one ready opportunity, got {other:?}"),
    }
}

#[test]
fn cadence_and_configuration_reject_zero_subnanosecond_and_unbounded_inputs() {
    assert_eq!(FrameCadence::from_interval_ns(0), Err(FramePacingError::ZeroCadence));
    assert_eq!(FrameCadence::from_refresh_rate(0, 1), Err(FramePacingError::ZeroCadence));
    assert_eq!(FrameCadence::from_refresh_rate(1, 0), Err(FramePacingError::ZeroCadence));
    assert_eq!(FrameCadence::from_refresh_rate(u32::MAX, 1), Err(FramePacingError::SubNanosecondCadence));
    let cadence = FrameCadence::from_interval_ns(INTERVAL_NS).unwrap();
    assert_eq!(FramePacingConfig::new(cadence, INTERVAL_NS, LATENCY_WINDOW), Err(FramePacingError::LeadTooLong));
    assert_eq!(FramePacingConfig::new(cadence, LEAD_NS, 0), Err(FramePacingError::InvalidLatencyWindow));
    let valid = config();
    assert_eq!(valid.cadence(), cadence);
    assert_eq!(valid.render_lead_ns(), LEAD_NS);
    assert_eq!(valid.latency_window(), LATENCY_WINDOW);
    assert!(FramePacingConfig::new(cadence, 0, LATENCY_WINDOW).is_ok());
}

#[test]
fn rational_60_hz_and_5994_hz_use_drift_free_anchored_deadlines() {
    let cadence = FrameCadence::from_interval_ns(INTERVAL_NS).unwrap();
    let expected = [100, 110, 120, 130, 140, 150];
    for (slot, deadline) in expected.into_iter().enumerate() {
        assert_eq!(cadence.deadline_ns(ANCHOR_NS, slot as u64), Ok(deadline));
    }
    assert_eq!(cadence.numerator_ns(), INTERVAL_NS);
    assert_eq!(cadence.denominator(), 1);
    assert_eq!(cadence.shortest_interval_ns(), INTERVAL_NS);

    let cadence = FrameCadence::from_refresh_rate(RATE_60_HZ, 1).unwrap();
    let fixtures = [(0, 0), (1, 16_666_667), (2, 33_333_334), (3, 50_000_000),
        (RATE_60_HZ as u64, NANOSECONDS_PER_SECOND), (60_000, 1_000_000_000_000)];
    for (slot, expected) in fixtures { assert_eq!(cadence.deadline_ns(0, slot), Ok(expected)); }
    assert_eq!(cadence.numerator_ns(), 50_000_000);
    assert_eq!(cadence.denominator(), 3);
    assert_eq!(cadence.shortest_interval_ns(), 16_666_666);
    let fractional = FrameCadence::from_refresh_rate(FRACTIONAL_RATE_NUMERATOR, FRACTIONAL_RATE_DENOMINATOR).unwrap();
    let fixtures = [(1, 16_683_334), (3, 50_050_000), (60, 1_001_000_000),
        (60_000, 1_001_000_000_000)];
    for (slot, expected) in fixtures { assert_eq!(fractional.deadline_ns(0, slot), Ok(expected)); }
}

#[test]
fn lead_time_issues_once_at_render_boundary_and_completion_releases_next_slot() {
    let mut pacer = pacer();
    assert_eq!(pacer.anchor_ns(), ANCHOR_NS);
    assert_eq!(pacer.config(), config());
    assert_eq!(pacer.request(107), Ok(PacingDecision::Wait { render_at_ns: 108, deadline_ns: 110 }));
    assert_eq!(pacer.metrics(), FramePacingMetrics::default());
    let first = ready(&mut pacer, 108);
    assert_eq!(first.slot, 1);
    assert_eq!(first.deadline_ns, 110);
    assert_eq!(first.render_at_ns, 108);
    assert_eq!(first.issued_ns, 108);
    assert_eq!(first.skipped_intervals, 0);
    assert_eq!(pacer.request(109), Ok(PacingDecision::Outstanding(first)));
    assert_eq!(pacer.outstanding(), Some(first));
    assert_eq!(pacer.metrics().issued_frames, 1);
    let completion = pacer.complete(first.id, 110, FrameFeedback::Presented).unwrap();
    assert_eq!(completion.opportunity, first);
    assert_eq!(completion.latency_ns, 2);
    assert_eq!(completion.lateness_ns, 0);
    assert_eq!(pacer.outstanding(), None);
    assert_eq!(pacer.next_deadline_ns(), Ok(120));
    assert_eq!(pacer.request(110), Ok(PacingDecision::Wait { render_at_ns: 118, deadline_ns: 120 }));
    assert_eq!(ready(&mut pacer, 118).slot, 2);
}

#[test]
fn late_poll_skips_intermediate_slots_and_same_timestamp_never_bursts() {
    let mut pacer = pacer();
    let frame = ready(&mut pacer, 137);
    assert_eq!(frame.slot, 3);
    assert_eq!(frame.deadline_ns, 130);
    assert_eq!(frame.render_at_ns, 128);
    assert_eq!(frame.skipped_intervals, 2);
    let completion = pacer.complete(frame.id, 137, FrameFeedback::Presented).unwrap();
    assert_eq!(completion.latency_ns, 0);
    assert_eq!(completion.lateness_ns, 7);
    assert_eq!(pacer.request(137), Ok(PacingDecision::Wait { render_at_ns: 138, deadline_ns: 140 }));
    let next = ready(&mut pacer, 138);
    pacer.complete(next.id, 139, FrameFeedback::Dropped).unwrap();
    let metrics = pacer.metrics();
    assert_eq!(metrics.issued_frames, 2);
    assert_eq!(metrics.completed_frames, 2);
    assert_eq!(metrics.presented_frames, 1);
    assert_eq!(metrics.dropped_frames, 1);
    assert_eq!(metrics.missed_intervals, 2);
    assert_eq!(metrics.late_completions, 1);
    assert_eq!(metrics.last_completion_ns, Some(139));
    assert_eq!(metrics.issued_frames + metrics.missed_intervals, next.slot);
}

#[test]
fn one_outstanding_opportunity_blocks_new_work_and_later_skips_are_conserved() {
    let mut pacer = pacer();
    let first = ready(&mut pacer, 108);
    assert_eq!(pacer.request(150), Ok(PacingDecision::Outstanding(first)));
    assert_eq!(pacer.metrics().issued_frames, 1);
    assert_eq!(pacer.metrics().missed_intervals, 0);
    let completed = pacer.complete(first.id, 150, FrameFeedback::Presented).unwrap();
    assert_eq!(completed.latency_ns, 42);
    assert_eq!(completed.lateness_ns, 40);
    let next = ready(&mut pacer, 150);
    assert_eq!(next.slot, 5);
    assert_eq!(next.skipped_intervals, 3);
    assert_eq!(pacer.metrics().issued_frames + pacer.metrics().missed_intervals, 5);
    pacer.complete(next.id, 150, FrameFeedback::Dropped).unwrap();
    assert_eq!(pacer.request(150), Ok(PacingDecision::Wait { render_at_ns: 158, deadline_ns: 160 }));
}

#[test]
fn backward_request_and_completion_errors_preserve_clock_outstanding_and_metrics() {
    let mut pacer = pacer();
    let frame = ready(&mut pacer, 108);
    pacer.request(109).unwrap();
    let saved = pacer.metrics();
    assert_eq!(pacer.request(108), Err(FramePacingError::TimeWentBackwards));
    assert_eq!(pacer.complete(frame.id, 108, FrameFeedback::Dropped), Err(FramePacingError::TimeWentBackwards));
    assert_eq!(pacer.last_observed_ns(), 109);
    assert_eq!(pacer.outstanding(), Some(frame));
    assert_eq!(pacer.metrics(), saved);
    pacer.complete(frame.id, 109, FrameFeedback::Presented).unwrap();
}

#[test]
fn foreign_and_repeated_completion_ids_are_rejected_without_changing_active_state() {
    let mut first = pacer();
    let mut other = pacer();
    let frame = ready(&mut first, 108);
    let foreign = ready(&mut other, 108);
    assert_ne!(frame.id, foreign.id);
    assert_eq!(first.complete(foreign.id, 110, FrameFeedback::Dropped), Err(FramePacingError::UnknownOpportunity));
    assert_eq!(first.outstanding(), Some(frame));
    assert_eq!(first.last_observed_ns(), 108);
    first.complete(frame.id, 110, FrameFeedback::Presented).unwrap();
    let saved = first.metrics();
    assert_eq!(first.complete(frame.id, 111, FrameFeedback::Dropped), Err(FramePacingError::UnknownOpportunity));
    assert_eq!(first.metrics(), saved);
    assert_eq!(first.last_observed_ns(), 110);
}

#[test]
fn rolling_latency_evicts_oldest_sample_and_mean_uses_only_bounded_recent_window() {
    let cadence = FrameCadence::from_interval_ns(INTERVAL_NS).unwrap();
    let config = FramePacingConfig::new(cadence, 0, LATENCY_WINDOW).unwrap();
    let mut pacer = FramePacer::new(config, 0).unwrap();
    let fixtures = [(10, 14, FrameFeedback::Presented), (20, 27, FrameFeedback::Dropped),
        (30, 35, FrameFeedback::Presented), (40, 41, FrameFeedback::Presented)];
    for (issued, completed, feedback) in fixtures {
        let frame = ready(&mut pacer, issued);
        pacer.complete(frame.id, completed, feedback).unwrap();
    }
    let metrics = pacer.metrics();
    assert_eq!(metrics.recent_latency, Some(LatencySummary { samples: LATENCY_WINDOW,
        minimum_ns: 1, maximum_ns: 7, mean_ns: 4 }));
    assert_eq!(metrics.issued_frames, 4);
    assert_eq!(metrics.completed_frames, 4);
    assert_eq!(metrics.presented_frames, 3);
    assert_eq!(metrics.dropped_frames, 1);
    assert_eq!(metrics.late_completions, 4);
    assert_eq!(metrics.last_completion_ns, Some(41));

    const SHORT_INTERVAL: u64 = 3;
    const EXTRA_COMPLETIONS: usize = 5;
    const WIDE_WINDOW: usize = 8;
    let config = FramePacingConfig::new(FrameCadence::from_interval_ns(SHORT_INTERVAL).unwrap(), 1,
        WIDE_WINDOW).unwrap();
    let mut pacer = FramePacer::new(config, 0).unwrap();
    for slot in 1..=(WIDE_WINDOW + EXTRA_COMPLETIONS) {
        let deadline = slot as u64 * SHORT_INTERVAL;
        let frame = ready(&mut pacer, deadline - 1);
        pacer.complete(frame.id, deadline, FrameFeedback::Presented).unwrap();
    }
    let metrics = pacer.metrics();
    assert_eq!(metrics.recent_latency, Some(LatencySummary { samples: WIDE_WINDOW,
        minimum_ns: 1, maximum_ns: 1, mean_ns: 1 }));
    assert_eq!(metrics.completed_frames, (WIDE_WINDOW + EXTRA_COMPLETIONS) as u64);
    assert_eq!(metrics.missed_intervals, 0);
    assert_eq!(metrics.late_completions, 0);
}

#[test]
fn reset_returns_abandoned_work_clears_metrics_and_never_reuses_opportunity_identity() {
    let mut pacer = pacer();
    let old = ready(&mut pacer, 108);
    assert_eq!(pacer.reset(0), Ok(Some(old)));
    assert_eq!(pacer.metrics(), FramePacingMetrics::default());
    assert_eq!(pacer.outstanding(), None);
    assert_eq!(pacer.anchor_ns(), 0);
    assert_eq!(pacer.last_observed_ns(), 0);
    let new = ready(&mut pacer, 8);
    assert_eq!(new.slot, 1);
    assert_ne!(new.id, old.id);
    assert_eq!(pacer.complete(old.id, 999, FrameFeedback::Dropped), Err(FramePacingError::UnknownOpportunity));
    assert_eq!(pacer.outstanding(), Some(new));
    assert_eq!(pacer.last_observed_ns(), 8);
    pacer.complete(new.id, 10, FrameFeedback::Presented).unwrap();
    assert_eq!(pacer.reset(0), Ok(None));
    assert_eq!(pacer.metrics().recent_latency, None);
}

#[test]
fn deadline_and_index_overflow_are_explicit_and_failed_reset_is_atomic() {
    let cadence = FrameCadence::from_interval_ns(INTERVAL_NS).unwrap();
    assert_eq!(cadence.deadline_ns(u64::MAX, 1), Err(FramePacingError::TimeOverflow));
    assert_eq!(cadence.deadline_ns(0, u64::MAX), Err(FramePacingError::TimeOverflow));
    assert!(matches!(FramePacer::new(config(), u64::MAX), Err(FramePacingError::TimeOverflow)));
    let mut pacer = pacer();
    let outstanding = ready(&mut pacer, 108);
    let saved = pacer.metrics();
    assert_eq!(pacer.reset(u64::MAX), Err(FramePacingError::TimeOverflow));
    assert_eq!(pacer.metrics(), saved);
    assert_eq!(pacer.outstanding(), Some(outstanding));
    assert_eq!(pacer.anchor_ns(), ANCHOR_NS);
    assert_eq!(pacer.last_observed_ns(), 108);
    let one_ns = FramePacingConfig::new(FrameCadence::from_interval_ns(1).unwrap(), 0, LATENCY_WINDOW).unwrap();
    let mut tiny = FramePacer::new(one_ns, 0).unwrap();
    assert_eq!(tiny.request(u64::MAX), Err(FramePacingError::TimeOverflow));
    assert_eq!(tiny.last_observed_ns(), 0);
    assert_eq!(tiny.metrics(), FramePacingMetrics::default());
}

#[test]
fn last_representable_deadline_completes_but_future_deadline_overflow_remains_explicit() {
    let mut pacer = FramePacer::new(config(), u64::MAX - INTERVAL_NS).unwrap();
    let frame = ready(&mut pacer, u64::MAX - LEAD_NS);
    assert_eq!(frame.deadline_ns, u64::MAX);
    let completed = pacer.complete(frame.id, u64::MAX, FrameFeedback::Presented).unwrap();
    assert_eq!(completed.latency_ns, LEAD_NS);
    let saved = pacer.metrics();
    assert_eq!(pacer.request(u64::MAX), Err(FramePacingError::TimeOverflow));
    assert_eq!(pacer.metrics(), saved);
    assert_eq!(pacer.next_deadline_ns(), Err(FramePacingError::TimeOverflow));
}

#[test]
fn rational_latest_due_slots_conserve_skips_and_follow_independent_dither_fixture() {
    // 300 MHz means 10/3 ns: deadline increments repeat 4, 3, 3.
    const SYNTHETIC_RATE_HZ: u32 = 300_000_000;
    const CLOCK_FIXTURE: [u64; 11] = [0, 1, 3, 4, 5, 17, 50, 51, 90, 150, 200];
    let cadence = FrameCadence::from_refresh_rate(SYNTHETIC_RATE_HZ, 1).unwrap();
    for lead in 0..cadence.shortest_interval_ns() {
        let config = FramePacingConfig::new(cadence, lead, LATENCY_WINDOW).unwrap();
        let mut pacer = FramePacer::new(config, 0).unwrap();
        let mut issued = 0;
        for now in CLOCK_FIXTURE {
            match pacer.request(now).unwrap() {
                PacingDecision::Ready(frame) => {
                    issued += 1;
                    let remainder = match frame.slot % 3 { 0 => 0, 1 => 4, _ => 7 };
                    let expected = (frame.slot / 3) * 10 + remainder;
                    assert_eq!(frame.deadline_ns, expected);
                    assert!(frame.deadline_ns <= now + lead);
                    assert!(cadence.deadline_ns(0, frame.slot + 1).unwrap() > now + lead);
                    let metrics = pacer.metrics();
                    assert_eq!(metrics.issued_frames, issued);
                    assert_eq!(metrics.issued_frames + metrics.missed_intervals, frame.slot);
                    pacer.complete(frame.id, now, FrameFeedback::Presented).unwrap();
                    assert!(matches!(pacer.request(now).unwrap(), PacingDecision::Wait { .. }));
                }
                PacingDecision::Wait { render_at_ns, .. } => assert!(render_at_ns > now),
                PacingDecision::Outstanding(_) => panic!("fixture always completes each opportunity"),
            }
        }
        assert_eq!(pacer.metrics().completed_frames, issued);
        assert_eq!(pacer.metrics().recent_latency.unwrap().mean_ns, 0);
    }
}
