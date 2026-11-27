//! Module: hex_toolkit.tests.verify_gdk.g04.windows
//! Purpose: Prove the window-bound GDK utilities on fake servers: the toplevel frame clock and its
//! lifetime, gdk_synthesize_window_state, gdk_test_simulate_button and the X11 STRING target
//! conversion.
//! Created: 2026-11-21
//! Architecture: Each test opens its own FakeX and FakeSession. GTK facts from
//! V/probes/g04/clock_probe.c and misc_probe.c (GTK 3.24.52): children share the toplevel clock,
//! destroyed windows have none, synthetic state events only for toplevels, simulated buttons are
//! core SendEvents with the given state that warp the pointer and centre on (-1, -1).

use crate::fakes::{FakeSession, FakeX};
use crate::gdk_g02_support::{PUMP_WAIT, pump_for};
use crate::gdk_g03_support::{drain_events, input_window, next_event};
use hex_toolkit::accelerator::ACCEL_SHIFT;
use hex_toolkit::gdk_event::{
    GDK_BUTTON3_MASK, GdkEvent, GdkEventMask, GdkEventPayload, GdkEventPoint, GdkEventType,
};
use hex_toolkit::gdk_window::{
    GDK_WINDOW_STATE_ABOVE, GDK_WINDOW_STATE_FULLSCREEN, GDK_WINDOW_STATE_MAXIMIZED,
    GDK_WINDOW_STATE_STICKY, GDK_WINDOW_STATE_WITHDRAWN, GdkNativeWindowType, GdkWindowAttr,
    GdkWindowError, GdkWindowParent,
};
use hex_toolkit::selection_data::utf8_to_string_target;
use hex_toolkit::{GdkFramePhase, GdkFramePhases, GdkWindow, GdkWindowDisplay};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const SETTLE: Duration = Duration::from_millis(150);
const WIDTH: i32 = 50;
const HEIGHT: i32 = 40;

fn child_of(session: &FakeSession, parent: &GdkWindow) -> GdkWindow {
    let windows = GdkWindowDisplay::from_native(&session.display).unwrap();
    let attributes = GdkWindowAttr {
        x: Some(2),
        y: Some(2),
        width: 10,
        height: 10,
        window_type: GdkNativeWindowType::Child,
        ..GdkWindowAttr::default()
    };
    session
        .run(GdkWindow::new(
            &windows,
            Some(&GdkWindowParent::Window(parent.clone())),
            &attributes,
        ))
        .unwrap()
}

fn state_events(session: &FakeSession) -> Vec<(u32, u32)> {
    drain_events(session, SETTLE)
        .into_iter()
        .filter_map(|event| match event.payload() {
            GdkEventPayload::WindowState {
                changed_mask,
                new_window_state,
            } => Some((*new_window_state, *changed_mask)),
            _ => None,
        })
        .collect()
}

fn paint_phase() -> GdkFramePhases {
    GdkFramePhases::phase(GdkFramePhase::Paint)
}

