//! Module: hex_toolkit.tests.verify_deep.d04.entry
//! Purpose: Verify GTK 3.24 Entry, EntryBuffer and Editable emission order, coalesced changed,
//! re-entrant edits, max-length truncation, shared buffers, visibility and progress.
//! Created: 2026-11-17
//! Architecture: Scenarios record the Editable insert-text/delete-text requests, the coalesced
//! changed signal, buffer inserted/deleted-text and the Entry's widget notify names into one
//! NameLog; expectations follow gtkentry.c (begin_change/end_change) and gtkentrybuffer.c.

use crate::fixture::{NameLog, OffscreenHost};
use hex_toolkit::editable::{EditableBuffer, EditableBufferProperty, EditableError};
use hex_toolkit::entry::Entry;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

/// Names recorded: "insert-text:abc@0", "delete-text:1-3", "changed", "notify::<prop>".
fn record_entry(entry: &Entry, log: &NameLog) {
    let editable = entry.editable();
    let sink = log.clone();
    editable.connect_insert_text(move |request| {
        sink.push(&format!(
            "insert-text:{}@{}",
            request.text,
            request.position.get()
        ));
        false
    });
    let sink = log.clone();
    editable.connect_delete_text(move |request| {
        let end = request.end.map_or(-1, |end| end as i64);
        sink.push(&format!("delete-text:{}-{end}", request.start));
        false
    });
    let sink = log.clone();
    editable.connect_text_changed(move |_| sink.push("changed"));
    let sink = log.clone();
    entry.widget().connect_notify(None, move |event| {
        sink.push(&format!("notify::{}", event.name))
    });
}

/// Records the buffer's own inserted-text, deleted-text and property notifications.
fn record_buffer(buffer: &EditableBuffer, log: &NameLog) {
    let sink = log.clone();
    buffer.connect_inserted_text(move |event| {
        sink.push(&format!("inserted-text:{}@{}", event.text, event.position));
    });
    let sink = log.clone();
    buffer.connect_deleted_text(move |event| {
        sink.push(&format!(
            "deleted-text:{}+{}",
            event.position, event.characters
        ));
    });
    let sink = log.clone();
    buffer.connect_property_notify(move |property| {
        sink.push(match property {
            EditableBufferProperty::Text => "buffer::text",
            EditableBufferProperty::Length => "buffer::length",
            EditableBufferProperty::MaxLength => "buffer::max-length",
        });
    });
}

fn take(log: &NameLog) -> Vec<String> {
    let names = log.names();
    log.clear();
    names
}

