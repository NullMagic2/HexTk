//! Module: hex_toolkit.tests.verify_hex.h05b.buffer_life
//! Purpose: Prove TextBuffer lifecycles: dropping a buffer deletes its marks and releases its
//! handlers while snapshots, iterators over them and the shared tag table persist; edits make old
//! iterators stale for the live buffer but not for their own historical image.
//! Created: 2026-11-24
//! Architecture: A TextBuffer has no destroy; its terminal state is the drop of its last handle.
//! Snapshots are immutable images, so historical navigation, visible-line motion and character
//! search keep working after the buffer is gone. Handler release is observed with Rc counts.

use crate::hex_h05_support::Log;
use hex_toolkit::text_buffer::{
    TextIterMoveKind, TextIterPositionRequest, TextIterRange, TextMarkGravity,
};
use hex_toolkit::text_tag::{
    TextTagError, TextTagProperties, TextTagTable, TextTagTableChangeKind,
};
use hex_toolkit::{TextBuffer, TextBufferError, TextIter, TextUserActionKind};
use std::rc::Rc;

fn at(buffer: &TextBuffer, offset: i64) -> TextIter {
    buffer.iter_at_offset(offset).expect("offset inside buffer")
}

fn hidden() -> TextTagProperties {
    TextTagProperties {
        invisible: Some(true),
        ..TextTagProperties::default()
    }
}

#[test]
fn dropping_a_buffer_deletes_its_marks_releases_handlers_and_keeps_its_images() {
    let buffer = TextBuffer::from_text("one\ntwo").unwrap();
    let mark = buffer
        .create_mark_object(Some("here"), at(&buffer, 4), TextMarkGravity::Left)
        .unwrap();
    assert!(!mark.get_deleted());
    assert!(
        mark.get_buffer()
            .is_some_and(|owner| owner.same_buffer(&buffer))
    );
    assert_eq!(mark.placement().unwrap().offset, 4);
    let probe = Rc::new(());
    let held = probe.clone();
    buffer.connect_changed(move |_| drop(held.clone()));
    let held = probe.clone();
    buffer.connect_user_action(move |_| drop(held.clone()));
    assert_eq!(Rc::strong_count(&probe), 3);
    let image = buffer.snapshot();
    let start = image.iter_at_offset(0).unwrap();
    let weak = buffer.downgrade();
    drop(buffer);

    assert!(
        weak.upgrade().is_none(),
        "marks and iterators never own their buffer"
    );
    assert_eq!(
        Rc::strong_count(&probe),
        1,
        "the buffer released its handlers"
    );
    assert!(mark.get_deleted(), "a mark dies with its buffer");
    assert!(mark.get_buffer().is_none());
    assert_eq!(mark.placement(), None);
    assert_eq!(mark.admission(), None);
    assert_eq!(
        mark.get_name().as_deref(),
        Some("here"),
        "the body keeps its name"
    );
    assert!(
        mark.set_visible(true).is_ok(),
        "a detached body still keeps local state"
    );
    assert!(mark.get_visible());

    // The historical image still answers every query, and its iterators name no buffer.
    assert_eq!(image.text(), "one\ntwo");
    assert!(start.get_buffer(&image).unwrap().is_none());
    let (moved, returned) = image
        .move_iter(start, TextIterMoveKind::ForwardLines, 1)
        .unwrap();
    assert_eq!((moved.offset(), returned), (4, true));
    let named = image
        .named_mark("here")
        .expect("the image keeps the mark record");
    assert_eq!(image.mark(named).unwrap().offset, 4);

    // A body detached by its buffer's drop may be admitted again elsewhere.
    let other = TextBuffer::from_text("xyz").unwrap();
    let handle = other.add_mark(&mark, at(&other, 2)).unwrap();
    assert_eq!(mark.admission(), Some(handle));
    assert_eq!(
        other.add_mark(&mark, at(&other, 1)),
        Err(TextBufferError::MarkAlreadyAttached)
    );
}