#[test]
fn toplevel_frame_clocks_are_shared_by_children_and_retired_with_the_window() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let toplevel = session.toplevel(0, 0, WIDTH, HEIGHT);
    let child = child_of(&session, &toplevel);
    let clock = session.run(toplevel.get_frame_clock()).unwrap().unwrap();
    let shared = session.run(child.get_frame_clock()).unwrap().unwrap();
    assert!(
        clock.same_object(&shared),
        "children use the toplevel clock"
    );
    let other = session.toplevel(0, 0, WIDTH, HEIGHT);
    let separate = session.run(other.get_frame_clock()).unwrap().unwrap();
    assert!(!clock.same_object(&separate), "one clock per toplevel");
    let paints = Rc::new(Cell::new(0));
    let count = paints.clone();
    clock.connect_phase(GdkFramePhase::Paint, move |clock| {
        assert!(clock.get_current_timings().is_some());
        count.set(count.get() + 1);
    });
    assert!(
        !session.run(toplevel.drive_frame_clock()).unwrap(),
        "nothing due"
    );
    // GTK freezes the clock until the toplevel maps (clock_map_probe.c), so it is shown first.
    session.run(toplevel.show()).unwrap();
    clock.request_phase(paint_phase()).unwrap();
    assert!(session.run(child.drive_frame_clock()).unwrap());
    assert_eq!(paints.get(), 1);
    assert_eq!(clock.get_frame_counter(), 0);
    // Frozen toplevel updates hold frames back until the matching thaw.
    toplevel.freeze_toplevel_updates_libgtk_only().unwrap();
    clock.request_phase(paint_phase()).unwrap();
    assert_eq!(
        clock.next_wakeup_us(),
        None,
        "frozen clocks schedule nothing"
    );
    assert!(!session.run(toplevel.drive_frame_clock()).unwrap());
    toplevel.thaw_toplevel_updates_libgtk_only().unwrap();
    let due = clock
        .next_wakeup_us()
        .expect("thawing reschedules the paint");
    assert!(
        clock
            .drive_at(due.max(clock.get_frame_time().unwrap()))
            .unwrap()
    );
    assert_eq!(paints.get(), 2);
    assert!(matches!(
        child.freeze_toplevel_updates_libgtk_only(),
        Err(GdkWindowError::WrongWindowType)
    ));
    // Destroying the toplevel drops pending work and the window no longer has a clock.
    clock.request_phase(paint_phase()).unwrap();
    clock.begin_updating().unwrap();
    session.run(toplevel.destroy()).unwrap();
    assert_eq!(clock.next_wakeup_us(), None);
    assert!(session.run(toplevel.get_frame_clock()).unwrap().is_none());
    assert!(
        session
            .run(child.get_frame_clock())
            .unwrap_or(None)
            .is_none()
    );
    assert!(!session.run(toplevel.drive_frame_clock()).unwrap_or(false));
    // The clock object itself stays usable by whoever holds it, as GTK's referenced clock.
    clock.request_phase(paint_phase()).unwrap();
    let due = clock.next_wakeup_us().expect("a plain clock again");
    assert!(
        clock
            .drive_at(due.max(clock.get_frame_time().unwrap()))
            .unwrap()
    );
    assert_eq!(paints.get(), 3);
    assert_eq!(
        clock.end_updating(),
        Err(hex_toolkit::GdkFrameClockError::UpdateUnderflow)
    );
    assert!(session.run(other.get_frame_clock()).unwrap().is_some());
}

#[test]
fn synthesized_window_states_queue_events_for_toplevels_only() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let queues = session.manager.event_queues();
    let window = session.toplevel(0, 0, WIDTH, HEIGHT);
    let child = child_of(&session, &window);
    pump_for(&session, SETTLE);
    let start = window.get_cached_state_flags();
    assert_eq!(start, GDK_WINDOW_STATE_WITHDRAWN, "a new hidden toplevel");
    window
        .synthesize_window_state(&queues, 0, GDK_WINDOW_STATE_MAXIMIZED)
        .unwrap();
    let maximized = start | GDK_WINDOW_STATE_MAXIMIZED;
    assert_eq!(
        window.get_cached_state_flags(),
        maximized,
        "updated at once"
    );
    assert_eq!(
        state_events(&session),
        [(maximized, GDK_WINDOW_STATE_MAXIMIZED)]
    );
    // No change, no event: the same flag again, and unset winning over set.
    window
        .synthesize_window_state(&queues, 0, GDK_WINDOW_STATE_MAXIMIZED)
        .unwrap();
    window
        .synthesize_window_state(&queues, GDK_WINDOW_STATE_ABOVE, GDK_WINDOW_STATE_ABOVE)
        .unwrap();
    assert!(state_events(&session).is_empty());
    assert_eq!(window.get_cached_state_flags(), maximized);
    // Swapping flags reports both in the changed mask (GTK: new 0x88 changed 0xc).
    window
        .synthesize_window_state(&queues, GDK_WINDOW_STATE_MAXIMIZED, GDK_WINDOW_STATE_STICKY)
        .unwrap();
    let sticky = start | GDK_WINDOW_STATE_STICKY;
    assert_eq!(
        state_events(&session),
        [(sticky, GDK_WINDOW_STATE_MAXIMIZED | GDK_WINDOW_STATE_STICKY)]
    );
    // A handler-free reentrant use: synthesizing while the previous event is still queued.
    window
        .synthesize_window_state(&queues, 0, GDK_WINDOW_STATE_ABOVE)
        .unwrap();
    window
        .synthesize_window_state(&queues, GDK_WINDOW_STATE_ABOVE, 0)
        .unwrap();
    assert_eq!(window.get_cached_state_flags(), sticky);
    let events = state_events(&session);
    assert!(events.len() <= 1, "pending state events are replaced");
    assert!(events.iter().all(|(state, _)| *state == sticky));
    // Children change their state without any event.
    let before = child.get_cached_state_flags();
    child
        .synthesize_window_state(&queues, 0, GDK_WINDOW_STATE_FULLSCREEN)
        .unwrap();
    assert_eq!(
        child.get_cached_state_flags(),
        before | GDK_WINDOW_STATE_FULLSCREEN
    );
    assert!(state_events(&session).is_empty());
    // Destroyed windows refuse.
    session.run(window.destroy()).unwrap();
    assert!(
        window
            .synthesize_window_state(&queues, 0, GDK_WINDOW_STATE_MAXIMIZED)
            .is_err()
    );
}

