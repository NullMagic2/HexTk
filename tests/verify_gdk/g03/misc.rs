//! Module: hex_toolkit.tests.verify_gdk.g03.misc
//! Purpose: Prove gdk_test_simulate_key on a fake server (keycode lookup through the keymap, Shift
//! for level-one symbols, centring for negative coordinates, refusals) and gdk_get/set_show_events
//! with the debug flag they share.
//! Created: 2026-11-21
//! Architecture: The simulated keys are sent to a shown toplevel of a FakeSession and read back as
//! translated GdkEvents (g03 support); show_events is the display manager's program authority.

use crate::fakes::{FakeSession, FakeX};
use crate::gdk_g02_support::pump_for;
use crate::gdk_g03_support::{drain_events, input_window, next_event};
use hex_toolkit::accelerator::{ACCEL_CONTROL, ACCEL_SHIFT};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventMask, GdkEventType};
use hex_toolkit::gdk_keymap::GdkKeymap;
use hex_toolkit::gdk_program::GdkDebugFlag;
use hex_toolkit::gdk_window::GdkWindowError;
use std::time::Duration;

const WINDOW_SIZE: i32 = 120;
const KEYVAL_A: u32 = 0x61;
const KEYVAL_SHIFTED_A: u32 = 0x41;
const KEYVAL_RETURN: u32 = 0xff0d;
const KEYVAL_HEBREW_ALEPH: u32 = 0xce0;
const KEYCODE_A: u16 = 38;
const SETTLE: Duration = Duration::from_millis(150);

fn key_mask() -> GdkEventMask {
    GdkEventMask::KEY_PRESS.union(GdkEventMask::KEY_RELEASE)
}

fn key_event(session: &FakeSession, kind: GdkEventType) -> Option<GdkEvent> {
    next_event(session, |event| event.get_event_type() == kind)
}

#[test]
fn simulate_key_sends_the_keymaps_keycode_with_shift_for_level_one() {
    // GDK sends a core SendEvent key; like GTK 3.24.52 (V/probes/g03/simkey_probe.c) it reaches
    // the window only when core key events are selected, so this display runs without XI2.
    let fake = FakeX::plain();
    let session = FakeSession::open_core(&fake);
    let window = input_window(&session, WINDOW_SIZE, key_mask());
    pump_for(&session, SETTLE);
    session
        .run(window.simulate_key(10, 10, KEYVAL_A, 0, GdkEventType::KeyPress))
        .unwrap();
    let press = key_event(&session, GdkEventType::KeyPress).expect("the key press arrives");
    assert!(press.send_event(), "GDK sends the key with SendEvent");
    assert_eq!(press.get_keyval(), Some(KEYVAL_A));
    assert_eq!(press.get_keycode(), Some(KEYCODE_A));
    assert_eq!(press.get_state(), Some(0));
    assert_eq!(
        press.get_window().map(|identity| identity.native_id()),
        Some(u64::from(window.native_window().id()))
    );
    session
        .run(window.simulate_key(10, 10, KEYVAL_A, 0, GdkEventType::KeyRelease))
        .unwrap();
    let release = key_event(&session, GdkEventType::KeyRelease).expect("the release arrives");
    assert_eq!(release.get_keyval(), Some(KEYVAL_A));
    // A level-one symbol adds Shift to the given modifiers; the keycode is the same key.
    session
        .run(window.simulate_key(
            10,
            10,
            KEYVAL_SHIFTED_A,
            ACCEL_CONTROL,
            GdkEventType::KeyPress,
        ))
        .unwrap();
    let upper = key_event(&session, GdkEventType::KeyPress).expect("the shifted press arrives");
    assert_eq!(upper.get_keycode(), Some(KEYCODE_A));
    assert_eq!(upper.get_state(), Some(ACCEL_SHIFT | ACCEL_CONTROL));
    assert_eq!(upper.get_keyval(), Some(KEYVAL_SHIFTED_A));
    // Negative coordinates on both axes centre the key; with an explicit keymap it is the same.
    let keymap = session
        .run(GdkKeymap::get_for_display(&session.display))
        .unwrap();
    session
        .run(window.simulate_key_with_keymap(
            -1,
            -1,
            KEYVAL_RETURN,
            0,
            GdkEventType::KeyPress,
            &keymap,
        ))
        .unwrap();
    let centred = key_event(&session, GdkEventType::KeyPress).expect("Return arrives");
    assert_eq!(centred.get_keyval(), Some(KEYVAL_RETURN));
}

