//! Module: hex_toolkit.tests.verify_gdk.fix.text
//! Purpose: Prove gdk_pango_layout_get_clip_region and gdk_pango_layout_line_get_clip_region on
//! a two-line layout: line-height boxes over the selected clusters, ranges running past a line
//! end reaching the layout box edge, empty and out-of-text ranges, and refused input.
//! Created: 2026-11-21
//! Architecture: DejaVu Sans at 64 px gives exact advances ('l' 17.78125, line 74.5, baseline
//! 59.40625). Expected rectangles are GTK 3.24.52's for the same font with unrounded glyph
//! positions (V/probes/gdk-fix-rest/clip_probe.c, layout width 200).

use hex_toolkit::font::Font;
use hex_toolkit::gdk_window::GdkWindowRegion;
use hex_toolkit::text_layout::{TextClipError, TextLayout, TextLayoutOptions};
use hex_toolkit::vector_path::PathPoint;
use std::sync::Arc;

const DEJAVU_PATH: &str = "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf";
const FONT_SIZE: f64 = 64.0;
/// GTK's layout width in the probe; ranges past a line end extend to it.
const LAYOUT_WIDTH: f64 = 200.0;
/// "llll" then "ll": line 0 holds bytes 0..4, the break byte 4, line 1 bytes 5..7.
const TEXT: &str = "llll\nll";

type Rect = (i64, i64, u32, u32);

fn layout() -> TextLayout {
    let bytes = std::fs::read(DEJAVU_PATH).expect("DejaVu Sans is installed");
    let font = Arc::new(Font::from_bytes(bytes.into()).expect("DejaVu Sans parses"));
    let origin = PathPoint::new(0.0, 0.0).unwrap();
    let options = TextLayoutOptions::new(origin, LAYOUT_WIDTH, FONT_SIZE);
    TextLayout::from_text(font, TEXT, options).expect("the layout builds")
}

/// The region in cairo's normal form: touching boxes of one band are one rectangle.
fn rects(region: &GdkWindowRegion) -> Vec<Rect> {
    let mut merged: Vec<Rect> = Vec::new();
    for rect in region.rectangles() {
        let next = (rect.x(), rect.y(), rect.width(), rect.height());
        match merged.last_mut() {
            Some(last)
                if (last.1, last.3) == (next.1, next.3) && last.0 + i64::from(last.2) == next.0 =>
            {
                last.2 += next.2;
            }
            _ => merged.push(next),
        }
    }
    merged
}

#[test]
fn layout_clip_regions_cover_selected_clusters_with_line_boxes_as_gtk() {
    let layout = layout();
    assert_eq!(layout.lines().len(), 2);
    let region = |x, y, ranges: &[std::ops::Range<i32>]| {
        rects(&layout.get_clip_region(x, y, ranges).unwrap())
    };
    assert_eq!(region(10, 20, &[1..3]), [(28, 20, 35, 75)]);
    assert_eq!(
        region(0, 0, &[0..1, 2..3]),
        [(0, 0, 18, 75), (36, 0, 17, 75)]
    );
    // A range through the line break reaches the layout box edge on the first line.
    assert_eq!(region(0, 0, &[3..6]), [(53, 0, 147, 75), (0, 75, 18, 75)]);
    assert_eq!(region(0, 0, &[0..7]), [(0, 0, 200, 75), (0, 75, 36, 75)]);
    // The line variant places the line's logical left and baseline at the origin.
    let line = |index, x, y, ranges: &[std::ops::Range<i32>]| {
        rects(&layout.line_get_clip_region(index, x, y, ranges).unwrap())
    };
    assert_eq!(line(1, 100, 200, &[5..7]), [(100, 141, 36, 75)]);
    assert_eq!(line(1, 0, 0, &[3..9]), [(0, -59, 200, 75)]);
    assert_eq!(line(0, 0, 0, &[3..9]), [(53, -59, 147, 75)]);
}

#[test]
fn empty_outside_and_invalid_ranges_give_empty_regions_or_refusals() {
    let layout = layout();
    // GTK: empty ranges, ranges past the text and no ranges give empty regions.
    for ranges in [vec![2..2], vec![40..50], Vec::new()] {
        assert!(layout.get_clip_region(0, 0, &ranges).unwrap().is_empty());
        assert!(
            layout
                .line_get_clip_region(0, 0, 0, &ranges)
                .unwrap()
                .is_empty()
        );
    }
    assert!(
        layout
            .line_get_clip_region(1, 0, 0, &[0..4])
            .unwrap()
            .is_empty()
    );
    // GTK only warns for these; HexTk refuses them without a partial region.
    assert!(matches!(
        layout.get_clip_region(0, 0, &[3..1]),
        Err(TextClipError::InvalidRange)
    ));
    assert!(matches!(
        layout.line_get_clip_region(2, 0, 0, &[0..1]),
        Err(TextClipError::InvalidLine)
    ));
    let accented = {
        let bytes = std::fs::read(DEJAVU_PATH).unwrap();
        let font = Arc::new(Font::from_bytes(bytes.into()).unwrap());
        let origin = PathPoint::new(0.0, 0.0).unwrap();
        let options = TextLayoutOptions::new(origin, LAYOUT_WIDTH, FONT_SIZE);
        TextLayout::from_text(font, "lél", options).unwrap()
    };
    assert!(matches!(
        accented.get_clip_region(0, 0, &[0..2]),
        Err(TextClipError::InvalidRange)
    ));
}

#[test]
fn clip_regions_are_independent_values_that_outlive_their_layout() {
    let layout = layout();
    let first = layout.get_clip_region(0, 0, &[3..6]).unwrap();
    let again = layout.get_clip_region(0, 0, &[3..6]).unwrap();
    assert_eq!(
        rects(&first),
        rects(&again),
        "the same input gives the same region"
    );
    let line = layout.line_get_clip_region(1, 0, 0, &[5..7]).unwrap();
    drop(layout);
    assert_eq!(rects(&first), [(53, 0, 147, 75), (0, 75, 18, 75)]);
    assert_eq!(rects(&line), [(0, -59, 36, 75)]);
    // A fresh layout of the same text answers the same way.
    let fresh = self::layout();
    assert_eq!(
        rects(&fresh.get_clip_region(0, 0, &[3..6]).unwrap()),
        rects(&first)
    );
}