fn button_event(session: &FakeSession, kind: GdkEventType) -> Option<GdkEvent> {
    next_event(session, |event| event.get_event_type() == kind)
}

fn pointer_position(fake: &FakeX) -> String {
    let location = fake.tool_ok("xdotool", &["getmouselocation"]);
    location
        .split_whitespace()
        .take(2)
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn simulated_buttons_are_core_send_events_that_warp_the_pointer() {
    let fake = FakeX::plain();
    let session = FakeSession::open_core(&fake);
    let mask = GdkEventMask::BUTTON_PRESS.union(GdkEventMask::BUTTON_RELEASE);
    let window = input_window(&session, WIDTH, mask);
    pump_for(&session, SETTLE);
    session
        .run(window.simulate_button(10, 12, 1, ACCEL_SHIFT, GdkEventType::ButtonPress))
        .unwrap();
    let press = button_event(&session, GdkEventType::ButtonPress).expect("the press arrives");
    assert!(press.send_event());
    assert_eq!(press.get_button(), Some(1));
    assert_eq!(press.get_state(), Some(ACCEL_SHIFT), "the given modifiers");
    assert_eq!(press.get_coords(), Some(GdkEventPoint { x: 10.0, y: 12.0 }));
    assert_eq!(
        press.get_root_coords(),
        Some(GdkEventPoint { x: 10.0, y: 12.0 })
    );
    assert_eq!(
        pointer_position(&fake),
        "x:10 y:12",
        "the pointer was warped"
    );
    // Both coordinates negative: the window centre.
    session
        .run(window.simulate_button(-1, -1, 3, GDK_BUTTON3_MASK, GdkEventType::ButtonRelease))
        .unwrap();
    let release = button_event(&session, GdkEventType::ButtonRelease).expect("the release arrives");
    assert_eq!(release.get_button(), Some(3));
    assert_eq!(release.get_state(), Some(GDK_BUTTON3_MASK));
    // The input window is WIDTH square.
    let centre = GdkEventPoint {
        x: f64::from(WIDTH / 2),
        y: f64::from(WIDTH / 2),
    };
    assert_eq!(release.get_coords(), Some(centre));
    assert_eq!(pointer_position(&fake), "x:25 y:25");
    // Only press and release are button simulations.
    for kind in [
        GdkEventType::KeyPress,
        GdkEventType::MotionNotify,
        GdkEventType::DoubleButtonPress,
    ] {
        assert!(matches!(
            session.run(window.simulate_button(1, 1, 1, 0, kind)),
            Err(GdkWindowError::InvalidEvent)
        ));
    }
    let late = drain_events(&session, SETTLE);
    assert!(
        late.iter()
            .all(|event| event.get_event_type() != GdkEventType::ButtonPress),
        "refused simulations send nothing"
    );
    session.run(window.destroy()).unwrap();
    assert!(
        session
            .run(window.simulate_button(1, 1, 1, 0, GdkEventType::ButtonPress))
            .is_err()
    );
    let survivor = input_window(&session, WIDTH, mask);
    session.display.close();
    assert!(
        session
            .run(survivor.simulate_button(1, 1, 1, 0, GdkEventType::ButtonPress))
            .is_err()
    );
}

#[test]
fn simulated_buttons_still_warp_under_xi2_where_no_core_event_arrives() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let mask = GdkEventMask::BUTTON_PRESS.union(GdkEventMask::BUTTON_RELEASE);
    let window = input_window(&session, WIDTH, mask);
    pump_for(&session, SETTLE);
    session
        .run(window.simulate_button(30, 5, 1, 0, GdkEventType::ButtonPress))
        .unwrap();
    assert_eq!(pointer_position(&fake), "x:30 y:5");
    let events = drain_events(&session, PUMP_WAIT / 3);
    assert!(
        events
            .iter()
            .all(|event| event.get_event_type() != GdkEventType::ButtonPress),
        "GTK's probe: XI2-selected windows get no synthetic core press"
    );
}

