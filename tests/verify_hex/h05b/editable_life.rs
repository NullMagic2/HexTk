//! Module: hex_toolkit.tests.verify_hex.h05b.editable_life
//! Purpose: Prove EditableBuffer and EditableModel lifecycles: lazy acquisition, adoption and
//! replacement, peer membership across model drops, observer histories, limit phases, and the
//! terminal refusal of a model whose owning Entry was destroyed.
//! Created: 2026-11-24
//! Architecture: Buffers are shared text and limit authorities; models keep their own endpoints.
//! Scenarios record buffer observers, model changes and replacement callbacks into one Log and
//! compare exact intervals; expectations follow gtkentrybuffer.c and gtkentry.c 3.24.

use crate::hex_h05_support::Log;
use hex_toolkit::editable::{
    EditableBuffer, EditableChangeKind, EditableError, EditableModel, MAX_EDITABLE_BYTES,
    MAX_EDITABLE_CHARACTERS,
};
use hex_toolkit::entry::{Entry, EntryError};
use hex_toolkit::widget::WidgetError;
use std::rc::Rc;

fn record_buffer(buffer: &EditableBuffer, log: &Log) {
    let sink = log.clone();
    buffer.connect_inserted_text(move |event| {
        sink.push(format!(
            "inserted:{}+{}:{}",
            event.position, event.characters, event.text
        ))
    });
    let sink = log.clone();
    buffer.connect_deleted_text(move |event| {
        sink.push(format!("deleted:{}+{}", event.position, event.characters))
    });
    let sink = log.clone();
    buffer.connect_property_notify(move |property| sink.push(format!("notify:{property:?}")));
}

fn kind(kind: EditableChangeKind) -> String {
    match kind {
        EditableChangeKind::Inserted {
            position,
            characters,
        } => format!("Inserted({position}+{characters})"),
        EditableChangeKind::Deleted(range) => format!("Deleted({}-{})", range.start, range.end),
        other => format!("{other:?}"),
    }
}

fn record_model(model: &EditableModel, log: &Log, name: &str) {
    let sink = log.clone();
    let label = name.to_owned();
    model.connect_change(move |change| sink.push(format!("{label}:{}", kind(change.kind))));
    let sink = log.clone();
    let label = name.to_owned();
    model.connect_buffer_replaced(move |change| {
        sink.push(format!(
            "{label}:replaced:{}->{}",
            change
                .previous
                .as_ref()
                .map_or("none".to_owned(), EditableBuffer::text),
            change
                .current
                .as_ref()
                .map_or("none".to_owned(), EditableBuffer::text)
        ))
    });
}

#[test]
fn lazy_models_stay_absent_until_acquisition_and_adopt_exactly_once() {
    let model = EditableModel::new_without_buffer();
    let log = Log::default();
    record_model(&model, &log, "m");
    assert!(model.peek_buffer().is_none());
    assert_eq!(
        (model.text(), model.length(), model.get_max_length()),
        (String::new(), 0, 0)
    );
    model.set_editable(false);
    assert!(
        !model.get_editable(),
        "editing policy is independent of authority"
    );
    assert!(
        model.peek_buffer().is_none(),
        "policy writes never acquire a buffer"
    );
    assert_eq!(log.take(), ["m:EditableChanged"]);

    // Reading characters acquires an empty buffer through the replacement path.
    assert_eq!(model.get_chars(0, None).unwrap(), "");
    let acquired = model.peek_buffer().expect("acquired lazily");
    assert_eq!(log.take(), ["m:replaced:none->"]);
    assert_eq!(
        model.buffer().unwrap(),
        acquired,
        "a second acquisition reuses it"
    );
    assert!(log.names().is_empty());

    // Explicit absence commits before callbacks and edits of the old authority stop arriving.
    let sink = log.clone();
    let weak = model.downgrade();
    model.connect_buffer_replaced(move |_| {
        let absent = weak.upgrade().unwrap().peek_buffer().is_none();
        sink.push(format!("absent-in-callback:{absent}"));
    });
    assert_eq!(model.replace_buffer(None), Some(acquired.clone()));
    assert_eq!(log.take(), ["m:replaced:->none", "absent-in-callback:true"]);
    acquired.insert_text(0, "orphan").unwrap();
    assert_eq!(
        model.text(),
        "",
        "a released buffer no longer reaches the model"
    );
    assert!(log.names().is_empty());

    // set_buffer_optional(None) on a model with a buffer ends on a fresh one, cursor zero.
    let shared = EditableBuffer::new("xyz").unwrap();
    model.set_buffer_optional(Some(&shared)).unwrap();
    model.set_position(Some(3));
    log.take();
    model.set_buffer_optional(None).unwrap();
    let fresh = model
        .peek_buffer()
        .expect("a fresh buffer replaces the absence");
    assert_ne!(fresh, shared);
    assert_eq!(model.get_position(), 0);
    let names = log.take();
    assert_eq!(names.first().map(String::as_str), Some("m:BufferReplaced"));
    assert!(
        names.contains(&"m:replaced:xyz->none".to_owned()),
        "{names:?}"
    );
    assert!(names.contains(&"m:replaced:none->".to_owned()), "{names:?}");

    let weak = model.downgrade();
    drop(model);
    assert!(
        weak.upgrade().is_none(),
        "callbacks capture the model weakly"
    );
    shared.insert_text(0, "!").unwrap();
    assert_eq!(shared.text(), "!xyz", "the buffer outlives every model");
}

