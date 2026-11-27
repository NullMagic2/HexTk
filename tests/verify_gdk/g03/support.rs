//! Module: hex_toolkit.tests.verify_gdk.g03.support
//! Purpose: Shared helpers of the gdk-g03 batch: bounded waits for translated GdkEvents and raw
//! X11 events, a shown toplevel that selects input, and XTEST pointer and key input on the fake
//! server.
//! Created: 2026-11-21
//! Architecture: Builds on FakeSession and the g02 helpers. Translated events come from the
//! session manager's gdk_event_get; raw events from the display's native queue. The two consume
//! the same server events, so a test uses one of them per session.

use crate::fakes::{FakeSession, FakeX};
use crate::gdk_g02_support::{PUMP_WAIT, shown_toplevel};
use hex_toolkit::GdkWindow;
use hex_toolkit::gdk_event::{GdkEvent, GdkEventMask, GdkEventType};
use hex_toolkit::x11::{X11Event, X11FocusTime};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(5);

/// The first translated event the filter accepts, skipping others; None after PUMP_WAIT.
pub fn next_event(session: &FakeSession, wanted: impl Fn(&GdkEvent) -> bool) -> Option<GdkEvent> {
    let deadline = Instant::now() + PUMP_WAIT;
    while Instant::now() < deadline {
        match session.run(session.manager.event_get()) {
            Ok(Some(event)) if wanted(&event) => return Some(event),
            Ok(Some(_)) => {}
            _ => std::thread::sleep(POLL),
        }
    }
    None
}

pub fn next_of_type(session: &FakeSession, kind: GdkEventType) -> Option<GdkEvent> {
    next_event(session, |event| event.get_event_type() == kind)
}

/// Every translated event that arrives within the duration.
pub fn drain_events(session: &FakeSession, duration: Duration) -> Vec<GdkEvent> {
    let deadline = Instant::now() + duration;
    let mut events = Vec::new();
    while Instant::now() < deadline {
        match session.run(session.manager.event_get()) {
            Ok(Some(event)) => events.push(event),
            _ => std::thread::sleep(POLL),
        }
    }
    events
}

/// The first raw server event the filter accepts, skipping others; None after PUMP_WAIT.
pub fn next_raw(session: &FakeSession, wanted: impl Fn(&X11Event) -> bool) -> Option<X11Event> {
    let deadline = Instant::now() + PUMP_WAIT;
    while Instant::now() < deadline {
        match session.run(session.display.get_event()) {
            Ok(Some(event)) if wanted(&event) => return Some(event),
            Ok(Some(_)) => {}
            _ => std::thread::sleep(POLL),
        }
    }
    None
}

/// A shown toplevel at the root origin that selects the given events and holds the focus.
pub fn input_window(session: &FakeSession, size: i32, mask: GdkEventMask) -> GdkWindow {
    let window = shown_toplevel(session, 0, 0, size, size);
    session.run(window.set_events(mask)).unwrap();
    session
        .run(window.focus(X11FocusTime::current_time()))
        .unwrap();
    session.run(session.display.sync()).unwrap();
    window
}

/// Moves the XTEST pointer to a root position and clicks a button there.
pub fn click_at(fake: &FakeX, x: i32, y: i32, button: u32) {
    fake.tool_ok(
        "xdotool",
        &[
            "mousemove",
            &x.to_string(),
            &y.to_string(),
            "click",
            &button.to_string(),
        ],
    );
}

pub fn move_to(fake: &FakeX, x: i32, y: i32) {
    fake.tool_ok("xdotool", &["mousemove", &x.to_string(), &y.to_string()]);
}

pub fn press_key(fake: &FakeX, name: &str) {
    fake.tool_ok("xdotool", &["key", name]);
}
