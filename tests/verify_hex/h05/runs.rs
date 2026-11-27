//! Module: hex_toolkit.tests.verify_hex.h05.runs
//! Purpose: Prove scalar text runs (mapping, raw advances, kerning, repositioning, curves and
//! exact pixel fills) and shaped runs (admission, clusters, signed positions, engine output).
//! Created: 2026-11-18
//! Architecture: DejaVu Sans at size 64 makes one font unit 1/32 logical unit, so every
//! expected baseline is an exact binary value derived from the support constants. Fills are
//! rasterized by the CPU vector renderer with center coverage and checked pixel by pixel.

use crate::hex_h04_support::{scene, srgb};
use crate::hex_h05_support::{
    ADVANCE_A, ADVANCE_LOWER_A, ADVANCE_LOWER_L, ADVANCE_SPACE, ADVANCE_T, ADVANCE_V,
    DEJAVU_ASCENT, DEJAVU_DESCENT, EXACT_SIZE, GLYPH_A, GLYPH_LOWER_A, GLYPH_LOWER_L, GLYPH_SPACE,
    GLYPH_T, GLYPH_V, KERN_A_V, KERN_T_LOWER_A, LOWER_L_INK, dejavu, exact, point,
};
use hex_toolkit::font::GlyphId;
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::text_run::{
    MissingGlyphPolicy, ShapedGlyphInput, ShapedTextRun, ShapedTextRunOptions, TextKerningPolicy,
    TextRun, TextRunError, TextRunOptions, TextShapeDirection, TextShapingConfig,
};
use hex_toolkit::vector_cpu::render_vector_cpu;
use hex_toolkit::vector_path::{FlattenOptions, MAX_PATH_COORDINATE};
use hex_toolkit::vector_render::{VectorCoverage, VectorFill};

const LATIN: [u8; 4] = *b"Latn";
const BASELINE_X: f64 = 2.0;
const BASELINE_Y: f64 = 52.0;
const INK: RgbaPixel = RgbaPixel::BLACK;
const PAPER: RgbaPixel = RgbaPixel::WHITE;

fn options(kerning: TextKerningPolicy) -> TextRunOptions {
    TextRunOptions {
        kerning,
        ..TextRunOptions::new(point(BASELINE_X, BASELINE_Y), EXACT_SIZE)
    }
}

fn render(width: u32, height: u32, fills: &[VectorFill]) -> CpuSurface {
    render_vector_cpu(&scene(width, height, PAPER, VectorCoverage::Center, fills)).unwrap()
}

/// Columns covered by center sampling of a horizontal span [left, right).
fn covered(left: f64, right: f64, width: u32) -> Vec<u32> {
    (0..width)
        .filter(|column| {
            let center = f64::from(*column) + 0.5;
            center > left && center < right
        })
        .collect()
}

fn ink_columns(surface: &CpuSurface, row: u32) -> Vec<u32> {
    (0..surface.dimensions().width())
        .filter(|column| surface.pixel(*column, row) == Some(INK))
        .collect()
}

fn ink_rows(surface: &CpuSurface, column: u32) -> Vec<u32> {
    (0..surface.dimensions().height())
        .filter(|row| surface.pixel(column, *row) == Some(INK))
        .collect()
}

fn shaped_input(glyph: u16, byte_cluster: usize, x_advance: i32) -> ShapedGlyphInput {
    ShapedGlyphInput {
        glyph: GlyphId::new(glyph),
        byte_cluster,
        x_advance,
        y_advance: 0,
        x_offset: 0,
        y_offset: 0,
        unsafe_to_break: false,
    }
}

