//! Module: hex_toolkit.tests.verify_hex.h05b.input_more
//! Purpose: Prove routed selectable-Label input (click focus without activation, selection-only
//! actions, owned copy snapshots) and routed Entry clipboard actions whose hooks move focus or
//! destroy the target, with the router's focus rechecked after each dispatch.
//! Created: 2026-11-24
//! Architecture: The router is driven by explicit coordinates and keys; Labels and Entries are
//! shown with fixed bounds, and results are asserted as typed outcomes plus widget state.

use crate::hex_h05_support::Log;
use hex_toolkit::entry::{Entry, EntryClipboardKind, EntryCursorMovement, EntryMovementStep};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::input::{ActivationKey, InputError, InputOutcome, InputRouter, InputTextAction};
use hex_toolkit::widget::Label;
use hex_toolkit::widget_layout::WidgetLayoutDirection;

fn bounds(y: i64) -> PixelRect {
    PixelRect::new(0, y, 80, 20).unwrap()
}

#[test]
fn selectable_labels_take_click_focus_never_activate_and_admit_selection_actions_only() {
    let router = InputRouter::new();
    let label = Label::new("select me");
    label.widget().show().unwrap();
    label.set_selectable(true).unwrap();
    let id = router.register_label(&label, bounds(0)).unwrap();
    assert_eq!(
        router.pointer_press(5, 5).unwrap(),
        InputOutcome::Captured(id)
    );
    assert_eq!(router.focused(), Some(id), "click focus applies to labels");
    assert_eq!(
        router.pointer_release(5, 5),
        InputOutcome::Ignored,
        "labels never activate"
    );
    assert_eq!(
        router.key_activate(ActivationKey::Enter),
        InputOutcome::Ignored
    );
    assert_eq!(
        router.key_activate(ActivationKey::Space),
        InputOutcome::Ignored
    );

    assert_eq!(
        router.label_copy(id).unwrap(),
        None,
        "no selection copies nothing"
    );
    router
        .text_action(
            id,
            InputTextAction::MoveCursor {
                step: EntryMovementStep::BufferEnds,
                count: 1,
                extend_selection: true,
                resolved_direction: WidgetLayoutDirection::LeftToRight,
            },
        )
        .unwrap();
    let copied = router.label_copy(id).unwrap();
    assert_eq!(copied.as_deref(), Some("select me"));
    router
        .text_action(
            id,
            InputTextAction::Move {
                movement: EntryCursorMovement::Start,
                extend: false,
            },
        )
        .unwrap();
    assert_eq!(router.label_copy(id).unwrap(), None);
    assert_eq!(
        copied.as_deref(),
        Some("select me"),
        "an earlier copy is an owned snapshot"
    );
    for refused in [
        InputTextAction::Commit("x"),
        InputTextAction::Backspace,
        InputTextAction::DeleteForward,
        InputTextAction::ToggleOverwrite,
    ] {
        assert_eq!(
            router.text_action(id, refused),
            Err(InputError::NotTextTarget),
            "{refused:?}"
        );
    }
    assert_eq!(label.text(), "select me", "routing never edits a label");

    // Focus-on-click off: a press captures without focusing.
    label.widget().set_focus_on_click(false).unwrap();
    router.set_focus(None).unwrap();
    assert_eq!(
        router.pointer_press(5, 5).unwrap(),
        InputOutcome::Captured(id)
    );
    assert_eq!(router.focused(), None);
    assert_eq!(router.pointer_move(500, 5), InputOutcome::Cancelled(id));
    label.widget().destroy();
    assert_eq!(router.pointer_press(5, 5).unwrap(), InputOutcome::Ignored);
    assert_eq!(router.label_copy(id), Err(InputError::UnavailableTarget));
}

#[test]
fn routed_clipboard_hooks_that_move_focus_or_destroy_the_entry_are_rechecked() {
    let router = InputRouter::new();
    let first = Entry::new("copy").unwrap();
    let second = Entry::new("cut").unwrap();
    first.widget().show().unwrap();
    second.widget().show().unwrap();
    let a = router.register_entry(&first, bounds(0)).unwrap();
    let b = router.register_entry(&second, bounds(30)).unwrap();
    let log = Log::default();
    let hook_router = router.clone();
    let sink = log.clone();
    first.connect_copy_clipboard(move |request| {
        sink.push(format!("copy:{:?}", request.display.selected_text()));
        hook_router.set_focus(Some(b)).unwrap();
        true
    });
    router.set_focus(Some(a)).unwrap();
    first.editable().select_region(0, None);
    router.entry_clipboard(a, EntryClipboardKind::Copy).unwrap();
    assert_eq!(log.take(), ["copy:Some(\"copy\")"]);
    assert_eq!(router.focused(), Some(b), "the hook's focus change is kept");
    assert_eq!(
        router.entry_clipboard(a, EntryClipboardKind::Copy),
        Err(InputError::FocusChanged)
    );
    assert!(log.names().is_empty(), "a stale expectation runs no hook");

    let weak = second.downgrade();
    let sink = log.clone();
    second.connect_cut_clipboard(move |_| {
        sink.push("cut");
        weak.upgrade().unwrap().widget().destroy();
        false
    });
    second.editable().select_region(0, None);
    router.entry_clipboard(b, EntryClipboardKind::Cut).unwrap();
    assert_eq!(log.take(), ["cut"]);
    assert_eq!(
        router.focused(),
        None,
        "the destroyed target lost focus after the dispatch"
    );
    assert_eq!(
        router.entry_clipboard(b, EntryClipboardKind::Cut),
        Err(InputError::UnavailableTarget)
    );
    assert!(log.names().is_empty());
}
