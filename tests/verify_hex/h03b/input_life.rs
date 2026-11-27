//! Module: hex_toolkit.tests.verify_hex.h03b.input_life
//! Purpose: Prove X11 input adapter lifecycles: held-key retirement on genuine focus loss,
//! unmap, destroy and ineligibility; text, label and clipboard routes after unregistration,
//! widget destruction and window removal; wheel targets after controller loss.
//! Created: 2026-11-25
//! Architecture: Native tokens come from Xvfb windows; core events are synthesized with exact
//! fields so each gate is exercised deliberately. Keymaps are exact synthetic replies.

use crate::hex_h03b_support::{connect, input_event, key, keymap, window};
use hex_toolkit::entry::{Entry, EntryClipboardKind};
use hex_toolkit::input::{InputError, InputOutcome, InputTextAction};
use hex_toolkit::scroll_event::{ScrollEventController, ScrollEventFlags};
use hex_toolkit::x11::{X11Event, X11EventKind, X11EventMask, X11InputKind, X11Window};
use hex_toolkit::x11_input::{
    X11CoreTextRoutingOutcome, X11InputAdapter, X11InputError, X11InputIgnoreReason,
    X11InputRoutingOutcome, X11KeyAction, X11SyntheticInputPolicy, X11TextRoutingOutcome,
    X11WheelButtons, X11WheelIgnoreReason, X11WheelRoutingOutcome, X11WindowInputMetadata,
};
use hex_toolkit::x11_keyboard::{
    X11CoreKeyPolicy, X11CoreTextPolicy, X11KeyReleaseDisposition, X11KeyboardMapper,
    X11TextKeyboardMapper,
};
use hex_toolkit::{Button, Label, PixelRect};
use std::cell::Cell;
use std::rc::Rc;

const ROOT: u32 = 0x0000_0666;
const KEY_RETURN: u8 = 10;
const KEY_SPACE: u8 = 12;
const KEY_A: u8 = 13;
const KEY_ROWS: [[u32; 2]; 4] = [[0xff0d, 0], [0xff09, 0xfe20], [0x0020, 0], [0x0061, 0x0041]];
const WHEEL_DOWN: u8 = 5;
const INSIDE: (i16, i16) = (20, 15);
const GENUINE: X11KeyReleaseDisposition = X11KeyReleaseDisposition::Genuine;
const TIMESTAMP_NS: u64 = 1_000;

fn metadata() -> X11WindowInputMetadata {
    X11WindowInputMetadata {
        root: ROOT,
        eligible: true,
        event_bounds: PixelRect::new(0, 0, 200, 100).unwrap(),
        router_offset_x: 0,
        router_offset_y: 0,
        primary_button: 1,
        synthetic_input: X11SyntheticInputPolicy::Reject,
    }
}

fn slot() -> PixelRect {
    PixelRect::new(10, 10, 60, 20).unwrap()
}

fn text_keymap() -> hex_toolkit::x11_keyboard::X11CoreKeymap {
    let rows: Vec<&[u32]> = KEY_ROWS.iter().map(|row| row.as_slice()).collect();
    keymap(KEY_RETURN, 2, &rows)
}

fn event(kind: X11EventKind, synthetic: bool) -> X11Event {
    X11Event {
        sequence: Some(3),
        synthetic,
        kind,
    }
}

fn focus_out(window: X11Window) -> X11EventKind {
    X11EventKind::Focus {
        window: window.id(),
        focused: false,
        detail: 3,
        mode: 0,
    }
}

fn visible_entry() -> Entry {
    let entry = Entry::new("").unwrap();
    entry.widget().set_visible(true).unwrap();
    entry
}

