//! Module: hex_toolkit.tests.verify_hex.h05.shaped
//! Purpose: Prove shaped layout: engine-shaped hard-break paragraphs, rebased feature ranges,
//! whitespace wrapping on cluster boundaries, pen-span geometry, justification, shaped
//! ellipsis and shaped mnemonic underlines.
//! Created: 2026-11-18
//! Architecture: DejaVu Sans with the Latin script; GPOS kerning shortens A before V by the
//! independently read pair value (-131 units), so every pen span is an exact binary value at
//! size 64. Feature overrides name original document bytes and must rebase per line.

use crate::hex_h04_support::srgb;
use crate::hex_h05_support::{
    ADVANCE_A, ADVANCE_ELLIPSIS, ADVANCE_LOWER_L, ADVANCE_SPACE, ADVANCE_V, DEJAVU_ASCENT,
    DEJAVU_DESCENT, DEJAVU_UNDERLINE_POSITION, EXACT_SIZE, GLYPH_ELLIPSIS, KERN_A_V, dejavu, exact,
    point,
};
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::text_layout::{
    ShapedTextLayout, ShapedTextLayoutOptions, ShapedTextWrapMode, TextEllipsisOptions,
    TextEllipsizeMode, TextLayoutError, TextLineAlignment, TextUnderlineMarkKind,
    TextUnderlineSource,
};
use hex_toolkit::text_run::{TextShapeDirection, TextShapeFeature, TextShapingConfig};
use hex_toolkit::vector_path::FlattenOptions;
use hex_toolkit::vector_render::VectorClipRect;

const LATIN: [u8; 4] = *b"Latn";

fn options(width: f64, wrap: ShapedTextWrapMode) -> ShapedTextLayoutOptions {
    ShapedTextLayoutOptions {
        wrap,
        ..ShapedTextLayoutOptions::new(
            point(0.0, 0.0),
            width,
            EXACT_SIZE,
            TextShapeDirection::LeftToRight,
        )
    }
}

fn kerned_pair() -> f64 {
    exact(ADVANCE_A + KERN_A_V + ADVANCE_V)
}

fn raw_pair() -> f64 {
    exact(ADVANCE_A + ADVANCE_V)
}

#[test]
fn shaped_paragraphs_wrap_on_whitespace_clusters_and_rebase_document_features() {
    let mut config = TextShapingConfig::new(LATIN);
    // Disable kerning for the first "AV" only, by original document bytes.
    config.features.push(TextShapeFeature {
        tag: *b"kern",
        value: 0,
        bytes: Some(0..2),
    });
    let width = raw_pair() + 1.0;
    let layout = ShapedTextLayout::from_text(
        dejavu(),
        "AV AV\r\nAV",
        options(width, ShapedTextWrapMode::Word),
        &config,
    )
    .unwrap();
    let lines: Vec<_> = layout
        .lines()
        .iter()
        .map(|line| (line.source_range(), line.hard_break_range(), line.width()))
        .collect();
    assert_eq!(
        lines,
        [
            (0..3, None, raw_pair()),
            (3..5, Some(5..7), kerned_pair()),
            (7..9, None, kerned_pair()),
        ],
        "the feature range stays on document bytes 0..2 and does not leak to later lines"
    );
    let first = layout.lines()[0].run();
    assert_eq!(
        first.text(),
        "AV ",
        "the omitted space keeps its original bytes"
    );
    assert_eq!(layout.lines()[0].glyph_source_range(2), Some(2..3));
    assert_eq!(layout.lines()[1].glyph_source_range(0), Some(3..4));
    let stride = exact(f64::from(DEJAVU_ASCENT) - f64::from(DEJAVU_DESCENT));
    assert_eq!(layout.baseline_stride(), stride);
    for (index, line) in layout.lines().iter().enumerate() {
        assert_eq!(
            line.run().options().baseline.y(),
            exact(f64::from(DEJAVU_ASCENT)) + index as f64 * stride
        );
    }
    assert_eq!(layout.height(), 3.0 * stride);

    // Overwide unbreakable words refuse under Word but fall back under WordCluster.
    let narrow = exact(ADVANCE_A) + 1.0;
    let plain = TextShapingConfig::new(LATIN);
    assert!(matches!(
        ShapedTextLayout::from_text(
            dejavu(),
            "AV",
            options(narrow, ShapedTextWrapMode::Word),
            &plain
        ),
        Err(TextLayoutError::LineTooWide)
    ));
    // Kerned A|V is unsafe to break, so even WordCluster cannot split it; l|l can split.
    assert!(matches!(
        ShapedTextLayout::from_text(
            dejavu(),
            "AV",
            options(narrow, ShapedTextWrapMode::WordCluster),
            &plain
        ),
        Err(TextLayoutError::LineTooWide)
    ));
    let l = exact(ADVANCE_LOWER_L);
    let clusters = ShapedTextLayout::from_text(
        dejavu(),
        "ll",
        options(l + 1.0, ShapedTextWrapMode::WordCluster),
        &plain,
    )
    .unwrap();
    let ranges: Vec<_> = clusters
        .lines()
        .iter()
        .map(|line| line.source_range())
        .collect();
    assert_eq!(ranges, [0..1, 1..2], "safe cluster cuts are the fallback");
    assert_eq!(clusters.lines()[1].width(), l);
    for invalid in [f64::NAN, -2.0] {
        assert!(matches!(
            ShapedTextLayout::from_text(
                dejavu(),
                "A",
                options(invalid, ShapedTextWrapMode::None),
                &plain
            ),
            Err(TextLayoutError::InvalidMetrics)
        ));
    }
}

