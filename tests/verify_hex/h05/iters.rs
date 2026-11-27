//! Module: hex_toolkit.tests.verify_hex.h05.iters
//! Purpose: Prove iterator motion, comparison and range membership, absolute and line-local
//! repositioning, visible positioning and visible-line motion, and character search.
//! Created: 2026-11-18
//! Architecture: Every scenario validates iterators against one immutable snapshot; edits
//! between capture and use must refuse with StaleIter. Returned booleans follow gtktextiter.c
//! (a move that lands on the end iterator reports false).

use hex_toolkit::text_buffer::{
    TextBufferSnapshot, TextIterMoveKind, TextIterPositionRequest, TextIterRange,
};
use hex_toolkit::text_tag::TextTagProperties;
use hex_toolkit::{TextBuffer, TextBufferError, TextIter};
use std::cell::Cell;
use std::cmp::Ordering;

fn iter(image: &TextBufferSnapshot, offset: i64) -> TextIter {
    image.iter_at_offset(offset).unwrap()
}

fn moved(
    image: &TextBufferSnapshot,
    from: i64,
    kind: TextIterMoveKind,
    count: i32,
) -> (usize, bool) {
    let (position, returned) = image.move_iter(iter(image, from), kind, count).unwrap();
    (position.offset(), returned)
}

fn reposition(
    image: &TextBufferSnapshot,
    from: i64,
    request: TextIterPositionRequest,
) -> Result<usize, TextBufferError> {
    image
        .reposition_iter(iter(image, from), request)
        .map(TextIter::offset)
}

/// "ab#cd" with '#'..'c' hidden on the first line, plus two more lines.
fn hidden_buffer() -> TextBuffer {
    let buffer = TextBuffer::from_text("ab#cd\nhid\nlast").unwrap();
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
    let start = buffer.iter_at_offset(2).unwrap();
    let end = buffer.iter_at_offset(4).unwrap();
    buffer.apply_tag(hidden, start, end).unwrap();
    let start = buffer.iter_at_offset(6).unwrap();
    let end = buffer.iter_at_offset(10).unwrap();
    buffer.apply_tag(hidden, start, end).unwrap();
    buffer
}

#[test]
fn signed_character_and_line_motion_reverses_negative_counts_and_clips() {
    let buffer = TextBuffer::from_text("one\ntwo\nthree").unwrap();
    let image = buffer.snapshot();
    use TextIterMoveKind::{BackwardChars, BackwardLines, ForwardChars, ForwardLines};
    assert_eq!(moved(&image, 0, ForwardChars, 2), (2, true));
    assert_eq!(
        moved(&image, 2, ForwardChars, -2),
        (0, true),
        "negative reverses"
    );
    assert_eq!(
        moved(&image, 10, ForwardChars, 99),
        (13, false),
        "landing on the end is false"
    );
    assert_eq!(
        moved(&image, 3, ForwardChars, 0),
        (3, false),
        "zero never moves"
    );
    assert_eq!(moved(&image, 0, BackwardChars, 1), (0, false));
    assert_eq!(
        moved(&image, 5, BackwardChars, i32::MIN),
        (13, false),
        "the minimum count normalizes before reversal"
    );
    assert_eq!(moved(&image, 1, ForwardLines, 1), (4, true));
    assert_eq!(moved(&image, 9, ForwardLines, -1), (4, true));
    assert_eq!(moved(&image, 6, BackwardLines, 1), (0, true));
    assert_eq!(
        moved(&image, 2, BackwardLines, 1),
        (0, true),
        "line zero snaps to its start"
    );
    assert_eq!(moved(&image, 0, BackwardLines, 1), (0, false));
    assert_eq!(moved(&image, 4, ForwardLines, 9), (13, false));

    // The snapshot answers after the buffer moves on; the live buffer refuses old iterators.
    let old = iter(&image, 3);
    buffer.insert(buffer.end_iter(), "!").unwrap();
    assert_eq!(image.move_iter(old, ForwardChars, 1).unwrap().0.offset(), 4);
    assert_eq!(
        buffer.snapshot().move_iter(old, ForwardChars, 1).err(),
        Some(TextBufferError::StaleIter)
    );
    let foreign = TextBuffer::from_text("x").unwrap().snapshot();
    assert_eq!(
        image.move_iter(iter(&foreign, 0), ForwardChars, 1).err(),
        Some(TextBufferError::ForeignHandle)
    );
}

