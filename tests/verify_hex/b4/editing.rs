//! Module: hex_toolkit.tests.verify_hex.b4.editing
//! Purpose: Verify shared EditableBuffer authority with independent models, observer payloads
//! through reentry and disconnection, buffer replacement life, Entry buffer adoption and the
//! activates-default selector.
//! Created: 2026-11-29
//! Architecture: Models and entries share one buffer; observers record payloads in order and
//! some edit or disconnect during delivery, so original payloads and final state are separable.

use crate::hex_h07_support::Log;
use hex_toolkit::editable::{EditableBuffer, EditableModel, MAX_EDITABLE_CHARACTERS};
use hex_toolkit::entry::Entry;
use std::cell::Cell;
use std::rc::Rc;

#[test]
fn one_buffer_owns_text_and_limit_while_each_model_keeps_its_own_endpoints_and_policy() {
    let buffer = EditableBuffer::new("hello").unwrap();
    let first = EditableModel::new_with_buffer(&buffer).unwrap();
    let second = EditableModel::new_with_buffer(&buffer).unwrap();
    first.set_position(Some(5));
    second.select_region(1, Some(3));
    second.set_editable(false);
    first.insert_text(5, " world").unwrap();
    assert_eq!(second.text(), "hello world", "text is the buffer's");
    assert_eq!(
        (
            first.get_position(),
            second.selection_bounds().start,
            second.selection_bounds().end
        ),
        (5, 1, 3),
        "endpoints stay per model (GTK moves the inserting entry's cursor only by its own action)"
    );
    assert!(first.get_editable() && !second.get_editable());
    buffer.set_max_length_clamped(7);
    assert_eq!(
        (
            first.get_max_length(),
            second.get_max_length(),
            buffer.text()
        ),
        (7, 7, "hello w".to_owned()),
        "the limit is shared and truncates the text"
    );
    assert_eq!(
        first.insert_text(7, "xyz").unwrap(),
        7,
        "a full buffer accepts nothing"
    );
    assert_eq!(buffer.text(), "hello w");
    first.delete_text(0, Some(2)).unwrap();
    assert_eq!(
        buffer.insert_text(0, "ABCD").unwrap(),
        2,
        "only the remaining room is inserted"
    );
    assert_eq!(second.text(), "ABllo w");
    buffer.set_max_length_clamped(-5);
    assert_eq!(
        buffer.get_max_length(),
        0,
        "negative limits clamp to unlimited"
    );
    buffer.set_max_length_clamped(i32::MAX);
    assert_eq!(buffer.get_max_length(), MAX_EDITABLE_CHARACTERS);
    assert!(buffer.insert_text(0, "a\0b").is_err(), "NUL is refused");
    drop(first);
    assert_eq!(
        second.text(),
        "ABllo w",
        "dropping one model leaves the shared text"
    );
    buffer.insert_text(0, "!").unwrap();
    assert_eq!(second.text(), "!ABllo w");
}

#[test]
fn buffer_observers_keep_original_payloads_through_reentrant_edits_and_self_disconnect() {
    let buffer = EditableBuffer::new("abc").unwrap();
    let log = Log::default();
    let (sink, editor) = (log.clone(), buffer.clone());
    buffer.connect_inserted_text(move |inserted| {
        sink.push(format!(
            "ins {} {} {:?}",
            inserted.position, inserted.characters, inserted.text
        ));
        if inserted.text == "X" {
            editor.insert_text(0, "Y").unwrap();
        }
    });
    let once = Rc::new(Cell::new(None));
    let (sink, slot, weak) = (log.clone(), once.clone(), buffer.downgrade());
    let id = buffer.connect_inserted_text(move |inserted| {
        sink.push(format!("once {:?}", inserted.text));
        if let (Some(id), Some(buffer)) = (slot.get(), weak.upgrade()) {
            buffer.disconnect_inserted_text(id);
        }
    });
    once.set(Some(id));
    let sink = log.clone();
    buffer.connect_deleted_text(move |deleted| {
        sink.push(format!("del {} {}", deleted.position, deleted.characters))
    });
    buffer.insert_text(3, "X").unwrap();
    assert_eq!(buffer.text(), "YabcX");
    assert_eq!(
        log.take(),
        ["ins 3 1 \"X\"", "ins 0 1 \"Y\"", "once \"Y\""],
        "the nested insertion completes its delivery first and the outer payload is unchanged; \
         an observer disconnected inside the nested emission is skipped by the outer one, as \
         GLib skips handlers disconnected during emission"
    );
    buffer.insert_text(5, "Z").unwrap();
    assert_eq!(
        log.take(),
        ["ins 5 1 \"Z\""],
        "the disconnected observer is gone"
    );
    buffer.insert_text(0, "").unwrap();
    buffer.set_max_length_clamped(6);
    assert_eq!(
        log.len(),
        0,
        "empty insertion is quiet and a limit equal to the length deletes nothing"
    );
    buffer.insert_text(0, "Q").unwrap();
    assert_eq!(
        log.take().len(),
        0,
        "an insertion refused by the full limit is quiet"
    );
    buffer.delete_text(1, Some(3)).unwrap();
    assert_eq!(log.take(), ["del 1 2"]);
}

