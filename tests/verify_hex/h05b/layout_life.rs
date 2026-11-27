//! Module: hex_toolkit.tests.verify_hex.h05b.layout_life
//! Purpose: Prove scalar and shaped layout lifecycles: layouts own their font and original text,
//! consuming repositioning and justification keep source maps, ellipsis provenance and underline
//! marks, and a failed reposition consumes the layout without a partial result.
//! Created: 2026-11-24
//! Architecture: DejaVu Sans at size 64 gives exact binary advances; prepared underline paint is
//! an owned value compared before and after repositioning and after the layout is dropped.

use crate::hex_h04_support::srgb;
use crate::hex_h05_support::{
    ADVANCE_A, ADVANCE_ELLIPSIS, ADVANCE_LOWER_L, DEJAVU_ASCENT, EXACT_SIZE, dejavu, exact, point,
};
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::text_layout::{
    ShapedTextLayout, ShapedTextLayoutOptions, ShapedTextWrapMode, TextEllipsisOptions,
    TextEllipsizeMode, TextLayout, TextLayoutError, TextLayoutOptions, TextLineAlignment,
    TextUnderlineMarkKind, TextUnderlineSource, TextWrapMode,
};
use hex_toolkit::text_run::{TextShapeDirection, TextShapeFeature, TextShapingConfig};
use hex_toolkit::vector_path::{FlattenOptions, MAX_PATH_COORDINATE};
use hex_toolkit::vector_render::VectorClipRect;
use std::sync::Arc;

const LATIN: [u8; 4] = *b"Latn";

fn options(width: f64, wrap: TextWrapMode) -> TextLayoutOptions {
    TextLayoutOptions {
        wrap,
        ..TextLayoutOptions::new(point(0.0, 0.0), width, EXACT_SIZE)
    }
}

fn sources(layout: &TextLayout) -> Vec<(std::ops::Range<usize>, Option<std::ops::Range<usize>>)> {
    layout
        .lines()
        .iter()
        .map(|line| (line.source_range(), line.hard_break_range()))
        .collect()
}

fn clip() -> VectorClipRect {
    VectorClipRect::new(-1000.0, -1000.0, 2000.0, 2000.0).unwrap()
}

#[test]
fn positioned_layouts_keep_paragraph_maps_and_a_failed_move_releases_the_font() {
    let font = dejavu();
    let weak = Arc::downgrade(&font);
    let pair = exact(2.0 * ADVANCE_LOWER_L);
    let layout = TextLayout::from_text(
        font.clone(),
        "ll ll\r\nl",
        TextLayoutOptions {
            alignment: TextLineAlignment::End,
            line_spacing: 2.0,
            ..options(pair + 1.0, TextWrapMode::Word)
        },
    )
    .unwrap();
    drop(font);
    let maps = sources(&layout);
    assert_eq!(maps, [(0..3, None), (3..5, Some(5..7)), (7..8, None)]);
    let stride = layout.baseline_stride();
    let heights = (layout.height(), layout.line_metrics());
    let before: Vec<_> = layout
        .lines()
        .iter()
        .map(|line| line.run().options().baseline)
        .collect();
    assert_eq!(
        before[2].x(),
        pair + 1.0 - exact(ADVANCE_LOWER_L),
        "end alignment"
    );

    let moved = layout.positioned(point(5.0, 7.0)).unwrap();
    assert_eq!(sources(&moved), maps, "source ownership is unchanged");
    assert_eq!((moved.height(), moved.line_metrics()), heights);
    assert_eq!(moved.text(), "ll ll\r\nl");
    for (index, line) in moved.lines().iter().enumerate() {
        let baseline = line.run().options().baseline;
        assert_eq!(baseline.x(), before[index].x() + 5.0);
        assert_eq!(
            baseline.y(),
            7.0 + exact(f64::from(DEJAVU_ASCENT)) + index as f64 * stride
        );
    }
    assert_eq!(
        moved.lines()[0].run().collapsed_space_glyph(),
        Some(2),
        "omitted space kept"
    );

    let realigned = moved
        .positioned_with_line_alignment(point(0.0, 0.0), pair, TextLineAlignment::Start)
        .unwrap();
    assert_eq!(realigned.line_alignment_width(), pair);
    assert_eq!(
        realigned.options().width,
        pair + 1.0,
        "the wrap width is kept"
    );
    let refused = realigned.positioned_with_line_alignment(
        point(0.0, 0.0),
        pair - 1.0,
        TextLineAlignment::Start,
    );
    assert!(matches!(refused, Err(TextLayoutError::LineTooWide)));
    assert!(
        weak.upgrade().is_none(),
        "a refused move consumed the layout and its font"
    );

    let layout = TextLayout::from_text(dejavu(), "l", options(100.0, TextWrapMode::None)).unwrap();
    let font = layout.lines()[0].run().font().clone();
    let failed = layout.positioned(point(MAX_PATH_COORDINATE, 0.0));
    assert!(failed.is_err(), "pens beyond the path domain refuse");
    assert_eq!(
        Arc::strong_count(&font),
        1,
        "no partially moved layout survives"
    );
}