fn strings(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

#[test]
fn insert_text_notifies_text_then_length_and_emits_changed_at_end_change() {
    let entry = Entry::new("").unwrap();
    let log = NameLog::default();
    record_entry(&entry, &log);
    let editable = entry.editable();
    let end = editable.insert_text(0, "abc").unwrap();
    assert_eq!(end, 3, "the position returned is after the insertion");
    // begin_change freezes the Entry's notify: text and text-length come out at end_change's
    // thaw (GLib queue order, not asserted), then changed.
    let names = take(&log);
    assert_eq!(names[0], "insert-text:abc@0");
    let mut relayed = names[1..3].to_vec();
    relayed.sort();
    assert_eq!(relayed, strings(&["notify::text", "notify::text-length"]));
    assert_eq!(names[3..], strings(&["changed"]));
    assert_eq!(
        editable.get_position(),
        0,
        "insertion at the cursor does not move it"
    );

    editable.set_position(Some(3));
    log.clear();
    editable.insert_text(1, "XY").unwrap();
    let names = take(&log);
    assert_eq!(names[0], "insert-text:XY@1");
    assert_eq!(names.last().map(String::as_str), Some("changed"));
    assert!(
        names.contains(&"notify::cursor-position".to_owned()),
        "{names:?}"
    );
    assert_eq!(
        editable.get_position(),
        5,
        "a cursor after the insertion shifts"
    );
}

#[test]
fn delete_text_shifts_the_cursor_and_emits_one_changed() {
    let entry = Entry::new("abcdef").unwrap();
    let editable = entry.editable();
    editable.set_position(Some(5));
    let log = NameLog::default();
    record_entry(&entry, &log);
    editable.delete_text(1, Some(3)).unwrap();
    let names = take(&log);
    assert_eq!(names.first().map(String::as_str), Some("delete-text:1-3"));
    assert_eq!(names.last().map(String::as_str), Some("changed"));
    assert_eq!(names.iter().filter(|name| *name == "changed").count(), 1);
    assert!(names.contains(&"notify::text".to_owned()));
    assert!(names.contains(&"notify::cursor-position".to_owned()));
    assert_eq!(entry.get_text().unwrap(), "adef");
    assert_eq!(editable.get_position(), 3);

    // Clipped and empty ranges: GTK clamps to the text and an empty range changes nothing.
    editable.delete_text(10, None).unwrap();
    assert_eq!(entry.get_text().unwrap(), "adef");
    let names = take(&log);
    assert!(!names.contains(&"changed".to_owned()), "{names:?}");
    editable.delete_text(2, None).unwrap();
    assert_eq!(entry.get_text().unwrap(), "ad");
}

#[test]
fn set_text_coalesces_into_one_changed_and_skips_equal_text() {
    let entry = Entry::new("old").unwrap();
    let log = NameLog::default();
    record_entry(&entry, &log);
    entry.set_text("new text").unwrap();
    let names = take(&log);
    assert_eq!(names[0], "delete-text:0--1");
    assert_eq!(names[1], "insert-text:new text@0");
    assert_eq!(names.iter().filter(|name| *name == "changed").count(), 1);
    assert_eq!(
        names.last().map(String::as_str),
        Some("changed"),
        "{names:?}"
    );
    assert_eq!(entry.get_text().unwrap(), "new text");

    // gtk_entry_set_text returns early when the text is unchanged.
    entry.set_text("new text").unwrap();
    assert!(log.names().is_empty(), "{:?}", log.names());
}

#[test]
fn a_changed_handler_may_rewrite_the_text_reentrantly() {
    let entry = Entry::new("").unwrap();
    let changes = Rc::new(Cell::new(0));
    let count = changes.clone();
    let weak = entry.downgrade();
    entry.editable().connect_text_changed(move |_| {
        count.set(count.get() + 1);
        let entry = weak.upgrade().unwrap();
        let upper = entry.get_text().unwrap().to_uppercase();
        entry.set_text(&upper).unwrap();
    });
    entry.set_text("shout").unwrap();
    assert_eq!(entry.get_text().unwrap(), "SHOUT");
    // The nested set_text emits changed once more; the third call finds equal text.
    assert_eq!(changes.get(), 2);
}

#[test]
fn an_insert_text_handler_filters_by_stopping_and_inserting_itself() {
    let entry = Entry::new("").unwrap();
    let editable = entry.editable();
    let busy = Rc::new(Cell::new(false));
    let weak = editable.downgrade();
    let guard = busy.clone();
    editable.connect_insert_text(move |request| {
        if guard.get() {
            return false;
        }
        let digits: String = request.text.chars().filter(char::is_ascii_digit).collect();
        guard.set(true);
        let model = weak.upgrade().unwrap();
        let end = model.insert_text(request.position.get(), &digits).unwrap();
        guard.set(false);
        request.position.set(end);
        true
    });
    let end = editable.insert_text(0, "a1b2c3").unwrap();
    assert_eq!(entry.get_text().unwrap(), "123");
    assert_eq!(
        end, 3,
        "the handler moved the position past its own insertion"
    );
    let end = editable.insert_text(1, "x9").unwrap();
    assert_eq!(entry.get_text().unwrap(), "1923");
    assert_eq!(end, 2);
}

#[test]
fn a_delete_text_handler_can_veto_and_the_class_default_still_runs_otherwise() {
    let entry = Entry::new("keep this").unwrap();
    let editable = entry.editable();
    let log = NameLog::default();
    record_entry(&entry, &log);
    let veto = editable.connect_delete_text(|request| request.start == 0);
    editable.delete_text(0, Some(5)).unwrap();
    assert_eq!(entry.get_text().unwrap(), "keep this");
    assert_eq!(
        take(&log),
        strings(&["delete-text:0-5"]),
        "vetoed: nothing changes"
    );
    editable.delete_text(4, None).unwrap();
    assert_eq!(entry.get_text().unwrap(), "keep");
    assert!(editable.disconnect_delete_text(veto));
    assert!(!editable.disconnect_delete_text(veto));
}

#[test]
fn max_length_truncates_existing_text_then_notifies_and_caps_insertions() {
    let entry = Entry::new("abcdefgh").unwrap();
    let buffer = entry.get_buffer().unwrap();
    let log = NameLog::default();
    record_buffer(&buffer, &log);
    record_entry(&entry, &log);
    entry.set_max_length(5).unwrap();
    let names = take(&log);
    // The excess is deleted before max-length is notified (the Entry's relay runs first); the
    // deletion bypasses begin_change, so buffer_notify_text emits changed before notify::text.
    let position = |wanted: &str| names.iter().position(|name| name == wanted).unwrap();
    assert!(position("changed") < position("notify::text"), "{names:?}");
    assert!(
        position("deleted-text:5+3") < position("notify::max-length"),
        "{names:?}"
    );
    assert!(
        position("notify::max-length") < position("buffer::max-length"),
        "{names:?}"
    );
    assert_eq!(entry.get_text().unwrap(), "abcde");
    assert_eq!(entry.get_max_length().unwrap(), 5);

    // Insertions keep only the prefix that fits; a full buffer inserts nothing.
    let editable = entry.editable();
    editable.delete_text(3, None).unwrap();
    log.clear();
    let end = editable.insert_text(3, "XYZ").unwrap();
    assert_eq!(entry.get_text().unwrap(), "abcXY");
    assert_eq!(end, 5);
    assert!(log.names().contains(&"inserted-text:XY@3".to_owned()));
    log.clear();
    assert_eq!(editable.insert_text(5, "!").unwrap(), 5);
    assert_eq!(entry.get_text().unwrap(), "abcXY");
    assert!(
        !log.names()
            .iter()
            .any(|name| name.starts_with("inserted-text"))
    );

    // The limit clamps to GTK's range; zero removes it.
    entry.set_max_length(-4).unwrap();
    assert_eq!(entry.get_max_length().unwrap(), 0);
    editable.insert_text(5, "more").unwrap();
    assert_eq!(entry.get_text().unwrap(), "abcXYmore");
}

#[test]
fn entries_sharing_a_buffer_follow_each_others_edits() {
    let buffer = EditableBuffer::new("shared").unwrap();
    let first = Entry::new_with_buffer(&buffer).unwrap();
    let second = Entry::new_with_buffer(&buffer).unwrap();
    second.editable().set_position(Some(6));
    let first_log = NameLog::default();
    let second_log = NameLog::default();
    record_entry(&first, &first_log);
    record_entry(&second, &second_log);

    first.editable().insert_text(0, ">> ").unwrap();
    assert_eq!(second.get_text().unwrap(), ">> shared");
    assert_eq!(
        second.editable().get_position(),
        9,
        "the other entry's cursor shifts"
    );
    assert_eq!(first.editable().get_position(), 0);
    // Only the editing entry runs the Editable request signals; both emit changed.
    assert!(first_log.names().contains(&"insert-text:>> @0".to_owned()));
    assert!(
        !second_log
            .names()
            .iter()
            .any(|name| name.starts_with("insert-text"))
    );
    assert!(second_log.names().contains(&"changed".to_owned()));
    assert!(second_log.names().contains(&"notify::text".to_owned()));

    // A limit set through one entry applies to both.
    second.set_max_length(4).unwrap();
    assert_eq!(first.get_text().unwrap(), ">> s");
    assert_eq!(first.get_max_length().unwrap(), 4);

    // Destroying one entry leaves the buffer and the other entry working.
    first.widget().destroy();
    second.editable().delete_text(0, Some(3)).unwrap();
    assert_eq!(buffer.text(), "s");
    assert_eq!(second.get_text().unwrap(), "s");
}

#[test]
fn editable_endpoints_clamp_and_select_region_keeps_the_cursor_at_end() {
    let entry = Entry::new("0123456789").unwrap();
    let editable = entry.editable();
    editable.set_position(Some(100));
    assert_eq!(editable.get_position(), 10, "positions clamp to the length");
    editable.set_position(None);
    assert_eq!(editable.get_position(), 10, "-1 means the end");

    editable.select_region(7, Some(2));
    let bounds = editable.get_selection_bounds();
    assert!(bounds.selected);
    assert_eq!(
        (bounds.bounds.start, bounds.bounds.end),
        (2, 7),
        "bounds are sorted"
    );
    assert_eq!(bounds.cursor, 2, "the cursor goes to the end argument");
    editable.select_region_signed(4, -1);
    let bounds = editable.get_selection_bounds();
    assert_eq!(
        (bounds.bounds.start, bounds.bounds.end, bounds.cursor),
        (4, 10, 10)
    );
    editable.select_region_signed(-1, 3);
    let bounds = editable.get_selection_bounds();
    assert_eq!(
        (bounds.anchor, bounds.cursor),
        (10, 3),
        "a negative start is the end"
    );

    editable.delete_selection().unwrap();
    assert_eq!(entry.get_text().unwrap(), "012");
    assert!(!editable.get_selection_bounds().selected);
    editable.delete_selection().unwrap();
    assert_eq!(
        entry.get_text().unwrap(),
        "012",
        "no selection: nothing deleted"
    );

    assert_eq!(editable.get_chars(1, None).unwrap(), "12");
    assert_eq!(editable.get_chars(0, Some(99)).unwrap(), "012");
    assert_eq!(
        editable.get_chars(2, Some(1)),
        Err(EditableError::InvertedRange)
    );
}

#[test]
fn a_non_editable_entry_refuses_user_edits_but_takes_program_edits() {
    let entry = Entry::new("fixed").unwrap();
    let editable = entry.editable();
    let notified = NameLog::watch_widget(&entry.widget());
    editable.set_editable(false);
    assert!(!editable.get_editable());
    assert_eq!(notified.count("editable"), 1);
    editable.set_editable(false);
    assert_eq!(
        notified.count("editable"),
        1,
        "an equal value does not notify"
    );
    editable.set_position(Some(5));
    assert_eq!(
        editable.replace_selection("x"),
        Err(EditableError::ReadOnly)
    );
    assert_eq!(editable.delete_backward(), Err(EditableError::ReadOnly));
    assert_eq!(entry.get_text().unwrap(), "fixed");
    // gtk_editable_insert_text and delete_text ignore the editable flag.
    editable.insert_text(0, "[").unwrap();
    editable.delete_text(5, Some(6)).unwrap();
    assert_eq!(entry.get_text().unwrap(), "[fixe");
}

#[test]
fn visibility_masks_display_text_and_invisible_char_notifies_its_set_flag() {
    let entry = Entry::new("secret").unwrap();
    let notified = NameLog::watch_widget(&entry.widget());
    assert!(entry.get_visibility());
    entry.set_visibility(false);
    assert_eq!(notified.count("visibility"), 1);
    let masked = entry.display_text();
    assert_eq!(masked.chars().count(), 6);
    assert!(!masked.contains('s'));
    entry.set_invisible_char('*');
    assert_eq!(entry.display_text(), "******");
    assert!(entry.get_invisible_char_set());
    assert_eq!(notified.count("invisible-char"), 1);
    assert_eq!(notified.count("invisible-char-set"), 1);
    entry.unset_invisible_char();
    assert!(!entry.get_invisible_char_set());
    assert_eq!(notified.count("invisible-char-set"), 2);
    assert_ne!(
        entry.get_invisible_char(),
        '*',
        "the default character comes back"
    );
    entry.set_visibility(true);
    assert_eq!(entry.display_text(), "secret");
    assert_eq!(
        entry.get_text().unwrap(),
        "secret",
        "masking never changes the text"
    );
}

#[test]
fn progress_fraction_clamps_and_notifies_only_real_changes() {
    let entry = Entry::new("").unwrap();
    let notified = NameLog::watch_widget(&entry.widget());
    entry.set_progress_fraction(1.5).unwrap();
    assert_eq!(entry.get_progress_fraction(), 1.0);
    assert_eq!(notified.count("progress-fraction"), 1);
    entry.set_progress_fraction(2.0).unwrap();
    assert_eq!(
        notified.count("progress-fraction"),
        1,
        "still 1.0: no notify"
    );
    entry.set_progress_fraction(-1.0).unwrap();
    assert_eq!(entry.get_progress_fraction(), 0.0);
    assert_eq!(notified.count("progress-fraction"), 2);
    assert!(entry.set_progress_fraction(f64::NAN).is_err());
    entry.set_progress_pulse_step(0.25).unwrap();
    assert_eq!(entry.get_progress_pulse_step(), 0.25);
    assert_eq!(notified.count("progress-pulse-step"), 1);
}

#[test]
fn overwrite_mode_toggles_through_its_signal_and_replaces_characters() {
    let entry = Entry::new("abcd").unwrap();
    // Committed input-method text reaches only a shown Entry.
    let host = OffscreenHost::new();
    host.map(&OwnedWidget::new(entry.clone()));
    let notified = NameLog::watch_widget(&entry.widget());
    // gtk_entry_toggle_overwrite flips the flag without notifying; only the setter notifies.
    entry.toggle_overwrite().unwrap();
    assert!(entry.overwrite_mode());
    assert_eq!(notified.count("overwrite-mode"), 0);
    entry.editable().set_position(Some(1));
    entry.commit_text("XY").unwrap();
    // gtk_entry_enter_text deletes one character per commit, whatever the commit's length.
    assert_eq!(entry.get_text().unwrap(), "aXYcd");
    assert_eq!(entry.editable().get_position(), 3);
    entry.set_overwrite_mode(false);
    assert_eq!(notified.count("overwrite-mode"), 1);
    entry.set_overwrite_mode(false);
    assert_eq!(
        notified.count("overwrite-mode"),
        1,
        "an equal value is ignored"
    );
    entry.commit_text("Z").unwrap();
    assert_eq!(entry.get_text().unwrap(), "aXYZcd");
}

#[test]
fn a_changed_handler_that_destroys_the_entry_ends_safely() {
    let entry = Entry::new("").unwrap();
    let seen = Rc::new(Cell::new(0));
    let count = seen.clone();
    let weak = entry.downgrade();
    entry.editable().connect_text_changed(move |_| {
        count.set(count.get() + 1);
        if let Some(entry) = weak.upgrade() {
            entry.widget().destroy();
        }
    });
    let _ = entry.set_text("boom");
    assert!(entry.widget().is_destroyed());
    assert_eq!(seen.get(), 1);
    // Dispose destroyed the handlers: later edits do not panic and reach no handler.
    let _ = entry.set_text("after");
    let _ = entry.editable().insert_text(0, "x");
    assert_eq!(seen.get(), 1);
}