#[test]
fn scalar_runs_map_cmap_glyphs_with_raw_advances_and_original_byte_spans() {
    let font = dejavu();
    let run =
        TextRun::from_text(font.clone(), "Ta é", options(TextKerningPolicy::Disabled)).unwrap();
    let glyphs = run.glyphs();
    let ids: Vec<u16> = glyphs.iter().map(|glyph| glyph.glyph.value()).collect();
    assert_eq!(ids, [GLYPH_T, GLYPH_LOWER_A, GLYPH_SPACE, 171]);
    let spans: Vec<_> = glyphs
        .iter()
        .map(|glyph| (glyph.byte_start, glyph.byte_end))
        .collect();
    assert_eq!(
        spans,
        [(0, 1), (1, 2), (2, 3), (3, 5)],
        "é keeps its two-byte span"
    );
    let pens: Vec<f64> = glyphs.iter().map(|glyph| glyph.baseline.x()).collect();
    let mut expected = BASELINE_X;
    let mut expected_pens = Vec::new();
    for advance in [ADVANCE_T, ADVANCE_LOWER_A, ADVANCE_SPACE] {
        expected_pens.push(expected);
        expected += exact(advance);
    }
    expected_pens.push(expected);
    assert_eq!(
        pens, expected_pens,
        "raw unhinted advances accumulate exactly"
    );
    assert!(glyphs.iter().all(|glyph| glyph.baseline.y() == BASELINE_Y));
    assert!(
        glyphs
            .iter()
            .all(|glyph| glyph.kerning_before == 0.0 && !glyph.substituted)
    );
    assert_eq!(
        run.advance(),
        exact(ADVANCE_T + ADVANCE_LOWER_A + ADVANCE_SPACE + 1260.0)
    );
    let metrics = run.line_metrics();
    assert_eq!(metrics.ascent, exact(f64::from(DEJAVU_ASCENT)));
    assert_eq!(
        metrics.descent,
        exact(f64::from(DEJAVU_DESCENT)),
        "signed descent kept"
    );
    assert_eq!(metrics.line_gap, 0.0);
    assert_eq!(metrics.baseline_stride, metrics.ascent - metrics.descent);
    assert_eq!(run.text(), "Ta é");

    // Controls and unmapped scalars refuse with original byte offsets; Notdef substitutes.
    let error = TextRun::from_text(font.clone(), "ab\tc", options(TextKerningPolicy::Disabled));
    assert!(matches!(
        error,
        Err(TextRunError::ControlCharacter {
            byte_offset: 2,
            character: '\t'
        })
    ));
    let error = TextRun::from_text(
        font.clone(),
        "é\u{e000}",
        options(TextKerningPolicy::Disabled),
    );
    assert!(matches!(
        error,
        Err(TextRunError::MissingGlyph {
            byte_offset: 2,
            character: '\u{e000}'
        })
    ));
    let notdef = TextRun::from_text(
        font.clone(),
        "\u{e000}A",
        TextRunOptions {
            missing_glyphs: MissingGlyphPolicy::Notdef,
            ..options(TextKerningPolicy::Disabled)
        },
    )
    .unwrap();
    assert_eq!(notdef.glyphs()[0].glyph, GlyphId::new(0));
    assert!(notdef.glyphs()[0].substituted);
    assert!(!notdef.glyphs()[1].substituted);
    let notdef_advance = f64::from(font.glyph_metrics(GlyphId::new(0)).unwrap().advance_width);
    assert_eq!(
        notdef.glyphs()[1].baseline.x(),
        BASELINE_X + exact(notdef_advance)
    );

    for size in [-1.0, f64::NAN, f64::INFINITY] {
        let refused = TextRun::from_text(
            font.clone(),
            "A",
            TextRunOptions::new(point(0.0, 0.0), size),
        );
        assert!(matches!(refused, Err(TextRunError::InvalidSize)));
    }
    let empty = TextRun::from_text(font, "", options(TextKerningPolicy::Disabled)).unwrap();
    assert!(empty.glyphs().is_empty());
    assert_eq!(empty.advance(), 0.0);
    assert_eq!(empty.ink_bounds().unwrap(), None);
}

