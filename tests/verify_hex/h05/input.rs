//! Module: hex_toolkit.tests.verify_hex.h05.input
//! Purpose: Prove the local InputRouter: weak registration, hit testing and traversal, pointer
//! capture with click focus, Enter-only Entry activation, optional hierarchy eligibility,
//! focused text actions for Entry, SpinButton and selectable Label targets, and copy routing.
//! Created: 2026-11-18
//! Architecture: The router is driven by explicit caller coordinates and keys (native input is
//! external), so scenarios register shown widgets with fixed bounds and assert outcomes, typed
//! errors and the widgets' own text after each dispatch.

use crate::hex_h05_support::Log;
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::entry::{Entry, EntryClipboardKind, EntryCursorMovement, EntryDeleteType};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::input::{
    ActivationKey, FocusDirection, InputError, InputOutcome, InputRouter, InputTextAction,
};
use hex_toolkit::spin_button::{SpinButton, SpinButtonError};
use hex_toolkit::widget::{Button, Label};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_tree::WidgetTree;

fn bounds(x: i64, y: i64) -> PixelRect {
    PixelRect::new(x, y, 50, 20).unwrap()
}

fn shown_entry(text: &str) -> Entry {
    let entry = Entry::new(text).unwrap();
    entry.widget().show().unwrap();
    entry
}

fn shown_button(label: &str) -> Button {
    let button = Button::new(label);
    button.widget().show().unwrap();
    button
}

#[test]
fn registration_hit_testing_and_traversal_follow_order_and_eligibility() {
    let router = InputRouter::new();
    let first = shown_entry("one");
    let second = shown_entry("two");
    let button = shown_button("ok");
    let a = router.register_entry(&first, bounds(0, 0)).unwrap();
    let b = router.register_entry(&second, bounds(25, 0)).unwrap();
    let c = router.register_button(&button, bounds(0, 40)).unwrap();
    assert_eq!(
        router.hit_test(30, 5),
        Some(b),
        "the later registration wins the overlap"
    );
    assert_eq!(router.hit_test(10, 5), Some(a));
    assert_eq!(router.hit_test(50, 5), Some(b));
    assert_eq!(router.hit_test(75, 5), None, "bounds are half-open");
    second.widget().hide().unwrap();
    assert_eq!(
        router.hit_test(30, 5),
        Some(a),
        "hidden targets are skipped"
    );

    assert_eq!(router.focus_next(FocusDirection::Forward), Some(a));
    assert_eq!(
        router.focus_next(FocusDirection::Forward),
        Some(c),
        "ineligible b is skipped"
    );
    assert_eq!(
        router.focus_next(FocusDirection::Forward),
        Some(a),
        "traversal wraps"
    );
    assert_eq!(router.focus_next(FocusDirection::Backward), Some(c));
    assert_eq!(
        router.set_focus(Some(b)),
        Err(InputError::UnavailableTarget)
    );
    assert_eq!(
        router.focused(),
        Some(c),
        "a refused request keeps valid focus"
    );
    assert_eq!(router.set_focus(Some(c)).unwrap(), false, "unchanged focus");

    // Unregistering and widget destruction both drop focus; foreign IDs are unknown.
    assert!(router.unregister(c));
    assert!(!router.unregister(c));
    assert_eq!(router.focused(), None);
    router.set_focus(Some(a)).unwrap();
    first.widget().destroy();
    assert_eq!(router.focused(), None, "destroyed targets are sanitized");
    let other = InputRouter::new();
    assert_eq!(other.set_focus(Some(b)), Err(InputError::UnknownTarget));
    assert_eq!(
        other.set_bounds(b, bounds(0, 0)),
        Err(InputError::UnknownTarget)
    );
    assert_eq!(
        router.register_entry(&first, bounds(0, 0)),
        Err(InputError::UnavailableTarget)
    );
    // Registration is weak: dropping the last handle retires the target.
    let transient = shown_entry("gone");
    let id = router.register_entry(&transient, bounds(100, 100)).unwrap();
    drop(transient);
    assert_eq!(router.hit_test(110, 105), None);
    assert_eq!(
        router.set_focus(Some(id)),
        Err(InputError::UnavailableTarget)
    );
}