#[test]
fn replacing_a_model_buffer_moves_authority_and_lazy_models_create_one_on_demand() {
    let model = EditableModel::new("old").unwrap();
    let old = model.buffer().unwrap();
    let replacement = EditableBuffer::new("new text").unwrap();
    replacement.set_max_length_clamped(20);
    let log = Log::default();
    let sink = log.clone();
    model.connect_buffer_replaced(move |change| {
        sink.push(format!(
            "{:?}->{:?}",
            change.previous.as_ref().map(EditableBuffer::text),
            change.current.as_ref().map(EditableBuffer::text)
        ))
    });
    model.set_position(Some(3));
    let returned = model.replace_buffer(Some(&replacement));
    assert_eq!(returned.map(|buffer| buffer.text()).as_deref(), Some("old"));
    assert_eq!(
        (model.text(), model.get_max_length()),
        ("new text".to_owned(), 20)
    );
    old.insert_text(0, "ignored ").unwrap();
    assert_eq!(
        model.text(),
        "new text",
        "the retired buffer no longer feeds the model"
    );
    replacement.insert_text(0, ">").unwrap();
    assert_eq!(model.text(), ">new text");
    model.replace_buffer(Some(&replacement));
    assert_eq!(
        log.take(),
        [
            "Some(\"old\")->Some(\"new text\")",
            "Some(\">new text\")->Some(\">new text\")"
        ],
        "reassignment notifies even for the same authority"
    );
    assert!(
        model.get_position() <= model.length(),
        "endpoints are clipped to the new text"
    );
    model.replace_buffer(None);
    assert!(model.peek_buffer().is_none());
    assert_eq!(
        model.text(),
        "",
        "an absent buffer reads as empty without creating one"
    );
    assert!(
        model.peek_buffer().is_none(),
        "reading did not force a buffer"
    );
    let created = model.buffer().unwrap();
    assert_eq!(created.text(), "");
    assert!(
        model.peek_buffer().is_some(),
        "acquisition created exactly one buffer"
    );
    let lazy = EditableModel::new_without_buffer();
    assert!(lazy.peek_buffer().is_none());
    lazy.insert_text(0, "made").unwrap();
    assert_eq!(
        lazy.peek_buffer().map(|buffer| buffer.text()).as_deref(),
        Some("made")
    );
    drop(model);
    assert_eq!(
        replacement.text(),
        ">new text",
        "the buffer outlives its former model"
    );
}

#[test]
fn entries_adopt_shared_buffers_unchanged_and_activates_default_commits_changes_only() {
    let buffer = EditableBuffer::new("shared").unwrap();
    buffer.set_max_length_clamped(8);
    let seen = Log::default();
    let sink = seen.clone();
    buffer.connect_inserted_text(move |inserted| sink.push(inserted.text.clone()));
    let first = Entry::new_with_buffer(&buffer).unwrap();
    let second = Entry::new_with_buffer(&buffer).unwrap();
    assert_eq!(buffer.get_max_length(), 8, "adoption keeps the limit");
    first.get_buffer().unwrap().insert_text(6, "123").unwrap();
    assert_eq!(
        seen.take(),
        ["12"],
        "existing observers survive adoption; the limit applies"
    );
    assert_eq!(second.get_buffer().unwrap().text(), "shared12");
    let lazy = Entry::new_lazy().unwrap();
    let log = Log::default();
    let sink = log.clone();
    lazy.connect_activates_default_changed(move |change| {
        sink.push(format!("{}->{}", change.previous, change.current))
    });
    assert!(!lazy.activates_default(), "GTK default is false");
    lazy.set_activates_default(true);
    lazy.set_activates_default(true);
    lazy.set_activates_default(false);
    assert_eq!(
        log.take(),
        ["false->true", "true->false"],
        "changed-only history"
    );
    assert!(
        lazy.peek_buffer().is_none(),
        "the selector never acquires a buffer"
    );
    lazy.set_activates_default(true);
    assert_eq!(
        lazy.activate_default(),
        Ok(()),
        "no containing window: nothing to activate"
    );
    log.take();
    lazy.widget().destroy();
    lazy.set_activates_default(false);
    assert!(
        lazy.activates_default(),
        "a destroyed entry refuses the write silently"
    );
    assert_eq!(log.len(), 0);
    first.widget().destroy();
    assert_eq!(second.get_buffer().unwrap().text(), "shared12");
    second.widget().destroy();
}