#[test]
fn comparison_ordering_and_half_open_membership_validate_every_iterator() {
    let buffer = TextBuffer::from_text("abcdef").unwrap();
    let image = buffer.snapshot();
    let (two, four) = (iter(&image, 2), iter(&image, 4));
    assert_eq!(image.compare_iters(two, four).unwrap(), Ordering::Less);
    assert_eq!(image.compare_iters(four, two).unwrap(), Ordering::Greater);
    assert!(image.equal_iters(two, iter(&image, 2)).unwrap());
    let ordered = image.order_iters(four, two).unwrap();
    assert_eq!((ordered.start.offset(), ordered.end.offset()), (2, 4));
    assert_eq!(four.offset(), 4, "callers' iterators are never mutated");
    let range = TextIterRange {
        start: two,
        end: four,
    };
    assert!(image.iter_in_range(two, range).unwrap());
    assert!(image.iter_in_range(iter(&image, 3), range).unwrap());
    assert!(
        !image.iter_in_range(four, range).unwrap(),
        "the end is excluded"
    );
    let empty = TextIterRange {
        start: two,
        end: two,
    };
    assert!(!image.iter_in_range(two, empty).unwrap());
    let reversed = TextIterRange {
        start: four,
        end: two,
    };
    assert_eq!(
        image.iter_in_range(iter(&image, 3), reversed).err(),
        Some(TextBufferError::ReversedIterRange)
    );
    buffer.insert(buffer.end_iter(), "g").unwrap();
    let current = buffer.snapshot();
    assert_eq!(
        current.compare_iters(two, iter(&current, 1)).err(),
        Some(TextBufferError::StaleIter)
    );
    assert_eq!(
        current.iter_in_range(iter(&current, 1), range).err(),
        Some(TextBufferError::StaleIter)
    );
}

#[test]
fn absolute_and_line_local_positioning_follow_gtk_signed_rules() {
    let buffer = TextBuffer::from_text("aé\r\nxyz\nend").unwrap();
    let image = buffer.snapshot();
    use TextIterPositionRequest::{End, Line, LineIndex, LineOffset, Offset};
    assert_eq!(
        reposition(&image, 0, Offset(-5)),
        Ok(11),
        "negative offsets select the end"
    );
    assert_eq!(reposition(&image, 0, Offset(500)), Ok(11));
    assert_eq!(reposition(&image, 0, Line(1)), Ok(4));
    assert_eq!(
        reposition(&image, 0, Line(9)),
        Ok(8),
        "invalid lines select the last start"
    );
    assert_eq!(reposition(&image, 0, Line(-1)), Ok(8));
    assert_eq!(reposition(&image, 0, End), Ok(11));
    // Line-local offsets include stored delimiters; the full length reaches the next start.
    assert_eq!(reposition(&image, 1, LineOffset(4)), Ok(4));
    assert_eq!(
        reposition(&image, 1, LineOffset(5)),
        Err(TextBufferError::InvalidLineOffset)
    );
    assert_eq!(
        reposition(&image, 1, LineOffset(-1)),
        Err(TextBufferError::InvalidLineOffset)
    );
    assert_eq!(
        reposition(&image, 0, LineIndex(3)),
        Ok(2),
        "byte 3 follows é"
    );
    assert_eq!(
        reposition(&image, 0, LineIndex(2)),
        Err(TextBufferError::InvalidByteIndex),
        "byte 2 is inside é"
    );
    assert_eq!(
        reposition(&image, 0, LineIndex(6)),
        Err(TextBufferError::InvalidByteIndex)
    );
    assert_eq!(buffer.text(), "aé\r\nxyz\nend", "positioning never edits");
}

