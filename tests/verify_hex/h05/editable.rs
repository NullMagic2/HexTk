//! Module: hex_toolkit.tests.verify_hex.h05.editable
//! Purpose: Prove bounded scalar editing, directional endpoints, user policy, observers, shared
//! buffers, maximum length phases, buffer replacement and lazy buffers.
//! Created: 2026-11-18
//! Architecture: Scenarios drive EditableBuffer and EditableModel through the public API and
//! record buffer signals and committed model changes into one Log, so order and payloads are
//! asserted exactly; expectations follow gtkentrybuffer.c and gtkeditable.c.

use crate::hex_h05_support::Log;
use hex_toolkit::editable::{
    EditableBuffer, EditableBufferProperty, EditableChangeKind, EditableError, EditableModel,
    MAX_EDITABLE_BYTES, MAX_EDITABLE_CHARACTERS, TextSelection,
};
use hex_toolkit::entry::Entry;
use std::cell::Cell;
use std::rc::Rc;

/// Two-byte, three-byte and four-byte scalars, so scalar and byte indices differ.
const MIXED: &str = "aé€😀b";
const MIXED_BYTES: usize = 1 + 2 + 3 + 4 + 1;

fn record_buffer(buffer: &EditableBuffer, log: &Log) {
    let sink = log.clone();
    buffer.connect_inserted_text(move |event| {
        sink.push(format!(
            "inserted:{}@{}+{}",
            event.text, event.position, event.characters
        ));
    });
    let sink = log.clone();
    buffer.connect_deleted_text(move |event| {
        sink.push(format!("deleted:{}+{}", event.position, event.characters));
    });
    let sink = log.clone();
    buffer.connect_property_notify(move |property| {
        sink.push(match property {
            EditableBufferProperty::Text => "notify:text",
            EditableBufferProperty::Length => "notify:length",
            EditableBufferProperty::MaxLength => "notify:max-length",
        });
    });
}

fn kind_name(kind: EditableChangeKind) -> String {
    match kind {
        EditableChangeKind::Inserted {
            position,
            characters,
        } => format!("inserted@{position}+{characters}"),
        EditableChangeKind::Deleted(range) => format!("deleted:{}-{}", range.start, range.end),
        EditableChangeKind::SelectionChanged => "selection".to_owned(),
        EditableChangeKind::EditableChanged => "editable".to_owned(),
        EditableChangeKind::MaximumLengthChanged => "max-length".to_owned(),
        EditableChangeKind::BufferReplaced => "buffer-replaced".to_owned(),
        EditableChangeKind::BufferTextNotified => "text-notified".to_owned(),
    }
}

fn record_model(model: &EditableModel, log: &Log) {
    let sink = log.clone();
    model.connect_change(move |change| sink.push(kind_name(change.kind)));
    let sink = log.clone();
    model.connect_text_changed(move |snapshot| sink.push(format!("changed:{}", snapshot.text)));
}