#[test]
fn legacy_kerning_places_signed_pair_adjustments_before_the_right_glyph() {
    let font = dejavu();
    let kerned = TextRun::from_text(
        font.clone(),
        "AVTa",
        options(TextKerningPolicy::LegacyIfPresent),
    )
    .unwrap();
    let adjustments: Vec<f64> = kerned
        .glyphs()
        .iter()
        .map(|glyph| glyph.kerning_before)
        .collect();
    // A-V and T-a are pairs; V-T has none.
    assert_eq!(
        adjustments,
        [0.0, exact(KERN_A_V), 0.0, exact(KERN_T_LOWER_A)]
    );
    let pens: Vec<f64> = kerned
        .glyphs()
        .iter()
        .map(|glyph| glyph.baseline.x())
        .collect();
    let v = BASELINE_X + exact(ADVANCE_A + KERN_A_V);
    let t = v + exact(ADVANCE_V);
    let a = t + exact(ADVANCE_T + KERN_T_LOWER_A);
    assert_eq!(pens, [BASELINE_X, v, t, a]);
    let advances: Vec<f64> = kerned.glyphs().iter().map(|glyph| glyph.advance).collect();
    assert_eq!(
        advances,
        [
            exact(ADVANCE_A),
            exact(ADVANCE_V),
            exact(ADVANCE_T),
            exact(ADVANCE_LOWER_A)
        ],
        "advances stay raw; the pair is separate"
    );
    assert_eq!(
        kerned.advance(),
        exact(ADVANCE_A + ADVANCE_V + ADVANCE_T + ADVANCE_LOWER_A + KERN_A_V + KERN_T_LOWER_A)
    );
    let plain = TextRun::from_text(font, "AVTa", options(TextKerningPolicy::Disabled)).unwrap();
    assert!(
        plain
            .glyphs()
            .iter()
            .all(|glyph| glyph.kerning_before == 0.0)
    );
    assert_eq!(
        plain
            .glyphs()
            .iter()
            .map(|glyph| glyph.glyph.value())
            .collect::<Vec<_>>(),
        [GLYPH_A, GLYPH_V, GLYPH_T, GLYPH_LOWER_A],
        "kerning never reorders scalars"
    );
}

#[test]
fn repositioning_replays_retained_advances_and_pairs_at_the_new_baseline() {
    let font = dejavu();
    let run = TextRun::from_text(font, "AVa", options(TextKerningPolicy::LegacyIfPresent)).unwrap();
    let before: Vec<(f64, f64)> = run
        .glyphs()
        .iter()
        .map(|glyph| (glyph.baseline.x() - BASELINE_X, glyph.kerning_before))
        .collect();
    let advance = run.advance();
    let moved = run.reposition(point(-40.5, 7.25)).unwrap();
    let after: Vec<(f64, f64)> = moved
        .glyphs()
        .iter()
        .map(|glyph| (glyph.baseline.x() + 40.5, glyph.kerning_before))
        .collect();
    assert_eq!(
        after, before,
        "relative pens and pairs are replayed exactly"
    );
    assert!(
        moved
            .glyphs()
            .iter()
            .all(|glyph| glyph.baseline.y() == 7.25)
    );
    assert_eq!(moved.advance(), advance);
    assert_eq!(moved.options().baseline, point(-40.5, 7.25));
    assert_eq!(moved.text(), "AVa");
    // A baseline whose terminal pen leaves the path coordinate domain fails and consumes the run.
    let error = moved.reposition(point(MAX_PATH_COORDINATE, 0.0));
    assert!(matches!(error, Err(TextRunError::Path(_))));
}

