//! Module: hex_toolkit.tests.verify_hex.h05b.entry_actions
//! Purpose: Prove the typed Entry action signals (delete, move, overwrite, clipboard, insert and
//! backspace) recheck their target after hooks, and refuse once the Entry is hidden or destroyed.
//! Created: 2026-11-24
//! Architecture: Each Entry shares an EditableBuffer the test keeps, so the text a refused default
//! would have changed stays observable after dispose swaps the Entry onto its own empty buffer.
//! Hooks hide, desensitize or destroy the Entry mid-emission; results follow gtkentry.c 3.24.

use crate::hex_h05_support::Log;
use hex_toolkit::editable::{EditableBuffer, EditableError};
use hex_toolkit::entry::{
    Entry, EntryDeleteType, EntryError, EntryMovementStep, EntryTextActionKind,
    EntryTextActionPhase,
};
use hex_toolkit::widget::WidgetError;
use hex_toolkit::widget_layout::WidgetLayoutDirection;

const DESTROYED: EntryError = EntryError::Widget(WidgetError::Destroyed);
const HIDDEN: EntryError = EntryError::Widget(WidgetError::Hidden);
const LTR: WidgetLayoutDirection = WidgetLayoutDirection::LeftToRight;

fn shown(shared: &EditableBuffer) -> Entry {
    let entry = Entry::new_with_buffer(shared).unwrap();
    entry.widget().show().unwrap();
    entry
}

fn endpoints(entry: &Entry) -> (usize, usize) {
    let bounds = entry.editable().get_selection_bounds();
    (bounds.anchor, bounds.cursor)
}

#[test]
fn delete_hooks_that_hide_or_destroy_the_entry_block_the_default_deletion() {
    let shared = EditableBuffer::new("alpha beta").unwrap();
    let entry = shown(&shared);
    entry.editable().set_position(Some(5));
    let log = Log::default();
    let weak = entry.downgrade();
    let sink = log.clone();
    let hider = entry.connect_delete_from_cursor(move |request| {
        sink.push(format!("delete:{:?}:{}", request.kind, request.count));
        weak.upgrade().unwrap().widget().hide().unwrap();
        false
    });
    assert_eq!(
        entry.delete_from_cursor(EntryDeleteType::Characters, 1),
        Err(HIDDEN),
        "the default rechecks interactivity after the hook"
    );
    assert_eq!(log.take(), ["delete:Characters:1"]);
    assert_eq!(shared.text(), "alpha beta");
    assert!(entry.disconnect_delete_from_cursor(hider));
    assert_eq!(
        entry.delete_from_cursor(EntryDeleteType::Characters, 1),
        Err(HIDDEN),
        "a hidden entry refuses before any hook"
    );

    entry.widget().show().unwrap();
    entry
        .delete_from_cursor(EntryDeleteType::Characters, 0)
        .unwrap();
    assert_eq!(shared.text(), "alpha beta", "a zero count deletes nothing");
    entry
        .delete_from_cursor(EntryDeleteType::ParagraphEnds, 0)
        .unwrap();
    assert_eq!(
        shared.text(),
        "alpha",
        "zero paragraph-ends deletes forward"
    );
    entry.editable().select_region(1, Some(3));
    entry
        .delete_from_cursor(EntryDeleteType::Paragraphs, -4)
        .unwrap();
    assert_eq!(shared.text(), "aha", "a selection wins over kind and count");

    let weak = entry.downgrade();
    let sink = log.clone();
    entry.connect_delete_from_cursor(move |_| {
        sink.push("destroying");
        weak.upgrade().unwrap().widget().destroy();
        false
    });
    entry.editable().set_position(Some(3));
    assert_eq!(
        entry.delete_from_cursor(EntryDeleteType::Characters, -1),
        Err(DESTROYED)
    );
    assert_eq!(log.take(), ["destroying"]);
    assert_eq!(shared.text(), "aha", "the destroyed target never deletes");
    assert_eq!(
        entry.delete_from_cursor(EntryDeleteType::Characters, -1),
        Err(DESTROYED)
    );
    assert!(log.names().is_empty(), "hooks died with the entry");
}

