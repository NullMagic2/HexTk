//! Module: hex_toolkit.tests.verify_hex.h03.xtest
//! Purpose: Drive real XTEST input into native windows and route it through the input adapter,
//! the core keyboard mappers and the wheel policy, end to end.
//! Created: 2026-11-18
//! Architecture: xdotool (XTEST) presses keycodes and buttons on the Xvfb display; the window
//! owns the X focus or the pointer, so the server delivers genuine core events to the test's
//! own connection. Keycodes are looked up in the real server keymap, never assumed, which also
//! avoids xdotool's modifier handling for named keysyms.

use crate::hex_h03_support::{NATIVE_WAIT, POLL_STEP, connect, next_event, window};
use hex_toolkit::entry::Entry;
use hex_toolkit::input::InputOutcome;
use hex_toolkit::scroll_event::{ScrollEventController, ScrollEventFlags};
use hex_toolkit::x11::{
    X11Connection, X11Event, X11EventKind, X11EventMask, X11FocusDestination, X11FocusRevert,
    X11FocusTime, X11InputKind, X11ServerMessage, X11Window,
};
use hex_toolkit::x11_input::{
    X11CoreTextRoutingOutcome, X11InputAdapter, X11InputRoutingOutcome, X11KeyAction,
    X11PointerRoutingOutcome, X11SyntheticInputPolicy, X11WheelButtons, X11WheelRoutingOutcome,
    X11WindowInputMetadata,
};
use hex_toolkit::x11_keyboard::{
    X11CoreKeyPolicy, X11KeyReleaseDisposition, X11KeyRepeatPolicy, X11KeyboardMapper,
    X11TextKeyboardMapper,
};
use hex_toolkit::{Button, PixelRect};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

const KEYSYM_A: u32 = 0x61;
const KEYSYM_B: u32 = 0x62;
const KEYSYM_RETURN: u32 = 0xff0d;
const KEYSYM_SHIFT: u32 = 0xffe1;
const PRIMARY: u8 = 1;
const WHEEL_DOWN: u8 = 5;
const POINTER_AT: (i32, i32) = (20, 15);

fn xdotool(arguments: &[&str]) {
    let status = std::process::Command::new("xdotool")
        .args(arguments)
        .status()
        .expect("run xdotool");
    assert!(status.success(), "xdotool {arguments:?} failed");
}

fn keycode(connection: &mut X11Connection, keysym: u32) -> u8 {
    let keymap = connection.keyboard_mapping().unwrap();
    let range = keymap.query().range();
    (range.minimum()..=range.maximum())
        .find(|code| keymap.lookup_column(*code, 0).unwrap() == Some(keysym))
        .expect("keysym present in the server keymap")
}

/// A mapped window holding the X focus and the pointer.
fn focused_window(connection: &mut X11Connection) -> X11Window {
    let target = window(connection, X11EventMask::DEFAULT);
    connection.map_window(target).unwrap();
    let mut errors = Vec::new();
    next_event(
        connection,
        &mut errors,
        |event| matches!(event.kind, X11EventKind::Expose { window, .. } if window == target.id()),
    )
    .expect("mapped and exposed");
    connection
        .set_input_focus(
            X11FocusDestination::Owned(target),
            X11FocusRevert::PointerRoot,
            X11FocusTime::current_time(),
        )
        .unwrap();
    assert!(connection.synchronize().unwrap().errors.is_empty());
    target
}

/// Reads genuine input events for the window until the predicate collected enough.
fn input_events(connection: &mut X11Connection, target: X11Window, wanted: usize) -> Vec<X11Event> {
    let deadline = Instant::now() + NATIVE_WAIT;
    let mut events = Vec::new();
    while events.len() < wanted && Instant::now() < deadline {
        if let Some(X11ServerMessage::Event(event)) = connection.poll_message(POLL_STEP).unwrap() {
            if matches!(&event.kind, X11EventKind::Input(input) if input.window == target.id()) {
                events.push(event);
            }
        }
    }
    events
}

