//! Module: hex_toolkit.tests.verify_deep.d04.iter
//! Purpose: Verify GTK 3.24 TextIter motion at boundaries, Unicode paragraphs and clusters,
//! search flags, tag toggles, embedded objects and stale iterators.
//! Created: 2026-11-17
//! Architecture: Each scenario builds a buffer, takes one snapshot and moves iterators through
//! it; return values follow gtktextiter.c (a move that lands on the end iterator reports FALSE).

use crate::deep_d04_harness::{at, record_buffer, take};
use crate::fixture::NameLog;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::image::ImagePixels;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::text_buffer::{TextBufferSnapshot, TextSearchFlags};
use hex_toolkit::{TextBuffer, TextBufferError, TextIter, TextTagProperties};
use std::sync::Arc;

const PIXBUF_SIDE: u32 = 2;
/// U+FFFC OBJECT REPLACEMENT CHARACTER: what an iterator reads at a pixbuf or child anchor.
const OBJECT_REPLACEMENT: char = '\u{fffc}';

fn image_of(buffer: &TextBuffer) -> std::rc::Rc<TextBufferSnapshot> {
    buffer.snapshot()
}

fn iter(image: &TextBufferSnapshot, offset: i64) -> TextIter {
    image.iter_at_offset(offset).unwrap()
}

fn pixels() -> Arc<ImagePixels> {
    let dimensions = PixelDimensions::new(PIXBUF_SIDE, PIXBUF_SIDE).unwrap();
    let opaque = RgbaPixel {
        red: u8::MAX,
        green: 0,
        blue: 0,
        alpha: u8::MAX,
    };
    let surface = CpuSurface::new(dimensions, opaque).unwrap();
    Arc::new(ImagePixels::new(surface, RgbProfile::Srgb))
}

/// Applies one motion repeatedly and returns each (offset, returned) pair until it reports
/// FALSE; the final pair is the FALSE one.
fn walk(
    image: &TextBufferSnapshot,
    start: i64,
    mut step: impl FnMut(&mut TextIter, &TextBufferSnapshot) -> bool,
) -> Vec<(usize, bool)> {
    let mut position = iter(image, start);
    let mut seen = Vec::new();
    for _ in 0..32 {
        let moved = step(&mut position, image);
        seen.push((position.offset(), moved));
        if !moved {
            break;
        }
    }
    seen
}

#[test]
fn forward_to_line_end_skips_to_the_next_line_and_reports_false_at_the_end() {
    let buffer = TextBuffer::from_text("ab\n\ncd").unwrap();
    let image = image_of(&buffer);
    let walked = walk(&image, 0, |position, image| {
        position.forward_to_line_end(image).unwrap()
    });
    // 0 -> end of "ab"; at a delimiter it moves to the next line's end (the empty line's
    // end is its own start); the last line has no delimiter, so it lands on the end: FALSE.
    assert_eq!(walked, [(2, true), (3, true), (6, false)]);
    let mut end = iter(&image, -1);
    assert!(!end.forward_to_line_end(&image).unwrap());
    assert_eq!(end.offset(), 6);
}

#[test]
fn line_moves_snap_to_line_starts_and_clamp_counts() {
    let buffer = TextBuffer::from_text("one\ntwo\nthree").unwrap();
    let image = image_of(&buffer);
    let mut position = iter(&image, 2);
    assert!(
        position.backward_line(&image).unwrap(),
        "line 0 snaps to its start"
    );
    assert_eq!(position.offset(), 0);
    assert!(
        !position.backward_line(&image).unwrap(),
        "already at the start"
    );

    let mut position = iter(&image, 9);
    assert!(position.backward_line(&image).unwrap());
    assert_eq!(position.offset(), 4, "the start of the previous line");
    assert!(
        !position.forward_lines(&image, 0).unwrap(),
        "zero count does not move"
    );
    assert_eq!(position.offset(), 4);
    assert!(
        !position.forward_lines(&image, 99).unwrap(),
        "past the last line: end"
    );
    assert!(position.is_end(&image).unwrap());
    // The end sits on line 2; two lines back is the start of line 0.
    assert!(
        position.forward_lines(&image, -2).unwrap(),
        "negative counts go backward"
    );
    assert_eq!(position.offset(), 0);
    assert!(
        position.backward_lines(&image, -1).unwrap(),
        "and forward again"
    );
    assert_eq!(position.offset(), 4);
    assert!(position.backward_lines(&image, 99).unwrap());
    assert_eq!(position.offset(), 0);
}