#[test]
fn stationary_and_end_moves_follow_the_signed_rule_and_stop_after_destroy() {
    let shared = EditableBuffer::new("one two").unwrap();
    let entry = shown(&shared);
    entry.editable().select_region(1, Some(4));
    for step in [
        EntryMovementStep::DisplayLines,
        EntryMovementStep::Paragraphs,
        EntryMovementStep::Pages,
        EntryMovementStep::HorizontalPages,
    ] {
        entry.move_cursor_action(step, 3, true, LTR).unwrap();
        assert_eq!(
            endpoints(&entry),
            (1, 4),
            "{step:?} extend keeps both endpoints"
        );
    }
    entry
        .move_cursor_action(EntryMovementStep::Pages, i32::MIN, false, LTR)
        .unwrap();
    assert_eq!(
        endpoints(&entry),
        (4, 4),
        "nonextend collapses at the cursor"
    );
    entry
        .move_cursor_action(EntryMovementStep::ParagraphEnds, -1, false, LTR)
        .unwrap();
    assert_eq!(endpoints(&entry), (0, 0));
    entry
        .move_cursor_action(EntryMovementStep::BufferEnds, 0, true, LTR)
        .unwrap();
    assert_eq!(endpoints(&entry), (0, 7), "a zero count selects the end");
    entry
        .move_cursor_action(EntryMovementStep::DisplayLineEnds, -2, false, LTR)
        .unwrap();
    assert_eq!(
        endpoints(&entry),
        (0, 0),
        "a selection collapses to the signed end"
    );

    // Obscured text moves per scalar with clamping and words reach the buffer ends.
    entry.set_visibility(false);
    entry
        .move_cursor_action(EntryMovementStep::LogicalPositions, i32::MAX, false, LTR)
        .unwrap();
    assert_eq!(endpoints(&entry), (7, 7));
    entry
        .move_cursor_action(EntryMovementStep::LogicalPositions, -2, false, LTR)
        .unwrap();
    assert_eq!(endpoints(&entry), (5, 5));
    entry
        .move_cursor_action(EntryMovementStep::Words, -1, false, LTR)
        .unwrap();
    assert_eq!(endpoints(&entry), (0, 0), "obscured words select the start");
    entry
        .move_cursor_action(EntryMovementStep::Words, 0, false, LTR)
        .unwrap();
    assert_eq!(endpoints(&entry), (0, 0), "a zero count stays");

    let log = Log::default();
    let weak = entry.downgrade();
    let sink = log.clone();
    entry.connect_move_cursor(move |request| {
        sink.push(format!("move:{:?}:{}", request.step, request.count));
        weak.upgrade().unwrap().widget().destroy();
        false
    });
    assert_eq!(
        entry.move_cursor_action(EntryMovementStep::BufferEnds, 1, false, LTR),
        Err(DESTROYED)
    );
    assert_eq!(log.take(), ["move:BufferEnds:1"]);
    assert_eq!(
        endpoints(&entry),
        (0, 0),
        "dispose zeroes the cursor; no move follows"
    );
    assert_eq!(
        entry.move_cursor_action(EntryMovementStep::BufferEnds, 1, false, LTR),
        Err(DESTROYED)
    );
    assert!(log.names().is_empty());
}

