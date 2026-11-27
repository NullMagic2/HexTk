//! Module: hex_toolkit.tests.verify_hex.h05.buffer
//! Purpose: Prove TextBuffer edits, paragraph topology, coordinates, iterator admission, mark
//! identity and gravity, selection and modified state, committed callbacks, user actions,
//! automatic user-action branches, named tags and marks, and tagged insertion.
//! Created: 2026-11-18
//! Architecture: Scenarios edit one buffer and compare immutable snapshots taken before and
//! after; callbacks record into one Log. Expectations follow gtktextbuffer.c 3.24: only outer
//! user-action boundaries emit, interactive insertion is grouped only when permitted.

use crate::hex_h05_support::Log;
use hex_toolkit::text_buffer::{
    TEXT_INSERT_MARK, TextBufferChangeKind, TextIterCoordinates, TextMarkGravity,
};
use hex_toolkit::text_tag::TextTagProperties;
use hex_toolkit::{TextBuffer, TextBufferError, TextIter, TextMark, TextUserActionKind};
use std::cell::Cell;
use std::rc::Rc;

fn at(buffer: &TextBuffer, offset: i64) -> TextIter {
    buffer.iter_at_offset(offset).expect("offset inside buffer")
}

fn record_actions(buffer: &TextBuffer, log: &Log) {
    let sink = log.clone();
    buffer.connect_user_action(move |event| {
        sink.push(match event.kind {
            TextUserActionKind::Began => "begin",
            TextUserActionKind::Ended => "end",
        });
    });
    let sink = log.clone();
    buffer.connect_changed(move |change| {
        if let TextBufferChangeKind::TextEdited { range, inserted } = change.kind {
            sink.push(format!("edit:{}-{}+{inserted}", range.start, range.end));
        }
    });
}

fn locked() -> TextTagProperties {
    TextTagProperties {
        editable: Some(false),
        ..TextTagProperties::default()
    }
}

#[test]
fn edits_commit_atomically_and_old_iterators_become_stale_while_snapshots_persist() {
    let buffer = TextBuffer::from_text("hello").unwrap();
    let before = buffer.snapshot();
    let start = at(&buffer, 0);
    let revision = buffer.revision();
    let end = buffer.insert(at(&buffer, 5), " world").unwrap();
    assert_eq!(
        end.offset(),
        11,
        "the returned iterator follows the inserted text"
    );
    assert!(buffer.revision() > revision);
    assert_eq!(before.text(), "hello", "the earlier image is immutable");
    assert_eq!(buffer.text(), "hello world");
    assert_eq!(
        buffer.insert(start, "x").err(),
        Some(TextBufferError::StaleIter),
        "an iterator from before a text edit is stale"
    );
    assert_eq!(
        buffer.insert(end, "a\0b").err(),
        Some(TextBufferError::EmbeddedNul)
    );
    assert_eq!(
        buffer.text(),
        "hello world",
        "a refused edit changes nothing"
    );

    let other = TextBuffer::from_text("other").unwrap();
    assert_eq!(
        buffer.insert(at(&other, 0), "x").err(),
        Some(TextBufferError::ForeignHandle)
    );
    let replaced = buffer
        .replace(at(&buffer, 6), at(&buffer, 11), "you")
        .unwrap();
    assert_eq!(buffer.text(), "hello you");
    assert_eq!(replaced.offset(), 9);
    let deleted = buffer.delete(at(&buffer, 9), at(&buffer, 5)).unwrap();
    assert_eq!(buffer.text(), "hello", "reversed endpoints are ordered");
    assert_eq!(deleted.offset(), 5);

    // Snapshots and iterators outlive the buffer; the weak handle does not.
    let image = buffer.snapshot();
    let weak = buffer.downgrade();
    drop(buffer);
    assert!(weak.upgrade().is_none());
    assert_eq!(image.text(), "hello");
    assert_eq!(image.iter_at_offset(-1).unwrap().offset(), 5);
}

