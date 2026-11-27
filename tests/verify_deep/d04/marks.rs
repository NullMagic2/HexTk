//! Module: hex_toolkit.tests.verify_deep.d04.marks
//! Purpose: Verify GTK 3.24 TextMark gravity and the insert/selection_bound pair, and the
//! TextTagTable add/remove/changed signals, priorities and TextTag property notification.
//! Created: 2026-11-17
//! Architecture: Buffer scenarios move marks through edits and read offsets back; table
//! scenarios record tag-added, tag-removed, tag-changed and tag notify names in one NameLog to
//! assert order (a tag property set emits tag-changed before its frozen notifications).

use crate::deep_d04_harness::{at, describe_operation, offset_of};
use crate::fixture::NameLog;
use hex_toolkit::text_attributes::TextTagValue;
use hex_toolkit::text_tag::{TextTagError, TextTagTableChangeKind};
use hex_toolkit::{
    TextBuffer, TextMark, TextMarkGravity, TextTag, TextTagProperties, TextTagTable,
};
use std::cell::Cell;
use std::rc::Rc;

/// Records tag-added/removed/changed as "added:name@priority", "removed:name",
/// "changed:name:size" into the log.
fn record_table(table: &TextTagTable, log: &NameLog) {
    let sink = log.clone();
    table.connect_tag_added(move |event| {
        let name = event.tag.name();
        sink.push(&format!(
            "added:{}@{}",
            name.as_deref().unwrap_or("anon"),
            event.entry.priority
        ));
    });
    let sink = log.clone();
    table.connect_tag_removed(move |event| {
        let name = event.tag.name();
        sink.push(&format!("removed:{}", name.as_deref().unwrap_or("anon")));
    });
    let sink = log.clone();
    table.connect_tag_changed(move |event| {
        let name = event.tag.name();
        let TextTagTableChangeKind::PropertiesChanged { size_changed, .. } = event.change.kind
        else {
            return;
        };
        sink.push(&format!(
            "changed:{}:{size_changed}",
            name.as_deref().unwrap_or("anon")
        ));
    });
}

fn priorities(tags: &[&TextTag]) -> Vec<usize> {
    tags.iter().map(|tag| tag.get_priority()).collect()
}

#[test]
fn the_selection_marks_both_have_right_gravity_through_edits() {
    let buffer = TextBuffer::from_text("abcdefgh").unwrap();
    buffer.select_range(at(&buffer, 5), at(&buffer, 2)).unwrap();
    let insert = buffer.get_insert();
    let bound = buffer.get_selection_bound();
    assert!(!insert.get_left_gravity() && !bound.get_left_gravity());

    buffer.insert(at(&buffer, 5), "X").unwrap();
    assert_eq!(
        (offset_of(&buffer, &insert), offset_of(&buffer, &bound)),
        (6, 2)
    );
    buffer.insert(at(&buffer, 2), "Y").unwrap();
    assert_eq!(
        (offset_of(&buffer, &insert), offset_of(&buffer, &bound)),
        (7, 3),
        "right gravity moves the bound past text inserted at it"
    );
    let bounds = buffer.get_selection_bounds();
    assert_eq!((bounds.start.offset(), bounds.end.offset()), (3, 7));

    // A deletion over the bound collapses it to the start of the deletion.
    buffer.delete(at(&buffer, 1), at(&buffer, 4)).unwrap();
    assert_eq!(
        (offset_of(&buffer, &insert), offset_of(&buffer, &bound)),
        (4, 1)
    );

    // Moving only the insert mark creates or removes a selection.
    let selected = Rc::new(Cell::new(0));
    let count = selected.clone();
    buffer.connect_property_notify(move |notification| {
        if notification.property.name() == "has-selection" {
            count.set(count.get() + 1);
        }
    });
    buffer
        .move_mark(buffer.insert_mark(), at(&buffer, 1))
        .unwrap();
    assert!(!buffer.has_selection());
    buffer
        .move_mark(buffer.selection_bound_mark(), at(&buffer, 3))
        .unwrap();
    assert!(buffer.has_selection());
    assert_eq!(selected.get(), 2, "each transition notifies has-selection");
}

#[test]
fn left_and_right_marks_split_around_text_inserted_at_their_point() {
    let buffer = TextBuffer::from_text("0123456789").unwrap();
    let left = buffer
        .create_mark_object(None, at(&buffer, 3), TextMarkGravity::Left)
        .unwrap();
    let right = buffer
        .create_mark_object(None, at(&buffer, 7), TextMarkGravity::Right)
        .unwrap();
    // Both collapse into a deletion covering them, then split at a re-insertion there.
    buffer.delete(at(&buffer, 2), at(&buffer, 8)).unwrap();
    assert_eq!(
        (offset_of(&buffer, &left), offset_of(&buffer, &right)),
        (2, 2)
    );
    buffer.insert(at(&buffer, 2), "abc").unwrap();
    assert_eq!(
        (offset_of(&buffer, &left), offset_of(&buffer, &right)),
        (2, 5)
    );
    let marks = buffer.mark_objects_at(at(&buffer, 2)).unwrap();
    assert!(marks.contains(&left));
    assert!(!marks.contains(&right));
}