#[test]
fn buffer_inserts_bounded_scalar_prefixes_and_reports_exact_intervals() {
    assert_eq!(
        EditableBuffer::new("a\0b").err(),
        Some(EditableError::EmbeddedNul)
    );
    let buffer = EditableBuffer::new(MIXED).unwrap();
    assert_eq!(buffer.length(), 5);
    assert_eq!(buffer.byte_length(), MIXED_BYTES);
    let log = Log::default();
    record_buffer(&buffer, &log);

    // Positions are scalars; a far position clips to the end.
    assert_eq!(buffer.insert_text(3, "ü").unwrap(), 1);
    assert_eq!(buffer.text(), "aé€ü😀b");
    assert_eq!(buffer.insert_text(usize::MAX, "!").unwrap(), 1);
    assert_eq!(buffer.text(), "aé€ü😀b!");
    assert_eq!(
        log.take(),
        [
            "notify:text",
            "notify:length",
            "inserted:ü@3+1",
            "notify:text",
            "notify:length",
            "inserted:!@6+1"
        ]
    );
    assert_eq!(
        buffer.insert_text(0, "x\0").err(),
        Some(EditableError::EmbeddedNul)
    );
    assert_eq!(buffer.insert_text(0, "").unwrap(), 0);
    assert!(log.take().is_empty(), "nothing admitted emits nothing");

    // Deletion clips both ends; an inverted clipped range is refused unchanged.
    assert_eq!(buffer.delete_text(5, Some(99)).unwrap(), 2);
    assert_eq!(buffer.text(), "aé€ü😀");
    assert_eq!(
        buffer.delete_text(4, Some(2)),
        Err(EditableError::InvertedRange)
    );
    assert_eq!(buffer.delete_text(9, None).unwrap(), 0);
    assert_eq!(buffer.text(), "aé€ü😀");
    assert_eq!(log.take(), ["notify:text", "notify:length", "deleted:5+2"]);
    assert_eq!(buffer.byte_length(), "aé€ü😀".len());

    // The byte cap admits only the prefix that fits: one byte left takes "a" not "é".
    let full = EditableBuffer::new(&"z".repeat(MAX_EDITABLE_BYTES - 1)).unwrap();
    assert_eq!(full.insert_text(0, "éa").unwrap(), 0, "é needs two bytes");
    assert_eq!(full.insert_text(0, "aé").unwrap(), 1);
    assert_eq!(full.byte_length(), MAX_EDITABLE_BYTES);
    let clipped = EditableBuffer::new(&"y".repeat(MAX_EDITABLE_BYTES + 7)).unwrap();
    assert_eq!(
        clipped.byte_length(),
        MAX_EDITABLE_BYTES,
        "construction clips"
    );

    // The buffer owns no model; dropping the last handle retires it.
    let weak = buffer.downgrade();
    assert!(weak.upgrade().is_some());
    drop(buffer);
    assert!(weak.upgrade().is_none());
}

#[test]
fn directional_endpoints_shift_after_insertions_and_collapse_inside_deletions() {
    let model = EditableModel::new("abcdef").unwrap();
    model.select_region(4, Some(1));
    let bounds = model.get_selection_bounds();
    assert!(bounds.selected);
    assert_eq!(
        (bounds.anchor, bounds.cursor),
        (4, 1),
        "start is the anchor"
    );
    assert_eq!(bounds.bounds, TextSelection { start: 1, end: 4 });
    assert_eq!(model.snapshot().selection_bounds(), bounds.bounds);

    // Insertion at an endpoint leaves it; strictly before shifts it.
    model.insert_text(1, "XY").unwrap();
    assert_eq!(
        model.snapshot().cursor,
        1,
        "an endpoint at the insertion stays"
    );
    assert_eq!(model.snapshot().selection_anchor, 6);
    model.insert_text(0, "_").unwrap();
    assert_eq!(
        (model.snapshot().cursor, model.snapshot().selection_anchor),
        (2, 7)
    );

    // A deletion covering an endpoint collapses it to the deletion start.
    model.delete_text(5, Some(8)).unwrap();
    assert_eq!(model.text(), "_aXYbf");
    assert_eq!(
        (model.snapshot().cursor, model.snapshot().selection_anchor),
        (2, 5)
    );

    // Signed selection: negative values mean the text end; huge unsigned ones clip.
    model.select_region_signed(-1, 2);
    assert_eq!(
        (model.snapshot().selection_anchor, model.snapshot().cursor),
        (6, 2)
    );
    model.set_position(Some(usize::MAX));
    assert_eq!(model.get_position(), 6);
    assert!(!model.get_selection_bounds().selected);
    model.set_position(None);
    assert_eq!(model.get_position(), 6, "None selects the end");

    // Substrings use scalar indices and clip; inverted ranges refuse.
    let mixed = EditableModel::new(MIXED).unwrap();
    assert_eq!(mixed.get_chars(1, Some(4)).unwrap(), "é€😀");
    assert_eq!(mixed.get_chars(3, None).unwrap(), "😀b");
    assert_eq!(mixed.get_chars(9, None).unwrap(), "");
    assert_eq!(
        mixed.get_chars(4, Some(2)),
        Err(EditableError::InvertedRange)
    );
}

