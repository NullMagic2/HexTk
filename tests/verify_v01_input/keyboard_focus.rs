//! Module: hex_toolkit.tests.verify_v01_input.keyboard_focus
//! Purpose: Verify XTEST key and focus delivery to mapped GDK toplevels on Xvfb.
//! Created: 2026-11-13
//! Architecture: Uses the shared harness to open a real display, map toplevels and pump
//! translated GdkEvents; xdotool synthesizes keys through XTEST.

use crate::harness::{Session, block_on, is_for, xdotool};
use hex_toolkit::gdk_device::{GdkDeviceType, GdkInputSource};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventMask, GdkEventPayload, GdkEventType};
use hex_toolkit::x11::{X11EventMask, X11FocusTime};

const KEY_MASK: GdkEventMask = GdkEventMask::KEY_PRESS
    .union(GdkEventMask::KEY_RELEASE)
    .union(GdkEventMask::FOCUS_CHANGE)
    .union(GdkEventMask::STRUCTURE);

const LOWERCASE_A_KEYVAL: u32 = 0x61;

/// X11 keycodes start at 8 (X11R7.7 protocol, section Keyboards).
const MIN_X11_KEYCODE: u16 = 8;

/// Core KeyPress, KeyRelease and FocusChange selection bits (X11R7.7, SETofEVENT).
const CORE_KEY_AND_FOCUS_BITS: u32 = (1 << 0) | (1 << 1) | (1 << 21);

/// GDK's XI2 key event: the master keyboard as device and a slave keyboard as source.
fn assert_xi2_keyboard_devices(event: &GdkEvent) {
    let device = event.get_device().expect("event device");
    assert_eq!(device.get_device_type(), GdkDeviceType::Master);
    assert_eq!(device.get_source(), GdkInputSource::Keyboard);
    let source = event.get_source_device().expect("event source device");
    assert_eq!(source.get_device_type(), GdkDeviceType::Slave);
    assert_eq!(source.get_source(), GdkInputSource::Keyboard);
    assert!(source.get_associated_device() == Some(device));
}

#[test]
fn focused_toplevel_receives_key_press_and_release() {
    let session = Session::open();
    assert_eq!(session.manager.list_displays().len(), 1);
    let window = session.toplevel(40, 40, 200, 120, KEY_MASK);
    assert_eq!(window.get_events(), KEY_MASK);
    // With XI2 master delivery GDK selects keys and focus through XISelectEvents; the core
    // mask keeps only the remaining interests plus structure and property changes.
    let core = block_on(window.get_native_events()).expect("core selection");
    assert_eq!(core.bits() & CORE_KEY_AND_FOCUS_BITS, 0);
    assert_ne!(core.bits() & X11EventMask::STRUCTURE.bits(), 0);
    session.show_and_wait(&window);
    block_on(window.focus(X11FocusTime::current_time())).expect("focus");
    let focus = session.wait_for(|event| {
        is_for(event, &window) && event.get_event_type() == GdkEventType::FocusChange
    });
    let focus_in = focus.last().expect("focus event");
    assert!(matches!(
        focus_in.payload(),
        GdkEventPayload::Focus { in_: true }
    ));
    assert!(!focus_in.send_event());
    xdotool(&["key", "a"]);
    let events = session.wait_for(|event| {
        is_for(event, &window) && event.get_event_type() == GdkEventType::KeyRelease
    });
    let press = events
        .iter()
        .find(|event| event.get_event_type() == GdkEventType::KeyPress)
        .expect("key press delivered");
    assert!(is_for(press, &window));
    assert!(!press.send_event());
    assert_eq!(press.get_keyval(), Some(LOWERCASE_A_KEYVAL));
    assert!(
        press
            .get_keycode()
            .is_some_and(|code| code >= MIN_X11_KEYCODE)
    );
    assert_eq!(press.get_state(), Some(0));
    let GdkEventPayload::Key {
        text,
        is_modifier,
        group,
        ..
    } = press.payload()
    else {
        panic!("key payload");
    };
    assert_eq!(text, b"a");
    assert!(!is_modifier);
    assert_eq!(*group, 0);
    assert_xi2_keyboard_devices(press);
    let release = events.last().expect("release");
    assert_eq!(release.get_keyval(), Some(LOWERCASE_A_KEYVAL));
    assert_eq!(release.get_keycode(), press.get_keycode());
    assert!(release.get_time() >= press.get_time());
    assert_xi2_keyboard_devices(release);
}
