//! Module: hex_toolkit.tests.verify_hex.h05.tags
//! Purpose: Prove tag properties and admission, priority overlay, interval mutation and
//! insertion inheritance, historical images, table callbacks, the tag factory, boundary and
//! toggle queries, visibility projection, visible search and range copies.
//! Created: 2026-11-18
//! Architecture: Each scenario builds a buffer with explicit tags and inspects immutable
//! snapshots; offsets are scalar positions. Inheritance follows GTK's toggle segments: text
//! inserted inside a range is tagged, text at its start or end is not.

use crate::hex_h05_support::Log;
use hex_toolkit::color::{ProfiledColor, RgbProfile};
use hex_toolkit::editable::TextSelection;
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::text_attributes::TextTagValue;
use hex_toolkit::text_buffer::{TextSearchFlags, TextTagBoundary};
use hex_toolkit::text_tag::{
    MAX_TEXT_TAG_FONT_SIZE, TextTagError, TextTagProperties, TextTagPropertyAssignment,
    TextTagTable, TextTagTableChangeKind,
};
use hex_toolkit::{TextBuffer, TextBufferError, TextIter};

fn at(buffer: &TextBuffer, offset: i64) -> TextIter {
    buffer.iter_at_offset(offset).expect("offset inside buffer")
}

fn color(pixel: RgbaPixel) -> ProfiledColor {
    ProfiledColor::from_pixel(pixel, RgbProfile::Srgb)
}

fn spans(ranges: &[TextSelection]) -> Vec<(usize, usize)> {
    ranges
        .iter()
        .map(|range| (range.start, range.end))
        .collect()
}

fn hidden() -> TextTagProperties {
    TextTagProperties {
        invisible: Some(true),
        ..TextTagProperties::default()
    }
}

#[test]
fn tag_properties_validate_and_priority_overlays_only_set_values() {
    let buffer = TextBuffer::from_text("overlap").unwrap();
    for invalid in [
        TextTagProperties {
            font_size_points: Some(0.0),
            ..TextTagProperties::default()
        },
        TextTagProperties {
            font_size_points: Some(MAX_TEXT_TAG_FONT_SIZE * 2.0),
            ..TextTagProperties::default()
        },
        TextTagProperties {
            font_weight: Some(1001),
            ..TextTagProperties::default()
        },
    ] {
        assert_eq!(
            buffer.create_tag(None, invalid).err(),
            Some(TextTagError::InvalidProperty)
        );
    }
    assert!(
        buffer.tag_table().is_empty(),
        "refused tags are never admitted"
    );
    let low = buffer
        .create_tag(
            Some("low"),
            TextTagProperties {
                foreground: Some(color(RgbaPixel::new(255, 0, 0, 255))),
                font_weight: Some(700),
                ..TextTagProperties::default()
            },
        )
        .unwrap();
    let high = buffer
        .create_tag(
            Some("high"),
            TextTagProperties {
                foreground: Some(color(RgbaPixel::new(0, 0, 255, 255))),
                underline: Some(true),
                ..TextTagProperties::default()
            },
        )
        .unwrap();
    assert_eq!(
        (low.get_priority(), high.get_priority()),
        (0, 1),
        "newest is highest"
    );
    assert_eq!(
        buffer
            .create_tag(Some("low"), TextTagProperties::default())
            .err(),
        Some(TextTagError::DuplicateName)
    );
    buffer
        .apply_tag(low.admission().unwrap(), at(&buffer, 0), at(&buffer, 4))
        .unwrap();
    buffer
        .apply_tag(high.admission().unwrap(), at(&buffer, 2), at(&buffer, 7))
        .unwrap();
    let image = buffer.snapshot();
    let mixed = image
        .effective_properties(image.iter_at_offset(3).unwrap())
        .unwrap();
    assert_eq!(
        mixed.foreground,
        Some(color(RgbaPixel::new(0, 0, 255, 255)))
    );
    assert_eq!(
        mixed.font_weight,
        Some(700),
        "unset high properties keep the low value"
    );
    assert_eq!(mixed.underline, Some(true));

    // Raising the low tag reverses the winner without touching ranges.
    let table = buffer.tag_table();
    table.set_priority(low.admission().unwrap(), 1).unwrap();
    assert_eq!(
        table.set_priority(low.admission().unwrap(), 2),
        Err(TextTagError::InvalidPriority)
    );
    let image = buffer.snapshot();
    let mixed = image
        .effective_properties(image.iter_at_offset(3).unwrap())
        .unwrap();
    assert_eq!(
        mixed.foreground,
        Some(color(RgbaPixel::new(255, 0, 0, 255)))
    );
    let entries: Vec<usize> = image
        .tag_table()
        .entries()
        .iter()
        .map(|entry| entry.priority)
        .collect();
    assert_eq!(entries, [0, 1], "priorities stay compact");
}