#[test]
fn a_shared_table_purges_removed_tags_from_every_buffer_while_old_images_keep_them() {
    let table = TextTagTable::new();
    let first = TextBuffer::with_tag_table(table.clone());
    let second = TextBuffer::with_tag_table(table.clone());
    first.set_text("abcdef").unwrap();
    second.set_text("uvwxyz").unwrap();
    let bold = first
        .create_tag(
            Some("bold"),
            TextTagProperties {
                font_weight: Some(700),
                ..TextTagProperties::default()
            },
        )
        .unwrap();
    let handle = bold.admission().unwrap();
    assert!(
        second.tag_table().same_table(&table),
        "the factory forwards to the shared table"
    );
    first
        .apply_tag(handle, at(&first, 1), at(&first, 3))
        .unwrap();
    second
        .apply_tag(handle, at(&second, 0), at(&second, 6))
        .unwrap();
    let log = Log::default();
    let sink = log.clone();
    second.connect_changed(move |change| {
        let name = format!("{:?}", change.kind);
        sink.push(format!(
            "second:{}",
            name.split(['(', ' ', '{']).next().unwrap_or("")
        ));
    });
    let sink = log.clone();
    table.connect_changed(move |change| {
        if let TextTagTableChangeKind::Removed(_) = change.kind {
            sink.push("table:removed");
        }
    });
    let old_first = first.snapshot();
    let old_second = second.snapshot();

    table.remove(handle).unwrap();
    // GTK 3.24 (hex2-h05 tagremove probe): only the table emits; buffers purge silently.
    assert_eq!(log.take(), ["table:removed"]);
    assert!(
        first.snapshot().tag_intervals().is_empty(),
        "ranges are purged"
    );
    assert!(second.snapshot().tag_intervals().is_empty());
    assert_eq!(
        old_first.tag_ranges(handle).unwrap().len(),
        1,
        "history keeps the range"
    );
    assert_eq!(old_second.tag_ranges(handle).unwrap()[0].end, 6);
    assert_eq!(
        first.apply_tag(handle, at(&first, 0), at(&first, 1)),
        Err(TextBufferError::Tag(TextTagError::StaleHandle))
    );
    assert_eq!(bold.admission(), None, "the tag body is detached");

    // Dropping one buffer detaches its table observer; the table and the other buffer go on.
    let weak = first.downgrade();
    drop(first);
    assert!(weak.upgrade().is_none());
    let italic = second
        .create_tag(Some("italic"), TextTagProperties::default())
        .unwrap();
    assert_eq!(table.len(), 1);
    assert_eq!(table.lookup("italic"), italic.admission());
    let refused = second.create_tag(
        Some("broken"),
        TextTagProperties {
            font_weight: Some(5000),
            ..TextTagProperties::default()
        },
    );
    assert!(refused.is_err());
    assert_eq!(
        table.lookup("broken"),
        None,
        "a refused configuration admits nothing"
    );
    assert_eq!(table.len(), 1);
}

#[test]
fn historical_images_navigate_stale_iterators_that_the_live_buffer_refuses() {
    let buffer = TextBuffer::from_text("ab\ncd\nef").unwrap();
    let tag = buffer.create_tag(None, hidden()).unwrap();
    buffer
        .apply_tag(tag.admission().unwrap(), at(&buffer, 3), at(&buffer, 6))
        .unwrap();
    let image = buffer.snapshot();
    let origin = image.iter_at_offset(0).unwrap();
    buffer.insert(at(&buffer, 0), ">").unwrap();
    assert_eq!(
        buffer
            .move_iter(origin, TextIterMoveKind::ForwardChars, 1)
            .err(),
        Some(TextBufferError::StaleIter)
    );
    let other = TextBuffer::from_text("ab\ncd\nef").unwrap();
    let foreign = other.iter_at_offset(0).unwrap();
    assert_eq!(
        image
            .move_iter(foreign, TextIterMoveKind::ForwardChars, 1)
            .err(),
        Some(TextBufferError::ForeignHandle)
    );
    drop(buffer);

    // The paragraph "cd\n" is hidden: visible line motion skips it in the old image.
    let (visible, moved) = image
        .move_iter(origin, TextIterMoveKind::ForwardVisibleLines, 1)
        .unwrap();
    assert!(moved);
    assert_eq!(visible.offset(), 6, "the hidden paragraph is skipped");
    let (back, _) = image
        .move_iter(visible, TextIterMoveKind::ForwardVisibleLines, i32::MIN)
        .unwrap();
    assert_eq!(
        back.offset(),
        0,
        "the minimum count reverses without overflow"
    );
    let end = image
        .reposition_iter(origin, TextIterPositionRequest::Offset(-1))
        .unwrap();
    assert_eq!(end.offset(), 8, "a negative offset selects the end");
    let line = image
        .reposition_iter(origin, TextIterPositionRequest::Line(99))
        .unwrap();
    assert_eq!(
        line.offset(),
        6,
        "a line past the end selects the last line start (GTK)"
    );
    assert_eq!(
        image
            .reposition_iter(origin, TextIterPositionRequest::VisibleLineIndex(1))
            .unwrap()
            .offset(),
        1
    );
    let ordered = image.order_iters(end, origin).unwrap();
    assert_eq!((ordered.start.offset(), ordered.end.offset()), (0, 8));
    let reversed = TextIterRange {
        start: end,
        end: origin,
    };
    assert_eq!(
        image.iter_in_range(origin, reversed),
        Err(TextBufferError::ReversedIterRange),
        "membership never silently sorts"
    );
    assert!(!image.iter_in_range(end, ordered).unwrap(), "half-open end");

    // Character search runs on the image even when the predicate counts every scalar.
    let mut cursor = origin;
    let mut seen = Vec::new();
    let found = cursor
        .forward_find_char(
            &image,
            |character| {
                seen.push(character);
                character == 'e'
            },
            None,
        )
        .unwrap();
    assert!(found);
    assert_eq!(cursor.offset(), 6);
    assert_eq!(
        seen,
        ['b', '\n', 'c', 'd', '\n', 'e'],
        "the origin itself is excluded"
    );
    let mut limited = origin;
    let limit = image.iter_at_offset(2).unwrap();
    assert!(
        !limited
            .forward_find_char(&image, |_| false, Some(limit))
            .unwrap()
    );
    assert_eq!(limited.offset(), 2, "a failed search stops at the limit");
}

