//! Module: hex_toolkit.tests.verify_hex.h05b.runs_life
//! Purpose: Prove scalar and shaped text run lifecycles: font and text ownership beyond the
//! caller's handles, consuming repositioning that replays retained placements or consumes the
//! run on failure, and fills, metrics and clusters that survive both.
//! Created: 2026-11-24
//! Architecture: DejaVu Sans at size 64 gives exact binary placements; font lifetime is observed
//! through Arc strong counts and Weak upgrades, never through private state.

use crate::hex_h04_support::srgb;
use crate::hex_h05_support::{
    ADVANCE_A, ADVANCE_V, EXACT_SIZE, GLYPH_A, GLYPH_LOWER_A, GLYPH_V, KERN_A_V, dejavu, exact,
    point,
};
use hex_toolkit::font::GlyphId;
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::text_run::{
    ShapedGlyphInput, ShapedTextRun, ShapedTextRunOptions, TextKerningPolicy, TextRun,
    TextRunError, TextRunOptions, TextShapeDirection, TextShapeFeature, TextShapingConfig,
};
use hex_toolkit::vector_path::{FlattenOptions, MAX_PATH_COORDINATE};
use std::sync::Arc;

const LATIN: [u8; 4] = *b"Latn";

fn kerned() -> TextRunOptions {
    TextRunOptions {
        kerning: TextKerningPolicy::LegacyIfPresent,
        ..TextRunOptions::new(point(0.0, 50.0), EXACT_SIZE)
    }
}

fn glyph(id: u16, cluster: usize, x_advance: i32, y_offset: i32) -> ShapedGlyphInput {
    ShapedGlyphInput {
        glyph: GlyphId::new(id),
        byte_cluster: cluster,
        x_advance,
        y_advance: 0,
        x_offset: 0,
        y_offset,
        unsafe_to_break: cluster == 1,
    }
}

#[test]
fn scalar_runs_own_their_font_and_reposition_replays_kerned_advances() {
    let font = dejavu();
    let weak = Arc::downgrade(&font);
    let run = TextRun::from_text(font.clone(), "AVa", kerned()).unwrap();
    assert_eq!(
        Arc::strong_count(&font),
        2,
        "the run retains one font handle"
    );
    drop(font);
    let original: Vec<_> = run.glyphs().to_vec();
    assert_eq!(original[1].kerning_before, exact(KERN_A_V));
    assert_eq!(original[1].baseline.x(), exact(ADVANCE_A + KERN_A_V));
    let metrics = run.line_metrics();
    let fills = run
        .vector_fills(FlattenOptions::default(), srgb(RgbaPixel::BLACK))
        .unwrap();
    assert_eq!(
        fills.len(),
        3,
        "one NonZero fill per glyph after the caller dropped its font"
    );

    let moved = run.reposition(point(10.5, -4.0)).unwrap();
    assert_eq!(moved.text(), "AVa");
    for (before, after) in original.iter().zip(moved.glyphs()) {
        assert_eq!(after.glyph, before.glyph);
        assert_eq!(
            after.advance, before.advance,
            "advances are replayed, not remapped"
        );
        assert_eq!(after.kerning_before, before.kerning_before);
        assert_eq!(after.baseline.x(), before.baseline.x() + 10.5);
        assert_eq!(after.baseline.y(), -4.0);
    }
    assert_eq!(
        moved.line_metrics(),
        metrics,
        "metrics do not depend on the origin"
    );
    assert_eq!(moved.options().baseline, point(10.5, -4.0));
    assert_eq!(
        Arc::strong_count(&weak.upgrade().unwrap()),
        2,
        "still exactly one owner"
    );

    // A placement outside the path domain consumes the run without a partial result.
    let refused = moved.reposition(point(MAX_PATH_COORDINATE, 0.0));
    assert!(
        matches!(refused, Err(TextRunError::Path(_))),
        "{:?}",
        refused.err()
    );
    assert!(
        weak.upgrade().is_none(),
        "the consumed run released the font"
    );
}

#[test]
fn run_construction_refuses_invalid_sizes_and_zero_size_keeps_placements_without_ink() {
    let font = dejavu();
    for size in [f64::NAN, -1.0, f64::INFINITY] {
        let options = TextRunOptions::new(point(0.0, 0.0), size);
        assert!(
            matches!(
                TextRun::from_text(font.clone(), "A", options),
                Err(TextRunError::InvalidSize)
            ),
            "size {size}"
        );
    }
    assert_eq!(Arc::strong_count(&font), 1, "refusals retain nothing");
    let zero = TextRun::from_text(
        font.clone(),
        "AV",
        TextRunOptions::new(point(3.0, 4.0), 0.0),
    )
    .unwrap();
    assert_eq!(zero.glyphs().len(), 2);
    assert!(
        zero.glyphs()
            .iter()
            .all(|glyph| glyph.baseline == point(3.0, 4.0))
    );
    let fills = zero
        .vector_fills(FlattenOptions::default(), srgb(RgbaPixel::BLACK))
        .unwrap();
    assert!(fills.is_empty(), "zero size produces no ink");
    let empty = TextRun::from_text(font.clone(), "", kerned()).unwrap();
    assert!(empty.glyphs().is_empty());
    assert_eq!(empty.ink_bounds().unwrap(), None);
    let doubled = TextRun::from_text(font.clone(), "AV", kerned()).unwrap();
    let logical = doubled
        .vector_fills(FlattenOptions::default(), srgb(RgbaPixel::BLACK))
        .unwrap();
    let physical = doubled
        .physical_vector_fills(
            ScaleFactor::new(2, 1).unwrap(),
            FlattenOptions::default(),
            srgb(RgbaPixel::BLACK),
        )
        .unwrap();
    assert_eq!(
        logical.len(),
        physical.len(),
        "scaling changes geometry, not membership"
    );
    drop((zero, empty, doubled));
    assert_eq!(Arc::strong_count(&font), 1, "dropped runs release the font");
}

