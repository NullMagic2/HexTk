//! Module: hex_toolkit.tests.verify_hex.h03.input
//! Purpose: Prove the X11 input adapter's registration, pointer, key, text, wheel and
//! observation routing with real widgets and real native window tokens.
//! Created: 2026-11-18
//! Architecture: Native tokens come from Xvfb windows; core events are synthesized with exact
//! fields so every gate (source window, root, synthetic flag, eligibility, viewport, focus) is
//! exercised deliberately. Widgets are the crate's own Button, Entry, Label and toggles.

use crate::hex_h03_support::{connect, input_event, key, keymap, window};
use hex_toolkit::entry::{Entry, EntryClipboardKind};
use hex_toolkit::input::{
    ActivationKey, FocusDirection, InputError, InputOutcome, InputTextAction,
};
use hex_toolkit::scroll_event::{ScrollEventController, ScrollEventFlags};
use hex_toolkit::widget_tree::WidgetTree;
use hex_toolkit::x11::{
    X11Connection, X11Event, X11EventKind, X11EventMask, X11InputKind, X11MappingChange,
    X11MappingKind, X11PropertyState, X11Window, X11WindowGeometry,
};
use hex_toolkit::x11_input::{
    X11CoreTextRoutingOutcome, X11InputAdapter, X11InputError, X11InputIgnoreReason,
    X11InputRoutingOutcome, X11KeyAction, X11PointerRoutingOutcome, X11SyntheticInputPolicy,
    X11TextRoutingOutcome, X11WheelButtons, X11WheelIgnoreReason, X11WheelRoutingOutcome,
    X11WindowInputMetadata,
};
use hex_toolkit::x11_keyboard::{
    X11CoreKeyPolicy, X11CoreTextPolicy, X11KeyReleaseDisposition, X11KeyboardError,
    X11KeyboardMapper, X11TextKeyboardMapper,
};
use hex_toolkit::{
    Button, CheckButton, Label, PixelRect, RadioButton, SpinButton, Switch, ToggleButton,
};
use std::cell::Cell;
use std::rc::Rc;

const ROOT: u32 = 0x0000_0555;
const OFFSET_X: i64 = 1000;
const OFFSET_Y: i64 = -50;
const PRIMARY: u8 = 1;
const SECONDARY: u8 = 3;
const WHEEL_UP: u8 = 4;
const WHEEL_DOWN: u8 = 5;
const INSIDE: (i16, i16) = (20, 15);
const SECOND_SLOT: (i16, i16) = (70, 15);
const OUTSIDE: (i16, i16) = (250, 15);
const SYNTHETIC_FLAG: bool = true;
const CONTROL: u16 = 1 << 2;
const KEY_RETURN: u8 = 10;
const KEY_SPACE: u8 = 12;
const KEY_H: u8 = 13;
const KEY_I: u8 = 14;
const KEY_BACKSPACE: u8 = 15;
const KEY_A: u8 = 16;
const KEY_ROWS: [[u32; 2]; 7] = [
    [0xff0d, 0],
    [0xff09, 0xfe20],
    [0x0020, 0],
    [0x0068, 0x0048],
    [0x0069, 0x0049],
    [0xff08, 0],
    [0x0061, 0x0041],
];
const TIMESTAMP_NS: u64 = 5_000;
/// Frame time well past the switch toggle animation.
const SWITCH_SETTLED_NS: u64 = 10_000_000_000;

fn metadata() -> X11WindowInputMetadata {
    X11WindowInputMetadata {
        root: ROOT,
        eligible: true,
        event_bounds: PixelRect::new(0, 0, 200, 100).unwrap(),
        router_offset_x: OFFSET_X,
        router_offset_y: OFFSET_Y,
        primary_button: PRIMARY,
        synthetic_input: X11SyntheticInputPolicy::Reject,
    }
}

/// Router-space bounds of an event-window rectangle.
fn slot(x: i64, y: i64, width: u32, height: u32) -> PixelRect {
    PixelRect::new(x + OFFSET_X, y + OFFSET_Y, width, height).unwrap()
}

fn first_slot() -> PixelRect {
    slot(10, 10, 40, 20)
}

fn second_slot() -> PixelRect {
    slot(60, 10, 40, 20)
}

fn native() -> (X11Connection, X11Window, X11Window) {
    let mut connection = connect();
    let first = window(&mut connection, X11EventMask::DEFAULT);
    let second = window(&mut connection, X11EventMask::DEFAULT);
    (connection, first, second)
}

fn pointer(target: X11Window, kind: X11InputKind, button: u8, at: (i16, i16)) -> X11Event {
    input_event(target, ROOT, kind, button, 0, at)
}

fn click(
    adapter: &X11InputAdapter,
    id: hex_toolkit::x11_input::X11InputWindowId,
    target: X11Window,
    at: (i16, i16),
) -> (X11InputRoutingOutcome, X11InputRoutingOutcome) {
    let ignore = |_: &hex_toolkit::x11::X11InputEvent| X11KeyAction::Ignore;
    let pressed = adapter
        .route_event(
            id,
            target,
            &pointer(target, X11InputKind::ButtonPress, PRIMARY, at),
            ignore,
        )
        .unwrap();
    let released = adapter
        .route_event(
            id,
            target,
            &pointer(target, X11InputKind::ButtonRelease, PRIMARY, at),
            ignore,
        )
        .unwrap();
    (pressed, released)
}

fn synthetic(mut event: X11Event) -> X11Event {
    event.synthetic = SYNTHETIC_FLAG;
    event
}

fn visible_button(label: &str) -> Button {
    let button = Button::new(label);
    button.widget().set_visible(true).unwrap();
    button
}

fn counter(button: &Button) -> Rc<Cell<u32>> {
    let count = Rc::new(Cell::new(0));
    let observed = Rc::clone(&count);
    button
        .connect_clicked(move |_| observed.set(observed.get() + 1))
        .unwrap();
    count
}