#[test]
fn utf8_to_string_target_sanitizes_and_escapes_like_gdk() {
    // Expected bytes from misc_probe.c (gdk_utf8_to_string_target, GTK 3.24.52).
    assert_eq!(utf8_to_string_target("a\r\nb\rc\td\ne"), b"a\nb\nc\td\ne");
    assert_eq!(utf8_to_string_target("\u{1}x\u{7f}y\u{85}z"), b"xyz");
    assert_eq!(
        utf8_to_string_target("\u{e9}\u{20ac}\u{1f600}"),
        b"\xe9\\u20ac\\U0001f600"
    );
    assert_eq!(utf8_to_string_target(""), b"");
    // Latin-1 characters map to single bytes, the C1 range is dropped, NUL ends the text.
    assert_eq!(utf8_to_string_target("\u{a0}\u{ff}"), b"\xa0\xff");
    assert_eq!(utf8_to_string_target("\u{9f}"), b"");
    assert_eq!(utf8_to_string_target("ab\0cd"), b"ab");
    assert_eq!(utf8_to_string_target("\r"), b"\n");
    assert_eq!(utf8_to_string_target("\r\r\n"), b"\n\n");
    assert_eq!(utf8_to_string_target("\u{100}"), b"\\u0100");
    assert_eq!(utf8_to_string_target("\u{10ffff}"), b"\\U0010ffff");
    // The conversion does not depend on any display.
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    session.display.close();
    assert_eq!(utf8_to_string_target("\u{e9}"), b"\xe9");
}

#[test]
fn freezing_a_toplevel_inside_a_frame_resumes_the_remaining_phases_after_thaw() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let toplevel = session.toplevel(0, 0, WIDTH, HEIGHT);
    session.run(toplevel.show()).unwrap();
    let clock = session.run(toplevel.get_frame_clock()).unwrap().unwrap();
    let log = Rc::new(std::cell::RefCell::new(Vec::new()));
    let mut handlers = Vec::new();
    for (phase, name) in [
        (GdkFramePhase::BeforePaint, "before-paint"),
        (GdkFramePhase::Layout, "layout"),
        (GdkFramePhase::Paint, "paint"),
        (GdkFramePhase::AfterPaint, "after-paint"),
    ] {
        let log = log.clone();
        handlers.push(clock.connect_phase(phase, move |clock| {
            log.borrow_mut()
                .push(format!("{name}@{}", clock.get_frame_counter()));
        }));
    }
    let window = toplevel.clone();
    let froze = Rc::new(Cell::new(false));
    let once = froze.clone();
    handlers.push(clock.connect_phase(GdkFramePhase::Layout, move |_| {
        if !once.replace(true) {
            window.freeze_toplevel_updates_libgtk_only().unwrap();
        }
    }));
    let layout = GdkFramePhases::phase(GdkFramePhase::Layout);
    clock.request_phase(layout.union(paint_phase())).unwrap();
    assert!(session.run(toplevel.drive_frame_clock()).unwrap());
    assert!(froze.get());
    assert_eq!(
        *log.borrow(),
        ["before-paint@0", "layout@0"],
        "the freeze stops the frame"
    );
    assert_eq!(clock.next_wakeup_us(), None, "nothing runs while frozen");
    let frame_time = clock.get_timings(0).unwrap().get_frame_time();
    toplevel.thaw_toplevel_updates_libgtk_only().unwrap();
    assert!(clock.next_wakeup_us().is_some());
    assert!(session.run(toplevel.drive_frame_clock()).unwrap());
    // The same frame resumes after layout: no new counter, no second before-paint.
    assert_eq!(
        *log.borrow(),
        ["before-paint@0", "layout@0", "paint@0", "after-paint@0"]
    );
    assert_eq!(clock.get_frame_counter(), 0);
    assert_eq!(clock.get_timings(0).unwrap().get_frame_time(), frame_time);
    // An unbalanced thaw is refused.
    assert!(matches!(
        toplevel.thaw_toplevel_updates_libgtk_only(),
        Err(GdkWindowError::FrameClock(_))
    ));
    for handler in handlers {
        assert!(clock.disconnect(handler));
    }
}

