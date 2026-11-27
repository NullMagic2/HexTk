//! Module: hex_toolkit.tests.verify_deep.d04.buffer
//! Purpose: Verify GTK 3.24 TextBuffer emission order, default-handler position, iterator
//! revalidation, re-entrant handlers, user actions, the modified flag and insert_range.
//! Created: 2026-11-17
//! Architecture: Pure buffer scenarios record every signal through the d04 recorder and compare
//! whole sequences with gtktextbuffer.c: the class handler of insert-text and delete-range edits
//! and emits changed and notify::cursor-position before after-phase handlers run.

use crate::deep_d04_harness::{at, offset_of, record_buffer, take};
use crate::fixture::NameLog;
use hex_toolkit::text_buffer::TextBufferOperationKind;
use hex_toolkit::text_tag::TextTagError;
use hex_toolkit::{TextBuffer, TextBufferError, TextMarkGravity, TextTagProperties, TextTagTable};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const GREETING: &str = "Hello World";

fn strings(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// A buffer holding text with the modified flag cleared, plus its recorder.
fn recorded(text: &str) -> (TextBuffer, NameLog) {
    let buffer = TextBuffer::from_text(text).unwrap();
    buffer.set_modified(false);
    let log = NameLog::default();
    record_buffer(&buffer, &log);
    (buffer, log)
}

#[test]
fn insert_runs_changed_and_cursor_notify_inside_the_default_handler() {
    let (buffer, log) = recorded("");
    let end = buffer.insert_at_cursor("abc").unwrap();
    assert_eq!(end.offset(), 3, "the returned iterator is revalidated");
    assert_eq!(
        take(&log),
        strings(&[
            "insert-text:abc@0",
            "changed",
            "modified-changed:true",
            "changed+after",
            "notify::cursor-position",
            "insert-text:abc@3+after",
        ])
    );

    // The after phase sees the iterator at the end of the inserted text, also mid-buffer.
    buffer.insert(at(&buffer, 1), "XY").unwrap();
    assert_eq!(
        take(&log),
        strings(&[
            "insert-text:XY@1",
            "changed",
            "changed+after",
            "notify::cursor-position",
            "insert-text:XY@3+after",
        ])
    );
    assert_eq!(buffer.text(), "aXYbc");

    // Empty text emits nothing at all (gtk_text_buffer_emit_insert checks len > 0).
    buffer.insert(at(&buffer, 2), "").unwrap();
    assert!(log.names().is_empty(), "{:?}", log.names());
}

#[test]
fn delete_range_orders_selection_notify_before_changed_and_collapses_after_iters() {
    let (buffer, log) = recorded(GREETING);
    buffer.select_range(at(&buffer, 8), at(&buffer, 3)).unwrap();
    log.clear();
    // Reversed endpoints are ordered before emission; the selection inside is deleted.
    buffer.delete(at(&buffer, 9), at(&buffer, 2)).unwrap();
    assert_eq!(
        take(&log),
        strings(&[
            "delete-range:2-9",
            "notify::has-selection",
            "changed",
            "modified-changed:true",
            "changed+after",
            "notify::cursor-position",
            "delete-range:2-2+after",
        ])
    );
    assert_eq!(buffer.text(), "Held");
    assert!(!buffer.has_selection());
    assert_eq!(
        buffer.cursor_position(),
        2,
        "marks inside collapse to the start"
    );

    // Equal endpoints return before any emission (gtk_text_buffer_emit_delete).
    buffer.delete(at(&buffer, 1), at(&buffer, 1)).unwrap();
    assert!(log.names().is_empty());
}

#[test]
fn stopping_an_operation_skips_the_default_and_the_after_phase() {
    let (buffer, log) = recorded(GREETING);
    let stopper = buffer.connect_before_operation(|operation| {
        if matches!(operation.kind, TextBufferOperationKind::DeleteRange { .. }) {
            operation.stop_emission();
        }
    });
    let collapsed = buffer.delete(at(&buffer, 0), at(&buffer, 5)).unwrap();
    assert_eq!(collapsed.offset(), 0);
    assert_eq!(take(&log), strings(&["delete-range:0-5"]));
    assert_eq!(buffer.text(), GREETING);
    assert!(!buffer.modified());

    // An after-phase handler that stops the emission keeps later after handlers from running.
    assert!(buffer.disconnect_before_operation(stopper));
    let late = Rc::new(Cell::new(0));
    buffer.connect_after_operation(|operation| operation.stop_emission());
    let counter = late.clone();
    buffer.connect_after_operation(move |_| counter.set(counter.get() + 1));
    buffer.insert(at(&buffer, 0), ">").unwrap();
    assert_eq!(late.get(), 0, "stopped in the after phase");
    assert_eq!(buffer.text(), ">Hello World");
}

#[test]
fn an_after_handler_tags_inserted_text_through_the_revalidated_iterator() {
    let buffer = TextBuffer::new();
    let tag = buffer
        .create_tag(Some("typed"), TextTagProperties::default())
        .unwrap();
    let handle = tag.admission().unwrap();
    let weak = buffer.downgrade();
    buffer.connect_after_operation(move |operation| {
        let TextBufferOperationKind::InsertText { position, text } = &operation.kind else {
            return;
        };
        let buffer = weak.upgrade().unwrap();
        let length = text.chars().count() as i64;
        let start = at(&buffer, position.offset() as i64 - length);
        buffer.apply_tag(handle, start, *position).unwrap();
    });
    buffer.insert(buffer.start_iter(), "one ").unwrap();
    buffer.insert(buffer.end_iter(), "three").unwrap();
    buffer.insert(at(&buffer, 4), "two ").unwrap();
    assert_eq!(buffer.text(), "one two three");
    let image = buffer.snapshot();
    let ranges: Vec<(usize, usize)> = image
        .tag_ranges(handle)
        .unwrap()
        .iter()
        .map(|range| (range.start, range.end))
        .collect();
    assert_eq!(ranges, [(0, 13)], "adjacent tagged runs merge");
}

#[test]
fn a_before_handler_that_edits_invalidates_the_pending_insertion() {
    let (buffer, log) = recorded("abc");
    let nested = Rc::new(Cell::new(false));
    let weak = buffer.downgrade();
    let guard = nested.clone();
    buffer.connect_before_operation(move |operation| {
        if guard.get() || !matches!(operation.kind, TextBufferOperationKind::InsertText { .. }) {
            return;
        }
        guard.set(true);
        let buffer = weak.upgrade().unwrap();
        buffer.insert(buffer.start_iter(), ">").unwrap();
    });
    // GTK requires a before handler not to invalidate the location; the default handler then
    // refuses the stale iterator instead of inserting at a wrong place.
    assert_eq!(
        buffer.insert(at(&buffer, 3), "!"),
        Err(TextBufferError::StaleIter)
    );
    assert_eq!(buffer.text(), ">abc");
    assert_eq!(
        take(&log),
        strings(&[
            "insert-text:!@3",
            "insert-text:>@0",
            "changed",
            "modified-changed:true",
            "changed+after",
            "notify::cursor-position",
            "insert-text:>@1+after",
        ])
    );
}

#[test]
fn changed_handlers_may_edit_and_nested_emissions_complete_first() {
    let (buffer, log) = recorded("");
    let weak = buffer.downgrade();
    let once = Cell::new(false);
    buffer.connect_changed(move |_| {
        if once.replace(true) {
            return;
        }
        let buffer = weak.upgrade().unwrap();
        buffer.insert(buffer.end_iter(), "!").unwrap();
    });
    buffer.insert(buffer.start_iter(), "hi").unwrap();
    assert_eq!(buffer.text(), "hi!");
    // The nested insertion runs entirely inside the outer changed emission, after the
    // recorder's earlier changed handler; the outer class handler finds modified already set.
    assert_eq!(
        take(&log),
        strings(&[
            "insert-text:hi@0",
            "changed",
            "insert-text:!@2",
            "changed",
            "modified-changed:true",
            "changed+after",
            "notify::cursor-position",
            "insert-text:!@3+after",
            "changed+after",
            "notify::cursor-position",
            "insert-text:hi@2+after",
        ])
    );
}

#[test]
fn modified_flag_toggles_from_changed_handlers_in_both_phases() {
    let (buffer, log) = recorded("");
    buffer.set_modified(true);
    assert_eq!(take(&log), strings(&["modified-changed:true"]));
    buffer.set_modified(true);
    assert!(log.names().is_empty(), "an equal flag is silent");

    // A before handler clears the flag; the class handler sets it again; an after handler
    // clears it once more, as an application saving on every change would.
    let weak = buffer.downgrade();
    let first = buffer.connect_changed(move |_| weak.upgrade().unwrap().set_modified(false));
    let weak = buffer.downgrade();
    let second = buffer.connect_changed_after(move |_| weak.upgrade().unwrap().set_modified(false));
    buffer.insert_at_cursor("x").unwrap();
    assert_eq!(
        take(&log),
        strings(&[
            "insert-text:x@0",
            "changed",
            "modified-changed:false",
            "modified-changed:true",
            "changed+after",
            "modified-changed:false",
            "notify::cursor-position",
            "insert-text:x@1+after",
        ])
    );
    assert!(!buffer.modified());
    assert!(buffer.disconnect_changed(first));
    assert!(buffer.disconnect_changed(second));

    // Tag changes and mark moves never set the flag.
    let tag = buffer
        .create_tag(None, TextTagProperties::default())
        .unwrap()
        .admission()
        .unwrap();
    buffer
        .apply_tag(tag, at(&buffer, 0), at(&buffer, 1))
        .unwrap();
    buffer.place_cursor(at(&buffer, 0)).unwrap();
    assert!(!buffer.modified());
}

#[test]
fn apply_and_remove_tag_emit_without_changed_and_order_their_iterators() {
    let (buffer, log) = recorded(GREETING);
    let tag = buffer
        .create_tag(Some("bold"), TextTagProperties::default())
        .unwrap();
    let handle = tag.admission().unwrap();
    buffer
        .apply_tag(handle, at(&buffer, 7), at(&buffer, 2))
        .unwrap();
    assert_eq!(
        take(&log),
        strings(&["apply-tag:2-7", "apply-tag:2-7+after"])
    );
    buffer
        .remove_tag_by_name("bold", at(&buffer, 3), at(&buffer, 5))
        .unwrap();
    assert_eq!(
        take(&log),
        strings(&["remove-tag:3-5", "remove-tag:3-5+after"])
    );
    assert!(!buffer.modified(), "tags do not modify the buffer");
    let image = buffer.snapshot();
    let ranges: Vec<(usize, usize)> = image
        .tag_ranges(handle)
        .unwrap()
        .iter()
        .map(|range| (range.start, range.end))
        .collect();
    assert_eq!(ranges, [(2, 3), (5, 7)]);

    // gtk_text_buffer_emit_tag has no empty-range check: an empty range still emits.
    buffer
        .apply_tag(handle, at(&buffer, 4), at(&buffer, 4))
        .unwrap();
    assert_eq!(
        take(&log),
        strings(&["apply-tag:4-4", "apply-tag:4-4+after"])
    );

    // A tag of another table is refused before any emission.
    let other = TextBuffer::new();
    let foreign = other
        .create_tag(None, TextTagProperties::default())
        .unwrap()
        .admission()
        .unwrap();
    assert!(
        buffer
            .apply_tag(foreign, at(&buffer, 0), at(&buffer, 2))
            .is_err()
    );
    assert!(log.names().is_empty());
}

#[test]
fn mark_set_follows_every_explicit_move_and_mark_deleted_sees_a_deleted_mark() {
    let (buffer, log) = recorded(GREETING);
    let mark = buffer
        .create_mark_object(Some("spot"), at(&buffer, 4), TextMarkGravity::Left)
        .unwrap();
    let handle = mark.admission().unwrap();
    buffer.move_mark(handle, at(&buffer, 4)).unwrap();
    buffer.move_mark_by_name("spot", at(&buffer, 6)).unwrap();
    assert_eq!(
        take(&log),
        strings(&["mark-set:spot@4", "mark-set:spot@4", "mark-set:spot@6"]),
        "an unchanged position still emits mark-set"
    );

    // Text edits move marks silently.
    buffer.insert(at(&buffer, 0), "__").unwrap();
    assert!(!log.names().iter().any(|name| name.starts_with("mark-set")));
    assert_eq!(offset_of(&buffer, &mark), 8);
    log.clear();

    let deleted_inside = Rc::new(Cell::new(None));
    let seen = deleted_inside.clone();
    let body = mark.clone();
    buffer.connect_mark_deleted(move |_| seen.set(Some(body.get_deleted())));
    buffer.delete_mark(handle).unwrap();
    assert_eq!(take(&log), strings(&["mark-deleted:spot"]));
    assert_eq!(
        deleted_inside.get(),
        Some(true),
        "the mark is gone while handlers run"
    );
    assert_eq!(
        buffer.move_mark(handle, at(&buffer, 0)),
        Err(TextBufferError::StaleMark)
    );
    assert!(log.names().is_empty());
}

#[test]
fn a_mark_set_handler_moving_another_mark_nests_its_emission() {
    let (buffer, log) = recorded(GREETING);
    let follower = buffer
        .create_mark_object(Some("follower"), at(&buffer, 0), TextMarkGravity::Right)
        .unwrap();
    let handle = follower.admission().unwrap();
    log.clear();
    let weak = buffer.downgrade();
    buffer.connect_mark_set(move |event| {
        let buffer = weak.upgrade().unwrap();
        if event.mark == buffer.get_insert() {
            let location = event.location.unwrap();
            buffer.move_mark(handle, location).unwrap();
        }
    });
    buffer.place_cursor(at(&buffer, 5)).unwrap();
    // select_range emits mark-set for insert then for selection_bound; the follower's
    // nested emission completes inside the insert emission.
    assert_eq!(
        take(&log),
        strings(&[
            "mark-set:insert@5",
            "mark-set:follower@5",
            "notify::cursor-position",
            "mark-set:selection_bound@5",
        ])
    );
    assert_eq!(offset_of(&buffer, &follower), 5);
}

#[test]
fn user_actions_nest_and_wrap_interactive_edits_and_selection_deletion() {
    let (buffer, log) = recorded(GREETING);
    assert!(
        buffer
            .insert_interactive(at(&buffer, 5), ",", true)
            .unwrap()
    );
    assert_eq!(
        take(&log),
        strings(&[
            "begin-user-action",
            "insert-text:,@5",
            "changed",
            "modified-changed:true",
            "changed+after",
            "notify::cursor-position",
            "insert-text:,@6+after",
            "end-user-action",
        ])
    );

    // Nesting emits only the outer boundaries; inner edits sit between them.
    buffer.begin_user_action();
    buffer.begin_user_action();
    buffer.insert(buffer.end_iter(), "!").unwrap();
    buffer.end_user_action().unwrap();
    buffer.insert(buffer.end_iter(), "?").unwrap();
    buffer.end_user_action().unwrap();
    let names = take(&log);
    assert_eq!(names.first().map(String::as_str), Some("begin-user-action"));
    assert_eq!(names.last().map(String::as_str), Some("end-user-action"));
    assert_eq!(
        names
            .iter()
            .filter(|name| name.contains("user-action"))
            .count(),
        2
    );
    assert_eq!(buffer.text(), "Hello, World!?");

    // Interactive selection deletion opens one action and, like gtk_text_buffer_delete_
    // interactive, tracks the range with two anonymous marks; a plain one opens none.
    buffer.select_range(at(&buffer, 0), at(&buffer, 7)).unwrap();
    log.clear();
    assert!(buffer.delete_selection(true, true).unwrap());
    let names = take(&log);
    assert_eq!(names.first().map(String::as_str), Some("begin-user-action"));
    assert_eq!(
        names[1..3],
        strings(&["mark-set:anon@0", "mark-set:anon@7"])
    );
    assert!(names.contains(&"delete-range:0-7".to_owned()), "{names:?}");
    assert_eq!(names.last().map(String::as_str), Some("end-user-action"));
    buffer.select_range(at(&buffer, 0), at(&buffer, 1)).unwrap();
    log.clear();
    assert!(buffer.delete_selection(false, true).unwrap());
    assert!(!take(&log).iter().any(|name| name.contains("user-action")));
    assert_eq!(
        buffer.end_user_action(),
        Err(TextBufferError::UnbalancedUserAction)
    );
}

#[test]
fn user_action_boundaries_see_the_depth_and_the_end_handler_may_edit() {
    let (buffer, log) = recorded("b");
    let weak = buffer.downgrade();
    let depths = Rc::new(RefCell::new(Vec::new()));
    let seen = depths.clone();
    buffer.connect_user_action(move |event| {
        let buffer = weak.upgrade().unwrap();
        seen.borrow_mut().push(buffer.user_action_depth());
        // The grouped edit is finished once end-user-action runs, so editing is safe here.
        if event.kind == hex_toolkit::TextUserActionKind::Ended && !buffer.text().ends_with('!') {
            buffer.insert(buffer.end_iter(), "!").unwrap();
        }
    });
    assert!(buffer.insert_interactive_at_cursor("c", true).unwrap());
    assert_eq!(buffer.text(), "bc!");
    // The count rises before begin-user-action and falls before end-user-action.
    assert_eq!(*depths.borrow(), [1, 0]);
    assert_eq!(
        take(&log),
        strings(&[
            "begin-user-action",
            "insert-text:c@1",
            "changed",
            "modified-changed:true",
            "changed+after",
            "notify::cursor-position",
            "insert-text:c@2+after",
            "end-user-action",
            "insert-text:!@2",
            "changed",
            "changed+after",
            "notify::cursor-position",
            "insert-text:!@3+after",
        ])
    );
}

#[test]
fn insert_range_copies_runs_then_tags_between_buffers_sharing_a_table() {
    let table = TextTagTable::new();
    let source = TextBuffer::with_tag_table(table.clone());
    source.set_text("plain bold tail").unwrap();
    let bold = source
        .create_tag(Some("bold"), TextTagProperties::default())
        .unwrap()
        .admission()
        .unwrap();
    source
        .apply_tag(bold, at(&source, 6), at(&source, 10))
        .unwrap();

    let target = TextBuffer::with_tag_table(table.clone());
    target.set_text("[]").unwrap();
    let log = NameLog::default();
    record_buffer(&target, &log);
    let image = source.snapshot();
    let end = target
        .insert_range(at(&target, 1), &image, at(&source, 2), at(&source, 13))
        .unwrap();
    assert_eq!(target.text(), "[ain bold ta]");
    assert_eq!(end.offset(), 12);
    let operations: Vec<String> = take(&log)
        .into_iter()
        .filter(|name| name.contains("-text:") || name.contains("-tag:"))
        .filter(|name| !name.ends_with("+after"))
        .collect();
    assert_eq!(
        operations,
        strings(&[
            "insert-text:ain @1",
            "insert-text:bold@5",
            "apply-tag:5-9",
            "insert-text: ta@9",
        ])
    );

    // A buffer with another table refuses the range before any emission.
    let other = TextBuffer::new();
    other.set_text("x").unwrap();
    let other_log = NameLog::default();
    record_buffer(&other, &other_log);
    assert_eq!(
        other.insert_range(other.start_iter(), &image, at(&source, 0), at(&source, 4)),
        Err(TextBufferError::Tag(TextTagError::ForeignHandle))
    );
    assert!(other_log.names().is_empty());
}

#[test]
fn set_text_deletes_then_inserts_through_signals() {
    let (buffer, log) = recorded("old");
    let texts = Rc::new(RefCell::new(Vec::new()));
    let sink = texts.clone();
    let weak = buffer.downgrade();
    buffer.connect_text_property_notify(move || {
        sink.borrow_mut().push(weak.upgrade().unwrap().text());
    });
    buffer.set_text("new").unwrap();
    assert_eq!(
        take(&log),
        strings(&[
            "delete-range:0-3",
            "changed",
            "modified-changed:true",
            "changed+after",
            "notify::cursor-position",
            "delete-range:0-0+after",
            "insert-text:new@0",
            "changed",
            "changed+after",
            "notify::cursor-position",
            "insert-text:new@3+after",
        ])
    );
    // The changed class handler notifies text once per edit.
    assert_eq!(*texts.borrow(), ["", "new"]);
    assert_eq!(buffer.cursor_position(), 3);
}