#[test]
fn shaped_runs_retain_raw_signed_output_and_reposition_without_reshaping() {
    let font = dejavu();
    let weak = Arc::downgrade(&font);
    let options = ShapedTextRunOptions::new(
        point(0.0, 40.0),
        EXACT_SIZE,
        TextShapeDirection::LeftToRight,
    );
    let output = [
        glyph(GLYPH_A, 0, ADVANCE_A as i32, 0),
        glyph(GLYPH_V, 1, ADVANCE_V as i32, 64),
        glyph(GLYPH_LOWER_A, 1, -32, 0),
    ];
    let run = ShapedTextRun::from_glyphs(font.clone(), "AV", options, &output).unwrap();
    drop(font);
    let glyphs = run.glyphs().to_vec();
    assert_eq!(glyphs[0].byte_end, 1);
    assert_eq!(
        (glyphs[1].byte_end, glyphs[2].byte_end),
        (2, 2),
        "repeated clusters end alike"
    );
    assert_eq!(
        glyphs[1].baseline.y(),
        40.0 - exact(64.0),
        "upward offsets point up"
    );
    assert!(glyphs[1].source.unsafe_to_break && glyphs[2].source.unsafe_to_break);
    let advance = run.advance();
    assert_eq!(
        advance,
        [exact(ADVANCE_A + ADVANCE_V - 32.0), 0.0],
        "signed sum"
    );

    let moved = run.reposition(point(-8.0, 0.0)).unwrap();
    for (before, after) in glyphs.iter().zip(moved.glyphs()) {
        assert_eq!(after.source, before.source, "raw engine values are kept");
        assert_eq!(after.baseline.x(), before.baseline.x() - 8.0);
        assert_eq!(after.baseline.y(), before.baseline.y() - 40.0);
    }
    assert_eq!(moved.advance(), advance);
    let refused = moved.reposition(point(MAX_PATH_COORDINATE, 0.0));
    assert!(refused.is_err(), "an unrepresentable origin is refused");
    assert!(
        weak.upgrade().is_none(),
        "the consumed shaped run released the font"
    );

    // Malformed output publishes nothing and keeps no font handle.
    let font = dejavu();
    let backwards = [glyph(GLYPH_V, 1, 0, 0), glyph(GLYPH_A, 0, 0, 0)];
    let rejected = ShapedTextRun::from_glyphs(font.clone(), "AV", options, &backwards);
    assert!(matches!(rejected, Err(TextRunError::InvalidShapedOutput)));
    let inside = [glyph(GLYPH_A, 1, 0, 0)];
    assert!(ShapedTextRun::from_glyphs(font.clone(), "é", options, &inside).is_err());
    assert_eq!(Arc::strong_count(&font), 1);
}

#[test]
fn engine_runs_keep_their_configuration_and_refuse_bad_features_before_shaping() {
    let font = dejavu();
    let mut configuration = TextShapingConfig::new(LATIN);
    configuration.features.push(TextShapeFeature {
        tag: *b"kern",
        value: 0,
        bytes: Some(0..2),
    });
    let options =
        ShapedTextRunOptions::new(point(0.0, 0.0), EXACT_SIZE, TextShapeDirection::LeftToRight);
    let run = ShapedTextRun::from_text(font.clone(), "AVA", options, &configuration).unwrap();
    assert_eq!(run.shaping_configuration(), Some(&configuration));
    assert_eq!(run.text(), "AVA");
    let ids: Vec<u16> = run
        .glyphs()
        .iter()
        .map(|glyph| glyph.source.glyph.value())
        .collect();
    assert_eq!(ids, [GLYPH_A, GLYPH_V, GLYPH_A]);
    let clusters: Vec<usize> = run
        .glyphs()
        .iter()
        .map(|glyph| glyph.source.byte_cluster)
        .collect();
    assert_eq!(clusters, [0, 1, 2], "monotone original byte clusters");
    assert_eq!(
        run.glyphs()[1].source.x_advance,
        ADVANCE_V as i32,
        "kerning disabled on the first pair keeps the raw advance"
    );
    configuration.features.clear();
    assert_ne!(
        run.shaping_configuration(),
        Some(&configuration),
        "the run owns a copy"
    );

    for (tag, bytes) in [
        (*b"ke\0n", None),
        (*b"kern", Some(2..1)),
        (*b"kern", Some(0..9)),
    ] {
        let mut bad = TextShapingConfig::new(LATIN);
        bad.features.push(TextShapeFeature {
            tag,
            value: 1,
            bytes: bytes.clone(),
        });
        let refused = ShapedTextRun::from_text(font.clone(), "AVA", options, &bad);
        assert!(
            matches!(refused, Err(TextRunError::ShapingConfiguration(_))),
            "{tag:?} {bytes:?}: {:?}",
            refused.err()
        );
    }
    let script = ShapedTextRun::from_text(
        font.clone(),
        "A",
        options,
        &TextShapingConfig::new(*b"L4tn"),
    );
    assert!(matches!(script, Err(TextRunError::ShapingConfiguration(_))));
    drop(run);
    assert_eq!(Arc::strong_count(&font), 1);
}