#[test]
fn paragraphs_keep_cr_lf_crlf_and_separators_with_delimiter_inclusive_coordinates() {
    let buffer = TextBuffer::from_text("a\r\nb\rc\u{2029}dé\u{2028}e").unwrap();
    assert_eq!(buffer.line_count(), 4, "U+2028 stays inside its paragraph");
    let image = buffer.snapshot();
    let at_e = image.iter_at_offset(10).unwrap();
    assert_eq!(image.character(at_e).unwrap(), Some('e'));
    assert_eq!(
        image.coordinates(at_e).unwrap(),
        TextIterCoordinates {
            offset: 10,
            byte_offset: 15,
            line: 3,
            line_offset: 3,
            line_index: 6,
            characters_in_line: 4,
            bytes_in_line: 7,
            starts_line: false,
            ends_line: false,
            is_end: false,
        }
    );
    let crlf = image.coordinates(image.iter_at_offset(0).unwrap()).unwrap();
    assert_eq!(
        (crlf.characters_in_line, crlf.bytes_in_line),
        (3, 3),
        "counts include the CRLF delimiter"
    );
    let end = image
        .coordinates(image.iter_at_offset(-1).unwrap())
        .unwrap();
    assert!(end.is_end && end.ends_line);
    assert_eq!(
        image.iter_at_byte(13).err(),
        Some(TextBufferError::InvalidByteIndex),
        "byte 13 is inside U+2028"
    );
    assert_eq!(image.iter_at_byte(12).unwrap().offset(), 9);
    assert_eq!(
        image.iter_at_byte(10).unwrap().offset(),
        8,
        "é starts at byte 10"
    );
    assert_eq!(
        image.iter_at_offset(-2).err(),
        Some(TextBufferError::InvalidOffset)
    );
    assert_eq!(
        image.iter_at_offset(99).unwrap().offset(),
        11,
        "clipped to the end"
    );

    // Deleting the LF of CRLF keeps a lone CR break; reinserting LF merges again.
    buffer.delete(at(&buffer, 2), at(&buffer, 3)).unwrap();
    assert_eq!(buffer.text(), "a\rb\rc\u{2029}dé\u{2028}e");
    assert_eq!(buffer.line_count(), 4);
    buffer.insert(at(&buffer, 0), "\n").unwrap();
    assert_eq!(buffer.line_count(), 5, "a leading LF is its own paragraph");
    buffer.insert(at(&buffer, 3), "\n").unwrap();
    assert_eq!(buffer.text(), "\na\r\nb\rc\u{2029}dé\u{2028}e");
    assert_eq!(buffer.line_count(), 5, "CR then LF form one CRLF break");
    // Text inserted between CR and LF splits the delimiter into two breaks.
    buffer.insert(at(&buffer, 3), "x").unwrap();
    assert_eq!(buffer.line_count(), 6);
    let starts: Vec<usize> = (0..buffer.line_count())
        .map(|line| buffer.iter_at_line(line).offset())
        .collect();
    assert_eq!(starts, [0, 1, 3, 5, 7, 9]);
    let fresh = TextBuffer::from_text(&buffer.text()).unwrap();
    assert_eq!(
        fresh.line_count(),
        buffer.line_count(),
        "edits match a fresh parse"
    );
}