#[test]
fn overwrite_toggle_reads_the_mode_after_hooks_and_destroy_freezes_it() {
    let shared = EditableBuffer::new("abc").unwrap();
    let entry = shown(&shared);
    let log = Log::default();
    let sink = log.clone();
    entry.connect_overwrite_mode_changed(move |change| {
        sink.push(format!("overwrite:{}", change.current))
    });
    let weak = entry.downgrade();
    let sink = log.clone();
    let flipper = entry.connect_toggle_overwrite(move |request| {
        sink.push(format!("request:{}", request.overwrite_mode));
        weak.upgrade().unwrap().set_overwrite_mode(true);
        false
    });
    entry.toggle_overwrite().unwrap();
    assert!(
        !entry.overwrite_mode(),
        "the default toggles the mode the hook just set"
    );
    assert_eq!(log.take(), ["request:false", "overwrite:true"]);
    assert!(entry.disconnect_toggle_overwrite(flipper));

    entry.widget().set_sensitive(false).unwrap();
    assert_eq!(
        entry.toggle_overwrite(),
        Err(EntryError::Widget(WidgetError::Insensitive))
    );
    entry.widget().set_sensitive(true).unwrap();
    let weak = entry.downgrade();
    let sink = log.clone();
    entry.connect_toggle_overwrite(move |_| {
        sink.push("destroying");
        weak.upgrade().unwrap().widget().destroy();
        false
    });
    assert_eq!(entry.toggle_overwrite(), Err(DESTROYED));
    assert_eq!(log.take(), ["destroying"]);
    assert!(
        !entry.overwrite_mode(),
        "no toggle after the hook destroyed it"
    );
    assert_eq!(entry.toggle_overwrite(), Err(DESTROYED));
    assert!(log.names().is_empty());
}

#[test]
fn clipboard_hooks_that_destroy_the_entry_skip_the_default_and_after_handlers() {
    let shared = EditableBuffer::new("cut me").unwrap();
    let entry = shown(&shared);
    let log = Log::default();
    let sink = log.clone();
    entry.connect_clipboard_after(move |operation| sink.push(format!("after:{operation:?}")));
    let sink = log.clone();
    let observer = entry.connect_copy_clipboard(move |request| {
        sink.push(format!("copy:{:?}", request.display.selected_text()));
        false
    });
    entry.editable().select_region(0, Some(3));
    entry.copy_clipboard().unwrap();
    assert_eq!(log.take(), ["copy:Some(\"cut\")", "after:Copy"]);
    assert_eq!(
        entry.take_runtime_error(),
        Some(EntryError::ClipboardUnavailable),
        "a missing transport is recorded, never thrown"
    );
    assert!(entry.disconnect_copy_clipboard(observer));

    let weak = entry.downgrade();
    let sink = log.clone();
    entry.connect_cut_clipboard(move |request| {
        sink.push(format!("cut:{}", request.editable));
        weak.upgrade().unwrap().widget().destroy();
        false
    });
    entry.cut_clipboard().unwrap();
    assert_eq!(log.take(), ["cut:true"], "after handlers do not run");
    assert_eq!(
        shared.text(),
        "cut me",
        "the destroyed entry deletes nothing"
    );
    assert_eq!(
        entry.take_runtime_error(),
        None,
        "no transport was attempted"
    );

    entry.copy_clipboard().unwrap();
    entry.cut_clipboard().unwrap();
    entry.paste_clipboard().unwrap();
    assert!(
        log.names().is_empty(),
        "clipboard signals died with the entry"
    );
    assert_eq!(shared.text(), "cut me");
}