#[test]
fn table_admission_is_single_owner_and_handles_are_never_reused() {
    let table = TextTagTable::new();
    let log = Log::default();
    let sink = log.clone();
    table.connect_changed(move |change| {
        sink.push(match change.kind {
            TextTagTableChangeKind::Added(_) => "added",
            TextTagTableChangeKind::Removed(_) => "removed",
            TextTagTableChangeKind::PriorityChanged(_) => "priority",
            TextTagTableChangeKind::PropertiesChanged { .. } => "properties",
        });
    });
    let tag = hex_toolkit::text_tag::TextTag::new(Some("only")).unwrap();
    let first = table.add(&tag).unwrap();
    let other = TextTagTable::new();
    assert_eq!(other.add(&tag).err(), Some(TextTagError::AlreadyAttached));
    assert_eq!(table.add(&tag).err(), Some(TextTagError::AlreadyAttached));
    assert_eq!(
        other.snapshot().entry(first).err(),
        Some(TextTagError::ForeignHandle)
    );
    let before = table.snapshot();
    table.remove(first).unwrap();
    assert_eq!(table.remove(first).err(), Some(TextTagError::StaleHandle));
    assert_eq!(tag.admission(), None);
    let second = table.add(&tag).unwrap();
    assert_ne!(first, second, "re-adding issues a new admission");
    assert_eq!(
        before.entry(first).unwrap().tag.name.as_deref(),
        Some("only")
    );
    assert_eq!(table.lookup("only"), Some(second));
    tag.set_properties(TextTagProperties {
        underline: Some(true),
        ..TextTagProperties::default()
    })
    .unwrap();
    assert_eq!(log.take(), ["added", "removed", "added", "properties"]);
    assert!(
        before
            .entry(first)
            .unwrap()
            .tag
            .properties
            .underline
            .is_none(),
        "earlier images keep earlier properties"
    );

    // The factory admits first, then assigns values in order; a refused value keeps the tag.
    let made = table
        .create_with_values(
            Some("made"),
            &[TextTagPropertyAssignment {
                name: "weight".to_owned(),
                value: TextTagValue::I32(600),
            }],
        )
        .unwrap();
    assert_eq!(
        made.get_priority(),
        1,
        "factory tags get the highest priority"
    );
    assert_eq!(made.snapshot().properties.font_weight, Some(600));
    let refused = table.create_with_values(
        Some("broken"),
        &[TextTagPropertyAssignment {
            name: "no-such-property".to_owned(),
            value: TextTagValue::Bool(true),
        }],
    );
    assert!(refused.is_err());
    assert!(
        table.lookup("broken").is_some(),
        "admission precedes the refused assignment"
    );
    assert!(
        table.create_with_values(Some("made"), &[]).is_err(),
        "duplicate name"
    );
    assert_eq!(table.len(), 3);
}

