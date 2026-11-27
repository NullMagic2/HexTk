//! Module: hex_toolkit.tests.verify_hex.h05b.buffer_more
//! Purpose: Prove the live/historical split of TextBuffer queries: live visible motion needs the
//! synchronized tag table, tag boundary, toggle and visible search queries keep answering from old
//! images after the tag and buffer are gone, and tagged insertions and range copies return
//! iterators of their own image.
//! Created: 2026-11-24
//! Architecture: A table observer connected before the buffer exists runs while the buffer's
//! image is still obsolete; every other scenario compares immutable snapshots with the live state.

use crate::hex_h05_support::Log;
use hex_toolkit::text_buffer::WeakTextBuffer;
use hex_toolkit::text_buffer::{
    TextBufferChangeKind, TextIterMoveKind, TextSearchFlags, TextTagBoundary,
};
use hex_toolkit::text_tag::{TextTagError, TextTagProperties, TextTagTable};
use hex_toolkit::{TextBuffer, TextBufferError, TextIter};
use std::cell::RefCell;
use std::rc::Rc;

fn at(buffer: &TextBuffer, offset: i64) -> TextIter {
    buffer.iter_at_offset(offset).expect("offset inside buffer")
}

fn invisible(hidden: bool) -> TextTagProperties {
    TextTagProperties {
        invisible: Some(hidden),
        ..TextTagProperties::default()
    }
}

#[test]
fn live_visible_motion_needs_a_synchronized_table_while_old_images_keep_their_own() {
    let table = TextTagTable::new();
    let slot: Rc<RefCell<Option<WeakTextBuffer>>> = Rc::default();
    let log = Log::default();
    let early = slot.clone();
    let sink = log.clone();
    table.connect_changed(move |_| {
        let buffer = early.borrow().as_ref().and_then(WeakTextBuffer::upgrade);
        let Some(buffer) = buffer else {
            sink.push("buffer gone");
            return;
        };
        let start = buffer.start_iter();
        let moved = buffer.move_iter(start, TextIterMoveKind::ForwardVisibleLines, 1);
        sink.push(format!("during:{:?}", moved.map(|(iter, _)| iter.offset())));
    });
    let buffer = TextBuffer::with_tag_table(table.clone());
    buffer.set_text("ab\ncd\nef").unwrap();
    *slot.borrow_mut() = Some(buffer.downgrade());
    let tag = buffer.create_tag(Some("hide"), invisible(true)).unwrap();
    buffer
        .apply_tag(tag.admission().unwrap(), at(&buffer, 3), at(&buffer, 6))
        .unwrap();
    log.take();
    let hidden_image = buffer.snapshot();

    tag.set_properties(invisible(false)).unwrap();
    assert_eq!(
        log.take(),
        ["during:Ok(3)"],
        "the buffer adopts the table image before table observers run"
    );
    let (live, _) = buffer
        .move_iter(
            buffer.start_iter(),
            TextIterMoveKind::ForwardVisibleLines,
            1,
        )
        .unwrap();
    assert_eq!(
        live.offset(),
        3,
        "after synchronization the paragraph is visible"
    );
    let origin = hidden_image.iter_at_offset(0).unwrap();
    let (old, _) = hidden_image
        .move_iter(origin, TextIterMoveKind::ForwardVisibleLines, 1)
        .unwrap();
    assert_eq!(
        old.offset(),
        6,
        "the old image keeps its own hidden paragraph"
    );
    let end = hidden_image.iter_at_offset(-1).unwrap();
    let (back, moved) = hidden_image
        .move_iter(end, TextIterMoveKind::BackwardVisibleLines, 1)
        .unwrap();
    assert!(moved);
    // GTK 3.24 (hex2-h05 visline probe): the scan stops on the visible delimiter before it.
    assert_eq!(
        back.offset(),
        2,
        "backward motion stops on the first visible scalar"
    );
    let (same, moved) = hidden_image
        .move_iter(end, TextIterMoveKind::BackwardVisibleLines, 0)
        .unwrap();
    assert_eq!((same.offset(), moved), (8, false), "a zero count stays");

    drop(buffer);
    tag.set_properties(invisible(true)).unwrap();
    assert_eq!(log.take(), ["buffer gone"]);
    let (still, _) = hidden_image
        .move_iter(origin, TextIterMoveKind::ForwardVisibleLines, 1)
        .unwrap();
    assert_eq!(still.offset(), 6, "images never depend on the live buffer");
    assert_eq!(
        hidden_image
            .reposition_iter(
                hidden_image.iter_at_offset(7).unwrap(),
                hex_toolkit::text_buffer::TextIterPositionRequest::VisibleLineOffset(1)
            )
            .unwrap()
            .offset(),
        7,
        "visible offsets restart at the logical line start"
    );
}