#[test]
fn ellipsis_provenance_and_mnemonic_marks_survive_repositioning_and_layout_drop() {
    let a = exact(ADVANCE_A);
    let marker = exact(ADVANCE_ELLIPSIS);
    let layout = TextLayout::from_text_ellipsized(
        dejavu(),
        "AAAAAAAA",
        options(3.0 * a + marker + 1.0, TextWrapMode::None),
        TextEllipsisOptions {
            mode: TextEllipsizeMode::End,
            maximum_lines_per_paragraph: None,
        },
    )
    .unwrap();
    let provenance = layout.lines()[0].ellipsis().cloned().expect("ellipsized");
    assert_eq!(provenance.omitted, 3..8);
    let color = srgb(RgbaPixel::BLACK);
    let underline = |layout: &TextLayout| {
        layout
            .mnemonic_underlines(
                &[1, 5],
                TextUnderlineSource::Font,
                clip(),
                FlattenOptions::default(),
                color,
            )
            .unwrap()
    };
    let here = underline(&layout);
    let kinds: Vec<_> = here.report.marks.iter().map(|mark| mark.kind).collect();
    assert_eq!(
        kinds,
        [
            TextUnderlineMarkKind::Rendered,
            TextUnderlineMarkKind::NotDisplayed
        ],
        "an omitted scalar gets no mark"
    );

    let moved = layout.positioned(point(30.0, 0.0)).unwrap();
    assert_eq!(
        moved.lines()[0].ellipsis(),
        Some(&provenance),
        "provenance is kept"
    );
    assert_eq!(
        moved.lines()[0].glyph_source_range(3),
        None,
        "the marker has no source"
    );
    let there = underline(&moved);
    assert_eq!(there.report.marks.len(), 2);
    assert_eq!(there.report.marks[0].source, here.report.marks[0].source);
    assert_eq!(there.report.marks[0].kind, TextUnderlineMarkKind::Rendered);
    assert_eq!(
        there.fills.len(),
        here.fills.len(),
        "same primitives, moved"
    );
    drop(moved);
    assert_eq!(
        there.clipped_fills().len(),
        there.fills.len(),
        "paint outlives the layout"
    );

    // Invalid mark indices and ellipsis options refuse before any layout exists.
    let refused = TextLayout::from_text_ellipsized(
        dejavu(),
        "AAAA",
        options(10.0, TextWrapMode::None),
        TextEllipsisOptions {
            mode: TextEllipsizeMode::End,
            maximum_lines_per_paragraph: Some(0),
        },
    );
    assert!(matches!(refused, Err(TextLayoutError::InvalidMetrics)));
    let short = TextLayout::from_text(dejavu(), "AB", options(400.0, TextWrapMode::None)).unwrap();
    let mark = short.mnemonic_underlines(
        &[2],
        TextUnderlineSource::Font,
        clip(),
        FlattenOptions::default(),
        color,
    );
    assert!(matches!(
        mark,
        Err(TextLayoutError::InvalidUnderlineMark { scalar_index: 2 })
    ));
}

#[test]
fn shaped_layouts_keep_configuration_and_pen_spans_through_justify_and_move() {
    let font = dejavu();
    let weak = Arc::downgrade(&font);
    let mut configuration = TextShapingConfig::new(LATIN);
    configuration.features.push(TextShapeFeature {
        tag: *b"kern",
        value: 0,
        bytes: Some(3..5),
    });
    let width = exact(4.0 * ADVANCE_A) + 1.0;
    let layout = ShapedTextLayout::from_text(
        font.clone(),
        "AV AV AA",
        ShapedTextLayoutOptions {
            wrap: ShapedTextWrapMode::Word,
            ..ShapedTextLayoutOptions::new(
                point(0.0, 0.0),
                width,
                EXACT_SIZE,
                TextShapeDirection::LeftToRight,
            )
        },
        &configuration,
    )
    .unwrap();
    drop(font);
    assert_eq!(layout.shaping_configuration(), &configuration);
    let spans: Vec<_> = layout
        .lines()
        .iter()
        .map(|line| line.source_range())
        .collect();
    assert_eq!(spans.first().map(|range| range.start), Some(0));
    assert_eq!(
        spans.last().map(|range| range.end),
        Some(8),
        "every byte stays owned"
    );
    let widths: Vec<f64> = layout.lines().iter().map(|line| line.width()).collect();
    assert!(widths.iter().all(|span| *span <= width), "{widths:?}");

    let justified = layout.justified().unwrap();
    assert_eq!(
        justified
            .lines()
            .iter()
            .map(|line| line.source_range())
            .collect::<Vec<_>>(),
        spans,
        "justification never rewraps"
    );
    let moved = justified.positioned(point(0.0, 100.0)).unwrap();
    assert_eq!(moved.shaping_configuration(), &configuration);
    let first = moved.lines()[0].run().glyphs()[0].baseline;
    assert_eq!(first.y(), 100.0 + exact(f64::from(DEJAVU_ASCENT)));
    let marks = moved
        .mnemonic_underlines(
            &[0],
            TextUnderlineSource::Font,
            clip(),
            FlattenOptions::default(),
            srgb(RgbaPixel::BLACK),
        )
        .unwrap();
    assert_eq!(marks.report.marks[0].kind, TextUnderlineMarkKind::Rendered);
    drop(moved);
    assert!(
        weak.upgrade().is_none(),
        "lines released the font with the layout"
    );

    let mut bad = TextShapingConfig::new(LATIN);
    bad.features.push(TextShapeFeature {
        tag: *b"kern",
        value: 0,
        bytes: Some(1..99),
    });
    let refused = ShapedTextLayout::from_text(
        dejavu(),
        "AV",
        ShapedTextLayoutOptions::new(
            point(0.0, 0.0),
            1000.0,
            EXACT_SIZE,
            TextShapeDirection::LeftToRight,
        ),
        &bad,
    );
    assert!(
        refused.is_err(),
        "document feature ranges must lie inside the text"
    );
}