fn text_keymap() -> hex_toolkit::x11_keyboard::X11CoreKeymap {
    let rows: Vec<&[u32]> = KEY_ROWS.iter().map(|row| row.as_slice()).collect();
    keymap(KEY_RETURN, 2, &rows)
}

fn visible_entry(text: &str) -> Entry {
    let entry = Entry::new(text).unwrap();
    entry.widget().set_visible(true).unwrap();
    entry
}

#[test]
fn registrations_are_exact_window_scoped_with_independent_routers_and_weak_targets() {
    let (_connection, first, second) = native();
    let adapter = X11InputAdapter::new();
    let id = adapter.register_window(first, metadata()).unwrap();
    assert!(matches!(
        adapter.register_window(first, metadata()),
        Err(X11InputError::DuplicateWindow)
    ));
    let other = adapter.register_window(second, metadata()).unwrap();
    assert_ne!(id, other);
    for invalid in [
        X11WindowInputMetadata {
            root: 0,
            ..metadata()
        },
        X11WindowInputMetadata {
            primary_button: 0,
            ..metadata()
        },
        X11WindowInputMetadata {
            event_bounds: PixelRect::new(0, 0, 0, 10).unwrap(),
            ..metadata()
        },
    ] {
        assert!(matches!(
            adapter.set_metadata(id, invalid),
            Err(X11InputError::InvalidMetadata)
        ));
    }
    assert!(matches!(
        adapter.set_metadata(
            id,
            X11WindowInputMetadata {
                router_offset_x: i64::MAX,
                ..metadata()
            }
        ),
        Err(X11InputError::CoordinateOverflow)
    ));

    let button = visible_button("plain");
    let clicks = counter(&button);
    let toggle = ToggleButton::new("toggle");
    toggle.widget().set_visible(true).unwrap();
    let switch = Switch::new();
    switch.widget().set_visible(true).unwrap();
    let check = CheckButton::new("check");
    check.widget().set_visible(true).unwrap();
    let leader = RadioButton::new("leader");
    let follower = RadioButton::new_from("follower", &leader).unwrap();
    follower.widget().set_visible(true).unwrap();
    let spin = SpinButton::with_range(0.0, 10.0, 1.0).unwrap();
    spin.widget().set_visible(true).unwrap();
    let button_id = adapter.register_button(id, &button, first_slot()).unwrap();
    let second_router_button = adapter
        .register_button(other, &button, first_slot())
        .unwrap();
    assert_ne!(button_id, second_router_button);
    assert!(
        matches!(click(&adapter, id, first, INSIDE).1, X11InputRoutingOutcome::Routed(InputOutcome::Activated(target)) if target == button_id)
    );
    assert_eq!(clicks.get(), 1);
    assert_eq!(adapter.focused(id).unwrap(), Some(button_id));
    assert_eq!(
        adapter.focused(other).unwrap(),
        None,
        "routers are independent"
    );

    let concrete: [(&dyn Fn() -> bool, hex_toolkit::input::InputTargetId); 4] = [
        (
            &|| toggle.is_active(),
            adapter.register_toggle(id, &toggle, second_slot()).unwrap(),
        ),
        (
            // GtkSwitch activation animates; the toggle lands when the frame clock completes it.
            &|| {
                switch.advance_frame(0).unwrap();
                switch.advance_frame(SWITCH_SETTLED_NS).unwrap();
                switch.is_active()
            },
            adapter.register_switch(id, &switch, second_slot()).unwrap(),
        ),
        (
            &|| check.is_active(),
            adapter.register_check(id, &check, second_slot()).unwrap(),
        ),
        (
            &|| follower.is_active(),
            adapter
                .register_radio(id, &follower, second_slot())
                .unwrap(),
        ),
    ];
    for (index, (active, target)) in concrete.iter().enumerate().rev() {
        assert!(!active(), "{index}");
        let outcome = click(&adapter, id, first, SECOND_SLOT);
        assert!(
            matches!(outcome.1, X11InputRoutingOutcome::Routed(InputOutcome::Activated(routed)) if routed == *target),
            "{index} {outcome:?}"
        );
        assert!(active(), "{index} {outcome:?}");
        assert!(adapter.unregister_target(id, *target).unwrap());
    }
    assert!(!leader.is_active(), "the radio group moved to the follower");
    let spin_id = adapter.register_spin(id, &spin, second_slot()).unwrap();
    assert!(matches!(
        click(&adapter, id, first, SECOND_SLOT).1,
        X11InputRoutingOutcome::Routed(InputOutcome::Ignored | InputOutcome::Cancelled(_))
    ));
    assert_eq!(
        adapter.focused(id).unwrap(),
        Some(spin_id),
        "numeric entries take focus only"
    );
    assert!(matches!(
        adapter.unregister_target(other, spin_id),
        Ok(false)
    ));

    let tree = WidgetTree::new();
    let parent = visible_button("parent");
    let parent_node = tree.insert(parent.widget().clone(), None, 0).unwrap();
    let node = tree
        .insert(button.widget().clone(), Some(parent_node), 0)
        .unwrap();
    adapter
        .attach_hierarchy(id, button_id, &tree, node)
        .unwrap();
    assert!(matches!(
        adapter.attach_hierarchy(id, button_id, &tree, parent_node),
        Err(X11InputError::Router(InputError::HierarchyMismatch))
    ));
    parent.widget().set_sensitive(false).unwrap();
    assert!(matches!(
        click(&adapter, id, first, INSIDE).0,
        X11InputRoutingOutcome::Routed(InputOutcome::Ignored)
    ));
    adapter.detach_hierarchy(id, button_id).unwrap();
    assert!(matches!(
        click(&adapter, id, first, INSIDE).1,
        X11InputRoutingOutcome::Routed(InputOutcome::Activated(_))
    ));
    assert!(matches!(
        adapter.attach_hierarchy(other, button_id, &tree, node),
        Err(X11InputError::UnknownTarget)
    ));

    drop(button);
    assert!(matches!(
        click(&adapter, id, first, INSIDE).0,
        X11InputRoutingOutcome::Routed(InputOutcome::Ignored)
    ));
    assert!(matches!(
        adapter.route_event(
            other,
            first,
            &pointer(first, X11InputKind::ButtonPress, PRIMARY, INSIDE),
            |_| X11KeyAction::Ignore
        ),
        Err(X11InputError::ForeignWindow)
    ));
    assert!(adapter.remove_window(id));
    assert!(!adapter.remove_window(id));
    assert!(matches!(
        adapter.route_event(
            id,
            first,
            &pointer(first, X11InputKind::Motion, 0, INSIDE),
            |_| X11KeyAction::Ignore
        ),
        Err(X11InputError::UnknownWindow)
    ));
    let replacement = adapter.register_window(first, metadata()).unwrap();
    assert_ne!(replacement, id, "registration identities are never reused");
    let foreign_adapter = X11InputAdapter::new();
    assert!(matches!(
        foreign_adapter.focused(replacement),
        Err(X11InputError::UnknownWindow)
    ));
}