#[test]
fn peers_follow_one_authority_until_dropped_and_replacement_resets_the_cursor() {
    let shared = EditableBuffer::new("hello").unwrap();
    let first = EditableModel::new_with_buffer(&shared).unwrap();
    let second = EditableModel::new_with_buffer(&shared).unwrap();
    let log = Log::default();
    record_model(&first, &log, "a");
    record_model(&second, &log, "b");
    first.select_region(1, Some(4));
    second.set_position(Some(5));
    log.take();

    shared.insert_text(0, ">>").unwrap();
    assert_eq!(first.get_selection_bounds().bounds.start, 3);
    assert_eq!(second.get_position(), 7);
    assert_eq!(
        log.take(),
        [
            "a:BufferTextNotified",
            "b:BufferTextNotified",
            "a:Inserted(0+2)",
            "b:Inserted(0+2)"
        ],
        "the text notification mirrors first, then intervals in connection order"
    );
    shared.delete_text(2, Some(4)).unwrap();
    assert_eq!(
        (first.get_selection_bounds().anchor, first.get_position()),
        (2, 4),
        "an endpoint inside the deletion collapses to its start"
    );
    assert_eq!(
        log.take(),
        [
            "a:BufferTextNotified",
            "b:BufferTextNotified",
            "a:Deleted(2-4)",
            "b:Deleted(2-4)"
        ]
    );

    // A dropped peer leaves membership; the survivor keeps following.
    let weak = second.downgrade();
    drop(second);
    assert!(weak.upgrade().is_none());
    shared.insert_text(7, "!").unwrap();
    assert_eq!(
        log.take(),
        ["a:BufferTextNotified"],
        "the end insertion moves no endpoint"
    );
    assert_eq!(first.text(), ">>llo!", "text mirrors the authority");

    // Replacement moves membership and resets the cursor; the old authority is left alone.
    let other = EditableBuffer::new("new text").unwrap();
    first.set_buffer_optional(Some(&other)).unwrap();
    assert_eq!(first.get_position(), 0);
    assert_eq!(first.text(), "new text");
    let names = log.take();
    assert_eq!(names[0], "a:BufferReplaced");
    assert!(
        names.contains(&"a:replaced:>>llo!->new text".to_owned()),
        "{names:?}"
    );
    shared.insert_text(0, "x").unwrap();
    assert!(
        log.names().is_empty(),
        "the old authority no longer reaches the model"
    );
    other.insert_text(0, ".").unwrap();
    assert_eq!(
        log.take(),
        ["a:BufferTextNotified"],
        "the cursor at zero stays"
    );
    assert_eq!(shared.text(), "x>>llo!");
}