#[test]
fn tag_queries_answer_from_old_images_after_the_tag_and_buffer_are_gone() {
    let buffer = TextBuffer::from_text("ab#HIDDEN#cd").unwrap();
    let bold = buffer
        .create_tag(Some("bold"), TextTagProperties::default())
        .unwrap();
    let mask = buffer.create_tag(Some("mask"), invisible(true)).unwrap();
    let (bold, mask) = (bold.admission().unwrap(), mask.admission().unwrap());
    buffer
        .apply_tag(bold, at(&buffer, 0), at(&buffer, 5))
        .unwrap();
    buffer
        .apply_tag(mask, at(&buffer, 2), at(&buffer, 10))
        .unwrap();
    let image = buffer.snapshot();
    buffer.tag_table().remove(bold).unwrap();
    assert_eq!(
        buffer
            .snapshot()
            .starts_tag(buffer.start_iter(), Some(bold)),
        Err(TextBufferError::Tag(TextTagError::StaleHandle)),
        "the live image no longer admits the removed tag"
    );
    drop(buffer);

    let iter = |offset| image.iter_at_offset(offset).unwrap();
    assert!(image.starts_tag(iter(0), Some(bold)).unwrap());
    assert!(image.ends_tag(iter(5), Some(bold)).unwrap());
    let starting: Vec<_> = image
        .toggled_tags(iter(2), TextTagBoundary::Starts)
        .unwrap()
        .iter()
        .map(|entry| entry.handle)
        .collect();
    assert_eq!(starting, [mask]);
    let mut cursor = iter(0);
    assert!(cursor.forward_to_tag_toggle(&image, None).unwrap());
    assert_eq!(cursor.offset(), 2, "the strict next toggle after the start");
    assert!(cursor.forward_to_tag_toggle(&image, Some(bold)).unwrap());
    assert_eq!(cursor.offset(), 5);
    let mut end = iter(-1);
    assert!(end.backward_to_tag_toggle(&image, Some(mask)).unwrap());
    assert_eq!(end.offset(), 10);
    let found = iter(0)
        .forward_search(&image, "bc", TextSearchFlags::VISIBLE_ONLY, None)
        .unwrap()
        .expect("the hidden span is skipped");
    assert_eq!(
        (found.start.offset(), found.end.offset()),
        (1, 11),
        "original endpoints"
    );
    assert!(
        image
            .toggled_tags(iter(12), TextTagBoundary::Ends)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn tagged_insertions_return_iterators_of_their_own_image() {
    let buffer = TextBuffer::from_text("[]").unwrap();
    let tag = buffer
        .create_tag(Some("t"), TextTagProperties::default())
        .unwrap()
        .admission()
        .unwrap();
    let log = Log::default();
    let sink = log.clone();
    buffer.connect_changed(move |change| {
        if let TextBufferChangeKind::TextEdited { range, inserted } = change.kind {
            sink.push(format!("edit:{}-{}+{inserted}", range.start, range.end));
        }
    });
    let end = buffer
        .insert_with_tags(at(&buffer, 1), "xyz", &[tag])
        .unwrap();
    assert_eq!(end.offset(), 4);
    let image = buffer.snapshot();
    assert_eq!(
        image.character(end).unwrap(),
        Some(']'),
        "the iterator belongs to this image"
    );
    assert_eq!(image.tag_ranges(tag).unwrap()[0].start, 1);
    assert_eq!(
        image.tag_ranges(tag).unwrap()[0].end,
        4,
        "exactly the inserted scalars"
    );
    assert_eq!(log.take(), ["edit:1-1+3"], "one committed text edit");

    // Empty text with tags is a no-op; an unknown name refuses before any mutation.
    let same = buffer.insert_with_tags(end, "", &[tag]).unwrap();
    assert_eq!(same.offset(), 4);
    assert!(log.names().is_empty());
    assert_eq!(
        buffer.insert_with_tags_by_name(end, "q", &["t", "missing"]),
        Err(TextBufferError::UnknownTagName)
    );
    assert_eq!(buffer.text(), "[xyz]");
    buffer.insert(at(&buffer, 0), ">").unwrap();
    assert_eq!(
        buffer.snapshot().character(end),
        Err(TextBufferError::StaleIter)
    );
    assert_eq!(
        image.character(end).unwrap(),
        Some(']'),
        "the old image still answers"
    );
}

#[test]
fn range_copies_from_an_image_outlive_their_source_buffer() {
    let table = TextTagTable::new();
    let source = TextBuffer::with_tag_table(table.clone());
    source.set_text("copy|lock").unwrap();
    let bold = source
        .create_tag(Some("bold"), TextTagProperties::default())
        .unwrap()
        .admission()
        .unwrap();
    source
        .apply_tag(bold, at(&source, 0), at(&source, 4))
        .unwrap();
    let image = source.snapshot();
    let (first, second) = (
        image.iter_at_offset(0).unwrap(),
        image.iter_at_offset(4).unwrap(),
    );
    drop(source);

    let target = TextBuffer::with_tag_table(table.clone());
    target.set_text("<>").unwrap();
    let end = target
        .insert_range(at(&target, 1), &image, second, first)
        .unwrap();
    assert_eq!(
        target.text(),
        "<copy>",
        "reversed source endpoints are ordered"
    );
    assert_eq!(end.offset(), 5);
    assert_eq!(
        target.snapshot().tag_ranges(bold).unwrap()[0].end,
        5,
        "tags travel with the copy"
    );

    let locked = target
        .create_tag(
            None,
            TextTagProperties {
                editable: Some(false),
                ..TextTagProperties::default()
            },
        )
        .unwrap()
        .admission()
        .unwrap();
    target
        .apply_tag(locked, at(&target, 0), at(&target, 6))
        .unwrap();
    assert!(
        !target
            .insert_range_interactive(at(&target, 3), &image, first, second, true)
            .unwrap()
    );
    assert_eq!(target.text(), "<copy>", "denied copies change nothing");
    assert!(
        target
            .insert_range_interactive(at(&target, 6), &image, first, first, true)
            .unwrap()
    );
    assert_eq!(
        target.text(),
        "<copy>",
        "a permitted empty copy is accepted without change"
    );

    let foreign = TextBuffer::from_text("x").unwrap();
    assert_eq!(
        foreign.insert_range(foreign.start_iter(), &image, first, second),
        Err(TextBufferError::Tag(TextTagError::ForeignHandle)),
        "copies need the shared table"
    );
    assert_eq!(foreign.text(), "x");
}
