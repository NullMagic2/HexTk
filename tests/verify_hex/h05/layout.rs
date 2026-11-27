//! Module: hex_toolkit.tests.verify_hex.h05.layout
//! Purpose: Prove scalar text layout: hard-break paragraphs, wrapping modes, alignment and
//! spacing, exact painted pixels, ellipsis provenance and mnemonic underline rectangles.
//! Created: 2026-11-18
//! Architecture: DejaVu Sans at size 64 gives exact binary advances (l 17.78125, space
//! 20.34375, A 43.78125, U+2026 64); expected baselines and pixel spans are computed from the
//! support constants and the layout formula (top-left origin plus ascent, then line strides).

use crate::hex_h04_support::{dims, srgb};
use crate::hex_h05_support::{
    ADVANCE_A, ADVANCE_ELLIPSIS, ADVANCE_LOWER_L, DEJAVU_ASCENT, DEJAVU_DESCENT,
    DEJAVU_UNDERLINE_POSITION, DEJAVU_UNDERLINE_THICKNESS, EXACT_SIZE, GLYPH_ELLIPSIS, LOWER_L_INK,
    dejavu, exact, point,
};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::text_layout::{
    TextEllipsisOptions, TextEllipsisSegment, TextEllipsizeMode, TextLayout, TextLayoutError,
    TextLayoutOptions, TextLineAlignment, TextUnderlineMarkKind, TextUnderlineMetrics,
    TextUnderlineSource, TextWrapMode,
};
use hex_toolkit::vector_cpu::render_vector_cpu;
use hex_toolkit::vector_path::FlattenOptions;
use hex_toolkit::vector_render::{VectorClipRect, VectorCoverage, VectorFill, VectorScene};

const INK: RgbaPixel = RgbaPixel::BLACK;
const PAPER: RgbaPixel = RgbaPixel::WHITE;
const WIDE: f64 = 400.0;

fn options(width: f64, wrap: TextWrapMode) -> TextLayoutOptions {
    TextLayoutOptions {
        wrap,
        ..TextLayoutOptions::new(point(0.0, 0.0), width, EXACT_SIZE)
    }
}

fn ascent() -> f64 {
    exact(f64::from(DEJAVU_ASCENT))
}

fn line_height() -> f64 {
    exact(f64::from(DEJAVU_ASCENT) - f64::from(DEJAVU_DESCENT))
}

fn sources(layout: &TextLayout) -> Vec<(std::ops::Range<usize>, Option<std::ops::Range<usize>>)> {
    layout
        .lines()
        .iter()
        .map(|line| (line.source_range(), line.hard_break_range()))
        .collect()
}

fn render(width: u32, height: u32, fills: &[VectorFill]) -> CpuSurface {
    let scene = VectorScene::prepare(
        dims(width, height),
        PAPER,
        RgbProfile::Srgb,
        VectorCoverage::Center,
        fills,
    )
    .unwrap();
    render_vector_cpu(&scene).unwrap()
}

fn centers_inside(low: f64, high: f64, limit: u32) -> Vec<u32> {
    (0..limit)
        .filter(|index| {
            let center = f64::from(*index) + 0.5;
            center > low && center < high
        })
        .collect()
}

#[test]
fn hard_breaks_split_paragraphs_keep_separator_bytes_and_final_empty_lines() {
    let text = "ab\ncd\r\nef\u{2028}g\u{2029}\r";
    let layout = TextLayout::from_text(dejavu(), text, options(WIDE, TextWrapMode::None)).unwrap();
    assert_eq!(
        sources(&layout),
        [
            (0..2, Some(2..3)),
            (3..5, Some(5..7)),
            (7..9, Some(9..12)),
            (12..13, Some(13..16)),
            (16..16, Some(16..17)),
            (17..17, None),
        ],
        "CRLF is one separator; a trailing CR leaves a final empty paragraph"
    );
    assert_eq!(layout.text(), text, "original bytes are kept");
    let stride = layout.baseline_stride();
    assert_eq!(stride, line_height(), "zero gap and spacing");
    for (index, line) in layout.lines().iter().enumerate() {
        let baseline = line.run().options().baseline;
        assert_eq!(baseline.x(), 0.0);
        assert_eq!(baseline.y(), ascent() + index as f64 * stride);
    }
    assert_eq!(layout.height(), line_height() + 5.0 * stride);

    let empty = TextLayout::from_text(dejavu(), "", options(WIDE, TextWrapMode::None)).unwrap();
    assert_eq!(
        sources(&empty),
        [(0..0, None)],
        "empty input is one empty line"
    );
    assert_eq!(empty.height(), line_height());
}