#[test]
fn read_only_user_edits_refuse_while_application_edits_and_selection_still_work() {
    let model = EditableModel::new("hello").unwrap();
    let log = Log::default();
    record_model(&model, &log);
    model.set_editable(false);
    assert!(!model.get_editable());
    assert_eq!(log.take(), ["editable"]);
    model.set_position(Some(2));
    assert_eq!(
        model.get_position(),
        2,
        "read-only text still moves the cursor"
    );
    log.take();
    for refused in [
        model.insert_at_cursor("x"),
        model.replace_selection("x"),
        model.delete_backward(),
        model.delete_forward(),
    ] {
        assert_eq!(refused, Err(EditableError::ReadOnly));
    }
    assert_eq!(model.text(), "hello");
    assert!(log.take().is_empty(), "refusals publish nothing");

    // Application edits ignore the user policy.
    model.insert_text(5, "!").unwrap();
    model.set_text("bye").unwrap();
    assert_eq!(model.text(), "bye");
    model.set_editable(true);
    log.take();

    // A user replacement deletes the selection then inserts the prefix the limit admits,
    // under one coalesced text-changed emission.
    model.set_text("abcdef").unwrap();
    model.set_max_length(6).unwrap();
    model.select_region(1, Some(3));
    log.take();
    model.replace_selection("WXYZ").unwrap();
    assert_eq!(
        model.text(),
        "aWXdef",
        "two deleted scalars make room for two"
    );
    assert_eq!(model.get_position(), 3);
    assert!(!model.get_selection_bounds().selected);
    let names = log.take();
    assert_eq!(
        names
            .iter()
            .filter(|name| name.starts_with("changed:"))
            .count(),
        1,
        "{names:?}"
    );
    assert_eq!(names.last().map(String::as_str), Some("changed:aWXdef"));
    assert_eq!(
        model.insert_at_cursor("\0"),
        Err(EditableError::EmbeddedNul)
    );
    assert_eq!(model.text(), "aWXdef");
}

#[test]
fn user_deletion_removes_the_selection_or_one_adjacent_scalar_atomically() {
    let model = EditableModel::new("a😀cd").unwrap();
    let log = Log::default();
    record_model(&model, &log);

    model.set_position(Some(2));
    log.take();
    model.delete_backward().unwrap();
    assert_eq!(model.text(), "acd");
    assert_eq!(model.get_position(), 1);
    // The buffer's text notification mirrors the text first, then the relayed interval moves
    // the cursor; no separate selection callback follows.
    assert_eq!(log.take(), ["text-notified", "deleted:1-2", "changed:acd"]);

    model.select_region(3, Some(1));
    log.take();
    model.delete_forward().unwrap();
    assert_eq!(
        model.text(),
        "a",
        "a selection wins over the adjacent scalar"
    );
    assert_eq!(model.get_position(), 1);
    assert_eq!(log.take(), ["text-notified", "deleted:1-3", "changed:a"]);

    // At the text edges the adjacent deletion is empty and changes nothing.
    model.delete_forward().unwrap();
    model.set_position(Some(0));
    log.take();
    model.delete_backward().unwrap();
    assert_eq!(model.text(), "a");
    assert!(log.take().is_empty());

    model.set_editable(false);
    model.select_region(0, None);
    assert_eq!(model.delete_backward(), Err(EditableError::ReadOnly));
    assert_eq!(model.text(), "a");
}