#[test]
fn word_motion_stops_at_pango_word_boundaries_and_reports_the_end() {
    let buffer = TextBuffer::from_text("Hello, world! foo").unwrap();
    let image = image_of(&buffer);
    let forward = walk(&image, 0, |position, image| {
        position.forward_word_end(image).unwrap()
    });
    assert_eq!(forward, [(5, true), (12, true), (17, false)]);
    let backward = walk(&image, 17, |position, image| {
        position.backward_word_start(image).unwrap()
    });
    assert_eq!(backward, [(14, true), (7, true), (0, true), (0, false)]);

    let probe = iter(&image, 7);
    assert!(probe.starts_word(&image).unwrap());
    assert!(iter(&image, 12).ends_word(&image).unwrap());
    assert!(iter(&image, 9).inside_word(&image).unwrap());
    assert!(!iter(&image, 6).inside_word(&image).unwrap());
    let mut counted = iter(&image, 0);
    assert!(counted.forward_word_ends(&image, 2).unwrap());
    assert_eq!(counted.offset(), 12);
    assert!(
        counted.forward_word_ends(&image, -1).unwrap(),
        "negative count reverses"
    );
    assert_eq!(counted.offset(), 7);
}

#[test]
fn sentence_motion_follows_terminators() {
    let buffer = TextBuffer::from_text("One. Two? Three").unwrap();
    let image = image_of(&buffer);
    let forward = walk(&image, 0, |position, image| {
        position.forward_sentence_end(image).unwrap()
    });
    assert_eq!(forward, [(4, true), (9, true), (15, false)]);
    let backward = walk(&image, 15, |position, image| {
        position.backward_sentence_start(image).unwrap()
    });
    assert_eq!(backward, [(10, true), (5, true), (0, true), (0, false)]);
    assert!(iter(&image, 5).starts_sentence(&image).unwrap());
    assert!(iter(&image, 9).ends_sentence(&image).unwrap());
    assert!(iter(&image, 6).inside_sentence(&image).unwrap());
}

#[test]
fn cursor_positions_skip_combining_marks_and_the_inside_of_crlf() {
    // e + COMBINING ACUTE, a, CR LF, b
    let buffer = TextBuffer::from_text("e\u{301}a\r\nb").unwrap();
    let image = image_of(&buffer);
    let forward = walk(&image, 0, |position, image| {
        position.forward_cursor_position(image).unwrap()
    });
    assert_eq!(forward, [(2, true), (3, true), (5, true), (6, false)]);
    let backward = walk(&image, 6, |position, image| {
        position.backward_cursor_position(image).unwrap()
    });
    assert_eq!(
        backward,
        [(5, true), (3, true), (2, true), (0, true), (0, false)]
    );
    assert!(!iter(&image, 1).is_cursor_position(&image).unwrap());
    assert!(!iter(&image, 4).is_cursor_position(&image).unwrap());
    // Character motion still enters the cluster.
    let mut character = iter(&image, 0);
    assert!(character.forward_char(&image).unwrap());
    assert_eq!(character.offset(), 1);
    assert_eq!(character.get_char(&image).unwrap(), '\u{301}');
}