#[test]
fn simulate_key_refuses_wrong_types_and_skips_keys_without_a_keycode() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = input_window(&session, WINDOW_SIZE, key_mask());
    pump_for(&session, SETTLE);
    // Only key press and release are key simulations.
    for kind in [
        GdkEventType::ButtonPress,
        GdkEventType::MotionNotify,
        GdkEventType::Nothing,
    ] {
        assert!(matches!(
            session.run(window.simulate_key(1, 1, KEYVAL_A, 0, kind)),
            Err(GdkWindowError::InvalidEvent)
        ));
    }
    // A key value with no keycode in the map sends nothing.
    session
        .run(window.simulate_key(1, 1, KEYVAL_HEBREW_ALEPH, 0, GdkEventType::KeyPress))
        .unwrap();
    // An unmapped window gets nothing either.
    let hidden = session.toplevel(0, 0, 20, 20);
    session.run(hidden.set_events(key_mask())).unwrap();
    session
        .run(hidden.simulate_key(1, 1, KEYVAL_A, 0, GdkEventType::KeyPress))
        .unwrap();
    // With XI2 key selection the synthetic core key reaches nobody, as GTK's probe showed.
    session
        .run(window.simulate_key(1, 1, KEYVAL_A, 0, GdkEventType::KeyPress))
        .unwrap();
    let sent = drain_events(&session, SETTLE * 2);
    assert!(
        sent.iter()
            .all(|event| event.get_event_type() != GdkEventType::KeyPress),
        "none of the calls produced a key event"
    );
    // A keymap of another display is refused; destroyed windows and closed displays fail.
    let other = FakeSession::open(&fake);
    let foreign = other
        .run(GdkKeymap::get_for_display(&other.display))
        .unwrap();
    assert!(matches!(
        session.run(window.simulate_key_with_keymap(
            1,
            1,
            KEYVAL_A,
            0,
            GdkEventType::KeyPress,
            &foreign
        )),
        Err(GdkWindowError::WrongDisplay)
    ));
    session.run(window.destroy()).unwrap();
    assert!(
        session
            .run(window.simulate_key(1, 1, KEYVAL_A, 0, GdkEventType::KeyPress))
            .is_err()
    );
    let late = input_window(&session, WINDOW_SIZE, key_mask());
    session.display.close();
    assert!(
        session
            .run(late.simulate_key(1, 1, KEYVAL_A, 0, GdkEventType::KeyPress))
            .is_err()
    );
}

#[test]
fn show_events_toggles_the_events_debug_flag_and_survives_displays() {
    let fake = FakeX::plain();
    let session = FakeSession::open_core(&fake);
    let window = input_window(&session, WINDOW_SIZE, key_mask());
    pump_for(&session, SETTLE);
    let program = session.manager.program();
    assert!(!program.get_show_events(), "off by default");
    assert!(!program.debug_flags().contains(&GdkDebugFlag::Events));
    program.set_show_events(true);
    assert!(program.get_show_events());
    assert!(program.debug_flags().contains(&GdkDebugFlag::Events));
    program.set_show_events(true);
    assert_eq!(
        program
            .debug_flags()
            .iter()
            .filter(|flag| **flag == GdkDebugFlag::Events)
            .count(),
        1,
        "setting it twice keeps one flag"
    );
    // The display shares the manager's program; events still flow while it is on.
    assert!(session.display.program().shares_authority_with(&program));
    assert!(session.display.program().get_show_events());
    session
        .run(window.simulate_key(1, 1, KEYVAL_A, 0, GdkEventType::KeyPress))
        .unwrap();
    assert!(key_event(&session, GdkEventType::KeyPress).is_some());
    program.set_show_events(false);
    assert!(!program.get_show_events());
    assert!(!program.debug_flags().contains(&GdkDebugFlag::Events));
    program.set_show_events(false);
    assert!(!program.get_show_events());
    // The setting belongs to the program, not to a display: it outlives the display.
    program.set_show_events(true);
    session.display.close();
    assert!(program.get_show_events());
    program.set_show_events(false);
    assert!(!session.manager.program().get_show_events());
}