#[test]
fn glyph_fills_paint_the_l_stem_to_exact_logical_and_physical_pixels() {
    let font = dejavu();
    let run = TextRun::from_text(font, "l l", options(TextKerningPolicy::Disabled)).unwrap();
    let color = srgb(INK);
    let fills = run.vector_fills(FlattenOptions::default(), color).unwrap();
    assert_eq!(fills.len(), 2, "the space has no ink and adds no fill");
    let bounds = run.ink_bounds().unwrap().unwrap();
    let [left, bottom, right, top] = LOWER_L_INK;
    let second = BASELINE_X + exact(ADVANCE_LOWER_L + ADVANCE_SPACE);
    assert_eq!(bounds.minimum().x(), BASELINE_X + exact(left));
    assert_eq!(bounds.maximum().x(), second + exact(right));
    assert_eq!(
        bounds.minimum().y(),
        BASELINE_Y - exact(top),
        "y is reflected"
    );
    assert_eq!(bounds.maximum().y(), BASELINE_Y - exact(bottom));

    let width = 64;
    let surface = render(width, 60, &fills);
    let mut expected = covered(BASELINE_X + exact(left), BASELINE_X + exact(right), width);
    expected.extend(covered(second + exact(left), second + exact(right), width));
    assert_eq!(expected, [8, 9, 10, 11, 12, 13, 46, 47, 48, 49, 50, 51]);
    for row in [4, 30, 51] {
        assert_eq!(ink_columns(&surface, row), expected, "row {row}");
    }
    let rows = ink_rows(&surface, 10);
    assert_eq!(
        (rows.first().copied(), rows.last().copied(), rows.len()),
        (Some(3), Some(51), 49),
        "ink spans y {}..{}",
        BASELINE_Y - exact(top),
        BASELINE_Y
    );

    // Physical fills scale baselines and curves once: x doubles, nothing is snapped.
    let scale = ScaleFactor::new(2, 1).unwrap();
    let physical = run
        .physical_vector_fills(scale, FlattenOptions::default(), color)
        .unwrap();
    let surface = render(2 * width, 120, &physical);
    let mut doubled = covered(
        2.0 * (BASELINE_X + exact(left)),
        2.0 * (BASELINE_X + exact(right)),
        2 * width,
    );
    doubled.extend(covered(
        2.0 * (second + exact(left)),
        2.0 * (second + exact(right)),
        2 * width,
    ));
    assert_eq!(ink_columns(&surface, 60), doubled);
    let rows = ink_rows(&surface, doubled[0]);
    assert_eq!(
        rows.first().copied(),
        Some(7),
        "2 * 3.375 = 6.75 -> first center 7.5"
    );
    assert_eq!(rows.last().copied(), Some(103));

    // Zero size keeps placements but produces no ink.
    let zero =
        TextRun::from_text(dejavu(), "ll", TextRunOptions::new(point(0.0, 0.0), 0.0)).unwrap();
    assert_eq!(zero.glyphs().len(), 2);
    assert!(
        zero.vector_fills(FlattenOptions::default(), color)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn shaped_output_admission_checks_glyphs_clusters_and_monotone_order() {
    let font = dejavu();
    let ltr = ShapedTextRunOptions::new(
        point(10.0, 40.0),
        EXACT_SIZE,
        TextShapeDirection::LeftToRight,
    );
    // A ligature-like repeated cluster: both glyphs start at byte 0 and end at the next start.
    let output = [
        shaped_input(GLYPH_A, 0, 1000),
        shaped_input(GLYPH_V, 0, 400),
        shaped_input(GLYPH_T, 3, 1251),
    ];
    let run = ShapedTextRun::from_glyphs(font.clone(), "aéb", ltr, &output).unwrap();
    let ends: Vec<usize> = run.glyphs().iter().map(|glyph| glyph.byte_end).collect();
    assert_eq!(
        ends,
        [3, 3, 4],
        "byte ends derive from the next distinct cluster start"
    );
    assert_eq!(run.advance_units(), [2651, 0]);
    let pens: Vec<f64> = run
        .glyphs()
        .iter()
        .map(|glyph| glyph.baseline.x())
        .collect();
    assert_eq!(pens, [10.0, 10.0 + exact(1000.0), 10.0 + exact(1400.0)]);

    // Signed offsets and vertical motion: y points up in font units, down on screen.
    let moved = [
        ShapedGlyphInput {
            x_offset: -64,
            y_offset: 320,
            ..shaped_input(GLYPH_A, 0, 1401)
        },
        ShapedGlyphInput {
            y_advance: -96,
            ..shaped_input(GLYPH_V, 1, 1401)
        },
        shaped_input(GLYPH_T, 2, 0),
    ];
    let run = ShapedTextRun::from_glyphs(font.clone(), "abc", ltr, &moved).unwrap();
    let points: Vec<(f64, f64)> = run
        .glyphs()
        .iter()
        .map(|glyph| (glyph.baseline.x(), glyph.baseline.y()))
        .collect();
    assert_eq!(
        points,
        [
            (10.0 - exact(64.0), 40.0 - exact(320.0)),
            (10.0 + exact(1401.0), 40.0),
            (10.0 + exact(2802.0), 40.0 + exact(96.0)),
        ]
    );
    assert_eq!(run.advance(), [exact(2802.0), exact(96.0)]);
    assert_eq!(run.glyph_advance(1), Some([exact(1401.0), exact(96.0)]));
    let replayed = run.reposition(point(0.0, 0.0)).unwrap();
    assert_eq!(replayed.glyphs()[2].baseline.y(), exact(96.0));

    // Refusals: descending clusters in LTR, a mid-scalar cluster, a foreign glyph, glyph zero.
    let refused = |text: &str, output: &[ShapedGlyphInput]| {
        ShapedTextRun::from_glyphs(font.clone(), text, ltr, output).err()
    };
    assert!(matches!(
        refused(
            "ab",
            &[shaped_input(GLYPH_A, 1, 0), shaped_input(GLYPH_V, 0, 0)]
        ),
        Some(TextRunError::InvalidShapedOutput)
    ));
    assert!(matches!(
        refused("é", &[shaped_input(GLYPH_A, 1, 0)]),
        Some(TextRunError::InvalidShapedOutput)
    ));
    assert!(matches!(
        refused("a", &[shaped_input(u16::MAX, 0, 0)]),
        Some(TextRunError::InvalidShapedOutput)
    ));
    assert!(matches!(
        refused("xy", &[shaped_input(GLYPH_A, 0, 0), shaped_input(0, 1, 0)]),
        Some(TextRunError::MissingGlyphCluster { byte_start: 1 })
    ));
    let rtl =
        ShapedTextRunOptions::new(point(0.0, 0.0), EXACT_SIZE, TextShapeDirection::RightToLeft);
    let reversed = [
        shaped_input(GLYPH_V, 1, 1401),
        shaped_input(GLYPH_A, 0, 1401),
    ];
    assert!(ShapedTextRun::from_glyphs(font, "ab", rtl, &reversed).is_ok());
}

#[test]
fn engine_shaping_applies_gpos_pairs_and_keeps_cluster_provenance() {
    let font = dejavu();
    let options = ShapedTextRunOptions::new(
        point(0.0, 30.0),
        EXACT_SIZE,
        TextShapeDirection::LeftToRight,
    );
    let config = TextShapingConfig::new(LATIN);
    let run = ShapedTextRun::from_text(font.clone(), "AVl", options, &config).unwrap();
    let glyphs: Vec<u16> = run
        .glyphs()
        .iter()
        .map(|glyph| glyph.source.glyph.value())
        .collect();
    assert_eq!(glyphs, [GLYPH_A, GLYPH_V, GLYPH_LOWER_L]);
    let clusters: Vec<(usize, usize)> = run
        .glyphs()
        .iter()
        .map(|glyph| (glyph.source.byte_cluster, glyph.byte_end))
        .collect();
    assert_eq!(clusters, [(0, 1), (1, 2), (2, 3)]);
    let advances: Vec<i32> = run
        .glyphs()
        .iter()
        .map(|glyph| glyph.source.x_advance)
        .collect();
    // GPOS kerning (enabled by default) shortens the A advance by the A-V pair.
    assert_eq!(advances, [1401 + KERN_A_V as i32, 1401, 569]);
    assert_eq!(
        run.advance_units(),
        [1401 + KERN_A_V as i64 + 1401 + 569, 0]
    );
    assert_eq!(run.shaping_configuration(), Some(&config));

    // Disabling the kern feature for the whole run restores raw advances.
    let mut unkerned = TextShapingConfig::new(LATIN);
    unkerned
        .features
        .push(hex_toolkit::text_run::TextShapeFeature {
            tag: *b"kern",
            value: 0,
            bytes: None,
        });
    let raw = ShapedTextRun::from_text(font.clone(), "AV", options, &unkerned).unwrap();
    let advances: Vec<i32> = raw
        .glyphs()
        .iter()
        .map(|glyph| glyph.source.x_advance)
        .collect();
    assert_eq!(advances, [1401, 1401]);

    // A missing scalar shapes to glyph zero, which the Reject policy refuses by cluster.
    let missing = ShapedTextRun::from_text(font.clone(), "a\u{e000}", options, &config);
    assert!(matches!(
        missing,
        Err(TextRunError::MissingGlyphCluster { byte_start: 1 })
    ));
    let bad_script =
        ShapedTextRun::from_text(font, "a", options, &TextShapingConfig::new(*b"L@tn"));
    assert!(
        bad_script.is_err(),
        "the script tag must be four ASCII letters"
    );
}