#[test]
fn wrapping_modes_break_at_whitespace_or_scalars_and_refuse_overwide_lines() {
    let font = dejavu();
    let pair = exact(2.0 * ADVANCE_LOWER_L);
    let width = pair + 1.0;
    let word =
        TextLayout::from_text(font.clone(), "ll ll", options(width, TextWrapMode::Word)).unwrap();
    assert_eq!(word.lines().len(), 2);
    let first = &word.lines()[0];
    assert_eq!(
        first.run().advance(),
        pair,
        "the wrapped space has no width"
    );
    assert_eq!(
        first.source_range(),
        0..3,
        "the omitted space stays owned by line one"
    );
    assert_eq!(first.run().text(), "ll ");
    assert_eq!(first.run().collapsed_space_glyph(), Some(2));
    assert_eq!(first.run().glyphs()[2].advance, 0.0);
    assert_eq!(word.lines()[1].source_range(), 3..5);
    assert_eq!(word.lines()[1].run().advance(), pair);
    assert!(
        word.lines()
            .iter()
            .all(|line| line.run().advance() <= width)
    );

    let too_narrow = exact(ADVANCE_LOWER_L) + 1.0;
    assert!(matches!(
        TextLayout::from_text(font.clone(), "ll", options(too_narrow, TextWrapMode::Word)),
        Err(TextLayoutError::LineTooWide)
    ));
    assert!(matches!(
        TextLayout::from_text(font.clone(), "ll", options(too_narrow, TextWrapMode::None)),
        Err(TextLayoutError::LineTooWide)
    ));
    let fallback = TextLayout::from_text(
        font.clone(),
        "ll",
        options(too_narrow, TextWrapMode::WordCharacter),
    )
    .unwrap();
    let ranges: Vec<_> = fallback
        .lines()
        .iter()
        .map(|line| line.source_range())
        .collect();
    assert_eq!(
        ranges,
        [0..1, 1..2],
        "long words fall back to scalar breaks"
    );
    let characters =
        TextLayout::from_text(font.clone(), "lll", options(width, TextWrapMode::Character))
            .unwrap();
    let ranges: Vec<_> = characters
        .lines()
        .iter()
        .map(|line| line.source_range())
        .collect();
    assert_eq!(ranges, [0..2, 2..3]);
    let clipped =
        TextLayout::from_text_clipped(font.clone(), "ll", options(too_narrow, TextWrapMode::None))
            .unwrap();
    assert_eq!(
        clipped.lines().len(),
        1,
        "the clipped constructor keeps overflow"
    );
    assert_eq!(clipped.lines()[0].run().advance(), pair);

    for refused in [f64::NAN, -1.0, f64::INFINITY] {
        assert!(matches!(
            TextLayout::from_text(font.clone(), "l", options(refused, TextWrapMode::None)),
            Err(TextLayoutError::InvalidMetrics)
        ));
    }
    let spaced = TextLayoutOptions {
        line_spacing: -0.5,
        ..options(WIDE, TextWrapMode::None)
    };
    assert!(matches!(
        TextLayout::from_text(font, "l", spaced),
        Err(TextLayoutError::InvalidMetrics)
    ));
}

#[test]
fn alignment_and_line_spacing_place_every_baseline_exactly() {
    let font = dejavu();
    let spacing = 3.5;
    let width = 100.0;
    let aligned = |alignment| TextLayoutOptions {
        alignment,
        line_spacing: spacing,
        origin: point(5.0, 7.0),
        ..options(width, TextWrapMode::None)
    };
    let text = "l\nAA";
    let l = exact(ADVANCE_LOWER_L);
    let aa = exact(2.0 * ADVANCE_A);
    let stride = line_height() + spacing;
    for (alignment, fraction) in [
        (TextLineAlignment::Start, 0.0),
        (TextLineAlignment::Center, 0.5),
        (TextLineAlignment::End, 1.0),
    ] {
        let layout = TextLayout::from_text(font.clone(), text, aligned(alignment)).unwrap();
        assert_eq!(layout.baseline_stride(), stride);
        let baselines: Vec<(f64, f64)> = layout
            .lines()
            .iter()
            .map(|line| {
                let baseline = line.run().options().baseline;
                (baseline.x(), baseline.y())
            })
            .collect();
        assert_eq!(
            baselines,
            [
                (5.0 + (width - l) * fraction, 7.0 + ascent()),
                (5.0 + (width - aa) * fraction, 7.0 + ascent() + stride),
            ],
            "{alignment:?}"
        );
    }

    // Repositioning replays the retained runs; a narrower alignment box must still fit.
    let layout = TextLayout::from_text(font.clone(), text, aligned(TextLineAlignment::Start))
        .unwrap()
        .positioned_with_line_alignment(point(0.0, 0.0), 200.0, TextLineAlignment::End)
        .unwrap();
    assert_eq!(layout.lines()[1].run().options().baseline.x(), 200.0 - aa);
    assert_eq!(layout.line_alignment_width(), 200.0);
    assert_eq!(
        layout.options().width,
        width,
        "the construction width is kept"
    );
    let narrow = TextLayout::from_text(font, text, aligned(TextLineAlignment::Start))
        .unwrap()
        .positioned_with_line_alignment(point(0.0, 0.0), aa - 1.0, TextLineAlignment::End);
    assert!(matches!(narrow, Err(TextLayoutError::LineTooWide)));
}