#[test]
fn paragraph_delimiters_are_cr_lf_crlf_and_u2029_but_not_u2028() {
    let buffer = TextBuffer::from_text("a\rb\r\nc\u{2029}d\u{2028}e").unwrap();
    let image = image_of(&buffer);
    assert_eq!(buffer.line_count(), 4);
    let starts: Vec<usize> = (0..4)
        .map(|line| image.iter_at_line(line).offset())
        .collect();
    assert_eq!(starts, [0, 2, 5, 7]);
    // The CR of CRLF ends the line; the LF in its middle does not.
    assert!(iter(&image, 3).ends_line(&image).unwrap());
    assert!(!iter(&image, 4).ends_line(&image).unwrap());
    assert_eq!(iter(&image, 2).get_chars_in_line(&image).unwrap(), 3);
    assert!(
        iter(&image, 6).ends_line(&image).unwrap(),
        "U+2029 is a delimiter"
    );
    assert!(!iter(&image, 8).ends_line(&image).unwrap(), "U+2028 is not");
    assert_eq!(iter(&image, 9).get_line(&image).unwrap(), 3);
    let mut end_of_crlf_line = iter(&image, 2);
    assert!(end_of_crlf_line.forward_to_line_end(&image).unwrap());
    assert_eq!(
        end_of_crlf_line.offset(),
        3,
        "line end is before the whole delimiter"
    );
}

#[test]
fn search_honours_case_limits_line_spans_and_direction() {
    let buffer = TextBuffer::from_text("Hello hello HELLO\nlo\nwo").unwrap();
    let image = image_of(&buffer);
    let start = iter(&image, 0);
    let exact = start
        .forward_search(&image, "hello", TextSearchFlags::ALL, None)
        .unwrap()
        .unwrap();
    assert_eq!((exact.start.offset(), exact.end.offset()), (6, 11));
    let folded = start
        .forward_search(&image, "hello", TextSearchFlags::CASE_INSENSITIVE, None)
        .unwrap()
        .unwrap();
    assert_eq!((folded.start.offset(), folded.end.offset()), (0, 5));
    let last = iter(&image, -1)
        .backward_search(&image, "HeLLo", TextSearchFlags::CASE_INSENSITIVE, None)
        .unwrap()
        .unwrap();
    assert_eq!((last.start.offset(), last.end.offset()), (12, 17));
    // The whole match must end before a forward limit.
    let limited = start
        .forward_search(
            &image,
            "hello",
            TextSearchFlags::ALL,
            Some(iter(&image, 10)),
        )
        .unwrap();
    assert_eq!(limited, None);
    // A needle with a newline matches across lines.
    let spanning = start
        .forward_search(&image, "lo\nwo", TextSearchFlags::ALL, None)
        .unwrap()
        .unwrap();
    assert_eq!((spanning.start.offset(), spanning.end.offset()), (18, 23));
    // A match starting exactly at the iterator is found forward but not backward.
    let at_match = iter(&image, 6);
    let found = at_match
        .forward_search(&image, "hello", TextSearchFlags::ALL, None)
        .unwrap()
        .unwrap();
    assert_eq!(found.start.offset(), 6);
    assert_eq!(
        at_match
            .backward_search(&image, "hello", TextSearchFlags::ALL, None)
            .unwrap(),
        None
    );
}

#[test]
fn visible_only_and_text_only_searches_skip_hidden_text_and_objects() {
    let buffer = TextBuffer::from_text("abXXcd").unwrap();
    let hidden = buffer
        .create_tag(
            Some("hidden"),
            TextTagProperties {
                invisible: Some(true),
                ..TextTagProperties::default()
            },
        )
        .unwrap()
        .admission()
        .unwrap();
    buffer
        .apply_tag(hidden, at(&buffer, 2), at(&buffer, 4))
        .unwrap();
    buffer.insert_pixbuf(buffer.end_iter(), pixels()).unwrap();
    buffer.insert(buffer.end_iter(), "ef").unwrap();
    let image = image_of(&buffer);
    let start = iter(&image, 0);
    assert_eq!(
        start
            .forward_search(&image, "abcd", TextSearchFlags::ALL, None)
            .unwrap(),
        None
    );
    let visible = start
        .forward_search(&image, "abcd", TextSearchFlags::VISIBLE_ONLY, None)
        .unwrap()
        .unwrap();
    assert_eq!((visible.start.offset(), visible.end.offset()), (0, 6));
    assert_eq!(
        start
            .forward_search(&image, "cdef", TextSearchFlags::ALL, None)
            .unwrap(),
        None,
        "the pixbuf is U+FFFC in the searched slice"
    );
    let text_only = start
        .forward_search(&image, "cdef", TextSearchFlags::TEXT_ONLY, None)
        .unwrap()
        .unwrap();
    assert_eq!((text_only.start.offset(), text_only.end.offset()), (4, 9));
    let with_object = format!("cd{OBJECT_REPLACEMENT}e");
    let slice = start
        .forward_search(&image, &with_object, TextSearchFlags::ALL, None)
        .unwrap()
        .unwrap();
    assert_eq!((slice.start.offset(), slice.end.offset()), (4, 8));
}