#[test]
fn marks_keep_nonreused_identity_gravity_and_collapse_inside_deletions() {
    let buffer = TextBuffer::from_text("abcdef").unwrap();
    let left = buffer
        .create_mark(Some("left"), at(&buffer, 3), TextMarkGravity::Left)
        .unwrap();
    let right = buffer
        .create_mark(Some("right"), at(&buffer, 3), TextMarkGravity::Right)
        .unwrap();
    let anonymous = buffer
        .create_mark(None, at(&buffer, 5), TextMarkGravity::Left)
        .unwrap();
    // gtk_text_buffer_create_mark with an existing name moves that mark, keeping its gravity.
    let reused = buffer
        .create_mark(Some("left"), at(&buffer, 3), TextMarkGravity::Right)
        .unwrap();
    assert_eq!(reused, left);
    assert_eq!(buffer.mark(left).unwrap().gravity, TextMarkGravity::Left);
    let detached = TextMark::new(Some("left"), false);
    assert_eq!(
        buffer.add_mark(&detached, at(&buffer, 0)).err(),
        Some(TextBufferError::DuplicateMarkName),
        "a second body cannot take an admitted name"
    );
    buffer.insert(at(&buffer, 3), "XY").unwrap();
    assert_eq!(
        buffer.mark(left).unwrap().offset,
        3,
        "left gravity stays before"
    );
    assert_eq!(
        buffer.mark(right).unwrap().offset,
        5,
        "right gravity moves after"
    );
    assert_eq!(buffer.mark(anonymous).unwrap().offset, 7);

    // A deletion covering marks collapses them to its start.
    buffer.delete(at(&buffer, 2), at(&buffer, 7)).unwrap();
    for handle in [left, right, anonymous] {
        assert_eq!(buffer.mark(handle).unwrap().offset, 2);
    }
    let image = buffer.snapshot();
    let names: Vec<_> = image
        .marks_at(image.iter_at_offset(2).unwrap())
        .unwrap()
        .iter()
        .map(|mark| mark.name.as_deref().map(str::to_owned))
        .collect();
    assert!(names.contains(&Some("left".to_owned())) && names.contains(&None));

    // Deletion retires the identity; a recreated name receives a new one.
    buffer.delete_mark_by_name("left").unwrap();
    assert_eq!(buffer.mark(left).err(), Some(TextBufferError::StaleMark));
    let again = buffer
        .create_mark(Some("left"), at(&buffer, 0), TextMarkGravity::Left)
        .unwrap();
    assert_ne!(again, left, "mark identities are never reused");
    assert_eq!(
        buffer.delete_mark(buffer.insert_mark()).err(),
        Some(TextBufferError::ProtectedMark)
    );
    assert_eq!(
        buffer.delete_mark_by_name(TEXT_INSERT_MARK).err(),
        Some(TextBufferError::ProtectedMark)
    );
    assert_eq!(
        buffer.move_mark_by_name("missing", at(&buffer, 0)).err(),
        Some(TextBufferError::UnknownMarkName)
    );
    assert_eq!(buffer.text(), "abf");
    buffer.move_mark_by_name("right", at(&buffer, 1)).unwrap();
    assert_eq!(buffer.mark(right).unwrap().offset, 1);
    assert_eq!(
        buffer.mark(right).unwrap().gravity,
        TextMarkGravity::Right,
        "movement keeps gravity"
    );
}

#[test]
fn selection_and_modified_state_commit_in_shared_snapshots() {
    let buffer = TextBuffer::from_text("select me").unwrap();
    let log = Log::default();
    let sink = log.clone();
    buffer.connect_modified_changed(move |change| {
        sink.push(format!("modified:{}", change.after.modified()));
    });
    // Construction inserts the text, which sets modified as gtk_text_buffer_set_text does.
    assert!(buffer.modified());
    buffer.set_modified(false);
    assert_eq!(log.take(), ["modified:false"]);
    let clean = buffer.snapshot();
    buffer.select_range(at(&buffer, 7), at(&buffer, 2)).unwrap();
    assert!(buffer.has_selection());
    let image = buffer.snapshot();
    assert_eq!(image.selection_bounds().start, 2);
    assert_eq!(image.selection_bounds().end, 7);
    assert_eq!(
        image.mark(image.insert_mark()).unwrap().offset,
        7,
        "insert is directional"
    );
    assert!(log.take().is_empty(), "selection does not set modified");

    buffer.insert(at(&buffer, 0), ">").unwrap();
    assert!(buffer.modified());
    buffer.insert(at(&buffer, 0), ">").unwrap();
    assert_eq!(
        log.take(),
        ["modified:true"],
        "only the flag change notifies"
    );
    buffer.set_modified(false);
    buffer.set_modified(false);
    assert_eq!(log.take(), ["modified:false"]);
    assert!(
        image.selection_bounds().start == 2 && !image.modified(),
        "history is kept"
    );
    assert!(
        clean.selection_bounds().is_empty(),
        "the clean image predates the selection"
    );
    buffer.place_cursor(at(&buffer, 1)).unwrap();
    assert!(!buffer.has_selection());
}

#[test]
fn committed_callbacks_run_outside_borrows_and_may_edit_reentrantly() {
    let buffer = TextBuffer::from_text("abc").unwrap();
    let weak = buffer.downgrade();
    let depth = Rc::new(Cell::new(0));
    let guard = depth.clone();
    let log = Log::default();
    let sink = log.clone();
    let handler = buffer.connect_changed(move |change| {
        if let TextBufferChangeKind::TextEdited { .. } = change.kind {
            sink.push(format!("{}->{}", change.before.text(), change.after.text()));
            if guard.get() == 0 {
                guard.set(1);
                let buffer = weak.upgrade().expect("buffer outlives its emission");
                buffer.insert(buffer.end_iter(), "!").unwrap();
                guard.set(0);
            }
        }
    });
    buffer.insert(at(&buffer, 0), "_").unwrap();
    assert_eq!(buffer.text(), "_abc!");
    assert_eq!(log.take(), ["abc->_abc", "_abc->_abc!"]);
    assert!(buffer.disconnect_changed(handler));
    assert!(!buffer.disconnect_changed(handler));
    buffer.insert(at(&buffer, 0), "x").unwrap();
    assert!(log.take().is_empty());
}