#[test]
fn held_text_keys_retire_on_genuine_focus_loss_unmap_and_ineligibility_only() {
    let mut connection = connect();
    let native = window(&mut connection, X11EventMask::DEFAULT);
    let adapter = X11InputAdapter::new();
    let id = adapter.register_window(native, metadata()).unwrap();
    let entry = visible_entry();
    let target = adapter.register_entry(id, &entry, slot()).unwrap();
    adapter.set_local_focus(id, Some(target)).unwrap();
    let mut mapper =
        X11TextKeyboardMapper::new(native, ROOT, text_keymap(), X11CoreTextPolicy::default())
            .unwrap();
    let press = |adapter: &X11InputAdapter, mapper: &mut X11TextKeyboardMapper| {
        adapter
            .route_with_text_keyboard(
                id,
                native,
                &key(native, ROOT, true, KEY_A, 0),
                mapper,
                GENUINE,
            )
            .unwrap()
    };
    let edited = X11CoreTextRoutingOutcome::Edited(Ok(()));
    let held = X11CoreTextRoutingOutcome::MappedWithoutCommand;
    assert_eq!(press(&adapter, &mut mapper), edited);
    assert_eq!(
        press(&adapter, &mut mapper),
        held,
        "a held key repeats nothing by default"
    );
    let synthetic_out = event(focus_out(native), true);
    assert!(matches!(
        adapter
            .route_with_text_keyboard(id, native, &synthetic_out, &mut mapper, GENUINE)
            .unwrap(),
        X11CoreTextRoutingOutcome::Observation(_)
    ));
    assert_eq!(
        press(&adapter, &mut mapper),
        held,
        "synthetic focus loss keeps held keys"
    );
    let genuine_out = event(focus_out(native), false);
    assert!(matches!(
        adapter
            .route_with_text_keyboard(id, native, &genuine_out, &mut mapper, GENUINE)
            .unwrap(),
        X11CoreTextRoutingOutcome::Observation(X11InputRoutingOutcome::Focus {
            focused: false,
            ..
        })
    ));
    assert_eq!(
        press(&adapter, &mut mapper),
        edited,
        "genuine focus loss retired the held key"
    );
    let other_window = event(
        focus_out(window(&mut connection, X11EventMask::DEFAULT)),
        false,
    );
    adapter
        .route_with_text_keyboard(id, native, &other_window, &mut mapper, GENUINE)
        .unwrap();
    assert_eq!(
        press(&adapter, &mut mapper),
        held,
        "another window's focus loss is not ours"
    );
    let unmap = event(
        X11EventKind::Unmap {
            event_window: native.id(),
            window: native.id(),
            from_configure: false,
        },
        false,
    );
    assert!(matches!(
        adapter
            .route_with_text_keyboard(id, native, &unmap, &mut mapper, GENUINE)
            .unwrap(),
        X11CoreTextRoutingOutcome::Observation(X11InputRoutingOutcome::Unmapped {
            from_configure: false
        })
    ));
    assert_eq!(
        press(&adapter, &mut mapper),
        edited,
        "unmap retired the held key"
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
    assert_eq!(
        press(&adapter, &mut mapper),
        X11CoreTextRoutingOutcome::Ignored(X11InputIgnoreReason::IneligibleWindow)
    );
    assert_eq!(
        adapter.focused(id).unwrap(),
        None,
        "ineligibility clears local focus"
    );
    adapter.set_metadata(id, metadata()).unwrap();
    adapter.set_local_focus(id, Some(target)).unwrap();
    assert_eq!(
        press(&adapter, &mut mapper),
        edited,
        "ineligibility retired the held key"
    );
    assert_eq!(entry.get_text().unwrap(), "aaaa");

    let destroy = event(
        X11EventKind::Destroy {
            event_window: native.id(),
            window: native.id(),
        },
        false,
    );
    assert!(matches!(
        adapter
            .route_with_text_keyboard(id, native, &destroy, &mut mapper, GENUINE)
            .unwrap(),
        X11CoreTextRoutingOutcome::Observation(X11InputRoutingOutcome::Destroyed {
            registration_removed: true
        })
    ));
    assert!(matches!(
        adapter.route_with_text_keyboard(
            id,
            native,
            &key(native, ROOT, true, KEY_A, 0),
            &mut mapper,
            GENUINE
        ),
        Err(X11InputError::UnknownWindow)
    ));
    assert_eq!(
        entry.get_text().unwrap(),
        "aaaa",
        "nothing routes after genuine destruction"
    );
    assert!(
        !adapter.remove_window(id),
        "the registration is already gone"
    );
}

#[test]
fn action_mapper_space_release_needs_the_held_press_to_survive() {
    let mut connection = connect();
    let native = window(&mut connection, X11EventMask::DEFAULT);
    let adapter = X11InputAdapter::new();
    let id = adapter.register_window(native, metadata()).unwrap();
    let button = Button::new("press");
    button.widget().set_visible(true).unwrap();
    let clicks = Rc::new(Cell::new(0));
    let seen = Rc::clone(&clicks);
    button
        .connect_clicked(move |_| seen.set(seen.get() + 1))
        .unwrap();
    let target = adapter.register_button(id, &button, slot()).unwrap();
    adapter.set_local_focus(id, Some(target)).unwrap();
    let mut mapper =
        X11KeyboardMapper::new(native, ROOT, text_keymap(), X11CoreKeyPolicy::default()).unwrap();
    let route = |adapter: &X11InputAdapter, event: &X11Event, mapper: &mut X11KeyboardMapper| {
        adapter
            .route_with_keyboard(id, native, event, mapper, GENUINE)
            .unwrap()
    };
    route(
        &adapter,
        &key(native, ROOT, true, KEY_SPACE, 0),
        &mut mapper,
    );
    let released = route(
        &adapter,
        &key(native, ROOT, false, KEY_SPACE, 0),
        &mut mapper,
    );
    assert!(matches!(
        released,
        X11InputRoutingOutcome::Routed(InputOutcome::Activated(_))
    ));
    assert_eq!(clicks.get(), 1);
    route(
        &adapter,
        &key(native, ROOT, true, KEY_SPACE, 0),
        &mut mapper,
    );
    route(&adapter, &event(focus_out(native), false), &mut mapper);
    assert_eq!(
        route(
            &adapter,
            &key(native, ROOT, false, KEY_SPACE, 0),
            &mut mapper
        ),
        X11InputRoutingOutcome::Ignored(X11InputIgnoreReason::UnmappedKey),
        "focus loss between press and release cancels activation"
    );
    assert_eq!(clicks.get(), 1);
    route(
        &adapter,
        &key(native, ROOT, true, KEY_RETURN, 0),
        &mut mapper,
    );
    assert_eq!(clicks.get(), 2, "Enter activates on press");
    route(
        &adapter,
        &key(native, ROOT, false, KEY_RETURN, 0),
        &mut mapper,
    );
    let foreign = window(&mut connect(), X11EventMask::DEFAULT);
    let mut foreign_mapper =
        X11KeyboardMapper::new(foreign, ROOT, text_keymap(), X11CoreKeyPolicy::default()).unwrap();
    assert!(matches!(
        adapter.route_with_keyboard(
            id,
            native,
            &key(native, ROOT, true, KEY_RETURN, 0),
            &mut foreign_mapper,
            GENUINE
        ),
        Err(X11InputError::Keyboard(_))
    ));
    assert_eq!(
        clicks.get(),
        2,
        "a foreign mapper is refused before mutation"
    );
    button.widget().destroy();
    route(
        &adapter,
        &key(native, ROOT, true, KEY_RETURN, 0),
        &mut mapper,
    );
    assert_eq!(clicks.get(), 2, "a destroyed button never activates");
    assert!(adapter.remove_window(id));
    assert!(matches!(
        adapter.route_with_keyboard(
            id,
            native,
            &key(native, ROOT, true, KEY_RETURN, 0),
            &mut mapper,
            GENUINE
        ),
        Err(X11InputError::UnknownWindow)
    ));
}

#[test]
fn text_label_and_clipboard_routes_follow_registration_and_widget_lifetimes() {
    let mut connection = connect();
    let native = window(&mut connection, X11EventMask::DEFAULT);
    let adapter = X11InputAdapter::new();
    let id = adapter.register_window(native, metadata()).unwrap();
    let entry = visible_entry();
    let entry_id = adapter.register_entry(id, &entry, slot()).unwrap();
    let label = Label::new("selectable text");
    label.widget().set_visible(true).unwrap();
    label.set_selectable(true).unwrap();
    let label_id = adapter
        .register_label(id, &label, PixelRect::new(10, 40, 60, 20).unwrap())
        .unwrap();

    adapter.set_local_focus(id, Some(entry_id)).unwrap();
    let commit = |text| InputTextAction::Commit(text);
    adapter
        .text_action(id, native, entry_id, commit("abc"))
        .unwrap();
    let mapped = |_: &hex_toolkit::x11::X11InputEvent| Some(InputTextAction::Commit("!"));
    let release = key(native, ROOT, false, KEY_A, 0);
    assert_eq!(
        adapter
            .route_key_text(id, native, &release, entry_id, mapped)
            .unwrap(),
        X11TextRoutingOutcome::NotKeyPress,
        "a release never falls through to an edit"
    );
    let press = key(native, ROOT, true, KEY_A, 0);
    assert_eq!(
        adapter
            .route_key_text(id, native, &press, entry_id, |_| None)
            .unwrap(),
        X11TextRoutingOutcome::UnmappedKey
    );
    assert_eq!(
        adapter
            .route_key_text(id, native, &press, label_id, mapped)
            .unwrap(),
        X11TextRoutingOutcome::Routed(Err(InputError::FocusChanged)),
        "stale focus never invokes translation"
    );
    assert_eq!(
        adapter
            .route_key_text(id, native, &press, entry_id, mapped)
            .unwrap(),
        X11TextRoutingOutcome::Routed(Ok(()))
    );
    assert_eq!(entry.get_text().unwrap(), "abc!");

    adapter.set_local_focus(id, Some(label_id)).unwrap();
    label.select_region(0, 10).unwrap();
    assert_eq!(
        adapter.label_copy(id, native, label_id).unwrap().as_deref(),
        Some("selectable")
    );
    assert!(adapter.unregister_target(id, label_id).unwrap());
    assert!(!adapter.unregister_target(id, label_id).unwrap());
    assert!(matches!(
        adapter.label_copy(id, native, label_id),
        Err(X11InputError::UnknownTarget)
    ));
    assert_eq!(
        adapter.focused(id).unwrap(),
        None,
        "unregistering the focus clears it"
    );

    adapter.set_local_focus(id, Some(entry_id)).unwrap();
    entry.widget().destroy();
    assert!(
        adapter
            .text_action(id, native, entry_id, commit("x"))
            .is_err(),
        "a destroyed entry refuses edits"
    );
    assert_eq!(
        entry.get_text().unwrap(),
        "",
        "dispose releases the buffer as GTK does, and the refused commit adds nothing"
    );
    assert!(
        adapter
            .entry_clipboard(id, native, entry_id, EntryClipboardKind::Cut)
            .is_err()
    );
    let foreign = window(&mut connection, X11EventMask::DEFAULT);
    assert!(matches!(
        adapter.text_action(id, foreign, entry_id, commit("x")),
        Err(X11InputError::ForeignWindow)
    ));
    assert!(adapter.remove_window(id));
    for result in [
        adapter.text_action(id, native, entry_id, commit("x")).err(),
        adapter
            .entry_clipboard(id, native, entry_id, EntryClipboardKind::Copy)
            .err(),
        adapter.label_copy(id, native, label_id).err(),
        adapter
            .route_key_text(id, native, &press, entry_id, mapped)
            .err(),
        adapter.set_local_focus(id, None).err(),
    ] {
        assert_eq!(result, Some(X11InputError::UnknownWindow));
    }
    let again = adapter.register_window(native, metadata()).unwrap();
    assert_ne!(again, id, "registration identities are never reused");
}

#[test]
fn wheel_targets_retire_with_their_controllers_and_registrations() {
    let mut connection = connect();
    let native = window(&mut connection, X11EventMask::DEFAULT);
    let adapter = X11InputAdapter::new();
    let id = adapter.register_window(native, metadata()).unwrap();
    adapter
        .set_wheel_buttons(id, Some(X11WheelButtons::default()))
        .unwrap();
    let route = |event: &X11Event| match adapter.route_wheel_event(id, native, event, TIMESTAMP_NS)
    {
        Ok(X11WheelRoutingOutcome::Routed { result, .. }) => Ok(result.is_ok()),
        Ok(X11WheelRoutingOutcome::Ignored(reason)) => Err(Some(reason)),
        Err(_) => Err(None),
    };
    let wheel = |kind, synthetic| {
        let mut event = input_event(native, ROOT, kind, WHEEL_DOWN, 0, INSIDE);
        event.synthetic = synthetic;
        event
    };
    let widget = Button::new("scrolled");
    widget.widget().set_visible(true).unwrap();
    let controller =
        ScrollEventController::new(widget.widget(), ScrollEventFlags::VERTICAL).unwrap();
    let steps = Rc::new(Cell::new(0));
    let seen = Rc::clone(&steps);
    controller.connect_scroll(move |_| seen.set(seen.get() + 1));
    let target = adapter.register_scroll(id, &controller, slot()).unwrap();
    assert_eq!(route(&wheel(X11InputKind::ButtonPress, false)), Ok(true));
    assert_eq!(
        route(&wheel(X11InputKind::ButtonRelease, false)),
        Err(Some(X11WheelIgnoreReason::NotWheelPress)),
        "a mapped release never repeats the step"
    );
    assert_eq!(
        route(&wheel(X11InputKind::ButtonPress, true)),
        Err(Some(X11WheelIgnoreReason::Input(
            X11InputIgnoreReason::SyntheticInput
        )))
    );
    assert_eq!(steps.get(), 1);
    assert!(adapter.unregister_scroll(id, target).unwrap());
    assert!(matches!(
        adapter.unregister_scroll(id, target),
        Err(X11InputError::UnknownScrollTarget) | Ok(false)
    ));
    assert_eq!(
        route(&wheel(X11InputKind::ButtonPress, false)),
        Err(Some(X11WheelIgnoreReason::NoTarget))
    );
    let _again = adapter.register_scroll(id, &controller, slot()).unwrap();
    assert_eq!(route(&wheel(X11InputKind::ButtonPress, false)), Ok(true));
    widget.widget().destroy();
    assert_eq!(
        route(&wheel(X11InputKind::ButtonPress, false)),
        Err(Some(X11WheelIgnoreReason::NoTarget)),
        "a destroyed controller widget no longer covers the point"
    );
    assert_eq!(steps.get(), 2);
    assert!(matches!(
        adapter.register_scroll(id, &controller, slot()),
        Err(X11InputError::Scroll(_))
    ));
    adapter.set_wheel_buttons(id, None).unwrap();
    assert_eq!(
        route(&wheel(X11InputKind::ButtonPress, false)),
        Err(Some(X11WheelIgnoreReason::NoPolicy))
    );
    assert!(adapter.remove_window(id));
    assert_eq!(route(&wheel(X11InputKind::ButtonPress, false)), Err(None));
}

#[test]
fn take_focus_and_close_offers_stay_inert_and_scoped_to_the_registration() {
    let mut connection = connect();
    let native = window(&mut connection, X11EventMask::DEFAULT);
    let adapter = X11InputAdapter::new();
    let id = adapter.register_window(native, metadata()).unwrap();
    let entry = visible_entry();
    let target = adapter.register_entry(id, &entry, slot()).unwrap();
    let ignore = |_: &hex_toolkit::x11::X11InputEvent| X11KeyAction::Ignore;
    let offer = |time_ms| {
        event(
            X11EventKind::TakeFocusRequested {
                window: native,
                time_ms,
            },
            true,
        )
    };
    assert_eq!(
        adapter
            .route_event(id, native, &offer(4_321), ignore)
            .unwrap(),
        X11InputRoutingOutcome::TakeFocusRequested { time_ms: 4_321 }
    );
    assert_eq!(
        adapter.route_event(id, native, &offer(0), ignore).unwrap(),
        X11InputRoutingOutcome::TakeFocusRequested { time_ms: 0 },
        "an invalid zero timestamp is kept, never turned into CurrentTime"
    );
    assert_eq!(
        adapter.focused(id).unwrap(),
        None,
        "an offer grants no local focus"
    );
    let close = event(
        X11EventKind::CloseRequested {
            window: native,
            time_ms: 77,
        },
        true,
    );
    assert_eq!(
        adapter.route_event(id, native, &close, ignore).unwrap(),
        X11InputRoutingOutcome::CloseRequested { time_ms: 77 }
    );
    assert!(
        !entry.widget().is_destroyed(),
        "a close offer destroys nothing locally"
    );
    let foreign = window(&mut connection, X11EventMask::DEFAULT);
    assert!(matches!(
        adapter.route_event(id, foreign, &offer(1), ignore),
        Err(X11InputError::ForeignWindow)
    ));
    adapter.set_local_focus(id, Some(target)).unwrap();
    assert!(adapter.remove_window(id));
    assert!(matches!(
        adapter.route_event(id, native, &offer(1), ignore),
        Err(X11InputError::UnknownWindow)
    ));
}

#[test]
fn keyboard_routes_reject_mismatched_mapper_scope_before_mutating_held_keys() {
    let mut connection = connect();
    let native = window(&mut connection, X11EventMask::DEFAULT);
    let adapter = X11InputAdapter::new();
    let id = adapter.register_window(native, metadata()).unwrap();
    let entry = visible_entry();
    let target = adapter.register_entry(id, &entry, slot()).unwrap();
    adapter.set_local_focus(id, Some(target)).unwrap();
    let mut wrong_root = X11TextKeyboardMapper::new(
        native,
        ROOT + 1,
        text_keymap(),
        X11CoreTextPolicy::default(),
    )
    .unwrap();
    assert!(matches!(
        adapter.route_with_text_keyboard(
            id,
            native,
            &key(native, ROOT, true, KEY_A, 0),
            &mut wrong_root,
            GENUINE
        ),
        Err(X11InputError::Keyboard(_))
    ));
    assert_eq!(
        entry.get_text().unwrap(),
        "",
        "a foreign-root mapper edits nothing"
    );
    let mut mapper =
        X11TextKeyboardMapper::new(native, ROOT, text_keymap(), X11CoreTextPolicy::default())
            .unwrap();
    let other_root = input_event(native, ROOT + 7, X11InputKind::KeyPress, KEY_A, 0, INSIDE);
    assert_eq!(
        adapter
            .route_with_text_keyboard(id, native, &other_root, &mut mapper, GENUINE)
            .unwrap(),
        X11CoreTextRoutingOutcome::Ignored(X11InputIgnoreReason::OtherScreen)
    );
    let mut synthetic = key(native, ROOT, true, KEY_A, 0);
    synthetic.synthetic = true;
    assert_eq!(
        adapter
            .route_with_text_keyboard(id, native, &synthetic, &mut mapper, GENUINE)
            .unwrap(),
        X11CoreTextRoutingOutcome::Ignored(X11InputIgnoreReason::SyntheticInput)
    );
    assert_eq!(
        adapter
            .route_with_text_keyboard(
                id,
                native,
                &key(native, ROOT, true, KEY_A, 0),
                &mut mapper,
                GENUINE
            )
            .unwrap(),
        X11CoreTextRoutingOutcome::Edited(Ok(())),
        "gated events never marked the key as held"
    );
    adapter
        .set_metadata(
            id,
            X11WindowInputMetadata {
                synthetic_input: X11SyntheticInputPolicy::Accept,
                ..metadata()
            },
        )
        .unwrap();
    adapter.set_local_focus(id, Some(target)).unwrap();
    let mut release = key(native, ROOT, false, KEY_A, 0);
    release.synthetic = true;
    adapter
        .route_with_text_keyboard(id, native, &release, &mut mapper, GENUINE)
        .unwrap();
    assert_eq!(
        adapter
            .route_with_text_keyboard(id, native, &synthetic, &mut mapper, GENUINE)
            .unwrap(),
        X11CoreTextRoutingOutcome::Edited(Ok(())),
        "an explicit accept policy routes synthetic keys"
    );
    assert_eq!(entry.get_text().unwrap(), "aa");
}