fn restore_focus(connection: &mut X11Connection) {
    connection
        .set_input_focus(
            X11FocusDestination::PointerRoot,
            X11FocusRevert::PointerRoot,
            X11FocusTime::current_time(),
        )
        .unwrap();
    connection.synchronize().unwrap();
}

fn metadata(connection: &X11Connection) -> X11WindowInputMetadata {
    X11WindowInputMetadata {
        root: connection.screen().root,
        eligible: true,
        event_bounds: PixelRect::new(0, 0, 96, 64).unwrap(),
        router_offset_x: 0,
        router_offset_y: 0,
        primary_button: PRIMARY,
        synthetic_input: X11SyntheticInputPolicy::Reject,
    }
}

#[test]
fn xtest_keys_reach_a_focused_entry_through_the_server_keymap_and_text_mapper() {
    let mut connection = connect();
    let target = focused_window(&mut connection);
    let a = keycode(&mut connection, KEYSYM_A);
    let b = keycode(&mut connection, KEYSYM_B);
    let shift = keycode(&mut connection, KEYSYM_SHIFT);
    let keymap = connection.keyboard_mapping().unwrap();
    let policy = connection
        .modifier_mapping()
        .unwrap()
        .derive_text_policy(&keymap, 0, X11KeyRepeatPolicy::Suppress)
        .unwrap();
    let root = connection.screen().root;
    let mut mapper = X11TextKeyboardMapper::new(target, root, keymap, policy).unwrap();
    let adapter = X11InputAdapter::new();
    let id = adapter
        .register_window(target, metadata(&connection))
        .unwrap();
    let entry = Entry::new("").unwrap();
    entry.widget().set_visible(true).unwrap();
    let entry_id = adapter
        .register_entry(id, &entry, PixelRect::new(0, 0, 96, 64).unwrap())
        .unwrap();
    adapter.set_local_focus(id, Some(entry_id)).unwrap();

    xdotool(&["key", &a.to_string()]);
    xdotool(&[
        "keydown",
        &shift.to_string(),
        "key",
        &b.to_string(),
        "keyup",
        &shift.to_string(),
    ]);
    let events = input_events(&mut connection, target, 6);
    restore_focus(&mut connection);
    assert_eq!(events.len(), 6, "{events:?}");
    let first = match &events[0].kind {
        X11EventKind::Input(input) => *input,
        _ => unreachable!(),
    };
    assert_eq!(
        (first.kind, first.detail, first.root),
        (X11InputKind::KeyPress, a, root)
    );
    assert!(
        events.iter().all(|event| !event.synthetic),
        "XTEST input is genuine"
    );
    for event in &events {
        let outcome = adapter
            .route_with_text_keyboard(
                id,
                target,
                event,
                &mut mapper,
                X11KeyReleaseDisposition::Genuine,
            )
            .unwrap();
        assert!(matches!(
            outcome,
            X11CoreTextRoutingOutcome::Edited(Ok(()))
                | X11CoreTextRoutingOutcome::MappedWithoutCommand
        ));
    }
    assert_eq!(entry.get_text().unwrap(), "aB");
    connection.destroy_window(target).unwrap();
}