#[test]
fn user_actions_nest_emit_outer_boundaries_and_refuse_unbalanced_ends() {
    let buffer = TextBuffer::from_text("").unwrap();
    let log = Log::default();
    record_actions(&buffer, &log);
    buffer.begin_user_action();
    buffer.begin_user_action();
    assert_eq!(buffer.user_action_depth(), 2);
    buffer.insert(at(&buffer, 0), "ab").unwrap();
    buffer.end_user_action().unwrap();
    buffer.end_user_action().unwrap();
    assert_eq!(log.take(), ["begin", "edit:0-0+2", "end"]);
    assert_eq!(
        buffer.end_user_action(),
        Err(TextBufferError::UnbalancedUserAction)
    );
    assert_eq!(buffer.user_action_depth(), 0);
    assert!(log.take().is_empty(), "an unbalanced end emits nothing");

    // An end handler may reopen and edit; the nested action reports its own boundaries.
    let weak = buffer.downgrade();
    let once = Rc::new(Cell::new(true));
    let gate = once.clone();
    let handler = buffer.connect_user_action(move |event| {
        if event.kind == TextUserActionKind::Ended && gate.replace(false) {
            let buffer = weak.upgrade().unwrap();
            buffer.begin_user_action();
            buffer.insert(buffer.end_iter(), "!").unwrap();
            buffer.end_user_action().unwrap();
        }
    });
    buffer.begin_user_action();
    buffer.insert(at(&buffer, 0), "<").unwrap();
    buffer.end_user_action().unwrap();
    assert_eq!(buffer.text(), "<ab!");
    assert_eq!(
        log.take(),
        ["begin", "edit:0-0+1", "end", "begin", "edit:3-3+1", "end"]
    );
    assert!(buffer.disconnect_user_action(handler));
    assert!(!buffer.disconnect_user_action(handler));
}

#[test]
fn interactive_helpers_group_permitted_edits_and_skip_denied_insertions() {
    let buffer = TextBuffer::from_text("open[lock]open").unwrap();
    let lock = buffer.create_tag(Some("lock"), locked()).unwrap();
    buffer
        .apply_tag(lock.admission().unwrap(), at(&buffer, 4), at(&buffer, 10))
        .unwrap();
    let log = Log::default();
    record_actions(&buffer, &log);

    assert!(
        !buffer
            .insert_interactive(at(&buffer, 6), "x", true)
            .unwrap()
    );
    assert!(
        log.take().is_empty(),
        "a denied insertion opens no user action"
    );
    assert!(
        buffer
            .insert_interactive(at(&buffer, 2), "+", true)
            .unwrap()
    );
    assert_eq!(log.take(), ["begin", "edit:2-2+1", "end"]);
    assert!(
        !buffer
            .insert_interactive(at(&buffer, 0), "x", false)
            .unwrap()
    );
    assert!(
        buffer.insert_interactive(at(&buffer, 0), "", true).unwrap(),
        "a permitted empty insertion still succeeds"
    );
    assert_eq!(log.take(), ["begin", "end"]);

    // Interactive deletion removes only the editable spans in one action.
    let deleted = buffer
        .delete_interactive(at(&buffer, 0), buffer.end_iter(), true)
        .unwrap();
    assert!(deleted);
    assert_eq!(buffer.text(), "[lock]");
    let names = log.take();
    assert_eq!(names.first().map(String::as_str), Some("begin"));
    assert_eq!(names.last().map(String::as_str), Some("end"));
    assert_eq!(
        names
            .iter()
            .filter(|name| name.starts_with("edit:"))
            .count(),
        2
    );
    assert!(
        !buffer
            .delete_interactive(at(&buffer, 1), at(&buffer, 5), true)
            .unwrap()
    );
    assert_eq!(
        log.take(),
        ["begin", "end"],
        "a locked-only deletion still groups"
    );

    // Selection deletion keeps locked spans and reports whether anything was deleted.
    buffer.insert(buffer.end_iter(), "tail").unwrap();
    log.take();
    buffer.select_range(at(&buffer, 3), at(&buffer, 8)).unwrap();
    assert!(buffer.delete_selection(true, true).unwrap());
    assert_eq!(buffer.text(), "[lock]il");
    buffer.place_cursor(at(&buffer, 0)).unwrap();
    assert!(
        !buffer.delete_selection(true, true).unwrap(),
        "no selection"
    );
}