#[test]
fn observers_receive_owned_snapshots_and_weak_models_retire_with_their_owner() {
    let buffer = EditableBuffer::new("one").unwrap();
    let model = EditableModel::new_with_buffer(&buffer).unwrap();
    let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = seen.clone();
    let handler = model.connect_change(move |change| sink.borrow_mut().push(change.clone()));
    model.select_region(0, Some(2));
    buffer.insert_text(3, "!").unwrap();
    buffer.insert_text(0, "<").unwrap();
    let changes = seen.borrow().clone();
    // The text notification mirrors each edit; an interval is published only when it moves
    // an endpoint (the insertion at 3 follows both endpoints, the one at 0 shifts them).
    let kinds: Vec<_> = changes.iter().map(|change| change.kind).collect();
    assert_eq!(
        kinds,
        [
            EditableChangeKind::SelectionChanged,
            EditableChangeKind::BufferTextNotified,
            EditableChangeKind::BufferTextNotified,
            EditableChangeKind::Inserted {
                position: 0,
                characters: 1
            },
        ]
    );
    assert_eq!((changes[0].before.cursor, changes[0].after.cursor), (0, 2));
    assert_eq!(changes[1].before.text, "one");
    assert_eq!(changes[1].after.text, "one!");
    assert_eq!(changes[1].after.character_count, 4);
    assert_eq!((changes[3].before.cursor, changes[3].after.cursor), (2, 3));
    assert_eq!(
        changes[3].after.selection_anchor, 0,
        "an endpoint equal to the insertion point stays"
    );
    assert!(model.disconnect_change(handler));
    assert!(
        !model.disconnect_change(handler),
        "a second disconnect is refused"
    );

    // A model observer may hold the model weakly; dropping the model leaves the buffer usable.
    let weak = model.downgrade();
    let reached = Rc::new(Cell::new(0));
    let count = reached.clone();
    let probe = weak.clone();
    buffer.connect_inserted_text(move |_| {
        if probe.upgrade().is_some() {
            count.set(count.get() + 1);
        }
    });
    buffer.insert_text(0, "a").unwrap();
    assert_eq!(reached.get(), 1);
    drop(model);
    assert!(weak.upgrade().is_none());
    buffer.insert_text(0, "b").unwrap();
    assert_eq!(buffer.text(), "ba<one!");
    assert_eq!(reached.get(), 1, "the retired model is not resurrected");
}

#[test]
fn maximum_length_clamps_then_deletes_excess_before_assigning_and_notifying() {
    let buffer = EditableBuffer::new("abcdef").unwrap();
    let model = EditableModel::new_with_buffer(&buffer).unwrap();
    model.set_position(Some(6));
    let log = Log::default();
    record_buffer(&buffer, &log);
    let sink = log.clone();
    model.connect_max_length_changed(move |change| {
        sink.push(format!(
            "model-max:{}->{}",
            change.before.max_length, change.after.max_length
        ));
    });

    buffer.set_max_length_clamped(4);
    assert_eq!(buffer.text(), "abcd");
    assert_eq!(buffer.get_max_length(), 4);
    assert_eq!(model.get_position(), 4, "the cursor follows the deletion");
    assert_eq!(
        log.take(),
        [
            "notify:text",
            "notify:length",
            "deleted:4+2",
            "model-max:0->4",
            "notify:max-length"
        ]
    );
    // An equal limit is silent in GTK 3.24.52 (gtk-k03 probe): nothing to relay.
    buffer.set_max_length_clamped(4);
    assert!(log.take().is_empty());
    assert_eq!(
        buffer.insert_text(0, "xyz").unwrap(),
        0,
        "the limit is full"
    );

    // Negative clamps to zero (unlimited); oversized clamps to the GTK cap.
    buffer.set_max_length_clamped(-9);
    assert_eq!(buffer.get_max_length(), 0);
    buffer.set_max_length_clamped(i32::MAX);
    assert_eq!(buffer.get_max_length(), MAX_EDITABLE_CHARACTERS);
    assert_eq!(
        model.set_max_length(MAX_EDITABLE_CHARACTERS + 1),
        Err(EditableError::MaximumLengthTooLarge)
    );
    assert_eq!(buffer.get_max_length(), MAX_EDITABLE_CHARACTERS);
    model.set_max_length(2).unwrap();
    assert_eq!(buffer.text(), "ab");

    // Entry delegates the signed clamp to its buffer.
    let entry = Entry::new_with_buffer(&buffer).unwrap();
    entry.set_max_length(-1).unwrap();
    assert_eq!(entry.get_max_length().unwrap(), 0);
    entry.set_max_length(1).unwrap();
    assert_eq!(entry.get_text().unwrap(), "a");
    assert_eq!(buffer.text(), "a", "the entry shares the exact buffer");
}