#[test]
fn intervals_merge_split_and_inherit_only_strictly_inside_insertions() {
    let buffer = TextBuffer::from_text("0123456789").unwrap();
    let tag = buffer
        .create_tag(Some("t"), TextTagProperties::default())
        .unwrap()
        .admission()
        .unwrap();
    buffer
        .apply_tag(tag, at(&buffer, 1), at(&buffer, 3))
        .unwrap();
    buffer
        .apply_tag(tag, at(&buffer, 3), at(&buffer, 5))
        .unwrap();
    buffer
        .apply_tag(tag, at(&buffer, 8), at(&buffer, 7))
        .unwrap();
    assert_eq!(
        spans(&buffer.snapshot().tag_ranges(tag).unwrap()),
        [(1, 5), (7, 8)]
    );
    buffer
        .remove_tag(tag, at(&buffer, 2), at(&buffer, 3))
        .unwrap();
    assert_eq!(
        spans(&buffer.snapshot().tag_ranges(tag).unwrap()),
        [(1, 2), (3, 5), (7, 8)]
    );

    // Insert at a range start, strictly inside, and at its end.
    buffer.insert(at(&buffer, 3), "S").unwrap();
    assert_eq!(
        spans(&buffer.snapshot().tag_ranges(tag).unwrap()),
        [(1, 2), (4, 6), (8, 9)],
        "text at a start boundary is not tagged"
    );
    buffer.insert(at(&buffer, 5), "I").unwrap();
    assert_eq!(
        spans(&buffer.snapshot().tag_ranges(tag).unwrap()),
        [(1, 2), (4, 7), (9, 10)],
        "text strictly inside is tagged"
    );
    buffer.insert(at(&buffer, 7), "E").unwrap();
    assert_eq!(
        spans(&buffer.snapshot().tag_ranges(tag).unwrap()),
        [(1, 2), (4, 7), (10, 11)],
        "text at an end boundary is not tagged"
    );
    // Deleting across a gap coalesces the remaining pieces.
    buffer.delete(at(&buffer, 2), at(&buffer, 4)).unwrap();
    assert_eq!(
        spans(&buffer.snapshot().tag_ranges(tag).unwrap()),
        [(1, 5), (8, 9)]
    );
    buffer
        .remove_all_tags(at(&buffer, 0), buffer.end_iter())
        .unwrap();
    assert!(buffer.snapshot().tag_ranges(tag).unwrap().is_empty());
    // Removing the tag from its table purges stale handles from buffer queries.
    buffer.tag_table().remove(tag).unwrap();
    assert!(matches!(
        buffer.snapshot().tag_ranges(tag),
        Err(TextBufferError::Tag(TextTagError::StaleHandle))
    ));
    assert!(
        buffer
            .apply_tag(tag, at(&buffer, 0), at(&buffer, 1))
            .is_err()
    );
}

#[test]
fn boundary_queries_and_toggle_navigation_return_exact_positions() {
    let buffer = TextBuffer::from_text("aa[bb]cc[dd]").unwrap();
    let tag = buffer
        .create_tag(Some("b"), TextTagProperties::default())
        .unwrap()
        .admission()
        .unwrap();
    buffer
        .apply_tag(tag, at(&buffer, 3), at(&buffer, 5))
        .unwrap();
    buffer
        .apply_tag(tag, at(&buffer, 9), at(&buffer, 11))
        .unwrap();
    let image = buffer.snapshot();
    let iter = |offset| image.iter_at_offset(offset).unwrap();
    assert!(image.starts_tag(iter(3), Some(tag)).unwrap());
    assert!(!image.starts_tag(iter(4), Some(tag)).unwrap());
    assert!(image.ends_tag(iter(5), Some(tag)).unwrap());
    assert!(image.toggles_tag(iter(9), None).unwrap());
    assert_eq!(
        image
            .toggled_tags(iter(5), TextTagBoundary::Ends)
            .unwrap()
            .len(),
        1
    );
    assert!(
        image
            .toggled_tags(iter(5), TextTagBoundary::Starts)
            .unwrap()
            .is_empty()
    );
    assert!(image.has_tag(iter(4), tag).unwrap());
    assert!(!image.has_tag(iter(5), tag).unwrap(), "half-open ranges");

    let mut walker = iter(0);
    let mut stops = Vec::new();
    while walker.forward_to_tag_toggle(&image, Some(tag)).unwrap() {
        stops.push(walker.offset());
    }
    assert_eq!(stops, [3, 5, 9, 11]);
    assert_eq!(
        walker.offset(),
        12,
        "an unsuccessful search ends at the buffer end"
    );
    let mut back = iter(-1);
    assert!(back.backward_to_tag_toggle(&image, None).unwrap());
    assert_eq!(back.offset(), 11);
    // Iterators from an older image refuse against a newer one.
    buffer.insert(at(&buffer, 0), "x").unwrap();
    assert_eq!(
        buffer.snapshot().starts_tag(iter(3), Some(tag)).err(),
        Some(TextBufferError::StaleIter)
    );
}

