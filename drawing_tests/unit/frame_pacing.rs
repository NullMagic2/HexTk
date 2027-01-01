use super::*;
use std::cell::Cell;
use std::rc::Rc;

const RATE_120_HZ: i32 = 120_000;
const INTERVAL_120_HZ: i64 = 8_333;

#[test]
fn burst_uses_one_wakeup_and_one_paint_per_refresh() {
    let clock = GdkFrameClock::with_source(|| 0);
    clock.set_output_refresh_millihz(RATE_120_HZ).unwrap();
    let paints = Rc::new(Cell::new(0));
    let calls = paints.clone();
    clock.connect_phase(GdkFramePhase::Paint, move |_| calls.set(calls.get() + 1));
    let wakes = Rc::new(Cell::new(0));
    let calls = wakes.clone();
    clock.connect_schedule(move |deadline| {
        if deadline.is_some() {
            calls.set(calls.get() + 1)
        }
    });
    let paint = GdkFramePhases::phase(GdkFramePhase::Paint);
    clock.request_phase(paint).unwrap();
    assert!(clock.drive_at(0).unwrap());
    for _ in 0..100 {
        clock
            .request_phase(GdkFramePhases::phase(GdkFramePhase::Layout))
            .unwrap();
        clock.request_phase(paint).unwrap();
    }
    assert_eq!(wakes.get(), 2);
    assert_eq!(clock.next_wakeup_us(), Some(INTERVAL_120_HZ));
    assert!(!clock.drive_at(INTERVAL_120_HZ - 1).unwrap());
    assert!(clock.drive_at(INTERVAL_120_HZ).unwrap());
    assert_eq!(paints.get(), 2);
    assert_eq!(clock.next_wakeup_us(), None);
    clock.set_output_refresh_millihz(0).unwrap();
    assert_eq!(
        clock.get_refresh_info(INTERVAL_120_HZ).refresh_interval_us,
        GDK_DEFAULT_REFRESH_INTERVAL_US
    );
}

#[test]
fn switching_to_a_faster_display_advances_pending_paint() {
    let clock = GdkFrameClock::with_source(|| 0);
    let paint = GdkFramePhases::phase(GdkFramePhase::Paint);
    clock.request_phase(paint).unwrap();
    clock.drive_at(0).unwrap();
    clock.request_phase(paint).unwrap();
    clock.set_output_refresh_millihz(RATE_120_HZ).unwrap();
    assert_eq!(clock.next_wakeup_us(), Some(INTERVAL_120_HZ));
}

#[test]
fn input_advances_one_pending_frame_without_spinning_or_accelerating_ticks() {
    let clock = GdkFrameClock::with_source(|| 0);
    let paint = GdkFramePhases::phase(GdkFramePhase::Paint);
    clock.flush_input_frame().unwrap();
    assert_eq!(clock.next_wakeup_us(), None);
    clock.request_phase(paint).unwrap();
    clock.drive_at(0).unwrap();
    clock.request_phase(paint).unwrap();
    assert!(clock.next_wakeup_us().unwrap() > 0);
    clock.flush_input_frame().unwrap();
    clock.flush_input_frame().unwrap();
    assert!(clock.drive_at(0).unwrap());
    assert!(!clock.drive_at(0).unwrap());
    clock.begin_updating().unwrap();
    let next = clock.next_wakeup_us().unwrap();
    clock.flush_input_frame().unwrap();
    assert!(next > 0);
    assert_eq!(clock.next_wakeup_us(), Some(next));
    clock.end_updating().unwrap();
}