#[test]
fn shared_buffer_edits_move_every_attached_model_and_set_text_runs_two_phases() {
    let buffer = EditableBuffer::new("hello world").unwrap();
    let first = EditableModel::new_with_buffer(&buffer).unwrap();
    let second = EditableModel::new_with_buffer(&buffer).unwrap();
    first.set_position(Some(11));
    second.select_region(6, Some(11));
    let log = Log::default();
    record_buffer(&buffer, &log);

    first.insert_text(0, ">> ").unwrap();
    assert_eq!(first.get_position(), 14);
    assert_eq!(
        (second.snapshot().selection_anchor, second.snapshot().cursor),
        (9, 14),
        "a peer model follows the shared interval"
    );
    second.delete_selection().unwrap();
    assert_eq!(first.text(), ">> hello ");
    assert_eq!(first.get_position(), 9);
    log.take();

    // set_text deletes then inserts; property notifications coalesce to the end.
    buffer.set_text("new").unwrap();
    assert_eq!(
        log.take(),
        [
            "deleted:0+9",
            "inserted:new@0+3",
            "notify:length",
            "notify:text"
        ]
    );
    assert_eq!((first.get_position(), second.get_position()), (0, 0));
    assert_eq!(buffer.set_text("bad\0"), Err(EditableError::EmbeddedNul));
    assert_eq!(
        buffer.text(),
        "new",
        "a refused replacement changes nothing"
    );
    assert!(log.take().is_empty());

    // An equal replacement still deletes and reinserts (no text diffing).
    buffer.set_text("new").unwrap();
    assert_eq!(
        log.take(),
        [
            "deleted:0+3",
            "inserted:new@0+3",
            "notify:length",
            "notify:text"
        ]
    );

    // Entries adopt the exact shared buffer without resetting its limit.
    buffer.set_max_length_clamped(5);
    let entry = Entry::new_with_buffer(&buffer).unwrap();
    assert!(entry.peek_buffer().is_some_and(|adopted| adopted == buffer));
    assert_eq!(entry.get_max_length().unwrap(), 5);
    entry.editable().insert_text(3, "!!!").unwrap();
    assert_eq!(first.text(), "new!!", "the shared limit admits two scalars");
}

#[test]
fn buffer_replacement_moves_membership_publishes_and_resets_the_cursor() {
    let old = EditableBuffer::new("old text").unwrap();
    let model = EditableModel::new_with_buffer(&old).unwrap();
    model.set_position(Some(5));
    let log = Log::default();
    record_model(&model, &log);
    let sink = log.clone();
    model.connect_buffer_replaced(move |change| {
        sink.push(format!(
            "replaced:{:?}->{:?}",
            change.previous.as_ref().map(EditableBuffer::text),
            change.current.as_ref().map(EditableBuffer::text)
        ));
    });

    let new = EditableBuffer::new("fresh").unwrap();
    model.set_buffer_optional(Some(&new)).unwrap();
    assert_eq!(model.text(), "fresh");
    assert_eq!(model.get_position(), 0, "set_buffer resets the cursor");
    let names = log.take();
    assert_eq!(names[0], "buffer-replaced", "{names:?}");
    assert!(
        names.contains(&"replaced:Some(\"old text\")->Some(\"fresh\")".to_owned()),
        "{names:?}"
    );
    assert!(names.contains(&"changed:fresh".to_owned()), "{names:?}");

    // The old buffer no longer drives the model; the new one does.
    old.insert_text(0, "zz").unwrap();
    assert!(
        log.take().is_empty(),
        "membership moved away from the old buffer"
    );
    new.insert_text(0, "a").unwrap();
    assert_eq!(model.text(), "afresh");
    log.take();

    // Replacing without moving the cursor keeps the clipped endpoint and returns the old one.
    model.set_position(Some(6));
    let short = EditableBuffer::new("ab").unwrap();
    let previous = model.replace_buffer(Some(&short));
    assert!(previous.is_some_and(|previous| previous == new));
    assert_eq!(
        model.get_position(),
        2,
        "the endpoint clips to the new text"
    );
}