#[test]
fn pointer_routing_translates_offsets_and_cancels_capture_for_changed_metadata_or_outside() {
    let (_connection, first, second) = native();
    let adapter = X11InputAdapter::new();
    let id = adapter.register_window(first, metadata()).unwrap();
    let button = visible_button("pointer");
    let clicks = counter(&button);
    let target = adapter.register_button(id, &button, first_slot()).unwrap();
    let route = |event: &X11Event| {
        adapter
            .route_event(id, first, event, |_| X11KeyAction::Ignore)
            .unwrap()
    };
    let press = pointer(first, X11InputKind::ButtonPress, PRIMARY, INSIDE);
    let release = pointer(first, X11InputKind::ButtonRelease, PRIMARY, INSIDE);
    assert_eq!(
        route(&press),
        X11InputRoutingOutcome::Routed(InputOutcome::Captured(target))
    );
    assert_eq!(adapter.captured(id).unwrap(), Some(target));
    assert_eq!(
        route(&pointer(first, X11InputKind::Motion, 0, OUTSIDE)),
        X11InputRoutingOutcome::Routed(InputOutcome::Cancelled(target))
    );
    assert_eq!(
        route(&release),
        X11InputRoutingOutcome::Routed(InputOutcome::Ignored)
    );
    assert_eq!(clicks.get(), 0);

    assert_eq!(
        route(&pointer(first, X11InputKind::ButtonPress, PRIMARY, OUTSIDE)),
        X11InputRoutingOutcome::Ignored(X11InputIgnoreReason::OutsideViewport)
    );
    assert_eq!(
        route(&pointer(
            first,
            X11InputKind::ButtonPress,
            SECONDARY,
            INSIDE
        )),
        X11InputRoutingOutcome::Ignored(X11InputIgnoreReason::UnsupportedButton)
    );
    assert_eq!(
        route(&synthetic(press.clone())),
        X11InputRoutingOutcome::Ignored(X11InputIgnoreReason::SyntheticInput)
    );
    let mut other_root = press.clone();
    if let X11EventKind::Input(input) = &mut other_root.kind {
        input.root = ROOT + 1;
    }
    assert_eq!(
        route(&other_root),
        X11InputRoutingOutcome::Ignored(X11InputIgnoreReason::OtherScreen)
    );
    let mut not_same_screen = press.clone();
    if let X11EventKind::Input(input) = &mut not_same_screen.kind {
        input.same_screen = false;
    }
    assert_eq!(
        route(&not_same_screen),
        X11InputRoutingOutcome::Ignored(X11InputIgnoreReason::OtherScreen)
    );
    assert_eq!(
        route(&pointer(second, X11InputKind::ButtonPress, PRIMARY, INSIDE)),
        X11InputRoutingOutcome::Ignored(X11InputIgnoreReason::OtherWindow)
    );

    assert_eq!(
        route(&press),
        X11InputRoutingOutcome::Routed(InputOutcome::Captured(target))
    );
    adapter
        .set_metadata(
            id,
            X11WindowInputMetadata {
                router_offset_x: OFFSET_X - 40,
                ..metadata()
            },
        )
        .unwrap();
    assert_eq!(
        adapter.captured(id).unwrap(),
        None,
        "changed metadata cancels the press"
    );
    assert_eq!(
        route(&release),
        X11InputRoutingOutcome::Routed(InputOutcome::Ignored)
    );
    assert_eq!(clicks.get(), 0);
    let shifted = pointer(first, X11InputKind::ButtonPress, PRIMARY, SECOND_SLOT);
    assert_eq!(
        route(&shifted),
        X11InputRoutingOutcome::Routed(InputOutcome::Captured(target)),
        "offset applies"
    );
    assert_eq!(
        route(&pointer(
            first,
            X11InputKind::ButtonRelease,
            PRIMARY,
            SECOND_SLOT
        )),
        X11InputRoutingOutcome::Routed(InputOutcome::Activated(target))
    );
    assert_eq!(clicks.get(), 1);

    adapter
        .set_metadata(
            id,
            X11WindowInputMetadata {
                synthetic_input: X11SyntheticInputPolicy::Accept,
                ..metadata()
            },
        )
        .unwrap();
    assert_eq!(
        route(&synthetic(press.clone())),
        X11InputRoutingOutcome::Routed(InputOutcome::Captured(target))
    );
    assert_eq!(adapter.cancel_local_capture(id).unwrap(), Some(target));
    assert_eq!(adapter.cancel_local_capture(id).unwrap(), None);
    assert_eq!(
        adapter.focused(id).unwrap(),
        Some(target),
        "cancelling keeps local focus"
    );
    adapter
        .set_metadata(
            id,
            X11WindowInputMetadata {
                eligible: false,
                ..metadata()
            },
        )
        .unwrap();
    assert_eq!(adapter.focused(id).unwrap(), None);
    assert_eq!(
        route(&press),
        X11InputRoutingOutcome::Ignored(X11InputIgnoreReason::IneligibleWindow)
    );
    assert!(matches!(
        adapter.set_local_focus(id, Some(target)),
        Err(X11InputError::Router(_))
    ));
    adapter.set_metadata(id, metadata()).unwrap();
    assert!(adapter.set_local_focus(id, Some(target)).unwrap());
    adapter
        .set_target_bounds(id, target, slot(150, 0, 10, 10))
        .unwrap();
    assert_eq!(
        route(&press),
        X11InputRoutingOutcome::Routed(InputOutcome::Ignored)
    );
    assert!(matches!(
        adapter.set_target_bounds(id, target, first_slot()),
        Ok(())
    ));
    assert!(matches!(
        adapter
            .set_target_bounds(id, target, first_slot())
            .and(adapter.unregister_target(id, target)),
        Ok(true)
    ));
    assert!(matches!(
        adapter.set_target_bounds(id, target, first_slot()),
        Err(X11InputError::UnknownTarget)
    ));
    assert!(matches!(
        adapter.set_local_focus(id, Some(target)),
        Err(X11InputError::UnknownTarget)
    ));
}