#[test]
fn buffer_observers_keep_exact_accepted_intervals_and_disconnect_independently() {
    let buffer = EditableBuffer::new("ab").unwrap();
    let log = Log::default();
    record_buffer(&buffer, &log);
    buffer.set_max_length_clamped(4);
    assert_eq!(log.take(), ["notify:MaxLength"]);
    assert_eq!(
        buffer.insert_text(1, "XYZ").unwrap(),
        2,
        "only the admitted prefix"
    );
    assert_eq!(
        log.take(),
        ["notify:Text", "notify:Length", "inserted:1+2:XY"],
        "notifications precede connected handlers"
    );
    assert_eq!(buffer.insert_text(0, "full").unwrap(), 0);
    assert!(log.names().is_empty(), "nothing admitted emits nothing");
    // Replacement: deletion first, then insertion of the admitted prefix, notify coalesced.
    buffer.set_text("é😀longer").unwrap();
    assert_eq!(
        log.take(),
        [
            "deleted:0+4",
            "inserted:0+4:é😀lo",
            "notify:Length",
            "notify:Text"
        ]
    );
    assert_eq!(buffer.length(), 4);
    assert_eq!(buffer.byte_length(), "é😀lo".len(), "bytes are not scalars");
    assert_eq!(
        buffer.delete_text(3, Some(1)),
        Err(EditableError::InvertedRange)
    );
    assert_eq!(
        buffer.delete_text(9, None).unwrap(),
        0,
        "a clipped empty range is a no-op"
    );
    assert_eq!(
        buffer.insert_text(0, "a\0"),
        Err(EditableError::EmbeddedNul)
    );
    assert!(log.names().is_empty());

    // Clamping: negatives become zero (unlimited) and huge values the cap; equal is a no-op.
    buffer.set_max_length_clamped(-5);
    assert_eq!(buffer.get_max_length(), 0);
    buffer.set_max_length_clamped(i32::MAX);
    assert_eq!(buffer.get_max_length(), MAX_EDITABLE_CHARACTERS);
    buffer.set_max_length_clamped(i32::MAX);
    assert_eq!(log.take(), ["notify:MaxLength", "notify:MaxLength"]);
    buffer.set_max_length_clamped(2);
    assert_eq!(
        buffer.text(),
        "é😀",
        "excess is deleted under the old limit first"
    );
    assert_eq!(
        log.take(),
        [
            "notify:Text",
            "notify:Length",
            "deleted:2+2",
            "notify:MaxLength"
        ]
    );

    // The byte cap admits whole scalars only.
    let full = EditableBuffer::new(&"x".repeat(MAX_EDITABLE_BYTES - 1)).unwrap();
    assert_eq!(
        full.insert_text(0, "é").unwrap(),
        0,
        "two bytes do not fit in one"
    );
    assert_eq!(full.insert_text(0, "y").unwrap(), 1);
    assert_eq!(full.byte_length(), MAX_EDITABLE_BYTES);

    // Handlers retire individually; a dropped buffer releases its captures.
    let probe = Rc::new(());
    let held = probe.clone();
    let handler = buffer.connect_inserted_text(move |_| drop(held.clone()));
    assert_eq!(Rc::strong_count(&probe), 2);
    assert!(buffer.disconnect_inserted_text(handler));
    assert!(
        !buffer.disconnect_inserted_text(handler),
        "a second disconnect is refused"
    );
    assert_eq!(Rc::strong_count(&probe), 1);
    let held = probe.clone();
    buffer.connect_deleted_text(move |_| drop(held.clone()));
    let weak = buffer.downgrade();
    drop(buffer);
    assert!(weak.upgrade().is_none());
    assert_eq!(
        Rc::strong_count(&probe),
        1,
        "the buffer released its handlers"
    );
}