#[test]
fn absent_buffers_stay_empty_until_acquired_lazily_on_demand() {
    let model = EditableModel::new_without_buffer();
    assert!(model.peek_buffer().is_none());
    assert_eq!(model.text(), "");
    assert_eq!(model.length(), 0);
    assert_eq!(model.get_max_length(), 0);
    assert!(
        model.peek_buffer().is_none(),
        "queries do not force a buffer"
    );
    assert!(model.get_editable());

    // Endpoint defaults resolve against a lazily created empty buffer.
    model.set_position(Some(3));
    assert_eq!(model.get_position(), 0);
    let acquired = model.peek_buffer().expect("set_position acquired a buffer");
    assert_eq!(acquired.text(), "");
    assert!(
        model.buffer().unwrap() == acquired,
        "acquisition happens once"
    );

    // Clearing the buffer commits absence; the next user edit acquires a fresh one.
    let previous = model.replace_buffer(None);
    assert!(previous.is_some_and(|previous| previous == acquired));
    assert!(model.peek_buffer().is_none());
    model.insert_at_cursor("hi").unwrap();
    let fresh = model.peek_buffer().expect("the edit acquired a buffer");
    assert!(fresh != acquired);
    assert_eq!(fresh.text(), "hi");

    // A lazy Entry acquires its buffer on the first text query.
    let entry = Entry::new_lazy().unwrap();
    assert!(entry.peek_buffer().is_none());
    assert_eq!(entry.get_text().unwrap(), "");
    assert!(entry.peek_buffer().is_some());
    entry.set_buffer_optional(None).unwrap();
    assert!(
        entry.peek_buffer().is_some(),
        "an Entry replaces an absent buffer with a fresh empty one"
    );
}

#[test]
fn insert_and_delete_requests_can_move_stop_or_reenter_the_edit() {
    let model = EditableModel::new("12").unwrap();
    let busy = Rc::new(Cell::new(false));
    let guard = busy.clone();
    let weak = model.downgrade();
    model.connect_insert_text(move |request| {
        if guard.get() {
            return false;
        }
        let digits: String = request.text.chars().filter(char::is_ascii_digit).collect();
        guard.set(true);
        let model = weak.upgrade().expect("model outlives its emission");
        let end = model.insert_text(request.position.get(), &digits).unwrap();
        guard.set(false);
        request.position.set(end);
        true
    });
    let after = Rc::new(Cell::new(usize::MAX));
    let seen = after.clone();
    model.connect_insert_text_after(move |request| {
        seen.set(request.position.get());
        false
    });
    assert_eq!(model.insert_text(1, "a3b4").unwrap(), 3);
    assert_eq!(model.text(), "1342");
    assert_eq!(
        after.get(),
        3,
        "only the nested default insertion ran after handlers"
    );

    let blocked = model.connect_delete_text(|request| request.start == 0);
    model.delete_text(0, Some(2)).unwrap();
    assert_eq!(model.text(), "1342", "a stopped deletion leaves the text");
    model.delete_text(2, None).unwrap();
    assert_eq!(model.text(), "13");
    assert!(model.disconnect_delete_text(blocked));
    model.delete_text(0, Some(1)).unwrap();
    assert_eq!(model.text(), "3");
}