#[test]
fn tag_toggle_motion_visits_every_boundary_in_order() {
    let buffer = TextBuffer::from_text("0123456789").unwrap();
    let props = TextTagProperties::default();
    let first = buffer
        .create_tag(Some("a"), props)
        .unwrap()
        .admission()
        .unwrap();
    let second = buffer
        .create_tag(Some("b"), props)
        .unwrap()
        .admission()
        .unwrap();
    buffer
        .apply_tag(first, at(&buffer, 2), at(&buffer, 5))
        .unwrap();
    buffer
        .apply_tag(second, at(&buffer, 4), at(&buffer, 8))
        .unwrap();
    let image = image_of(&buffer);
    let any = walk(&image, 0, |position, image| {
        position.forward_to_tag_toggle(image, None).unwrap()
    });
    assert_eq!(
        any,
        [(2, true), (4, true), (5, true), (8, true), (10, false)]
    );
    let only_b = walk(&image, 0, |position, image| {
        position.forward_to_tag_toggle(image, Some(second)).unwrap()
    });
    assert_eq!(only_b, [(4, true), (8, true), (10, false)]);
    let back = walk(&image, 10, |position, image| {
        position.backward_to_tag_toggle(image, None).unwrap()
    });
    assert_eq!(
        back,
        [(8, true), (5, true), (4, true), (2, true), (0, false)]
    );

    let five = iter(&image, 5);
    assert!(five.ends_tag(Some(first), &image).unwrap());
    assert!(!five.starts_tag(Some(first), &image).unwrap());
    assert!(five.toggles_tag(None, &image).unwrap());
    assert!(
        !five.has_tag(first, &image).unwrap(),
        "the end is outside the range"
    );
    let four = iter(&image, 4);
    let on: Vec<_> = four.get_toggled_tags(&image, true).unwrap();
    assert_eq!(
        on.iter().map(|entry| entry.handle).collect::<Vec<_>>(),
        [second]
    );
    // get_tags lists ascending priority.
    let tags: Vec<_> = four.get_tags(&image).unwrap();
    assert_eq!(
        tags.iter().map(|entry| entry.handle).collect::<Vec<_>>(),
        [first, second]
    );
}

#[test]
fn child_anchors_and_pixbufs_read_as_u_fffc_and_leave_get_text() {
    let buffer = TextBuffer::from_text("abcd").unwrap();
    let log = NameLog::default();
    record_buffer(&buffer, &log);
    let anchor = buffer.create_child_anchor(at(&buffer, 2)).unwrap();
    let names = take(&log);
    assert_eq!(
        names.first().map(String::as_str),
        Some("insert-child-anchor@2")
    );
    assert_eq!(
        names.last().map(String::as_str),
        Some("insert-child-anchor@3+after")
    );
    assert!(
        names.contains(&"changed".to_owned()),
        "an anchor is a text change"
    );
    buffer.insert_pixbuf(at(&buffer, 0), pixels()).unwrap();
    let image = image_of(&buffer);
    assert_eq!(buffer.character_count(), 6);
    assert_eq!(
        iter(&image, 0).get_char(&image).unwrap(),
        OBJECT_REPLACEMENT
    );
    assert!(iter(&image, 0).get_pixbuf(&image).unwrap().is_some());
    assert_eq!(
        iter(&image, 3).get_char(&image).unwrap(),
        OBJECT_REPLACEMENT
    );
    let found = iter(&image, 3).get_child_anchor(&image).unwrap().unwrap();
    assert_eq!(found.id(), anchor.id());
    let (start, end) = (iter(&image, 0), iter(&image, -1));
    assert_eq!(start.get_text(end, &image).unwrap(), "abcd");
    assert_eq!(
        start.get_slice(end, &image).unwrap(),
        format!("{OBJECT_REPLACEMENT}ab{OBJECT_REPLACEMENT}cd")
    );
    assert!(!anchor.get_deleted());
    buffer.delete(at(&buffer, 2), at(&buffer, 4)).unwrap();
    assert!(
        anchor.get_deleted(),
        "deleting the range deletes the anchor"
    );
    let (start, end) = buffer.bounds();
    assert_eq!(
        buffer.get_slice(start, end, true).unwrap(),
        format!("{OBJECT_REPLACEMENT}acd")
    );
    assert_eq!(
        buffer.insert_child_anchor(buffer.start_iter(), &anchor),
        Err(TextBufferError::AnchorAlreadyUsed)
    );
}