#[test]
fn invisible_tags_project_visible_text_coordinates_and_search_across_gaps() {
    let buffer = TextBuffer::from_text("ab#HIDDEN#cd\nxy").unwrap();
    let mask = buffer
        .create_tag(Some("mask"), hidden())
        .unwrap()
        .admission()
        .unwrap();
    let reveal = buffer
        .create_tag(
            Some("reveal"),
            TextTagProperties {
                invisible: Some(false),
                ..TextTagProperties::default()
            },
        )
        .unwrap()
        .admission()
        .unwrap();
    buffer
        .apply_tag(mask, at(&buffer, 2), at(&buffer, 10))
        .unwrap();
    buffer
        .apply_tag(reveal, at(&buffer, 5), at(&buffer, 6))
        .unwrap();
    let image = buffer.snapshot();
    let iter = |offset| image.iter_at_offset(offset).unwrap();
    assert_eq!(
        spans(&image.visible_ranges(iter(0), iter(-1)).unwrap()),
        [(0, 2), (5, 6), (10, 15)],
        "a higher explicit false re-reveals one scalar"
    );
    assert_eq!(
        image.visible_text_between(iter(0), iter(-1)).unwrap(),
        "abDcd\nxy"
    );
    let coordinates = image.visible_coordinates(iter(11)).unwrap();
    assert_eq!(
        (
            coordinates.line,
            coordinates.line_offset,
            coordinates.line_index
        ),
        (0, 4, 4),
        "hidden scalars do not count"
    );
    assert_eq!(image.visible_coordinates(iter(14)).unwrap().line, 1);

    // Visible-only search matches across the concealed gap with original endpoints.
    let found = iter(0)
        .forward_search(&image, "bD", TextSearchFlags::VISIBLE_ONLY, None)
        .unwrap()
        .expect("visible match");
    assert_eq!((found.start.offset(), found.end.offset()), (1, 6));
    assert!(
        iter(0)
            .forward_search(&image, "bD", TextSearchFlags::ALL, None)
            .unwrap()
            .is_none()
    );
    // Literal search is case-sensitive and finds overlapping occurrences in turn.
    let repeated = TextBuffer::from_text("aaaA").unwrap();
    let image = repeated.snapshot();
    let mut starts = Vec::new();
    let mut from = image.iter_at_offset(0).unwrap();
    while let Some(found) = from
        .forward_search(&image, "aa", TextSearchFlags::ALL, None)
        .unwrap()
    {
        starts.push(found.start.offset());
        from = image
            .iter_at_offset(found.start.offset() as i64 + 1)
            .unwrap();
    }
    assert_eq!(starts, [0, 1], "overlaps are retained; 'aA' does not match");
    let limit = image.iter_at_offset(1).unwrap();
    assert!(
        image
            .iter_at_offset(0)
            .unwrap()
            .forward_search(&image, "aa", TextSearchFlags::ALL, Some(limit))
            .unwrap()
            .is_none(),
        "a match must end before the limit"
    );
}

#[test]
fn range_copies_keep_tags_and_interactive_copies_respect_permission() {
    let buffer = TextBuffer::from_text("[copy]|lock|").unwrap();
    let bold = buffer
        .create_tag(Some("bold"), TextTagProperties::default())
        .unwrap()
        .admission()
        .unwrap();
    let lock = buffer
        .create_tag(
            Some("lock"),
            TextTagProperties {
                editable: Some(false),
                ..TextTagProperties::default()
            },
        )
        .unwrap()
        .admission()
        .unwrap();
    buffer
        .apply_tag(bold, at(&buffer, 1), at(&buffer, 5))
        .unwrap();
    buffer
        .apply_tag(lock, at(&buffer, 7), at(&buffer, 11))
        .unwrap();

    // Self-overlapping copy reads the immutable source image.
    let source = buffer.snapshot();
    let end = buffer
        .insert_range(
            at(&buffer, 3),
            &source,
            source.iter_at_offset(0).unwrap(),
            source.iter_at_offset(6).unwrap(),
        )
        .unwrap();
    assert_eq!(end.offset(), 9);
    assert_eq!(buffer.text(), "[co[copy]py]|lock|");
    assert_eq!(
        spans(&buffer.snapshot().tag_ranges(bold).unwrap()),
        [(1, 11)],
        "copied tagged text merges with the surrounding range"
    );

    let source = buffer.snapshot();
    let copy = |offset: i64| {
        buffer.insert_range_interactive(
            at(&buffer, offset),
            &source,
            source.iter_at_offset(0).unwrap(),
            source.iter_at_offset(2).unwrap(),
            true,
        )
    };
    assert!(
        !copy(15).unwrap(),
        "inside a locked span the copy is denied"
    );
    assert_eq!(buffer.text(), "[co[copy]py]|lock|");
    assert!(copy(0).unwrap());
    assert_eq!(buffer.text(), "[c[co[copy]py]|lock|");
    let snapshot = buffer.snapshot();
    let at_start = snapshot.iter_at_offset(0).unwrap();
    assert!(snapshot.can_insert(at_start, true).unwrap());
    assert!(
        !snapshot.can_insert(at_start, false).unwrap(),
        "default policy applies"
    );
    assert_eq!(
        spans(
            &snapshot
                .editable_ranges(at_start, snapshot.iter_at_offset(-1).unwrap(), true)
                .unwrap()
        ),
        [(0, 15), (19, 20)]
    );
}
