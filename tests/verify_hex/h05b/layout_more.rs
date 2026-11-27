//! Module: hex_toolkit.tests.verify_hex.h05b.layout_more
//! Purpose: Prove shaped layout paragraphs, cluster reshaping and fills across repositioning, and
//! shaped ellipsis candidates whose document feature overrides rebase onto the retained prefix.
//! Created: 2026-11-24
//! Architecture: DejaVu Sans at size 64 with the Latin script; GPOS kerning shortens A before V
//! by 131 units, so a disabled feature is visible as the raw advance of the first glyph.

use crate::hex_h04_support::srgb;
use crate::hex_h05_support::{
    ADVANCE_A, ADVANCE_ELLIPSIS, ADVANCE_LOWER_L, ADVANCE_V, EXACT_SIZE, GLYPH_ELLIPSIS, dejavu,
    exact, point,
};
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::text_layout::{
    ShapedTextLayout, ShapedTextLayoutOptions, ShapedTextWrapMode, TextEllipsisOptions,
    TextEllipsizeMode,
};
use hex_toolkit::text_run::{TextShapeDirection, TextShapeFeature, TextShapingConfig};
use hex_toolkit::vector_path::FlattenOptions;
use std::sync::Arc;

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

#[test]
fn shaped_paragraphs_reshape_long_words_and_keep_fills_through_a_move() {
    let font = dejavu();
    let weak = Arc::downgrade(&font);
    let l = exact(ADVANCE_LOWER_L);
    let layout = ShapedTextLayout::from_text(
        font.clone(),
        "lll\r\n",
        options(2.0 * l + 1.0, ShapedTextWrapMode::WordCluster),
        &TextShapingConfig::new(LATIN),
    )
    .unwrap();
    drop(font);
    let lines: Vec<_> = layout
        .lines()
        .iter()
        .map(|line| (line.source_range(), line.hard_break_range(), line.width()))
        .collect();
    assert_eq!(
        lines,
        [
            (0..2, None, 2.0 * l),
            (2..3, Some(3..5), l),
            (5..5, None, 0.0)
        ],
        "the longest fitting prefix, a fresh suffix and the final empty paragraph"
    );
    let color = srgb(RgbaPixel::BLACK);
    let fills = layout
        .vector_fills(FlattenOptions::default(), color)
        .unwrap();
    assert_eq!(
        fills.len(),
        3,
        "one fill per inked glyph, none for the empty line"
    );
    let moved = layout.positioned(point(0.0, 64.0)).unwrap();
    let moved_fills = moved
        .vector_fills(FlattenOptions::default(), color)
        .unwrap();
    assert_eq!(moved_fills.len(), fills.len());
    assert_eq!(
        moved
            .lines()
            .iter()
            .map(|line| line.source_range())
            .collect::<Vec<_>>(),
        [0..2, 2..3, 5..5]
    );
    drop(moved);
    assert!(
        weak.upgrade().is_none(),
        "the layout owned the only font handle"
    );

    let silent = ShapedTextLayout::from_text(
        dejavu(),
        "ll",
        ShapedTextLayoutOptions {
            font_size: 0.0,
            ..options(10.0, ShapedTextWrapMode::None)
        },
        &TextShapingConfig::new(LATIN),
    )
    .unwrap();
    assert_eq!(
        silent.lines()[0].source_range(),
        0..2,
        "zero size keeps the clusters"
    );
    assert!(
        silent
            .vector_fills(FlattenOptions::default(), color)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn shaped_ellipsis_rebases_document_features_onto_the_retained_prefix() {
    let mut configuration = TextShapingConfig::new(LATIN);
    configuration.features.push(TextShapeFeature {
        tag: *b"kern",
        value: 0,
        bytes: Some(0..2),
    });
    let width = exact(ADVANCE_A + ADVANCE_V + ADVANCE_ELLIPSIS) + 1.0;
    let ellipsized = |configuration: &TextShapingConfig| {
        ShapedTextLayout::from_text_ellipsized(
            dejavu(),
            "AVAVAVAV",
            options(width, ShapedTextWrapMode::None),
            configuration,
            TextEllipsisOptions {
                mode: TextEllipsizeMode::End,
                maximum_lines_per_paragraph: None,
            },
        )
        .unwrap()
    };
    let layout = ellipsized(&configuration);
    let line = &layout.lines()[0];
    let ellipsis = line.ellipsis().cloned().expect("the line is ellipsized");
    assert_eq!(ellipsis.omitted, 2..8);
    let glyphs = line.run().glyphs();
    assert_eq!(
        glyphs[0].source.x_advance, ADVANCE_A as i32,
        "kerning stays disabled on the retained document bytes"
    );
    assert_eq!(glyphs.last().unwrap().source.glyph.value(), GLYPH_ELLIPSIS);
    assert_eq!(
        line.glyph_source_range(glyphs.len() - 1),
        None,
        "the marker is synthetic"
    );

    // Without the override every A|V and V|A boundary is kerned, so no cut is safe to break
    // and only the marker remains.
    let plain = ellipsized(&TextShapingConfig::new(LATIN));
    let plain_line = &plain.lines()[0];
    assert_eq!(
        plain_line
            .ellipsis()
            .map(|ellipsis| ellipsis.omitted.clone()),
        Some(0..8)
    );
    let ids: Vec<u16> = plain_line
        .run()
        .glyphs()
        .iter()
        .map(|glyph| glyph.source.glyph.value())
        .collect();
    assert_eq!(ids, [GLYPH_ELLIPSIS]);
    let moved = layout.positioned(point(12.0, 0.0)).unwrap();
    assert_eq!(
        moved.lines()[0].ellipsis(),
        Some(&ellipsis),
        "provenance survives a move"
    );
    assert_eq!(moved.shaping_configuration(), &configuration);
    let refused = ShapedTextLayout::from_text_ellipsized(
        dejavu(),
        "AV",
        options(0.0, ShapedTextWrapMode::None),
        &configuration,
        TextEllipsisOptions {
            mode: TextEllipsizeMode::End,
            maximum_lines_per_paragraph: None,
        },
    );
    assert!(refused.is_err(), "a strict zero-width ellipsis is refused");
}