#[test]
fn unattached_marks_report_deleted_and_attach_to_one_buffer_only() {
    let mark = TextMark::new(Some("free"), true);
    assert!(
        mark.get_deleted(),
        "a mark outside any buffer reports deleted"
    );
    assert!(mark.get_buffer().is_none());
    let first = TextBuffer::from_text("one").unwrap();
    let second = TextBuffer::from_text("two").unwrap();
    first.add_mark(&mark, at(&first, 1)).unwrap();
    assert!(!mark.get_deleted());
    assert!(mark.get_buffer().unwrap().same_buffer(&first));
    assert_eq!(
        second.add_mark(&mark, at(&second, 0)),
        Err(hex_toolkit::TextBufferError::MarkAlreadyAttached)
    );
    first.delete_mark_by_name("free").unwrap();
    second.add_mark(&mark, at(&second, 2)).unwrap();
    assert!(mark.get_buffer().unwrap().same_buffer(&second));
    assert!(
        mark.get_left_gravity(),
        "gravity is construct-only and survives moves"
    );
    assert_eq!(offset_of(&second, &mark), 2);
}

#[test]
fn table_signals_report_priority_and_removal_purges_ranges_silently() {
    let table = TextTagTable::new();
    let log = NameLog::default();
    record_table(&table, &log);
    let buffer = TextBuffer::with_tag_table(table.clone());
    buffer.set_text("tagged text").unwrap();
    let removes = Rc::new(Cell::new(0));
    let count = removes.clone();
    buffer.connect_before_operation(move |operation| {
        if describe_operation(operation).starts_with("remove-tag") {
            count.set(count.get() + 1);
        }
    });
    let props = TextTagProperties::default();
    let low = buffer.create_tag(Some("low"), props).unwrap();
    let mid = buffer.create_tag(Some("mid"), props).unwrap();
    let high = buffer.create_tag(Some("high"), props).unwrap();
    assert_eq!(log.names(), ["added:low@0", "added:mid@1", "added:high@2"]);
    log.clear();
    let low_handle = low.admission().unwrap();
    buffer
        .apply_tag(low_handle, at(&buffer, 0), at(&buffer, 6))
        .unwrap();

    // tag-removed runs after the buffers dropped the ranges and the tag left the table.
    let observed = Rc::new(Cell::new(None));
    let seen = observed.clone();
    let weak = buffer.downgrade();
    table.connect_tag_removed(move |event| {
        let buffer = weak.upgrade().unwrap();
        let image = buffer.snapshot();
        let tagged = image
            .tag_intervals()
            .iter()
            .any(|range| range.tag == event.entry.handle);
        seen.set(Some((event.tag.admission().is_none(), tagged)));
    });
    table.remove(low_handle).unwrap();
    assert_eq!(log.names(), ["removed:low"]);
    assert_eq!(observed.get(), Some((true, false)));
    assert_eq!(
        removes.get(),
        0,
        "no remove-tag emission for a table removal"
    );
    assert_eq!(
        priorities(&[&mid, &high]),
        [0, 1],
        "priorities close the gap"
    );
    assert_eq!(table.len(), 2);
    assert!(table.lookup("low").is_none());
    assert_eq!(
        buffer
            .apply_tag(low_handle, at(&buffer, 0), at(&buffer, 1))
            .is_err(),
        true
    );

    // A removed tag may join a table again, at the highest priority.
    table.add(&low).unwrap();
    assert_eq!(low.get_priority(), 2);
}

#[test]
fn reentrant_table_handlers_add_and_remove_tags_during_emission() {
    let table = TextTagTable::new();
    let log = NameLog::default();
    record_table(&table, &log);
    let companion = TextTag::new(Some("companion")).unwrap();
    let weak = table.downgrade();
    let pending = companion.clone();
    table.connect_tag_added(move |event| {
        if event.tag.name().as_deref() == Some("first") {
            weak.upgrade().unwrap().add(&pending).unwrap();
        }
    });
    let weak = table.downgrade();
    table.connect_tag_removed(move |event| {
        if event.tag.name().as_deref() == Some("first") {
            let table = weak.upgrade().unwrap();
            let handle = table.lookup("companion").unwrap();
            table.remove(handle).unwrap();
        }
    });
    let first = TextTag::new(Some("first")).unwrap();
    let handle = table.add(&first).unwrap();
    assert_eq!(log.names(), ["added:first@0", "added:companion@1"]);
    log.clear();
    table.remove(handle).unwrap();
    assert_eq!(log.names(), ["removed:first", "removed:companion"]);
    assert!(table.is_empty());
    assert!(companion.admission().is_none());

    // Duplicate names and tags of another table are refused without signals.
    log.clear();
    table.add(&first).unwrap();
    let twin = TextTag::new(Some("first")).unwrap();
    assert_eq!(table.add(&twin), Err(TextTagError::DuplicateName));
    let other = TextTagTable::new();
    assert_eq!(other.add(&first), Err(TextTagError::AlreadyAttached));
    assert_eq!(log.names(), ["added:first@0", "added:companion@1"]);
}

