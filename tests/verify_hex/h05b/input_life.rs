//! Module: hex_toolkit.tests.verify_hex.h05b.input_life
//! Purpose: Prove InputRouter lifecycles: registrations stay weak, focus and capture drop when
//! their target dies, is destroyed or becomes ineligible, a dispatch keeps one strong handle across
//! hooks that unregister or destroy the target, and post-hook rechecks use the current focus.
//! Created: 2026-11-24
//! Architecture: The router is driven by explicit coordinates and keys; scenarios register shown
//! widgets with fixed bounds, mutate them from Entry, Spin and Label hooks, and assert the typed
//! outcome and the router's focus and capture afterwards.

use crate::hex_h05_support::Log;
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::entry::{
    Entry, EntryClipboardKind, EntryDeleteType, EntryError, EntryMovementStep,
};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::input::{ActivationKey, InputError, InputOutcome, InputRouter, InputTextAction};
use hex_toolkit::spin_button::SpinButton;
use hex_toolkit::widget::{Button, ButtonAction, Label, WidgetError};
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use std::cell::RefCell;
use std::rc::Rc;

fn bounds(x: i64, y: i64) -> PixelRect {
    PixelRect::new(x, y, 50, 20).unwrap()
}

fn shown_entry(text: &str) -> Entry {
    let entry = Entry::new(text).unwrap();
    entry.widget().show().unwrap();
    entry
}

#[test]
fn registrations_are_weak_and_focus_capture_drop_with_dead_or_destroyed_targets() {
    let router = InputRouter::new();
    let entry = shown_entry("text");
    let id = router.register_entry(&entry, bounds(0, 0)).unwrap();
    router.set_focus(Some(id)).unwrap();
    let weak = entry.downgrade();
    drop(entry);
    assert!(
        weak.upgrade().is_none(),
        "the router never owns its targets"
    );
    assert_eq!(router.focused(), None, "focus on a dead target is dropped");
    assert_eq!(
        router.text_action(id, InputTextAction::SelectAll),
        Err(InputError::UnavailableTarget)
    );
    assert_eq!(
        router.set_focus(Some(id)),
        Err(InputError::UnavailableTarget)
    );
    assert_eq!(router.hit_test(5, 5), None);
    assert!(router.unregister(id));
    assert!(!router.unregister(id), "a removed id is not reused");
    assert_eq!(
        router.set_bounds(id, bounds(1, 1)),
        Err(InputError::UnknownTarget)
    );

    // A destroyed widget cannot register; one destroyed while captured cancels nothing later.
    let dead = shown_entry("");
    dead.widget().destroy();
    assert_eq!(
        router.register_entry(&dead, bounds(0, 0)),
        Err(InputError::UnavailableTarget)
    );
    let button = Button::new("press");
    button.widget().show().unwrap();
    let log = Log::default();
    let sink = log.clone();
    button
        .connect_action(ButtonAction::Activate, move |_| sink.push("activate"))
        .unwrap();
    let pressed = router.register_button(&button, bounds(0, 40)).unwrap();
    assert_eq!(
        router.pointer_press(5, 45).unwrap(),
        InputOutcome::Captured(pressed)
    );
    assert_eq!(router.captured(), Some(pressed));
    button.widget().destroy();
    assert_eq!(
        router.captured(),
        None,
        "capture of a destroyed target is dropped"
    );
    assert_eq!(router.focused(), None);
    assert_eq!(router.pointer_release(5, 45), InputOutcome::Ignored);
    assert_eq!(
        router.key_activate(ActivationKey::Enter),
        InputOutcome::Ignored
    );
    assert!(
        log.names().is_empty(),
        "a destroyed button is never activated"
    );
    assert_eq!(router.pointer_press(5, 45).unwrap(), InputOutcome::Ignored);
}

#[test]
fn a_dispatch_survives_hooks_that_unregister_or_destroy_its_target() {
    let router = InputRouter::new();
    let entry = shown_entry("abc");
    let id = router.register_entry(&entry, bounds(0, 0)).unwrap();
    router.set_focus(Some(id)).unwrap();
    // The test's only strong handle sits in a slot the hook empties mid-dispatch.
    let slot = Rc::new(RefCell::new(Some(entry.clone())));
    let hook_router = router.clone();
    let weak = entry.downgrade();
    let hook_slot = slot.clone();
    entry.connect_delete_from_cursor(move |_| {
        drop(hook_slot.borrow_mut().take());
        assert!(
            hook_router.unregister(id),
            "the hook removes the registration"
        );
        let entry = weak.upgrade().expect("the dispatch holds a strong handle");
        entry.widget().destroy();
        false
    });
    let entry_weak = entry.downgrade();
    drop(entry);
    let result = router.text_action(
        id,
        InputTextAction::DeleteFromCursor {
            kind: EntryDeleteType::Characters,
            count: 1,
        },
    );
    assert_eq!(
        result,
        Err(InputError::Entry(EntryError::Widget(
            WidgetError::Destroyed
        ))),
        "the default rechecks its target after the hook"
    );
    assert_eq!(
        router.focused(),
        None,
        "the dispatch sanitized focus afterwards"
    );
    assert!(slot.borrow().is_none());
    assert!(
        entry_weak.upgrade().is_none(),
        "the strong dispatch handle was released"
    );
    assert_eq!(
        router.text_action(id, InputTextAction::SelectAll),
        Err(InputError::UnknownTarget)
    );
}