#[test]
fn layout_fills_paint_each_aligned_line_to_exact_pixels() {
    let width = 40.0;
    let layout = TextLayout::from_text(
        dejavu(),
        "l\nl",
        TextLayoutOptions {
            alignment: TextLineAlignment::End,
            ..options(width, TextWrapMode::None)
        },
    )
    .unwrap();
    let fills = layout
        .vector_fills(FlattenOptions::default(), srgb(INK))
        .unwrap();
    assert_eq!(fills.len(), 2);
    let surface = render(48, 140, &fills);
    let [left, _, right, top] = LOWER_L_INK;
    let pen = width - exact(ADVANCE_LOWER_L);
    let columns = centers_inside(pen + exact(left), pen + exact(right), 48);
    assert_eq!(columns, [28, 29, 30, 31, 32, 33]);
    for line in 0..2 {
        let baseline = ascent() + f64::from(line) * layout.baseline_stride();
        let rows = centers_inside(baseline - exact(top), baseline, 140);
        for row in [rows[0], rows[rows.len() / 2], *rows.last().unwrap()] {
            let inked: Vec<u32> = (0..48)
                .filter(|column| surface.pixel(*column, row) == Some(INK))
                .collect();
            assert_eq!(inked, columns, "line {line} row {row}");
        }
        assert_eq!(surface.pixel(columns[0], rows[0] - 1), Some(PAPER));
        assert_eq!(
            surface.pixel(columns[0], *rows.last().unwrap() + 1),
            Some(PAPER)
        );
    }
}

#[test]
fn ellipsized_lines_keep_exact_retained_omitted_and_synthetic_provenance() {
    let font = dejavu();
    let text = "AAAAAAAA";
    let a = exact(ADVANCE_A);
    let marker = exact(ADVANCE_ELLIPSIS);
    // Three A plus the marker fit; four do not.
    let width = 3.0 * a + marker + 1.0;
    let ellipsized = |mode| {
        TextLayout::from_text_ellipsized(
            font.clone(),
            text,
            options(width, TextWrapMode::None),
            TextEllipsisOptions {
                mode,
                maximum_lines_per_paragraph: None,
            },
        )
        .unwrap()
    };
    let end = ellipsized(TextEllipsizeMode::End);
    let line = &end.lines()[0];
    let ellipsis = line.ellipsis().expect("the line is ellipsized");
    assert_eq!(ellipsis.original, 0..8);
    assert_eq!(ellipsis.omitted, 3..8);
    assert_eq!(
        ellipsis.segments,
        [
            TextEllipsisSegment {
                display: 0..3,
                source: Some(0..3)
            },
            TextEllipsisSegment {
                display: 3..6,
                source: None
            },
        ]
    );
    assert!(!ellipsis.marker_overflow);
    let glyphs = line.run().glyphs();
    assert_eq!(glyphs.len(), 4);
    assert_eq!(glyphs[3].glyph.value(), GLYPH_ELLIPSIS);
    assert_eq!(glyphs[3].baseline.x(), 3.0 * a);
    assert_eq!(line.glyph_source_range(2), Some(2..3));
    assert_eq!(line.glyph_source_range(3), None, "the marker has no source");
    assert_eq!(line.run().advance(), 3.0 * a + marker);

    let start = ellipsized(TextEllipsizeMode::Start);
    let ellipsis = start.lines()[0].ellipsis().unwrap();
    assert_eq!(ellipsis.omitted, 0..5);
    assert_eq!(start.lines()[0].glyph_source_range(1), Some(5..6));
    let middle = ellipsized(TextEllipsizeMode::Middle);
    let ellipsis = middle.lines()[0].ellipsis().unwrap();
    assert_eq!(ellipsis.omitted.len(), 5, "middle removes the same count");
    assert!(ellipsis.omitted.start > 0 && ellipsis.omitted.end < 8);

    // A fitting line is not ellipsized; strict constructors refuse zero width.
    let fits = TextLayout::from_text_ellipsized(
        font.clone(),
        "AA",
        options(width, TextWrapMode::None),
        TextEllipsisOptions {
            mode: TextEllipsizeMode::End,
            maximum_lines_per_paragraph: None,
        },
    )
    .unwrap();
    assert!(fits.lines()[0].ellipsis().is_none());
    let strict = TextLayout::from_text_ellipsized(
        font.clone(),
        text,
        options(0.0, TextWrapMode::None),
        TextEllipsisOptions {
            mode: TextEllipsizeMode::End,
            maximum_lines_per_paragraph: None,
        },
    );
    assert!(matches!(strict, Err(TextLayoutError::InvalidMetrics)));
    let clipped = TextLayout::from_text_ellipsized_clipped(
        font,
        text,
        options(0.0, TextWrapMode::None),
        TextEllipsisOptions {
            mode: TextEllipsizeMode::End,
            maximum_lines_per_paragraph: None,
        },
    )
    .unwrap();
    let ellipsis = clipped.lines()[0].ellipsis().unwrap();
    assert!(
        ellipsis.marker_overflow,
        "zero width keeps an overflowing marker"
    );
    assert_eq!(ellipsis.omitted, 0..8);
}