#[test]
fn a_predicate_that_edits_the_live_buffer_cannot_change_the_searched_image() {
    let buffer = TextBuffer::from_text("needle").unwrap();
    let image = buffer.snapshot();
    let editor = buffer.clone();
    let mut cursor = image.iter_at_offset(0).unwrap();
    let found = cursor
        .forward_find_char(
            &image,
            |character| {
                if character == 'e' {
                    let start = editor.start_iter();
                    editor.insert(start, "XX").unwrap();
                }
                character == 'd'
            },
            None,
        )
        .unwrap();
    assert!(found);
    assert_eq!(cursor.offset(), 3, "the search saw only the captured text");
    assert_eq!(buffer.text(), "XXXXneedle", "each 'e' edit committed");
    assert_eq!(
        buffer.snapshot().character(cursor).err(),
        Some(TextBufferError::StaleIter),
        "the result belongs to the old image"
    );
    assert_eq!(image.character(cursor).unwrap(), Some('d'));
}

#[test]
fn user_action_groups_stay_balanced_when_handlers_edit_or_disconnect() {
    let buffer = TextBuffer::from_text("text").unwrap();
    let log = Log::default();
    let sink = log.clone();
    let editor = buffer.downgrade();
    let first = buffer.connect_user_action(move |event| {
        sink.push(format!("{:?}:{}", event.kind, event.after.text()));
        if event.kind == TextUserActionKind::Began {
            let buffer = editor.upgrade().unwrap();
            buffer.insert(buffer.end_iter(), "!").unwrap();
        }
    });
    // A begin handler edits first, so the caller's iterator is stale by the time it inserts.
    let position = buffer.start_iter();
    assert_eq!(
        buffer.insert_interactive(position, ">", true),
        Err(TextBufferError::StaleIter)
    );
    assert_eq!(
        buffer.user_action_depth(),
        0,
        "the group closed despite the failure"
    );
    assert_eq!(log.take(), ["Began:text", "Ended:text!"]);
    assert_eq!(
        buffer.text(),
        "text!",
        "the handler's committed edit is kept"
    );

    assert!(buffer.disconnect_user_action(first));
    let sink = log.clone();
    buffer.connect_user_action(move |event| sink.push(format!("{:?}", event.kind)));
    buffer.begin_user_action();
    buffer.begin_user_action();
    assert!(
        buffer
            .insert_interactive(buffer.end_iter(), "?", true)
            .unwrap()
    );
    buffer.end_user_action().unwrap();
    buffer.end_user_action().unwrap();
    assert_eq!(
        log.take(),
        ["Began", "Ended"],
        "only the outer boundaries emit"
    );
    assert_eq!(
        buffer.end_user_action(),
        Err(TextBufferError::UnbalancedUserAction)
    );
    assert!(log.names().is_empty());

    // A denied interactive insertion emits no group at all.
    let locked = buffer
        .create_tag(
            None,
            TextTagProperties {
                editable: Some(false),
                ..TextTagProperties::default()
            },
        )
        .unwrap();
    buffer
        .apply_tag(locked.admission().unwrap(), at(&buffer, 0), at(&buffer, 6))
        .unwrap();
    assert!(
        !buffer
            .insert_interactive(at(&buffer, 2), "x", true)
            .unwrap()
    );
    assert!(
        log.names().is_empty(),
        "denied insertion stays outside any group"
    );
    assert_eq!(buffer.text(), "text!?");
}
