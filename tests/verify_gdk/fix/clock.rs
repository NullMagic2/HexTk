//! Module: hex_toolkit.tests.verify_gdk.fix.clock
//! Purpose: Prove the GDK X11 wiring of toplevel frame clocks: frozen until mapped and while
//! unmapped, timings predicted at before-paint and completed at after-paint, and flush-events
//! pausing the display's event delivery until resume-events.
//! Created: 2026-11-21
//! Architecture: Each test opens its own FakeX and FakeSession and drives window clocks at their
//! wakeups. GTK facts from V/probes/gdk-fix-rest/clock_map_probe.c, misc_a_probe.c (clock) and
//! unmap_probe.c against GTK 3.24.52.

use crate::fakes::{FakeSession, FakeX};
use crate::gdk_fix_support::drive_due;
use crate::gdk_g02_support::{pump_for, pump_until};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventType};
use hex_toolkit::gdk_window::{GdkNativeWindowType, GdkWindowAttr, GdkWindowError};
use hex_toolkit::{
    GdkFrameClock, GdkFrameClockError, GdkFramePhase, GdkFramePhases, GdkWindow, GdkWindowDisplay,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const SIZE: i32 = 40;
/// GDK's default refresh interval in microseconds.
const REFRESH_US: i64 = 16_667;
/// The prediction after a slept main loop adds half an interval.
const SLEPT_PREDICTION_US: i64 = REFRESH_US + REFRESH_US / 2;
const SETTLE: Duration = Duration::from_millis(150);

fn paint() -> GdkFramePhases {
    GdkFramePhases::phase(GdkFramePhase::Paint)
}

fn clock_of(session: &FakeSession, window: &GdkWindow) -> GdkFrameClock {
    session
        .run(window.get_frame_clock())
        .unwrap()
        .expect("a toplevel clock")
}

fn count_paints(clock: &GdkFrameClock) -> Rc<Cell<u32>> {
    let paints = Rc::new(Cell::new(0));
    let count = paints.clone();
    clock.connect_phase(GdkFramePhase::Paint, move |_| count.set(count.get() + 1));
    paints
}

/// Requests a paint and reports whether the clock runs it.
fn paints_now(clock: &GdkFrameClock, paints: &Cell<u32>) -> bool {
    let before = paints.get();
    clock.request_phase(paint()).unwrap();
    drive_due(clock);
    paints.get() > before
}

fn window_of_type(session: &FakeSession, kind: GdkNativeWindowType) -> GdkWindow {
    let windows = GdkWindowDisplay::from_native(&session.display).unwrap();
    let attributes = GdkWindowAttr {
        width: SIZE,
        height: SIZE,
        window_type: kind,
        ..GdkWindowAttr::default()
    };
    session
        .run(GdkWindow::new(&windows, None, &attributes))
        .unwrap()
}

#[test]
fn toplevel_clocks_run_only_while_the_window_is_mapped() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = session.toplevel(0, 0, SIZE, SIZE);
    let clock = clock_of(&session, &window);
    let paints = count_paints(&clock);
    // GTK: an unmapped toplevel's clock is frozen; requests wait without a wakeup.
    clock.request_phase(paint()).unwrap();
    assert_eq!(clock.next_wakeup_us(), None);
    assert!(!session.run(window.drive_frame_clock()).unwrap());
    assert_eq!((paints.get(), clock.get_frame_counter()), (0, -1));
    // A balanced user freeze and thaw leaves the unmapped clock frozen; a further thaw is not
    // the caller's to make.
    window.freeze_toplevel_updates_libgtk_only().unwrap();
    window.thaw_toplevel_updates_libgtk_only().unwrap();
    assert_eq!(clock.next_wakeup_us(), None);
    assert!(matches!(
        window.thaw_toplevel_updates_libgtk_only(),
        Err(GdkWindowError::FrameClock(
            GdkFrameClockError::FreezeUnderflow
        ))
    ));
    // Mapping thaws the clock and the waiting paint runs as frame 0.
    session.run(window.show()).unwrap();
    assert!(clock.next_wakeup_us().is_some());
    assert!(drive_due(&clock));
    assert_eq!((paints.get(), clock.get_frame_counter()), (1, 0));
    assert!(paints_now(&clock, &paints));
    // Hidden and withdrawn windows freeze again; showing thaws.
    session.run(window.hide()).unwrap();
    assert!(!paints_now(&clock, &paints));
    assert_eq!(clock.next_wakeup_us(), None);
    session.run(window.show()).unwrap();
    assert!(drive_due(&clock), "the request made while hidden runs");
    session.run(window.withdraw()).unwrap();
    assert!(!paints_now(&clock, &paints));
    session.run(window.show()).unwrap();
    assert!(drive_due(&clock));
    // A user freeze outlives hide and show and still holds frames until its thaw.
    window.freeze_toplevel_updates_libgtk_only().unwrap();
    session.run(window.hide()).unwrap();
    session.run(window.show()).unwrap();
    assert!(!paints_now(&clock, &paints));
    window.thaw_toplevel_updates_libgtk_only().unwrap();
    assert!(drive_due(&clock));
    // Children use the toplevel clock and so follow its map state.
    let child = crate::gdk_g06_support::child(&session, &window, (1, 1, 4, 4));
    assert!(clock_of(&session, &child).same_object(&clock));
    session.run(window.hide()).unwrap();
    session.run(child.show()).unwrap();
    assert!(!paints_now(&clock, &paints), "a mapped child does not thaw");
}