#[test]
fn pointer_capture_focuses_on_click_and_release_activates_only_buttons_inside() {
    let router = InputRouter::new();
    let button = shown_button("press");
    let entry = shown_entry("field");
    let log = Log::default();
    let sink = log.clone();
    button
        .connect_clicked(move |_| sink.push("clicked"))
        .unwrap();
    let sink = log.clone();
    entry.connect_activate(move |_| sink.push("entry-activate"));
    let b = router.register_button(&button, bounds(0, 0)).unwrap();
    let e = router.register_entry(&entry, bounds(0, 30)).unwrap();

    assert_eq!(
        router.pointer_press(10, 10).unwrap(),
        InputOutcome::Captured(b)
    );
    assert_eq!(router.focused(), Some(b), "focus-on-click is the default");
    assert_eq!(
        router.pointer_press(10, 10),
        Err(InputError::CaptureAlreadyActive)
    );
    assert_eq!(
        router.pointer_move(20, 15),
        InputOutcome::CaptureContinues(b)
    );
    assert_eq!(router.pointer_move(200, 15), InputOutcome::Cancelled(b));
    assert_eq!(
        router.pointer_release(10, 10),
        InputOutcome::Ignored,
        "cancellation ended it"
    );
    assert!(log.take().is_empty());

    router.pointer_press(10, 10).unwrap();
    assert_eq!(router.pointer_release(10, 10), InputOutcome::Activated(b));
    assert_eq!(log.take(), ["clicked"]);
    router.pointer_press(10, 10).unwrap();
    assert_eq!(router.pointer_release(300, 10), InputOutcome::Cancelled(b));

    // Entries take focus from a press but never activate from a release.
    assert_eq!(
        router.pointer_press(5, 35).unwrap(),
        InputOutcome::Captured(e)
    );
    assert_eq!(router.focused(), Some(e));
    assert_eq!(router.pointer_release(5, 35), InputOutcome::Ignored);
    assert!(log.take().is_empty());
    button.widget().set_focus_on_click(false).unwrap();
    router.pointer_press(10, 10).unwrap();
    assert_eq!(
        router.focused(),
        Some(e),
        "focus-on-click false keeps focus"
    );
    router.pointer_release(10, 10);
    assert_eq!(
        router.pointer_press(500, 500).unwrap(),
        InputOutcome::Ignored
    );
}

#[test]
fn enter_activates_a_focused_entry_while_space_activates_only_buttons() {
    let router = InputRouter::new();
    let entry = shown_entry("submit");
    let button = shown_button("go");
    let log = Log::default();
    let sink = log.clone();
    entry.connect_activate(move |activation| {
        sink.push(format!("entry:{}", activation.editable.text));
    });
    let sink = log.clone();
    button
        .connect_clicked(move |_| sink.push("button"))
        .unwrap();
    let e = router.register_entry(&entry, bounds(0, 0)).unwrap();
    let b = router.register_button(&button, bounds(0, 30)).unwrap();
    assert_eq!(
        router.key_activate(ActivationKey::Enter),
        InputOutcome::Ignored,
        "no focus"
    );
    router.set_focus(Some(e)).unwrap();
    assert_eq!(
        router.key_activate(ActivationKey::Space),
        InputOutcome::Ignored
    );
    assert_eq!(
        router.key_activate(ActivationKey::Enter),
        InputOutcome::Activated(e)
    );
    router.set_focus(Some(b)).unwrap();
    assert_eq!(
        router.key_activate(ActivationKey::Space),
        InputOutcome::Activated(b)
    );
    assert_eq!(log.take(), ["entry:submit", "button"]);

    // Optional logical ancestry: a hidden ancestor makes the entry ineligible.
    let tree = WidgetTree::new();
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    column.widget().show().unwrap();
    let root = tree.insert(column.widget(), None, 0).unwrap();
    let node = tree.insert(entry.widget(), Some(root), 0).unwrap();
    router.attach_hierarchy(e, &tree, node).unwrap();
    assert_eq!(
        router.attach_hierarchy(b, &tree, node),
        Err(InputError::HierarchyMismatch)
    );
    router.set_focus(Some(e)).unwrap();
    column.widget().hide().unwrap();
    assert_eq!(router.focused(), None, "the hidden ancestor drops focus");
    assert_eq!(
        router.key_activate(ActivationKey::Enter),
        InputOutcome::Ignored
    );
    router.detach_hierarchy(e).unwrap();
    router.set_focus(Some(e)).unwrap();
    assert_eq!(
        router.key_activate(ActivationKey::Enter),
        InputOutcome::Activated(e)
    );
    drop(tree);
    assert!(
        log.take().len() == 1,
        "a dropped tree no longer gates the target"
    );
}