#[test]
fn mnemonic_underlines_use_post_metrics_and_clip_to_exact_pixel_rows() {
    let layout = TextLayout::from_text(
        dejavu(),
        "AlA",
        TextLayoutOptions {
            origin: point(4.0, 0.0),
            ..options(WIDE, TextWrapMode::None)
        },
    )
    .unwrap();
    let clip = VectorClipRect::new(0.0, 0.0, 200.0, 100.0).unwrap();
    let paint = layout
        .mnemonic_underlines(
            &[1],
            TextUnderlineSource::Font,
            clip,
            FlattenOptions::default(),
            srgb(INK),
        )
        .unwrap();
    let metrics = paint.report.metrics.expect("one shared metric");
    let top = -exact(f64::from(DEJAVU_UNDERLINE_POSITION));
    let thickness = exact(f64::from(DEJAVU_UNDERLINE_THICKNESS));
    assert_eq!(
        (metrics.top_offset(), metrics.thickness()),
        (top, thickness)
    );
    let mark = &paint.report.marks[0];
    assert_eq!(mark.kind, TextUnderlineMarkKind::Rendered);
    assert_eq!((mark.scalar_index, mark.source.clone()), (1, 1..2));
    assert_eq!(mark.line, Some(0));
    assert_eq!(paint.fills.len(), 1);

    let scene = VectorScene::prepare_clipped(
        dims(200, 100),
        PAPER,
        RgbProfile::Srgb,
        VectorCoverage::Center,
        &paint.clipped_fills(),
    )
    .unwrap();
    let surface = render_vector_cpu(&scene).unwrap();
    let pen = 4.0 + exact(ADVANCE_A);
    let baseline = ascent();
    let columns = centers_inside(pen, pen + exact(ADVANCE_LOWER_L), 200);
    let rows = centers_inside(baseline + top, baseline + top + thickness, 100);
    // y 60.65625..63.46875 holds the centers of rows 61 and 62.
    assert_eq!(rows, [61, 62]);
    for row in 0..100 {
        let inked: Vec<u32> = (0..200)
            .filter(|column| surface.pixel(*column, row) == Some(INK))
            .collect();
        let expected = if rows.contains(&row) {
            columns.clone()
        } else {
            Vec::new()
        };
        assert_eq!(inked, expected, "row {row}");
    }

    // Unknown indices refuse; a clip that excludes the rectangle reports Clipped.
    let refused = layout.mnemonic_underlines(
        &[9],
        TextUnderlineSource::Font,
        clip,
        FlattenOptions::default(),
        srgb(INK),
    );
    assert!(matches!(
        refused,
        Err(TextLayoutError::InvalidUnderlineMark { scalar_index: 9 })
    ));
    let tiny = VectorClipRect::new(0.0, 0.0, 1.0, 1.0).unwrap();
    let hidden = layout
        .mnemonic_underlines(
            &[1],
            TextUnderlineSource::Font,
            tiny,
            FlattenOptions::default(),
            srgb(INK),
        )
        .unwrap();
    assert_eq!(hidden.report.marks[0].kind, TextUnderlineMarkKind::Clipped);
    assert!(
        TextUnderlineMetrics::new(1.0, 0.0).is_err(),
        "thickness must be positive"
    );
    assert!(TextUnderlineMetrics::new(f64::NAN, 1.0).is_err());
    let explicit = TextUnderlineMetrics::new(2.0, 1.0).unwrap();
    let paint = layout
        .mnemonic_underlines(
            &[0, 0],
            TextUnderlineSource::Explicit(explicit),
            clip,
            FlattenOptions::default(),
            srgb(INK),
        )
        .unwrap();
    assert_eq!(paint.report.marks.len(), 2);
    assert_eq!(
        paint.report.marks[0].fills, paint.report.marks[1].fills,
        "duplicate marks share one fill range"
    );
    assert_eq!(paint.fills.len(), 1);
}