#[test]
fn temporary_windows_freeze_like_toplevels_and_destroyed_unmapped_clocks_stay_frozen() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let popup = window_of_type(&session, GdkNativeWindowType::Temporary);
    let clock = clock_of(&session, &popup);
    let paints = count_paints(&clock);
    assert!(!paints_now(&clock, &paints));
    session.run(popup.show()).unwrap();
    assert!(drive_due(&clock));
    assert_eq!(paints.get(), 1);
    // GTK: a never-mapped toplevel's referenced clock stays frozen after destroy, and so does
    // a hidden one; a mapped one's keeps running plain frames.
    let never = session.toplevel(0, 0, SIZE, SIZE);
    let never_clock = clock_of(&session, &never);
    let never_paints = count_paints(&never_clock);
    session.run(never.destroy()).unwrap();
    assert!(!paints_now(&never_clock, &never_paints));
    assert_eq!(never_clock.get_frame_counter(), -1);
    let hidden = session.toplevel(0, 0, SIZE, SIZE);
    let hidden_clock = clock_of(&session, &hidden);
    let hidden_paints = count_paints(&hidden_clock);
    session.run(hidden.show()).unwrap();
    session.run(hidden.hide()).unwrap();
    session.run(hidden.destroy()).unwrap();
    assert!(!paints_now(&hidden_clock, &hidden_paints));
    session.run(popup.destroy()).unwrap();
    assert!(
        paints_now(&clock, &paints),
        "the mapped popup's clock still runs"
    );
}

#[test]
fn unmaps_and_maps_by_other_clients_freeze_and_thaw_the_clock() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = crate::gdk_g02_support::shown_toplevel(&session, 0, 0, SIZE, SIZE);
    let clock = clock_of(&session, &window);
    let paints = count_paints(&clock);
    assert!(paints_now(&clock, &paints));
    let id = window.native_window().id().to_string();
    // GTK freezes on the UnmapNotify another client causes and thaws on the MapNotify.
    fake.tool_ok("xdotool", &["windowunmap", "--sync", &id]);
    assert!(pump_until(&session, || {
        clock.request_phase(paint()).unwrap();
        clock.next_wakeup_us().is_none()
    }));
    assert!(!paints_now(&clock, &paints));
    fake.tool_ok("xdotool", &["windowmap", "--sync", &id]);
    assert!(pump_until(&session, || clock.next_wakeup_us().is_some()));
    assert!(drive_due(&clock));
    pump_for(&session, SETTLE);
    assert!(
        paints_now(&clock, &paints),
        "the clock keeps running once mapped"
    );
}

#[derive(Debug, PartialEq)]
struct Observed {
    phase: &'static str,
    counter: i64,
    complete: bool,
    predicted_lead: i64,
}

fn observe(clock: &GdkFrameClock, log: &Rc<RefCell<Vec<Observed>>>) {
    for (phase, name) in [
        (GdkFramePhase::BeforePaint, "before-paint"),
        (GdkFramePhase::Paint, "paint"),
        (GdkFramePhase::AfterPaint, "after-paint"),
    ] {
        let log = log.clone();
        clock.connect_phase(phase, move |clock| {
            let timings = clock.get_current_timings().expect("frame timings");
            log.borrow_mut().push(Observed {
                phase: name,
                counter: clock.get_frame_counter(),
                complete: timings.get_complete(),
                predicted_lead: timings.get_predicted_presentation_time()
                    - timings.get_frame_time(),
            });
        });
    }
}

fn frame(counter: i64, lead: i64) -> Vec<Observed> {
    ["before-paint", "paint", "after-paint"]
        .into_iter()
        .map(|phase| Observed {
            phase,
            counter,
            complete: phase == "after-paint",
            predicted_lead: lead,
        })
        .collect()
}