#[test]
fn shaped_alignment_positions_pen_spans_and_justification_fills_wrapped_lines() {
    let config = TextShapingConfig::new(LATIN);
    let width = 2.0 * kerned_pair() + exact(ADVANCE_SPACE) + 10.0;
    let centered = ShapedTextLayout::from_text(
        dejavu(),
        "AV",
        ShapedTextLayoutOptions {
            alignment: TextLineAlignment::Center,
            origin: point(3.0, 1.0),
            ..options(width, ShapedTextWrapMode::None)
        },
        &config,
    )
    .unwrap();
    let baseline = centered.lines()[0].run().options().baseline;
    assert_eq!(baseline.x(), 3.0 + (width - kerned_pair()) / 2.0);
    assert_eq!(baseline.y(), 1.0 + exact(f64::from(DEJAVU_ASCENT)));
    assert_eq!(centered.lines()[0].pen_span(), [0.0, kerned_pair()]);
    let moved = centered.positioned(point(0.0, 0.0)).unwrap();
    assert_eq!(
        moved.lines()[0].run().options().baseline.x(),
        (width - kerned_pair()) / 2.0,
        "repositioning keeps the alignment box"
    );

    // Three words in a box that fits two: the wrapped first line justifies to the width,
    // the paragraph's final line keeps its natural advance.
    let wrapped = ShapedTextLayout::from_text(
        dejavu(),
        "AV AV AV",
        options(width, ShapedTextWrapMode::Word),
        &config,
    )
    .unwrap();
    assert_eq!(wrapped.lines().len(), 2);
    let natural = wrapped.lines()[0].width();
    assert_eq!(natural, 2.0 * kerned_pair() + exact(ADVANCE_SPACE));
    let justified = wrapped.justified().unwrap();
    let first = &justified.lines()[0];
    let span = first.run().advance()[0];
    assert!(
        (span - width).abs() < 1e-9,
        "justified span {span} vs width {width}"
    );
    assert_eq!(
        justified.lines()[1].width(),
        kerned_pair(),
        "final line is natural"
    );
    assert_eq!(first.source_range(), 0..6);
}

#[test]
fn shaped_ellipsis_reshapes_joined_segments_with_exact_marker_provenance() {
    let config = TextShapingConfig::new(LATIN);
    let marker = exact(ADVANCE_ELLIPSIS);
    let l = exact(ADVANCE_LOWER_L);
    // Three l plus the marker fit; four do not. Unkerned l clusters are all safe cuts.
    let width = 3.0 * l + marker + 1.0;
    let ellipsized = |text: &str| {
        ShapedTextLayout::from_text_ellipsized(
            dejavu(),
            text,
            options(width, ShapedTextWrapMode::None),
            &config,
            TextEllipsisOptions {
                mode: TextEllipsizeMode::End,
                maximum_lines_per_paragraph: None,
            },
        )
        .unwrap()
    };
    let layout = ellipsized("llllllll");
    let line = &layout.lines()[0];
    let ellipsis = line.ellipsis().expect("ellipsized");
    assert_eq!(ellipsis.original, 0..8);
    assert_eq!(ellipsis.omitted, 3..8);
    assert_eq!(line.run().text(), "lll\u{2026}");
    let glyphs = line.run().glyphs();
    assert_eq!(glyphs.len(), 4);
    assert_eq!(glyphs[3].source.glyph.value(), GLYPH_ELLIPSIS);
    assert_eq!(line.glyph_source_range(3), None, "the marker has no source");
    assert_eq!(line.glyph_source_range(2), Some(2..3));
    assert_eq!(line.width(), 3.0 * l + marker);
    assert_eq!(
        line.source_range(),
        0..8,
        "the represented range includes the omission"
    );

    // Kerned pairs report unsafe-to-break clusters: only admitted cuts are candidates, so
    // "AVAVAV" keeps the marker alone rather than splitting a kerned pair.
    let kerned = ellipsized("AVAVAV");
    let ellipsis = kerned.lines()[0].ellipsis().unwrap();
    assert!(
        kerned.lines()[0].width() <= width,
        "every published candidate fits"
    );
    assert_eq!(ellipsis.original, 0..6);

    // Shaped mnemonic underlines: the retained scalar 1 renders, the omitted scalar 4 does not.
    let clip = VectorClipRect::new(0.0, 0.0, 400.0, 200.0).unwrap();
    let paint = layout
        .mnemonic_underlines(
            &[1, 4],
            TextUnderlineSource::Font,
            clip,
            FlattenOptions::default(),
            srgb(RgbaPixel::BLACK),
        )
        .unwrap();
    let marks: Vec<_> = paint.report.marks.iter().map(|mark| mark.kind).collect();
    assert_eq!(
        marks,
        [
            TextUnderlineMarkKind::Rendered,
            TextUnderlineMarkKind::NotDisplayed
        ]
    );
    let metrics = paint.report.metrics.unwrap();
    assert_eq!(
        metrics.top_offset(),
        -exact(f64::from(DEJAVU_UNDERLINE_POSITION))
    );
    assert_eq!(paint.fills.len(), 1);
    let bounds = paint.fills[0].path.bounds().unwrap();
    assert_eq!(bounds.minimum().x(), l);
    assert_eq!(bounds.maximum().x(), 2.0 * l);
    let baseline = exact(f64::from(DEJAVU_ASCENT));
    assert_eq!(bounds.minimum().y(), baseline + metrics.top_offset());
}