#[test]
fn focused_text_actions_dispatch_only_to_the_exact_focused_target() {
    let router = InputRouter::new();
    let entry = shown_entry("hello");
    let other = shown_entry("other");
    let button = shown_button("b");
    let e = router.register_entry(&entry, bounds(0, 0)).unwrap();
    let o = router.register_entry(&other, bounds(0, 30)).unwrap();
    let b = router.register_button(&button, bounds(0, 60)).unwrap();
    assert_eq!(
        router.text_action(e, InputTextAction::Commit("x")),
        Err(InputError::FocusChanged)
    );
    router.set_focus(Some(e)).unwrap();
    router
        .text_action(
            e,
            InputTextAction::Move {
                movement: EntryCursorMovement::End,
                extend: false,
            },
        )
        .unwrap();
    router
        .text_action(e, InputTextAction::Commit(" world"))
        .unwrap();
    assert_eq!(entry.get_text().unwrap(), "hello world");
    router.text_action(e, InputTextAction::Backspace).unwrap();
    router
        .text_action(
            e,
            InputTextAction::DeleteFromCursor {
                kind: EntryDeleteType::Words,
                count: -1,
            },
        )
        .unwrap();
    assert_eq!(entry.get_text().unwrap(), "hello ");
    router.text_action(e, InputTextAction::SelectAll).unwrap();
    router
        .text_action(e, InputTextAction::Commit("new"))
        .unwrap();
    assert_eq!(entry.get_text().unwrap(), "new");
    assert_eq!(
        other.get_text().unwrap(),
        "other",
        "other targets are untouched"
    );
    assert_eq!(
        router.text_action(o, InputTextAction::SelectAll),
        Err(InputError::FocusChanged)
    );
    entry.editable().set_editable(false);
    assert!(matches!(
        router.text_action(e, InputTextAction::Commit("z")),
        Err(InputError::Entry(_))
    ));
    router.set_focus(Some(b)).unwrap();
    assert_eq!(
        router.text_action(b, InputTextAction::SelectAll),
        Err(InputError::NotTextTarget)
    );
    assert_eq!(
        router.entry_clipboard(b, EntryClipboardKind::Copy),
        Err(InputError::NotTextTarget)
    );

    // A numeric SpinButton commit runs its own filter.
    let adjustment = Adjustment::new(0.0, 0.0, 100.0, 1.0, 10.0, 0.0).unwrap();
    let spin = SpinButton::new(Some(adjustment), 1.0, 0).unwrap();
    spin.set_numeric(true).unwrap();
    spin.widget().show().unwrap();
    let s = router.register_spin(&spin, bounds(0, 90)).unwrap();
    router.set_focus(Some(s)).unwrap();
    router.text_action(s, InputTextAction::SelectAll).unwrap();
    router
        .text_action(s, InputTextAction::Commit("42"))
        .unwrap();
    assert_eq!(spin.entry().get_text().unwrap(), "42");
    assert_eq!(
        router.text_action(s, InputTextAction::Commit("x")),
        Err(InputError::Spin(SpinButtonError::NumericTextRejected))
    );

    // A selectable Label admits selection actions and copy; editing actions are refused.
    let label = Label::new("label text");
    label.widget().show().unwrap();
    label.set_selectable(true).unwrap();
    let l = router.register_label(&label, bounds(0, 120)).unwrap();
    router.set_focus(Some(l)).unwrap();
    router.text_action(l, InputTextAction::SelectAll).unwrap();
    assert_eq!(router.label_copy(l).unwrap(), Some("label text".to_owned()));
    assert_eq!(
        router.text_action(l, InputTextAction::Commit("x")),
        Err(InputError::NotTextTarget)
    );
    assert_eq!(router.label_copy(e), Err(InputError::FocusChanged));
    label.widget().set_sensitive(false).unwrap();
    assert_eq!(router.label_copy(l), Err(InputError::UnavailableTarget));
}