#[test]
fn xtest_return_activates_and_clicks_route_to_buttons_while_wheel_steps_scroll() {
    let mut connection = connect();
    let target = focused_window(&mut connection);
    let enter = keycode(&mut connection, KEYSYM_RETURN);
    let keymap = connection.keyboard_mapping().unwrap();
    let root = connection.screen().root;
    let mut mapper =
        X11KeyboardMapper::new(target, root, keymap, X11CoreKeyPolicy::default()).unwrap();
    let adapter = X11InputAdapter::new();
    let id = adapter
        .register_window(target, metadata(&connection))
        .unwrap();
    let button = Button::new("native");
    button.widget().set_visible(true).unwrap();
    let clicks = Rc::new(Cell::new(0));
    let observed = Rc::clone(&clicks);
    button
        .connect_clicked(move |_| observed.set(observed.get() + 1))
        .unwrap();
    let button_id = adapter
        .register_button(id, &button, PixelRect::new(0, 0, 48, 64).unwrap())
        .unwrap();
    let scroller_widget = Button::new("scroller");
    scroller_widget.widget().set_visible(true).unwrap();
    let scroller =
        ScrollEventController::new(scroller_widget.widget(), ScrollEventFlags::VERTICAL).unwrap();
    let steps = Rc::new(Cell::new(0.0));
    let seen = Rc::clone(&steps);
    scroller.connect_scroll(move |delta| seen.set(seen.get() + delta.dy));
    let scroll_id = adapter
        .register_scroll(id, &scroller, PixelRect::new(0, 0, 96, 64).unwrap())
        .unwrap();
    adapter
        .set_wheel_buttons(id, Some(X11WheelButtons::default()))
        .unwrap();
    adapter.set_local_focus(id, Some(button_id)).unwrap();

    xdotool(&["key", &enter.to_string()]);
    let keys = input_events(&mut connection, target, 2);
    assert_eq!(keys.len(), 2);
    let outcomes: Vec<X11InputRoutingOutcome> = keys
        .iter()
        .map(|event| {
            adapter
                .route_with_keyboard(
                    id,
                    target,
                    event,
                    &mut mapper,
                    X11KeyReleaseDisposition::Genuine,
                )
                .unwrap()
        })
        .collect();
    assert_eq!(
        outcomes[0],
        X11InputRoutingOutcome::Routed(InputOutcome::Activated(button_id))
    );
    assert_eq!(clicks.get(), 1);

    let (x, y) = POINTER_AT;
    let id_text = target.id().to_string();
    xdotool(&[
        "mousemove",
        "--window",
        &id_text,
        &x.to_string(),
        &y.to_string(),
    ]);
    xdotool(&["click", &PRIMARY.to_string()]);
    xdotool(&["click", &WHEEL_DOWN.to_string()]);
    let mut pointer = Vec::new();
    let deadline = Instant::now() + NATIVE_WAIT;
    while Instant::now() < deadline
        && !pointer.iter().any(|event: &X11Event| {
            matches!(&event.kind, X11EventKind::Input(input)
                if input.kind == X11InputKind::ButtonRelease && input.detail == WHEEL_DOWN)
        })
    {
        pointer.extend(input_events(&mut connection, target, 1));
    }
    restore_focus(&mut connection);
    let mut wheel_routed = false;
    for event in &pointer {
        let input = match &event.kind {
            X11EventKind::Input(input) => *input,
            _ => unreachable!(),
        };
        let outcome = adapter
            .route_with_wheel(id, target, event, 1, |_| X11KeyAction::Ignore)
            .unwrap();
        match (input.kind, input.detail, outcome) {
            (
                X11InputKind::ButtonPress,
                WHEEL_DOWN,
                X11PointerRoutingOutcome::Wheel(X11WheelRoutingOutcome::Routed { target, result }),
            ) => {
                assert_eq!((target, result.unwrap()), (scroll_id, true));
                wheel_routed = true;
            }
            (X11InputKind::ButtonRelease, PRIMARY, X11PointerRoutingOutcome::Input(outcome)) => {
                assert_eq!(
                    outcome,
                    X11InputRoutingOutcome::Routed(InputOutcome::Activated(button_id))
                );
            }
            _ => {}
        }
    }
    assert!(wheel_routed, "{pointer:?}");
    assert_eq!(clicks.get(), 2, "the XTEST click activated the button once");
    assert!(steps.get() > 0.0, "one downward wheel step");
    connection.destroy_window(target).unwrap();
}