#[test]
fn simulated_buttons_on_a_child_window_use_child_coordinates() {
    let fake = FakeX::plain();
    let session = FakeSession::open_core(&fake);
    let mask = GdkEventMask::BUTTON_PRESS.union(GdkEventMask::BUTTON_RELEASE);
    let toplevel = input_window(&session, WIDTH, mask);
    let child = child_of(&session, &toplevel);
    session.run(child.set_events(mask)).unwrap();
    session.run(child.show()).unwrap();
    session.run(session.display.sync()).unwrap();
    pump_for(&session, SETTLE);
    session
        .run(child.simulate_button(3, 4, 2, 0, GdkEventType::ButtonPress))
        .unwrap();
    let press = button_event(&session, GdkEventType::ButtonPress).expect("the press arrives");
    assert_eq!(
        press.get_window().map(|window| window.native_id()),
        Some(u64::from(child.native_window().id())),
        "sent to the child itself"
    );
    assert_eq!(press.get_coords(), Some(GdkEventPoint { x: 3.0, y: 4.0 }));
    assert_eq!(
        press.get_root_coords(),
        Some(GdkEventPoint { x: 5.0, y: 6.0 }),
        "translated through the child's origin at 2,2"
    );
    assert_eq!(pointer_position(&fake), "x:5 y:6");
    // A hidden child is still a target of the warp and the SendEvent; nothing breaks.
    session.run(child.hide()).unwrap();
    session
        .run(child.simulate_button(1, 1, 1, 0, GdkEventType::ButtonRelease))
        .unwrap();
}

#[test]
fn temporary_windows_report_synthesized_states_like_toplevels() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let queues = session.manager.event_queues();
    let windows = GdkWindowDisplay::from_native(&session.display).unwrap();
    let attributes = GdkWindowAttr {
        x: Some(5),
        y: Some(5),
        width: 20,
        height: 20,
        window_type: GdkNativeWindowType::Temporary,
        ..GdkWindowAttr::default()
    };
    let popup = session
        .run(GdkWindow::new(&windows, None, &attributes))
        .unwrap();
    pump_for(&session, SETTLE);
    let start = popup.get_cached_state_flags();
    popup
        .synthesize_window_state(&queues, 0, GDK_WINDOW_STATE_ABOVE)
        .unwrap();
    assert_eq!(
        state_events(&session),
        [(start | GDK_WINDOW_STATE_ABOVE, GDK_WINDOW_STATE_ABOVE)]
    );
    // Clearing the withdrawn flag through synthesis marks the window mapped in GDK's books.
    popup
        .synthesize_window_state(&queues, GDK_WINDOW_STATE_WITHDRAWN, 0)
        .unwrap();
    let events = state_events(&session);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].1, start & GDK_WINDOW_STATE_WITHDRAWN);
    assert_eq!(
        popup.get_cached_state_flags() & GDK_WINDOW_STATE_WITHDRAWN,
        0
    );
    // A closed display refuses further synthesis.
    session.display.close();
    assert!(
        popup
            .synthesize_window_state(&queues, 0, GDK_WINDOW_STATE_STICKY)
            .is_err()
    );
}
