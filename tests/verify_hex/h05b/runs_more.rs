//! Module: hex_toolkit.tests.verify_hex.h05b.runs_more
//! Purpose: Prove shaped run fills across repositioning, wrapped scalar layouts that reset the
//! first pair adjustment of every reused line, justification that leaves last lines alone, and
//! shaped mnemonic marks that refuse indices outside the retained text.
//! Created: 2026-11-24
//! Architecture: DejaVu Sans at size 64 gives exact binary placements; legacy kern A-V is -131
//! units (support constants), so a reset adjustment is visible on the first glyph of a line.

use crate::hex_h04_support::srgb;
use crate::hex_h05_support::{
    ADVANCE_A, ADVANCE_SPACE, ADVANCE_V, EXACT_SIZE, GLYPH_A, GLYPH_V, KERN_A_V, dejavu, exact,
    point,
};
use hex_toolkit::font::GlyphId;
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::text_layout::{
    ShapedTextLayout, ShapedTextLayoutOptions, TextLayout, TextLayoutError, TextLayoutOptions,
    TextUnderlineSource, TextWrapMode,
};
use hex_toolkit::text_run::{
    ShapedGlyphInput, ShapedTextRun, ShapedTextRunOptions, TextKerningPolicy, TextShapeDirection,
    TextShapingConfig,
};
use hex_toolkit::vector_path::FlattenOptions;
use hex_toolkit::vector_render::VectorClipRect;

const LATIN: [u8; 4] = *b"Latn";

fn input(glyph: u16, cluster: usize, advance: f64) -> ShapedGlyphInput {
    ShapedGlyphInput {
        glyph: GlyphId::new(glyph),
        byte_cluster: cluster,
        x_advance: advance as i32,
        y_advance: 0,
        x_offset: 0,
        y_offset: 0,
        unsafe_to_break: false,
    }
}

#[test]
fn shaped_run_fills_follow_repositioning_and_zero_size_has_no_ink() {
    let color = srgb(RgbaPixel::BLACK);
    let output = [input(GLYPH_A, 0, ADVANCE_A), input(GLYPH_V, 1, ADVANCE_V)];
    let options = ShapedTextRunOptions::new(
        point(0.0, 50.0),
        EXACT_SIZE,
        TextShapeDirection::LeftToRight,
    );
    let run = ShapedTextRun::from_glyphs(dejavu(), "AV", options, &output).unwrap();
    let fills = run.vector_fills(FlattenOptions::default(), color).unwrap();
    assert_eq!(fills.len(), 2, "one NonZero fill per inked glyph");
    let bounds = run.ink_bounds().unwrap().expect("inked");
    let moved = run.reposition(point(100.0, 50.0)).unwrap();
    let moved_bounds = moved.ink_bounds().unwrap().expect("inked");
    assert_eq!(moved_bounds.minimum().x(), bounds.minimum().x() + 100.0);
    assert_eq!(moved_bounds.maximum().y(), bounds.maximum().y());
    assert_eq!(
        moved
            .vector_fills(FlattenOptions::default(), color)
            .unwrap()
            .len(),
        2
    );

    let silent = ShapedTextRun::from_glyphs(
        dejavu(),
        "AV",
        ShapedTextRunOptions {
            font_size: 0.0,
            ..options
        },
        &output,
    )
    .unwrap();
    assert!(
        silent
            .vector_fills(FlattenOptions::default(), color)
            .unwrap()
            .is_empty()
    );
    assert!(
        ShapedTextRun::from_glyphs(
            dejavu(),
            "AV",
            ShapedTextRunOptions {
                font_size: -1.0,
                ..options
            },
            &output
        )
        .is_err()
    );
}

#[test]
fn wrapped_kerned_lines_reset_their_first_pair_and_last_lines_stay_unjustified() {
    let pair = exact(ADVANCE_A + KERN_A_V + ADVANCE_V);
    let layout = TextLayout::from_text(
        dejavu(),
        "AV VA",
        TextLayoutOptions {
            kerning: TextKerningPolicy::LegacyIfPresent,
            wrap: TextWrapMode::Word,
            ..TextLayoutOptions::new(
                point(0.0, 0.0),
                pair + exact(ADVANCE_SPACE) + 1.0,
                EXACT_SIZE,
            )
        },
    )
    .unwrap();
    assert_eq!(layout.lines().len(), 2);
    let second = layout.lines()[1].run();
    assert_eq!(second.text(), "VA");
    assert_eq!(
        second.glyphs()[0].kerning_before,
        0.0,
        "a new line has no predecessor"
    );
    assert_eq!(
        second.glyphs()[1].kerning_before,
        exact(KERN_A_V),
        "V-A keeps its pair"
    );
    assert_eq!(second.glyphs()[0].baseline.x(), 0.0);
    assert_eq!(second.advance(), pair, "exact replayed arithmetic");

    let configuration = TextShapingConfig::new(LATIN);
    let shaped = ShapedTextLayout::from_text(
        dejavu(),
        "AV AV",
        ShapedTextLayoutOptions::new(
            point(0.0, 0.0),
            2000.0,
            EXACT_SIZE,
            TextShapeDirection::LeftToRight,
        ),
        &configuration,
    )
    .unwrap();
    let before: Vec<f64> = shaped.lines().iter().map(|line| line.width()).collect();
    let justified = shaped.justified().unwrap();
    let after: Vec<f64> = justified.lines().iter().map(|line| line.width()).collect();
    assert_eq!(after, before, "a single (last) line is never stretched");
    let refused = justified.mnemonic_underlines(
        &[5],
        TextUnderlineSource::Font,
        VectorClipRect::new(0.0, 0.0, 100.0, 100.0).unwrap(),
        FlattenOptions::default(),
        srgb(RgbaPixel::BLACK),
    );
    assert!(matches!(
        refused,
        Err(TextLayoutError::InvalidUnderlineMark { scalar_index: 5 })
    ));
}