#[test]
fn visible_positioning_and_visible_line_motion_skip_hidden_scalars() {
    let buffer = hidden_buffer();
    let image = buffer.snapshot();
    use TextIterPositionRequest::{VisibleLineIndex, VisibleLineOffset};
    // Visible "ab", hidden "#c", visible "d": a quota of two stops before the hidden span
    // (gtk_text_iter_set_visible_line_offset), three passes it to just after 'd'.
    assert_eq!(reposition(&image, 5, VisibleLineOffset(2)), Ok(2));
    assert_eq!(reposition(&image, 5, VisibleLineOffset(3)), Ok(5));
    assert_eq!(
        reposition(&image, 5, VisibleLineOffset(0)),
        Ok(0),
        "reset to the line start"
    );
    assert_eq!(
        reposition(&image, 5, VisibleLineOffset(99)),
        Ok(6),
        "clip to the line end"
    );
    assert_eq!(reposition(&image, 0, VisibleLineIndex(3)), Ok(5));
    assert_eq!(
        reposition(&image, 0, VisibleLineIndex(-1)),
        Ok(6),
        "negative bytes: line end"
    );
    let visible = image.visible_coordinates(iter(&image, 5)).unwrap();
    assert_eq!((visible.line_offset, visible.line_index), (3, 3));

    // Line 1 ("hid\n") is entirely hidden: visible line motion passes over it.
    use TextIterMoveKind::{BackwardVisibleLines, ForwardLines, ForwardVisibleLines};
    assert_eq!(moved(&image, 0, ForwardLines, 1), (6, true));
    assert_eq!(moved(&image, 0, ForwardVisibleLines, 1), (10, true));
    // Backward: the hidden start of line 1 steps back to line 0's visible delimiter, as
    // gtk_text_iter_backward_visible_line does.
    assert_eq!(moved(&image, 12, BackwardVisibleLines, 1), (5, true));
    assert_eq!(moved(&image, 12, ForwardVisibleLines, -1), (5, true));
    assert_eq!(moved(&image, 5, BackwardVisibleLines, 1), (0, true));
    assert_eq!(moved(&image, 10, ForwardVisibleLines, 1), (14, false));
}

#[test]
fn character_search_excludes_the_origin_honours_limits_and_validates_first() {
    let buffer = TextBuffer::from_text("a1b2c3").unwrap();
    let image = buffer.snapshot();
    let calls = Cell::new(0);
    let mut position = iter(&image, 1);
    let found = position
        .forward_find_char(
            &image,
            |character| {
                calls.set(calls.get() + 1);
                character.is_ascii_digit()
            },
            None,
        )
        .unwrap();
    assert!(found);
    assert_eq!(position.offset(), 3, "the origin digit is excluded");
    assert_eq!(calls.get(), 2);
    let mut limited = iter(&image, 0);
    let limit = iter(&image, 3);
    assert!(
        !limited
            .forward_find_char(&image, |c| c == 'c', Some(limit))
            .unwrap()
    );
    assert_eq!(
        limited.offset(),
        3,
        "an unmatched search stops at the limit"
    );
    let mut back = iter(&image, -1);
    assert!(
        back.backward_find_char(&image, |c| c.is_alphabetic(), None)
            .unwrap()
    );
    assert_eq!(back.offset(), 4);
    let mut none = iter(&image, -1);
    assert!(!none.backward_find_char(&image, |c| c == 'z', None).unwrap());
    assert_eq!(none.offset(), 0);

    // A stale iterator is refused before the predicate runs.
    buffer.insert(buffer.end_iter(), "!").unwrap();
    let current = buffer.snapshot();
    calls.set(0);
    let mut stale = iter(&image, 0);
    let refused = stale.forward_find_char(
        &current,
        |_| {
            calls.set(calls.get() + 1);
            true
        },
        None,
    );
    assert_eq!(refused, Err(TextBufferError::StaleIter));
    assert_eq!(calls.get(), 0);
    assert_eq!(stale.offset(), 0);
}
