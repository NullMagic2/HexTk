//! Module: hex_toolkit.tests.verify_hex.h05b.buffer_bounds
//! Purpose: Prove boundary rules of historical TextBuffer navigation: visible offset and index
//! setters over a hidden scalar, signed character motion at the extremes, line-local refusals,
//! character search admission before any predicate call, and reentrant tag-table callbacks.
//! Created: 2026-11-24
//! Architecture: Expected positions come from the GTK 3.24.52 probe V/probes/hex2-h05/visset.c
//! (buffer "a\u{e9}z\nxyz" with the e-acute hidden); every query runs on a snapshot taken
//! before the live buffer is dropped.

use crate::hex_h05_support::Log;
use hex_toolkit::text_buffer::{TextIterMoveKind, TextIterPositionRequest};
use hex_toolkit::text_tag::{TextTagProperties, TextTagTable, TextTagTableChangeKind};
use hex_toolkit::{TextBuffer, TextBufferError};
use std::cell::Cell;

/// visset.out: set_visible_line_offset and set_visible_line_index from line 0.
const VISIBLE_OFFSETS: [(i32, usize); 5] = [(0, 0), (1, 1), (2, 3), (3, 4), (4, 4)];
const VISIBLE_INDEXES: [(i32, usize); 4] = [(0, 0), (1, 1), (2, 3), (3, 4)];

fn probe_image() -> std::rc::Rc<hex_toolkit::TextBufferSnapshot> {
    let buffer = TextBuffer::from_text("a\u{e9}z\nxyz").unwrap();
    let tag = buffer
        .create_tag(
            None,
            TextTagProperties {
                invisible: Some(true),
                ..TextTagProperties::default()
            },
        )
        .unwrap();
    let (start, end) = (
        buffer.iter_at_offset(1).unwrap(),
        buffer.iter_at_offset(2).unwrap(),
    );
    buffer
        .apply_tag(tag.admission().unwrap(), start, end)
        .unwrap();
    buffer.snapshot()
}

#[test]
fn visible_setters_and_signed_motion_follow_the_gtk_probe_on_an_old_image() {
    let image = probe_image();
    let origin = image.iter_at_offset(3).unwrap();
    let mut mismatches = Vec::new();
    for (request, expected) in VISIBLE_OFFSETS {
        let got = image
            .reposition_iter(origin, TextIterPositionRequest::VisibleLineOffset(request))
            .unwrap()
            .offset();
        if got != expected {
            mismatches.push(format!("visible offset {request}: {got} != {expected}"));
        }
    }
    for (request, expected) in VISIBLE_INDEXES {
        let got = image
            .reposition_iter(origin, TextIterPositionRequest::VisibleLineIndex(request))
            .unwrap()
            .offset();
        if got != expected {
            mismatches.push(format!("visible index {request}: {got} != {expected}"));
        }
    }
    assert!(mismatches.is_empty(), "{mismatches:#?}");

    // visset.out: set_line_offset(line 1, 3) = 7; extreme counts reach the end and report false.
    let line_one = image.iter_at_offset(6).unwrap();
    let end = image
        .reposition_iter(line_one, TextIterPositionRequest::LineOffset(3))
        .unwrap();
    assert_eq!(end.offset(), 7);
    let from_five = image.iter_at_offset(5).unwrap();
    let (moved, returned) = image
        .move_iter(from_five, TextIterMoveKind::BackwardChars, i32::MIN + 1)
        .unwrap();
    assert_eq!(
        (moved.offset(), returned),
        (7, false),
        "backward by a negative count"
    );
    let from_two = image.iter_at_offset(2).unwrap();
    let (moved, returned) = image
        .move_iter(from_two, TextIterMoveKind::ForwardChars, i32::MAX)
        .unwrap();
    assert_eq!((moved.offset(), returned), (7, false));

    // Line-local requests outside the line are refused rather than clamped.
    assert_eq!(
        image.reposition_iter(line_one, TextIterPositionRequest::LineOffset(4)),
        Err(TextBufferError::InvalidLineOffset)
    );
    assert_eq!(
        image.reposition_iter(line_one, TextIterPositionRequest::LineOffset(-1)),
        Err(TextBufferError::InvalidLineOffset)
    );
    assert_eq!(
        image.reposition_iter(origin, TextIterPositionRequest::LineIndex(2)),
        Err(TextBufferError::InvalidByteIndex),
        "byte 2 is inside the two-byte e-acute"
    );
}

#[test]
fn character_search_validates_source_and_limit_before_calling_the_predicate() {
    let image = probe_image();
    let other = TextBuffer::from_text("other").unwrap();
    let calls = Cell::new(0);
    let counting = |_: char| {
        calls.set(calls.get() + 1);
        false
    };
    let mut cursor = image.iter_at_offset(0).unwrap();
    let foreign = other.iter_at_offset(1).unwrap();
    assert_eq!(
        cursor.forward_find_char(&image, counting, Some(foreign)),
        Err(TextBufferError::ForeignHandle)
    );
    let mut stranger = other.iter_at_offset(0).unwrap();
    assert_eq!(
        stranger.backward_find_char(&image, counting, None),
        Err(TextBufferError::ForeignHandle)
    );
    assert_eq!(calls.get(), 0, "no predicate call before admission");
    assert_eq!(cursor.offset(), 0, "a refused search leaves the iterator");

    let behind = image.iter_at_offset(0).unwrap();
    let mut late = image.iter_at_offset(4).unwrap();
    assert!(
        !late
            .forward_find_char(&image, counting, Some(behind))
            .unwrap()
    );
    assert_eq!(
        (late.offset(), calls.get()),
        (4, 0),
        "a limit behind the origin never moves"
    );
    let mut back = image.iter_at_offset(-1).unwrap();
    assert!(
        back.backward_find_char(&image, |character| character == 'a', None)
            .unwrap()
    );
    assert_eq!(back.offset(), 0);
}

#[test]
fn reentrant_table_callbacks_nest_and_the_buffer_purges_the_retired_tag() {
    let table = TextTagTable::new();
    let buffer = TextBuffer::with_tag_table(table.clone());
    buffer.set_text("tagged").unwrap();
    let log = Log::default();
    let sink = log.clone();
    let remover = table.clone();
    table.connect_changed(move |change| match change.kind {
        TextTagTableChangeKind::Added(handle) => {
            sink.push("added");
            if change
                .after
                .entry(handle)
                .is_ok_and(|entry| entry.tag.name.as_deref() == Some("short"))
            {
                remover.remove(handle).unwrap();
            }
        }
        TextTagTableChangeKind::Removed(_) => sink.push("removed"),
        _ => sink.push("other"),
    });
    let keep = buffer
        .create_tag(Some("keep"), TextTagProperties::default())
        .unwrap();
    buffer
        .apply_tag(
            keep.admission().unwrap(),
            buffer.start_iter(),
            buffer.end_iter(),
        )
        .unwrap();
    assert_eq!(log.take(), ["added"]);
    let short = buffer.create_tag(Some("short"), TextTagProperties::default());
    let names = log.take();
    assert_eq!(
        names,
        ["added", "removed"],
        "the nested removal is delivered inside the addition"
    );
    assert!(short.is_err() || short.as_ref().is_ok_and(|tag| tag.admission().is_none()));
    assert_eq!(table.lookup("short"), None);
    assert_eq!(table.len(), 1);
    assert_eq!(
        buffer.snapshot().tag_intervals().len(),
        1,
        "the kept range is untouched"
    );
}