#[test]
fn model_limit_and_deletion_histories_follow_two_phases_and_signed_ends() {
    let model = EditableModel::new("abcdef").unwrap();
    let log = Log::default();
    record_model(&model, &log, "m");
    let sink = log.clone();
    model.connect_max_length_changed(move |change| {
        sink.push(format!(
            "limit:{}->{}:{}",
            change.before.max_length, change.after.max_length, change.after.text
        ))
    });
    model.set_position(Some(6));
    log.take();
    model.set_max_length(3).unwrap();
    assert_eq!(model.text(), "abc");
    assert_eq!(model.get_position(), 3, "the cursor follows the deletion");
    assert_eq!(
        log.take(),
        [
            "m:BufferTextNotified",
            "m:Deleted(3-6)",
            "limit:0->3:abc",
            "m:MaximumLengthChanged"
        ],
        "deletion under the old limit, then the limit"
    );
    assert_eq!(
        model.set_max_length(MAX_EDITABLE_CHARACTERS + 1),
        Err(EditableError::MaximumLengthTooLarge)
    );
    assert_eq!(model.get_max_length(), 3);
    model.set_max_length(3).unwrap();
    assert!(log.names().is_empty(), "an equal limit is a no-op");

    // An end before the start deletes to the end, as GTK's negative count does.
    model.set_max_length(0).unwrap();
    model.set_text("012345").unwrap();
    log.take();
    model.delete_text_default(4, Some(1)).unwrap();
    assert_eq!(model.text(), "0123");
    model.delete_text_default(9, None).unwrap();
    assert_eq!(model.text(), "0123", "a start past the end deletes nothing");
    assert_eq!(
        model.get_chars(3, Some(1)),
        Err(EditableError::InvertedRange)
    );
    assert_eq!(model.get_chars(1, Some(99)).unwrap(), "123");
}

#[test]
fn destroyed_owner_retires_its_model_and_its_handlers_stop_with_it() {
    let entry = Entry::new("text").unwrap();
    let model = entry.editable();
    let log = Log::default();
    record_model(&model, &log, "m");
    let sink = log.clone();
    model.connect_text_changed(move |snapshot| sink.push(format!("changed:{}", snapshot.text)));
    let sink = log.clone();
    model.connect_insert_text(move |request| {
        sink.push(format!("insert-request:{}", request.text));
        false
    });
    model.insert_text(4, "!").unwrap();
    assert!(log.take().contains(&"changed:text!".to_owned()));

    entry.widget().destroy();
    log.take();
    let destroyed = EditableError::Destroyed;
    assert_eq!(model.insert_text(0, "x"), Err(destroyed));
    assert_eq!(model.insert_text_default(0, "x"), Err(destroyed));
    assert_eq!(model.delete_text(0, None), Err(destroyed));
    assert_eq!(model.delete_text_default(0, None), Err(destroyed));
    assert_eq!(model.delete_selection(), Err(destroyed));
    assert_eq!(model.set_text("x"), Err(destroyed));
    assert_eq!(model.insert_at_cursor("x"), Err(destroyed));
    assert_eq!(model.replace_selection("x"), Err(destroyed));
    assert_eq!(model.delete_backward(), Err(destroyed));
    assert_eq!(model.delete_forward(), Err(destroyed));
    assert_eq!(model.set_max_length(2), Err(destroyed));
    let fresh = EditableBuffer::new("other").unwrap();
    assert_eq!(model.set_buffer_optional(Some(&fresh)), Err(destroyed));
    assert_eq!(
        model.replace_buffer(Some(&fresh)),
        None,
        "a retired model keeps its buffer"
    );
    let before = model.snapshot();
    model.set_position(Some(0));
    model.select_region(0, None);
    model.select_region_signed(-1, -1);
    model.set_editable(false);
    assert_eq!(model.snapshot(), before, "unit setters change nothing");
    assert!(
        log.names().is_empty(),
        "nothing is delivered: {:?}",
        log.names()
    );

    // Even a direct edit of the buffer the retired model still holds reaches no handler.
    let own = model
        .peek_buffer()
        .expect("dispose installed its own buffer");
    own.insert_text(0, "late").unwrap();
    assert!(
        log.names().is_empty(),
        "nothing is delivered: {:?}",
        log.names()
    );
    assert_eq!(
        entry.set_max_length(1),
        Err(EntryError::Widget(WidgetError::Destroyed))
    );
}