#[test]
fn iterators_survive_tag_and_mark_changes_but_not_text_edits() {
    let buffer = TextBuffer::from_text("stable text").unwrap();
    let kept = at(&buffer, 3);
    let tag = buffer
        .create_tag(None, TextTagProperties::default())
        .unwrap()
        .admission()
        .unwrap();
    buffer
        .apply_tag(tag, at(&buffer, 0), at(&buffer, 6))
        .unwrap();
    buffer
        .create_mark(None, at(&buffer, 1), hex_toolkit::TextMarkGravity::Left)
        .unwrap();
    buffer.select_range(at(&buffer, 1), at(&buffer, 2)).unwrap();
    let image = image_of(&buffer);
    assert_eq!(
        kept.get_char(&image).unwrap(),
        'b',
        "tags and marks keep iterators valid"
    );
    assert!(kept.has_tag(tag, &image).unwrap());

    buffer.insert(at(&buffer, 0), ">").unwrap();
    let image = image_of(&buffer);
    let mut stale = kept;
    assert_eq!(stale.get_char(&image), Err(TextBufferError::StaleIter));
    assert_eq!(stale.forward_char(&image), Err(TextBufferError::StaleIter));
    assert_eq!(
        stale.offset(),
        3,
        "a refused motion leaves the iterator unchanged"
    );
    assert_eq!(
        buffer.delete(stale, buffer.end_iter()),
        Err(TextBufferError::StaleIter)
    );
    let other = TextBuffer::from_text("stable text").unwrap();
    assert_eq!(
        buffer.insert(other.start_iter(), "x"),
        Err(TextBufferError::ForeignHandle)
    );
    assert_eq!(buffer.text(), ">stable text");
}

#[test]
fn visible_cursor_and_line_motion_skip_invisible_text() {
    let buffer = TextBuffer::from_text("ab\nHIDDEN\ncd").unwrap();
    let hidden = buffer
        .create_tag(
            None,
            TextTagProperties {
                invisible: Some(true),
                ..TextTagProperties::default()
            },
        )
        .unwrap()
        .admission()
        .unwrap();
    buffer
        .apply_tag(hidden, at(&buffer, 1), at(&buffer, 10))
        .unwrap();
    let image = image_of(&buffer);
    let mut cursor = iter(&image, 0);
    assert!(cursor.forward_visible_cursor_position(&image).unwrap());
    assert_eq!(cursor.offset(), 10, "the hidden run is one step");
    let (start, end) = (iter(&image, 0), iter(&image, -1));
    assert_eq!(start.get_visible_text(end, &image).unwrap(), "acd");
    assert_eq!(start.get_text(end, &image).unwrap(), "ab\nHIDDEN\ncd");
    let mut back = iter(&image, -1);
    assert!(back.backward_visible_cursor_position(&image).unwrap());
    assert_eq!(back.offset(), 11);
    assert!(back.backward_visible_cursor_position(&image).unwrap());
    assert_eq!(back.offset(), 10);
    assert!(back.backward_visible_cursor_position(&image).unwrap());
    assert_eq!(back.offset(), 0);
}