#[test]
fn priority_changes_shift_neighbours_and_decide_overlapping_properties() {
    let buffer = TextBuffer::from_text("abc").unwrap();
    let a = buffer
        .create_tag(
            Some("a"),
            TextTagProperties {
                editable: Some(false),
                ..TextTagProperties::default()
            },
        )
        .unwrap();
    let b = buffer
        .create_tag(Some("b"), TextTagProperties::default())
        .unwrap();
    let c = buffer
        .create_tag(
            Some("c"),
            TextTagProperties {
                editable: Some(true),
                ..TextTagProperties::default()
            },
        )
        .unwrap();
    for tag in [&a, &c] {
        buffer
            .apply_tag(tag.admission().unwrap(), at(&buffer, 0), at(&buffer, 3))
            .unwrap();
    }
    assert!(
        buffer.can_insert(at(&buffer, 1), false).unwrap(),
        "c wins at priority 2"
    );
    a.set_priority(2).unwrap();
    assert_eq!(priorities(&[&a, &b, &c]), [2, 0, 1]);
    assert!(
        !buffer.can_insert(at(&buffer, 1), true).unwrap(),
        "a wins now"
    );
    c.set_priority(0).unwrap();
    assert_eq!(priorities(&[&a, &b, &c]), [2, 1, 0]);
    assert_eq!(a.set_priority(3), Err(TextTagError::InvalidPriority));
    assert_eq!(
        priorities(&[&a, &b, &c]),
        [2, 1, 0],
        "an invalid priority changes nothing"
    );
    let detached = TextTag::new(None).unwrap();
    assert_eq!(detached.set_priority(0), Err(TextTagError::NotAttached));
}

#[test]
fn tag_property_sets_emit_tag_changed_before_their_frozen_notifications() {
    let table = TextTagTable::new();
    let log = NameLog::default();
    record_table(&table, &log);
    let tag = TextTag::new(Some("paint")).unwrap();
    table.add(&tag).unwrap();
    log.clear();
    let sink = log.clone();
    tag.connect_notify(None, move |event| {
        sink.push(&format!("notify::{}", event.property))
    })
    .unwrap();

    tag.set_property("foreground", TextTagValue::Text(Some("red".to_owned())))
        .unwrap();
    let names = log.names();
    log.clear();
    assert_eq!(names[0], "changed:paint:false", "{names:?}");
    assert!(
        names.contains(&"notify::foreground-set".to_owned()),
        "{names:?}"
    );
    // gtk_text_tag_set_property notifies foreground-gdk explicitly for the string form.
    assert!(
        names.contains(&"notify::foreground-gdk".to_owned()),
        "{names:?}"
    );
    assert!(
        !names.contains(&"notify::foreground".to_owned()),
        "write-only: no notify"
    );
    assert_eq!(
        tag.get_property("foreground-set").unwrap(),
        TextTagValue::Bool(true)
    );

    // Setting the colour again notifies the colour but not the unchanged -set flag.
    tag.set_property("foreground", TextTagValue::Text(Some("blue".to_owned())))
        .unwrap();
    let names = log.names();
    log.clear();
    assert_eq!(names[0], "changed:paint:false");
    assert!(names.contains(&"notify::foreground-gdk".to_owned()));
    assert!(
        !names.contains(&"notify::foreground-set".to_owned()),
        "{names:?}"
    );

    // Clearing the -set flag notifies it; a size property reports size_changed.
    tag.set_property("foreground-set", TextTagValue::Bool(false))
        .unwrap();
    let names = log.names();
    log.clear();
    assert_eq!(names, ["changed:paint:false", "notify::foreground-set"]);
    tag.set_property("size-points", TextTagValue::F64(20.0))
        .unwrap();
    let names = log.names();
    assert_eq!(names[0], "changed:paint:true", "{names:?}");
    assert!(names.contains(&"notify::size-points".to_owned()));
}

#[test]
fn a_tag_notify_handler_may_set_another_property_reentrantly() {
    let tag = TextTag::new(Some("chain")).unwrap();
    let log = NameLog::default();
    let sink = log.clone();
    let weak = tag.downgrade();
    tag.connect_notify(Some("weight"), move |_| {
        sink.push("notify::weight");
        let tag = weak.upgrade().unwrap();
        if tag.get_property("underline-set").unwrap() == TextTagValue::Bool(false) {
            tag.set_property("underline-set", TextTagValue::Bool(true))
                .unwrap();
        }
    })
    .unwrap();
    let sink = log.clone();
    tag.connect_notify(Some("underline-set"), move |_| {
        sink.push("notify::underline-set")
    })
    .unwrap();
    tag.set_property("weight", TextTagValue::I32(700)).unwrap();
    assert_eq!(log.names(), ["notify::weight", "notify::underline-set"]);
    assert_eq!(
        tag.get_property("underline-set").unwrap(),
        TextTagValue::Bool(true)
    );
    assert_eq!(tag.get_property("weight").unwrap(), TextTagValue::I32(700));
}