#[test]
fn key_routing_runs_the_mapper_once_and_rechecks_registration_after_reentry() {
    let (_connection, first, second) = native();
    let adapter = X11InputAdapter::new();
    let id = adapter.register_window(first, metadata()).unwrap();
    let ok = visible_button("ok");
    let cancel = visible_button("cancel");
    let ok_clicks = counter(&ok);
    let ok_id = adapter.register_button(id, &ok, first_slot()).unwrap();
    let cancel_id = adapter.register_button(id, &cancel, second_slot()).unwrap();
    let press = key(first, ROOT, true, KEY_RETURN, 0);
    let calls = Cell::new(0);
    let mapped = |action| {
        calls.set(calls.get() + 1);
        action
    };
    assert_eq!(
        adapter
            .route_event(id, first, &press, |_| mapped(X11KeyAction::Activate(
                ActivationKey::Enter
            )))
            .unwrap(),
        X11InputRoutingOutcome::Routed(InputOutcome::Ignored),
        "no local focus yet"
    );
    assert_eq!(
        adapter
            .route_event(id, first, &press, |_| mapped(X11KeyAction::Traverse(
                FocusDirection::Forward
            )))
            .unwrap(),
        X11InputRoutingOutcome::Traversed(Some(ok_id))
    );
    assert_eq!(
        adapter
            .route_event(id, first, &press, |_| mapped(X11KeyAction::Activate(
                ActivationKey::Enter
            )))
            .unwrap(),
        X11InputRoutingOutcome::Routed(InputOutcome::Activated(ok_id))
    );
    assert_eq!(ok_clicks.get(), 1);
    assert_eq!(calls.get(), 3, "one mapping per accepted key event");
    assert_eq!(
        adapter
            .route_event(id, first, &press, |_| X11KeyAction::Traverse(
                FocusDirection::Backward
            ))
            .unwrap(),
        X11InputRoutingOutcome::Traversed(Some(cancel_id))
    );
    assert_eq!(
        adapter
            .route_event(id, first, &press, |_| X11KeyAction::Ignore)
            .unwrap(),
        X11InputRoutingOutcome::Ignored(X11InputIgnoreReason::UnmappedKey)
    );
    assert_eq!(
        adapter
            .route_event(id, first, &synthetic(press.clone()), |_| panic!(
                "synthetic input is never mapped"
            ))
            .unwrap(),
        X11InputRoutingOutcome::Ignored(X11InputIgnoreReason::SyntheticInput)
    );
    let ineligible = adapter
        .route_event(id, first, &press, |_| {
            adapter
                .set_metadata(
                    id,
                    X11WindowInputMetadata {
                        eligible: false,
                        ..metadata()
                    },
                )
                .unwrap();
            X11KeyAction::Activate(ActivationKey::Enter)
        })
        .unwrap();
    assert_eq!(
        ineligible,
        X11InputRoutingOutcome::Ignored(X11InputIgnoreReason::IneligibleWindow)
    );
    assert_eq!(ok_clicks.get(), 1);
    adapter.set_metadata(id, metadata()).unwrap();
    let removed = adapter.route_event(id, first, &press, |_| {
        adapter.remove_window(id);
        X11KeyAction::Activate(ActivationKey::Enter)
    });
    assert!(matches!(removed, Err(X11InputError::UnknownWindow)));

    let id = adapter.register_window(first, metadata()).unwrap();
    let ok_id = adapter.register_button(id, &ok, first_slot()).unwrap();
    adapter.set_local_focus(id, Some(ok_id)).unwrap();
    let mut mapper =
        X11KeyboardMapper::new(first, ROOT, text_keymap(), X11CoreKeyPolicy::default()).unwrap();
    let genuine = X11KeyReleaseDisposition::Genuine;
    assert_eq!(
        adapter
            .route_with_keyboard(id, first, &press, &mut mapper, genuine)
            .unwrap(),
        X11InputRoutingOutcome::Routed(InputOutcome::Activated(ok_id))
    );
    assert_eq!(ok_clicks.get(), 2);
    adapter
        .route_with_keyboard(
            id,
            first,
            &key(first, ROOT, false, KEY_RETURN, 0),
            &mut mapper,
            genuine,
        )
        .unwrap();
    adapter
        .route_with_keyboard(
            id,
            first,
            &key(first, ROOT, true, KEY_SPACE, 0),
            &mut mapper,
            genuine,
        )
        .unwrap();
    let focus_out = X11Event {
        sequence: Some(1),
        synthetic: false,
        kind: X11EventKind::Focus {
            window: first.id(),
            focused: false,
            detail: 3,
            mode: 0,
        },
    };
    assert!(matches!(
        adapter
            .route_with_keyboard(id, first, &focus_out, &mut mapper, genuine)
            .unwrap(),
        X11InputRoutingOutcome::Focus {
            focused: false,
            detail: 3,
            mode: 0
        }
    ));
    assert_eq!(
        adapter
            .route_with_keyboard(
                id,
                first,
                &key(first, ROOT, false, KEY_SPACE, 0),
                &mut mapper,
                genuine
            )
            .unwrap(),
        X11InputRoutingOutcome::Ignored(X11InputIgnoreReason::UnmappedKey),
        "genuine focus loss retired the held Space"
    );
    assert_eq!(ok_clicks.get(), 2);
    let mapping = X11Event {
        sequence: Some(1),
        synthetic: false,
        kind: X11EventKind::MappingChanged(X11MappingChange {
            kind: X11MappingKind::Keyboard,
            first_keycode: KEY_RETURN,
            count: 1,
        }),
    };
    assert!(matches!(
        adapter
            .route_with_keyboard(id, first, &mapping, &mut mapper, genuine)
            .unwrap(),
        X11InputRoutingOutcome::MappingChanged(_)
    ));
    assert!(!mapper.validity().keymap_current);
    assert_eq!(
        adapter
            .route_with_keyboard(id, first, &press, &mut mapper, genuine)
            .unwrap(),
        X11InputRoutingOutcome::Ignored(X11InputIgnoreReason::UnmappedKey)
    );
    let mut foreign =
        X11KeyboardMapper::new(second, ROOT, text_keymap(), X11CoreKeyPolicy::default()).unwrap();
    assert!(matches!(
        adapter.route_with_keyboard(id, first, &press, &mut foreign, genuine),
        Err(X11InputError::Keyboard(X11KeyboardError::ForeignWindow))
    ));
}