#[test]
fn a_hook_that_moves_focus_makes_the_old_expectation_stale() {
    let router = InputRouter::new();
    let first = shown_entry("one");
    let second = shown_entry("two");
    let a = router.register_entry(&first, bounds(0, 0)).unwrap();
    let b = router.register_entry(&second, bounds(0, 30)).unwrap();
    router.set_focus(Some(a)).unwrap();
    let hook_router = router.clone();
    first.connect_move_cursor(move |_| {
        hook_router.set_focus(Some(b)).unwrap();
        false
    });
    router
        .text_action(
            a,
            InputTextAction::MoveCursor {
                step: EntryMovementStep::BufferEnds,
                count: 1,
                extend_selection: false,
                resolved_direction: WidgetLayoutDirection::LeftToRight,
            },
        )
        .unwrap();
    assert_eq!(
        first.editable().get_position(),
        3,
        "the accepted dispatch completes"
    );
    assert_eq!(router.focused(), Some(b));
    assert_eq!(
        router.text_action(a, InputTextAction::Commit("x")),
        Err(InputError::FocusChanged)
    );
    assert_eq!(
        router.entry_clipboard(a, EntryClipboardKind::Copy),
        Err(InputError::FocusChanged)
    );
    router.text_action(b, InputTextAction::Commit("!")).unwrap();
    assert_eq!(second.get_text().unwrap(), "!two");
    assert_eq!(
        first.get_text().unwrap(),
        "one",
        "only the exact target is edited"
    );

    // Hiding the focused entry drops focus; the next action is refused before any hook.
    second.widget().hide().unwrap();
    assert_eq!(router.focused(), None);
    assert_eq!(
        router.text_action(b, InputTextAction::SelectAll),
        Err(InputError::UnavailableTarget)
    );
}

#[test]
fn spin_and_label_targets_retire_with_their_widgets() {
    let router = InputRouter::new();
    let adjustment = Adjustment::new(5.0, 0.0, 10.0, 1.0, 1.0, 0.0).unwrap();
    let spin = SpinButton::new(Some(adjustment.clone()), 1.0, 0).unwrap();
    spin.set_numeric(true).unwrap();
    spin.widget().show().unwrap();
    let log = Log::default();
    let sink = log.clone();
    spin.entry().connect_activate(move |activation| {
        sink.push(format!("activate:{}", activation.editable.text))
    });
    let s = router.register_spin(&spin, bounds(0, 0)).unwrap();
    router.set_focus(Some(s)).unwrap();
    router.text_action(s, InputTextAction::SelectAll).unwrap();
    router.text_action(s, InputTextAction::Commit("7")).unwrap();
    assert_eq!(
        router.key_activate(ActivationKey::Space),
        InputOutcome::Ignored,
        "Space never"
    );
    assert_eq!(
        router.key_activate(ActivationKey::Enter),
        InputOutcome::Activated(s)
    );
    assert_eq!(
        adjustment.get_value(),
        7.0,
        "the numeric update ran before activation"
    );
    assert_eq!(log.take(), ["activate:7"]);
    spin.widget().destroy();
    assert_eq!(router.focused(), None);
    assert_eq!(
        router.key_activate(ActivationKey::Enter),
        InputOutcome::Ignored
    );
    assert!(log.names().is_empty());

    let label = Label::new("copy me");
    label.widget().show().unwrap();
    let l = router.register_label(&label, bounds(0, 30)).unwrap();
    assert_eq!(
        router.set_focus(Some(l)),
        Err(InputError::UnavailableTarget),
        "not selectable"
    );
    label.set_selectable(true).unwrap();
    router.set_focus(Some(l)).unwrap();
    router.text_action(l, InputTextAction::SelectAll).unwrap();
    assert_eq!(router.label_copy(l).unwrap().as_deref(), Some("copy me"));
    label.set_selectable(false).unwrap();
    assert_eq!(router.focused(), None, "losing selectability drops focus");
    assert_eq!(router.label_copy(l), Err(InputError::UnavailableTarget));
    label.set_selectable(true).unwrap();
    router.set_focus(Some(l)).unwrap();
    label.widget().destroy();
    assert_eq!(router.label_copy(l), Err(InputError::UnavailableTarget));
    assert_eq!(router.pointer_press(5, 35).unwrap(), InputOutcome::Ignored);
}