#[test]
fn window_frames_predict_presentation_and_complete_at_after_paint() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = session.toplevel(0, 0, SIZE, SIZE);
    let clock = clock_of(&session, &window);
    let log = Rc::new(RefCell::new(Vec::new()));
    observe(&clock, &log);
    session.run(window.show()).unwrap();
    clock.request_phase(paint()).unwrap();
    assert!(drive_due(&clock));
    // GTK: the first frame after a map has not slept (frame time + one interval), later ones
    // add half an interval; timings complete at after-paint without presentation feedback.
    assert_eq!(*log.borrow(), frame(0, REFRESH_US));
    log.borrow_mut().clear();
    clock.request_phase(paint()).unwrap();
    assert!(drive_due(&clock));
    assert_eq!(*log.borrow(), frame(1, SLEPT_PREDICTION_US));
    let timings = clock.get_timings(1).unwrap();
    assert!(timings.get_complete());
    assert_eq!(
        (
            timings.get_presentation_time(),
            timings.get_refresh_interval()
        ),
        (0, 0)
    );
    assert_eq!(
        clock.observe_presentation(&timings, 1, REFRESH_US, true),
        Err(GdkFrameClockError::AlreadyComplete),
        "complete timings take no later feedback"
    );
    // A new map starts again without sleep.
    session.run(window.hide()).unwrap();
    session.run(window.show()).unwrap();
    log.borrow_mut().clear();
    clock.request_phase(paint()).unwrap();
    assert!(drive_due(&clock));
    assert_eq!(*log.borrow(), frame(2, REFRESH_US));
    // After destroy the referenced clock runs plain frames: no prediction, never complete.
    session.run(window.destroy()).unwrap();
    log.borrow_mut().clear();
    clock.request_phase(paint()).unwrap();
    assert!(drive_due(&clock));
    let plain = log.borrow();
    assert_eq!(plain.len(), 3);
    assert!(plain.iter().all(|observed| !observed.complete));
    let timings = clock.get_current_timings().unwrap();
    assert_eq!(timings.get_predicted_presentation_time(), 0);
    // A clock of its own (no window) keeps timings open for explicit feedback.
    let own = GdkFrameClock::new();
    own.request_phase(paint()).unwrap();
    assert!(drive_due(&own));
    assert!(!own.get_current_timings().unwrap().get_complete());
}

fn tag(kind: GdkEventType) -> GdkEvent {
    let mut event = GdkEvent::new(kind);
    event.set_send_event(true);
    event
}

#[test]
fn flush_events_pauses_the_display_queue_until_resume_events() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = crate::gdk_g02_support::shown_toplevel(&session, 0, 0, SIZE, SIZE);
    let clock = clock_of(&session, &window);
    let queues = session.manager.event_queues();
    let display = session.display.identity();
    pump_for(&session, SETTLE);
    while queues.pop_display_event(&display).is_some() {}
    let log = Rc::new(RefCell::new(Vec::new()));
    let put_in_paint = Rc::new(Cell::new(false));
    for (phase, name) in [
        (GdkFramePhase::FlushEvents, "flush-events"),
        (GdkFramePhase::Paint, "paint"),
        (GdkFramePhase::AfterPaint, "after-paint"),
        (GdkFramePhase::ResumeEvents, "resume-events"),
    ] {
        let (log, queues, display, put) = (
            log.clone(),
            queues.clone(),
            display.clone(),
            put_in_paint.clone(),
        );
        clock.connect_phase(phase, move |_| {
            if name == "paint" && put.get() {
                queues.put(&tag(GdkEventType::Destroy)).unwrap();
            }
            let front = queues.peek().map(|event| event.get_event_type());
            log.borrow_mut().push((name, front));
            if name == "paint" {
                let first = queues.pop_display_event(&display);
                log.borrow_mut()
                    .push(("pop", first.map(|event| event.get_event_type())));
            }
        });
    }
    // An event queued before the frame is flushed and still delivered while paused; one put
    // during the frame waits for resume-events (GTK: peek NULL in paint and after-paint).
    queues.put(&tag(GdkEventType::Delete)).unwrap();
    put_in_paint.set(true);
    let flush = GdkFramePhases::phase(GdkFramePhase::FlushEvents);
    clock.request_phase(flush.union(paint())).unwrap();
    assert!(drive_due(&clock));
    let delete = Some(GdkEventType::Delete);
    let destroy = Some(GdkEventType::Destroy);
    assert_eq!(
        *log.borrow(),
        [
            ("flush-events", delete),
            ("paint", delete),
            ("pop", delete),
            ("after-paint", None),
            ("resume-events", destroy),
        ]
    );
    assert_eq!(
        queues
            .pop_display_event(&display)
            .map(|event| event.get_event_type()),
        destroy
    );
    // flush-events alone still brings resume-events, and nothing stays paused.
    log.borrow_mut().clear();
    put_in_paint.set(false);
    clock.request_phase(flush).unwrap();
    assert!(drive_due(&clock));
    assert_eq!(
        *log.borrow(),
        [("flush-events", None), ("resume-events", None)]
    );
    // Without flush-events a paint-time event is visible at once.
    log.borrow_mut().clear();
    put_in_paint.set(true);
    clock.request_phase(paint()).unwrap();
    assert!(drive_due(&clock));
    assert_eq!(
        *log.borrow(),
        [("paint", destroy), ("pop", destroy), ("after-paint", None)]
    );
}