#[test]
fn native_observations_stay_distinct_and_only_genuine_destroy_removes_registration() {
    let (mut connection, first, second) = native();
    let adapter = X11InputAdapter::new();
    let id = adapter.register_window(first, metadata()).unwrap();
    let route = |event: &X11Event| {
        adapter
            .route_event(id, first, event, |_| X11KeyAction::Ignore)
            .unwrap()
    };
    let event = |kind| X11Event {
        sequence: Some(2),
        synthetic: false,
        kind,
    };
    let geometry = X11WindowGeometry {
        x: -3,
        y: 4,
        width: 50,
        height: 60,
    };
    assert_eq!(
        route(&event(X11EventKind::Expose {
            window: first.id(),
            x: 1,
            y: 2,
            width: 3,
            height: 4,
            remaining: 5
        })),
        X11InputRoutingOutcome::Expose {
            rectangle: PixelRect::new(1, 2, 3, 4).unwrap(),
            remaining: 5
        }
    );
    assert_eq!(
        route(&event(X11EventKind::Configure {
            event_window: first.id(),
            window: first.id(),
            above_sibling: 0,
            geometry,
            border_width: 2,
            override_redirect: true
        })),
        X11InputRoutingOutcome::Configure {
            geometry,
            border_width: 2,
            override_redirect: true
        }
    );
    assert_eq!(
        route(&event(X11EventKind::Map {
            event_window: first.id(),
            window: first.id(),
            override_redirect: false
        })),
        X11InputRoutingOutcome::Mapped {
            override_redirect: false
        }
    );
    assert_eq!(
        route(&event(X11EventKind::Unmap {
            event_window: first.id(),
            window: first.id(),
            from_configure: true
        })),
        X11InputRoutingOutcome::Unmapped {
            from_configure: true
        }
    );
    assert_eq!(
        route(&event(X11EventKind::CloseRequested {
            window: first,
            time_ms: 77
        })),
        X11InputRoutingOutcome::CloseRequested { time_ms: 77 }
    );
    assert_eq!(
        route(&event(X11EventKind::TakeFocusRequested {
            window: first,
            time_ms: 0
        })),
        X11InputRoutingOutcome::TakeFocusRequested { time_ms: 0 }
    );
    assert_eq!(
        route(&event(X11EventKind::CloseRequested {
            window: second,
            time_ms: 77
        })),
        X11InputRoutingOutcome::Ignored(X11InputIgnoreReason::OtherWindow)
    );
    assert_eq!(
        route(&event(X11EventKind::Expose {
            window: second.id(),
            x: 0,
            y: 0,
            width: 1,
            height: 1,
            remaining: 0
        })),
        X11InputRoutingOutcome::Ignored(X11InputIgnoreReason::OtherWindow)
    );
    assert_eq!(
        route(&event(X11EventKind::PropertyChanged {
            window: first.id(),
            atom: 1,
            time_ms: 0,
            state: X11PropertyState::NewValue
        })),
        X11InputRoutingOutcome::Ignored(X11InputIgnoreReason::UnsupportedEvent)
    );
    let change = X11MappingChange {
        kind: X11MappingKind::Pointer,
        first_keycode: 0,
        count: 0,
    };
    assert_eq!(
        route(&event(X11EventKind::MappingChanged(change))),
        X11InputRoutingOutcome::MappingChanged(change)
    );
    let destroy = event(X11EventKind::Destroy {
        event_window: first.id(),
        window: first.id(),
    });
    assert_eq!(
        route(&synthetic(destroy.clone())),
        X11InputRoutingOutcome::Destroyed {
            registration_removed: false
        }
    );
    assert!(adapter.focused(id).is_ok());
    assert_eq!(
        route(&destroy),
        X11InputRoutingOutcome::Destroyed {
            registration_removed: true
        }
    );
    assert!(matches!(
        adapter.focused(id),
        Err(X11InputError::UnknownWindow)
    ));
    connection.destroy_window(first).unwrap();
}