#[test]
fn named_tags_and_marks_resolve_exact_admissions_and_refuse_unknown_names() {
    let buffer = TextBuffer::from_text("named text").unwrap();
    let tag = buffer
        .create_tag(Some("bold"), TextTagProperties::default())
        .unwrap();
    let handle = tag.admission().unwrap();
    buffer
        .apply_tag_by_name("bold", at(&buffer, 0), at(&buffer, 5))
        .unwrap();
    assert_eq!(
        buffer.snapshot().tag_ranges(handle).unwrap()[0],
        hex_toolkit::editable::TextSelection { start: 0, end: 5 }
    );
    let revision = buffer.revision();
    for refused in [
        buffer.apply_tag_by_name("missing", at(&buffer, 0), at(&buffer, 1)),
        buffer.remove_tag_by_name("missing", at(&buffer, 0), at(&buffer, 1)),
        buffer.apply_tag_by_name("bo\0ld", at(&buffer, 0), at(&buffer, 1)),
    ] {
        assert_eq!(refused, Err(TextBufferError::UnknownTagName));
    }
    assert_eq!(buffer.revision(), revision, "refusals precede mutation");
    buffer
        .remove_tag_by_name("bold", at(&buffer, 2), at(&buffer, 3))
        .unwrap();
    let ranges = buffer.snapshot().tag_ranges(handle).unwrap();
    assert_eq!(
        ranges
            .iter()
            .map(|range| (range.start, range.end))
            .collect::<Vec<_>>(),
        [(0, 2), (3, 5)],
        "removing the middle splits the interval"
    );
    assert_eq!(
        buffer.delete_mark_by_name("nope").err(),
        Some(TextBufferError::UnknownMarkName)
    );
    assert!(buffer.named_mark("insert").is_some());
    assert!(buffer.named_mark("").is_none());
}

#[test]
fn tagged_insertion_applies_every_tag_to_exactly_the_inserted_scalars() {
    let buffer = TextBuffer::from_text("[]").unwrap();
    let first = buffer
        .create_tag(Some("one"), TextTagProperties::default())
        .unwrap()
        .admission()
        .unwrap();
    let second = buffer
        .create_tag(None, TextTagProperties::default())
        .unwrap()
        .admission()
        .unwrap();
    let end = buffer
        .insert_with_tags(at(&buffer, 1), "tagged", &[first, second, first])
        .unwrap();
    assert_eq!(end.offset(), 7);
    let image = buffer.snapshot();
    for handle in [first, second] {
        let ranges = image.tag_ranges(handle).unwrap();
        assert_eq!(
            ranges
                .iter()
                .map(|range| (range.start, range.end))
                .collect::<Vec<_>>(),
            [(1, 7)],
            "repeated handles coalesce into one interval"
        );
    }
    let end = buffer
        .insert_with_tags_by_name(at(&buffer, 7), "+", &["one"])
        .unwrap();
    assert_eq!(end.offset(), 8);
    let ranges = buffer.snapshot().tag_ranges(first).unwrap();
    assert_eq!(
        ranges
            .iter()
            .map(|range| (range.start, range.end))
            .collect::<Vec<_>>(),
        [(1, 8)],
        "adjacent applications merge"
    );

    // Unknown names and foreign handles refuse before any text is inserted.
    let revision = buffer.revision();
    assert_eq!(
        buffer
            .insert_with_tags_by_name(at(&buffer, 0), "x", &["one", "missing"])
            .err(),
        Some(TextBufferError::UnknownTagName)
    );
    let foreign = TextBuffer::new()
        .create_tag(None, TextTagProperties::default())
        .unwrap()
        .admission()
        .unwrap();
    assert!(
        buffer
            .insert_with_tags(at(&buffer, 0), "x", &[foreign])
            .is_err()
    );
    assert_eq!(buffer.revision(), revision);
    assert_eq!(buffer.text(), "[tagged+]");
    let empty = buffer
        .insert_with_tags(at(&buffer, 0), "", &[first])
        .unwrap();
    assert_eq!(
        empty.offset(),
        0,
        "empty text still validates and returns the position"
    );
}