#[test]
fn text_action_hooks_see_the_source_and_a_destroying_hook_stops_the_edit() {
    let shared = EditableBuffer::new("ab").unwrap();
    let entry = shown(&shared);
    entry.editable().set_position(Some(1));
    let log = Log::default();
    let sink = log.clone();
    let observer = entry.connect_text_action(
        EntryTextActionKind::InsertAtCursor,
        EntryTextActionPhase::Ordinary,
        move |request| sink.push(format!("insert:{}@{}", request.text, request.source.cursor)),
    );
    let sink = log.clone();
    entry.connect_text_action_after(EntryTextActionKind::InsertAtCursor, move |request| {
        sink.push(format!("after:{}", request.source.text));
        false
    });
    entry.insert_at_cursor("X").unwrap();
    assert_eq!(shared.text(), "aXb");
    assert_eq!(endpoints(&entry), (2, 2));
    assert_eq!(
        log.take(),
        ["insert:X@1", "after:ab"],
        "the request keeps the source snapshot"
    );
    assert_eq!(
        entry.insert_at_cursor("\0"),
        Err(EntryError::Editable(EditableError::EmbeddedNul))
    );
    assert!(entry.disconnect_insert_at_cursor(observer));

    entry.editable().set_editable(false);
    entry.insert_at_cursor("Y").unwrap();
    assert_eq!(shared.text(), "aXb", "read-only insertion is a no-op");
    assert_eq!(
        entry.backspace(),
        Err(EntryError::Editable(EditableError::ReadOnly))
    );
    entry.editable().set_editable(true);

    let weak = entry.downgrade();
    let sink = log.clone();
    entry.connect_backspace(move |_| {
        sink.push("destroying");
        weak.upgrade().unwrap().widget().destroy();
        false
    });
    assert_eq!(entry.backspace(), Err(DESTROYED));
    assert_eq!(shared.text(), "aXb", "the default never ran");
    assert!(log.take().contains(&"destroying".to_owned()));
    assert_eq!(entry.insert_at_cursor("Z"), Err(DESTROYED));
    assert_eq!(entry.backspace(), Err(DESTROYED));
    assert_eq!(entry.insert_at_cursor_default("Z"), Err(DESTROYED));
    assert_eq!(entry.backspace_default(), Err(DESTROYED));
    assert!(log.names().is_empty());
    assert_eq!(shared.text(), "aXb");
}

#[test]
fn typing_paste_and_selection_writes_require_a_live_visible_sensitive_entry() {
    let shared = EditableBuffer::new("base").unwrap();
    let entry = Entry::new_with_buffer(&shared).unwrap();
    // Hidden: programmatic edits pass, user edits refuse.
    assert_eq!(entry.commit_text("x"), Err(HIDDEN));
    assert_eq!(entry.paste_text("x"), Err(HIDDEN));
    assert_eq!(entry.replace_selection("x"), Err(HIDDEN));
    assert_eq!(entry.delete_forward(), Err(HIDDEN));
    assert_eq!(entry.select_all(), Err(HIDDEN));
    entry.set_text("programmatic").unwrap();
    assert_eq!(shared.text(), "programmatic");

    entry.widget().show().unwrap();
    entry.widget().set_sensitive(false).unwrap();
    let insensitive = EntryError::Widget(WidgetError::Insensitive);
    assert_eq!(entry.commit_text("x"), Err(insensitive));
    assert_eq!(entry.paste_text("x"), Err(insensitive));
    entry.widget().set_sensitive(true).unwrap();
    entry.select_all().unwrap();
    entry.paste_text("one\ntwo").unwrap();
    assert_eq!(shared.text(), "one\ntwo", "paste replaces the selection");
    entry.set_truncate_multiline(true);
    entry.select_all().unwrap();
    entry.paste_text("\nlost").unwrap();
    assert_eq!(
        shared.text(),
        "",
        "an empty first line still replaces the selection"
    );
    entry.commit_text("kept").unwrap();

    entry.widget().destroy();
    for (name, result) in [
        ("commit_text", entry.commit_text("x")),
        (
            "commit_text_with_cursor_boundary",
            entry.commit_text_with_cursor_boundary("x", 1),
        ),
        ("paste_text", entry.paste_text("x")),
        ("replace_selection", entry.replace_selection("x")),
        ("delete_forward", entry.delete_forward()),
        ("select_all", entry.select_all()),
        ("set_text", entry.set_text("x")),
    ] {
        assert_eq!(result, Err(DESTROYED), "{name} after destroy");
    }
    // Malformed input is still refused by validation first.
    assert_eq!(
        entry.paste_text("a\0"),
        Err(EntryError::Editable(EditableError::EmbeddedNul))
    );
    assert_eq!(shared.text(), "kept");
}