#[test]
fn text_routes_commit_only_to_the_expected_focused_entry_and_keep_gates() {
    let (_connection, first, second) = native();
    let adapter = X11InputAdapter::new();
    let id = adapter.register_window(first, metadata()).unwrap();
    let entry = visible_entry("ab");
    let other = visible_entry("");
    let entry_id = adapter.register_entry(id, &entry, first_slot()).unwrap();
    let other_id = adapter.register_entry(id, &other, second_slot()).unwrap();
    adapter.set_local_focus(id, Some(entry_id)).unwrap();
    entry.editable().set_position(Some(2));
    adapter
        .text_action(id, first, entry_id, InputTextAction::Commit("cd"))
        .unwrap();
    assert_eq!(entry.get_text().unwrap(), "abcd");
    assert!(matches!(
        adapter.text_action(id, first, other_id, InputTextAction::Commit("x")),
        Err(X11InputError::Router(InputError::FocusChanged))
    ));
    assert!(matches!(
        adapter.text_action(id, second, entry_id, InputTextAction::Commit("x")),
        Err(X11InputError::ForeignWindow)
    ));
    let press = key(first, ROOT, true, KEY_H, 0);
    assert_eq!(
        adapter
            .route_key_text(id, first, &press, entry_id, |_| Some(
                InputTextAction::Commit("!")
            ))
            .unwrap(),
        X11TextRoutingOutcome::Routed(Ok(()))
    );
    assert_eq!(entry.get_text().unwrap(), "abcd!");
    assert_eq!(
        adapter
            .route_key_text(
                id,
                first,
                &key(first, ROOT, false, KEY_H, 0),
                entry_id,
                |_| panic!("release")
            )
            .unwrap(),
        X11TextRoutingOutcome::NotKeyPress
    );
    assert_eq!(
        adapter
            .route_key_text(id, first, &press, entry_id, |_| None)
            .unwrap(),
        X11TextRoutingOutcome::UnmappedKey
    );
    assert_eq!(
        adapter
            .route_key_text(id, first, &press, other_id, |_| panic!("stale focus"))
            .unwrap(),
        X11TextRoutingOutcome::Routed(Err(InputError::FocusChanged))
    );
    assert_eq!(
        adapter
            .route_key_text(id, first, &synthetic(press.clone()), entry_id, |_| panic!(
                "synthetic"
            ))
            .unwrap(),
        X11TextRoutingOutcome::Ignored(X11InputIgnoreReason::SyntheticInput)
    );
    let reentrant = adapter
        .route_key_text(id, first, &press, entry_id, |_| {
            adapter
                .set_metadata(
                    id,
                    X11WindowInputMetadata {
                        eligible: false,
                        ..metadata()
                    },
                )
                .unwrap();
            Some(InputTextAction::Commit("?"))
        })
        .unwrap();
    assert_eq!(
        reentrant,
        X11TextRoutingOutcome::Ignored(X11InputIgnoreReason::IneligibleWindow)
    );
    assert_eq!(
        entry.get_text().unwrap(),
        "abcd!",
        "gates rechecked after mapping"
    );
    assert!(matches!(
        adapter.text_action(id, first, entry_id, InputTextAction::Commit("x")),
        Err(X11InputError::Router(InputError::UnavailableTarget))
    ));
    adapter.set_metadata(id, metadata()).unwrap();
    adapter.set_local_focus(id, Some(entry_id)).unwrap();
    assert!(adapter.unregister_target(id, other_id).unwrap());
    assert!(matches!(
        adapter.route_key_text(id, first, &press, other_id, |_| None),
        Err(X11InputError::UnknownTarget)
    ));

    let label = Label::new("selectable text");
    label.widget().set_visible(true).unwrap();
    label.set_selectable(true).unwrap();
    let label_id = adapter.register_label(id, &label, second_slot()).unwrap();
    adapter.set_local_focus(id, Some(label_id)).unwrap();
    assert!(matches!(
        adapter.text_action(id, first, label_id, InputTextAction::Commit("no")),
        Err(X11InputError::Router(InputError::NotTextTarget))
    ));
    label.select_region(0, 10).unwrap();
    assert_eq!(
        adapter.label_copy(id, first, label_id).unwrap().as_deref(),
        Some("selectable")
    );
    adapter
        .text_action(id, first, label_id, InputTextAction::SelectAll)
        .unwrap();
    assert_eq!(
        adapter.label_copy(id, first, label_id).unwrap().as_deref(),
        Some("selectable text")
    );
    assert!(matches!(
        adapter.label_copy(id, first, entry_id),
        Err(X11InputError::Router(InputError::FocusChanged))
    ));
    assert!(matches!(
        adapter.label_copy(id, second, label_id),
        Err(X11InputError::ForeignWindow)
    ));

    adapter.set_local_focus(id, Some(entry_id)).unwrap();
    entry.editable().select_region(0, Some(2));
    adapter
        .entry_clipboard(id, first, entry_id, EntryClipboardKind::Cut)
        .unwrap();
    assert_eq!(entry.get_text().unwrap(), "cd!");
    adapter
        .entry_clipboard(id, first, entry_id, EntryClipboardKind::Copy)
        .unwrap();
    assert_eq!(entry.get_text().unwrap(), "cd!");
    assert!(matches!(
        adapter.entry_clipboard(id, first, label_id, EntryClipboardKind::Copy),
        Err(X11InputError::Router(InputError::FocusChanged))
    ));
    assert!(matches!(
        adapter.entry_clipboard(id, second, entry_id, EntryClipboardKind::Cut),
        Err(X11InputError::ForeignWindow)
    ));
    adapter
        .text_action(id, first, entry_id, InputTextAction::ToggleOverwrite)
        .unwrap();
    assert!(entry.overwrite_mode());
}

#[test]
fn core_text_routing_edits_the_focused_entry_and_runs_both_select_all_stages() {
    let (_connection, first, _second) = native();
    let adapter = X11InputAdapter::new();
    let id = adapter.register_window(first, metadata()).unwrap();
    let entry = visible_entry("");
    let entry_id = adapter.register_entry(id, &entry, first_slot()).unwrap();
    let mut mapper =
        X11TextKeyboardMapper::new(first, ROOT, text_keymap(), X11CoreTextPolicy::default())
            .unwrap();
    let genuine = X11KeyReleaseDisposition::Genuine;
    let mut stroke = |keycode: u8, state: u16| {
        let pressed = adapter
            .route_with_text_keyboard(
                id,
                first,
                &key(first, ROOT, true, keycode, state),
                &mut mapper,
                genuine,
            )
            .unwrap();
        let released = adapter
            .route_with_text_keyboard(
                id,
                first,
                &key(first, ROOT, false, keycode, state),
                &mut mapper,
                genuine,
            )
            .unwrap();
        assert_eq!(released, X11CoreTextRoutingOutcome::MappedWithoutCommand);
        pressed
    };
    assert_eq!(
        stroke(KEY_H, 0),
        X11CoreTextRoutingOutcome::MappedWithoutCommand,
        "no focus"
    );
    assert_eq!(entry.get_text().unwrap(), "");
    adapter.set_local_focus(id, Some(entry_id)).unwrap();
    assert_eq!(stroke(KEY_H, 0), X11CoreTextRoutingOutcome::Edited(Ok(())));
    assert_eq!(stroke(KEY_I, 1), X11CoreTextRoutingOutcome::Edited(Ok(())));
    assert_eq!(stroke(KEY_A, 0), X11CoreTextRoutingOutcome::Edited(Ok(())));
    assert_eq!(entry.get_text().unwrap(), "hIa");
    assert_eq!(
        stroke(KEY_BACKSPACE, 0),
        X11CoreTextRoutingOutcome::Edited(Ok(()))
    );
    assert_eq!(entry.get_text().unwrap(), "hI");
    assert_eq!(
        stroke(KEY_A, CONTROL),
        X11CoreTextRoutingOutcome::MappedWithoutCommand
    );
    mapper.set_selection_shortcuts(true);
    let mut stroke = |keycode: u8, state: u16| {
        let pressed = adapter
            .route_with_text_keyboard(
                id,
                first,
                &key(first, ROOT, true, keycode, state),
                &mut mapper,
                genuine,
            )
            .unwrap();
        adapter
            .route_with_text_keyboard(
                id,
                first,
                &key(first, ROOT, false, keycode, state),
                &mut mapper,
                genuine,
            )
            .unwrap();
        pressed
    };
    assert_eq!(
        stroke(KEY_A, CONTROL),
        X11CoreTextRoutingOutcome::Edited(Ok(()))
    );
    let selection = entry.editable().get_selection_bounds();
    assert!(selection.selected);
    assert_eq!((selection.bounds.start, selection.bounds.end), (0, 2));
    assert_eq!(
        (selection.anchor, selection.cursor),
        (0, 2),
        "start stage then extending end stage"
    );
    assert_eq!(stroke(KEY_H, 0), X11CoreTextRoutingOutcome::Edited(Ok(())));
    assert_eq!(
        entry.get_text().unwrap(),
        "h",
        "typing replaced the selection"
    );

    let mut other_root = key(first, ROOT, true, KEY_I, 0);
    if let X11EventKind::Input(input) = &mut other_root.kind {
        input.root = ROOT + 1;
    }
    assert_eq!(
        adapter
            .route_with_text_keyboard(id, first, &other_root, &mut mapper, genuine)
            .unwrap(),
        X11CoreTextRoutingOutcome::Ignored(X11InputIgnoreReason::OtherScreen)
    );
    assert_eq!(
        adapter
            .route_with_text_keyboard(
                id,
                first,
                &key(first, ROOT, true, KEY_I, 0),
                &mut mapper,
                genuine
            )
            .unwrap(),
        X11CoreTextRoutingOutcome::Edited(Ok(())),
        "the gated event never reached the mapper's held state"
    );
    let expose = X11Event {
        sequence: Some(1),
        synthetic: false,
        kind: X11EventKind::Expose {
            window: first.id(),
            x: 0,
            y: 0,
            width: 2,
            height: 2,
            remaining: 0,
        },
    };
    assert!(matches!(
        adapter
            .route_with_text_keyboard(id, first, &expose, &mut mapper, genuine)
            .unwrap(),
        X11CoreTextRoutingOutcome::Observation(X11InputRoutingOutcome::Expose { .. })
    ));
    adapter
        .set_metadata(
            id,
            X11WindowInputMetadata {
                eligible: false,
                ..metadata()
            },
        )
        .unwrap();
    assert_eq!(
        adapter
            .route_with_text_keyboard(
                id,
                first,
                &key(first, ROOT, true, KEY_H, 0),
                &mut mapper,
                genuine
            )
            .unwrap(),
        X11CoreTextRoutingOutcome::Ignored(X11InputIgnoreReason::IneligibleWindow)
    );
    assert_eq!(entry.get_text().unwrap(), "hi");
}

#[test]
fn wheel_policy_admission_and_gates_dispatch_one_step_to_the_newest_covering_controller() {
    assert!(matches!(
        X11WheelButtons::new(Some(0), None, None, None),
        Err(X11InputError::InvalidWheelPolicy)
    ));
    assert!(matches!(
        X11WheelButtons::new(Some(4), Some(4), None, None),
        Err(X11InputError::InvalidWheelPolicy)
    ));
    let disabled = X11WheelButtons::new(None, None, None, None).unwrap();
    assert_eq!(disabled.buttons(), [None; 4]);
    assert_eq!(
        X11WheelButtons::default().buttons(),
        [Some(4), Some(5), Some(6), Some(7)]
    );
    let (_connection, first, second) = native();
    let adapter = X11InputAdapter::new();
    let id = adapter.register_window(first, metadata()).unwrap();
    let wheel_press = |button, at| pointer(first, X11InputKind::ButtonPress, button, at);
    let route = |event: &X11Event| match adapter
        .route_wheel_event(id, first, event, TIMESTAMP_NS)
        .unwrap()
    {
        X11WheelRoutingOutcome::Routed { target, result } => Ok((target, result)),
        X11WheelRoutingOutcome::Ignored(reason) => Err(reason),
    };
    assert_eq!(
        route(&wheel_press(WHEEL_UP, INSIDE)).unwrap_err(),
        X11WheelIgnoreReason::NoPolicy
    );
    assert!(matches!(
        adapter.set_wheel_buttons(
            id,
            X11WheelButtons::new(Some(PRIMARY), None, None, None).ok()
        ),
        Err(X11InputError::InvalidWheelPolicy)
    ));
    assert!(
        adapter
            .set_wheel_buttons(id, Some(X11WheelButtons::default()))
            .unwrap()
    );
    assert!(
        !adapter
            .set_wheel_buttons(id, Some(X11WheelButtons::default()))
            .unwrap()
    );
    assert!(matches!(
        adapter.set_metadata(
            id,
            X11WindowInputMetadata {
                primary_button: WHEEL_DOWN,
                ..metadata()
            }
        ),
        Err(X11InputError::InvalidWheelPolicy)
    ));
    assert_eq!(
        route(&wheel_press(WHEEL_UP, INSIDE)).unwrap_err(),
        X11WheelIgnoreReason::NoTarget
    );

    let lower_widget = visible_button("lower");
    let upper_widget = visible_button("upper");
    let lower =
        ScrollEventController::new(lower_widget.widget(), ScrollEventFlags::VERTICAL).unwrap();
    let upper =
        ScrollEventController::new(upper_widget.widget(), ScrollEventFlags::VERTICAL).unwrap();
    let deltas = Rc::new(Cell::new((0u32, 0u32)));
    for (controller, upper_side) in [(&lower, false), (&upper, true)] {
        let deltas = Rc::clone(&deltas);
        controller.connect_scroll(move |delta| {
            let (low, high) = deltas.get();
            assert!(delta.dy != 0.0);
            deltas.set(if upper_side {
                (low, high + 1)
            } else {
                (low + 1, high)
            });
        });
    }
    let lower_id = adapter
        .register_scroll(id, &lower, slot(0, 0, 200, 100))
        .unwrap();
    let upper_id = adapter.register_scroll(id, &upper, first_slot()).unwrap();
    assert_ne!(lower_id, upper_id);
    let (target, result) = route(&wheel_press(WHEEL_DOWN, INSIDE)).unwrap();
    assert_eq!((target, result), (upper_id, Ok(true)));
    assert_eq!(deltas.get(), (0, 1));
    assert_eq!(
        route(&pointer(
            first,
            X11InputKind::ButtonRelease,
            WHEEL_DOWN,
            INSIDE
        ))
        .unwrap_err(),
        X11WheelIgnoreReason::NotWheelPress
    );
    assert_eq!(deltas.get(), (0, 1), "releases never step twice");
    let (target, _) = route(&wheel_press(WHEEL_UP, SECOND_SLOT)).unwrap();
    assert_eq!(target, lower_id);
    assert_eq!(
        route(&wheel_press(WHEEL_UP, OUTSIDE)).unwrap_err(),
        X11WheelIgnoreReason::Input(X11InputIgnoreReason::OutsideViewport)
    );
    assert_eq!(
        route(&synthetic(wheel_press(WHEEL_UP, INSIDE))).unwrap_err(),
        X11WheelIgnoreReason::Input(X11InputIgnoreReason::SyntheticInput)
    );
    assert_eq!(
        route(&wheel_press(9, INSIDE)).unwrap_err(),
        X11WheelIgnoreReason::NotWheelPress
    );
    upper_widget.widget().set_sensitive(false).unwrap();
    assert_eq!(
        route(&wheel_press(WHEEL_UP, INSIDE)).unwrap().0,
        lower_id,
        "insensitive regions are skipped"
    );
    upper_widget.widget().set_sensitive(true).unwrap();
    adapter
        .set_scroll_bounds(id, upper_id, slot(150, 0, 10, 10))
        .unwrap();
    assert_eq!(route(&wheel_press(WHEEL_UP, INSIDE)).unwrap().0, lower_id);
    assert!(adapter.unregister_scroll(id, lower_id).unwrap());
    assert!(!adapter.unregister_scroll(id, lower_id).unwrap());
    assert!(matches!(
        adapter.set_scroll_bounds(id, lower_id, first_slot()),
        Err(X11InputError::UnknownScrollTarget)
    ));
    assert_eq!(
        route(&wheel_press(WHEEL_UP, INSIDE)).unwrap_err(),
        X11WheelIgnoreReason::NoTarget
    );
    adapter
        .set_scroll_bounds(id, upper_id, first_slot())
        .unwrap();
    drop(upper);
    assert_eq!(
        route(&wheel_press(WHEEL_UP, INSIDE)).unwrap_err(),
        X11WheelIgnoreReason::NoTarget,
        "dead controllers are skipped"
    );

    let button = visible_button("click");
    let clicks = counter(&button);
    adapter.register_button(id, &button, second_slot()).unwrap();
    let combined = |event: &X11Event| {
        adapter
            .route_with_wheel(id, first, event, TIMESTAMP_NS, |_| X11KeyAction::Ignore)
            .unwrap()
    };
    assert!(matches!(
        combined(&wheel_press(WHEEL_UP, SECOND_SLOT)),
        X11PointerRoutingOutcome::Wheel(_)
    ));
    assert!(matches!(
        combined(&pointer(
            first,
            X11InputKind::ButtonPress,
            PRIMARY,
            SECOND_SLOT
        )),
        X11PointerRoutingOutcome::Input(X11InputRoutingOutcome::Routed(InputOutcome::Captured(_)))
    ));
    combined(&pointer(
        first,
        X11InputKind::ButtonRelease,
        PRIMARY,
        SECOND_SLOT,
    ));
    assert_eq!(clicks.get(), 1);
    assert!(adapter.set_wheel_buttons(id, None).unwrap());
    assert!(matches!(
        combined(&wheel_press(WHEEL_UP, SECOND_SLOT)),
        X11PointerRoutingOutcome::Input(X11InputRoutingOutcome::Ignored(
            X11InputIgnoreReason::UnsupportedButton
        ))
    ));
    assert!(matches!(
        adapter.route_wheel_event(id, second, &wheel_press(WHEEL_UP, INSIDE), TIMESTAMP_NS),
        Err(X11InputError::ForeignWindow)
    ));
}
