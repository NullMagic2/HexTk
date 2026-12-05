//! Module: hex_toolkit.tests.verify_hex.fa.text
//! Purpose: Verify shaping boundaries and failures, shaped output admission limits, physical
//! curve scaling, whitespace wrapping and ellipsis feature boundaries, and multiline Label paint.
//! Created: 2026-12-02
//! Architecture: DejaVu Sans with the Latin script at size 64, where one font unit is exactly
//! 1/32 logical unit (h05 fixture values). Label paints use the h06b DejaVu 32 px style and are
//! rendered on the CPU; refusals are typed errors and leave the font's owners unchanged.

use crate::hex_h04_support::{scene, srgb};
use crate::hex_h05_support::{
    ADVANCE_A, ADVANCE_ELLIPSIS, ADVANCE_LOWER_L, ADVANCE_SPACE, ADVANCE_V, EXACT_SIZE, GLYPH_A,
    GLYPH_ELLIPSIS, GLYPH_V, KERN_A_V, LOWER_L_INK, dejavu, exact, point,
};
use crate::hex_h06b_support::{BLACK, LINE_HEIGHT, count, raster, rect, text_style};
use hex_toolkit::font::GlyphId;
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::text_layout::{
    ShapedTextLayout, ShapedTextLayoutOptions, ShapedTextWrapMode, TextEllipsisOptions,
    TextEllipsizeMode, TextLayoutError,
};
use hex_toolkit::text_run::{
    MissingGlyphPolicy, ShapedGlyphInput, ShapedTextRun, ShapedTextRunOptions, TextRun,
    TextRunError, TextRunOptions, TextShapeDirection, TextShapeFeature, TextShapingConfig,
};
use hex_toolkit::vector_cpu::render_vector_cpu;
use hex_toolkit::vector_path::{FlattenOptions, MAX_PATH_COORDINATE};
use hex_toolkit::vector_render::{VectorCoverage, VectorFill};
use hex_toolkit::widget::{Label, LabelWrapMode};
use hex_toolkit::widget_paint::WidgetPaintSnapshot;
use std::sync::Arc;

const LATIN: [u8; 4] = *b"Latn";
const LTR: TextShapeDirection = TextShapeDirection::LeftToRight;
const INK: RgbaPixel = RgbaPixel::BLACK;
const BASELINE: (f64, f64) = (2.0, 52.0);

fn shaped_options() -> ShapedTextRunOptions {
    ShapedTextRunOptions::new(point(0.0, 30.0), EXACT_SIZE, LTR)
}

fn latin() -> TextShapingConfig {
    TextShapingConfig::new(LATIN)
}

fn glyph(id: u16, cluster: usize, advance: i32) -> ShapedGlyphInput {
    ShapedGlyphInput {
        glyph: GlyphId::new(id),
        byte_cluster: cluster,
        x_advance: advance,
        y_advance: 0,
        x_offset: 0,
        y_offset: 0,
        unsafe_to_break: false,
    }
}

fn feature(tag: [u8; 4], value: u32, bytes: Option<std::ops::Range<usize>>) -> TextShapeFeature {
    TextShapeFeature { tag, value, bytes }
}

fn advances(run: &ShapedTextRun) -> Vec<i32> {
    run.glyphs()
        .iter()
        .map(|glyph| glyph.source.x_advance)
        .collect()
}

fn layout_options(width: f64, wrap: ShapedTextWrapMode) -> ShapedTextLayoutOptions {
    ShapedTextLayoutOptions {
        wrap,
        ..ShapedTextLayoutOptions::new(point(0.0, 0.0), width, EXACT_SIZE, LTR)
    }
}

fn render(width: u32, height: u32, fills: &[VectorFill]) -> CpuSurface {
    render_vector_cpu(&scene(
        width,
        height,
        RgbaPixel::WHITE,
        VectorCoverage::Center,
        fills,
    ))
    .unwrap()
}

/// Columns whose pixel centers fall strictly inside [left, right).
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

#[test]
fn engine_shaping_admits_empty_text_and_refuses_malformed_configuration_before_output() {
    let font = dejavu();
    let empty = ShapedTextRun::from_text(font.clone(), "", shaped_options(), &latin()).unwrap();
    assert!(empty.glyphs().is_empty());
    assert_eq!(empty.advance_units(), [0, 0]);
    let mut language = latin();
    language.language = Some("en-US".into());
    assert!(ShapedTextRun::from_text(font.clone(), "AV", shaped_options(), &language).is_ok());
    let owners = Arc::strong_count(&font);
    let mut refused = Vec::new();
    language.language = Some("en US".into());
    refused.push(("language", language));
    let mut tag = latin();
    tag.features.push(feature(*b"ke\x01n", 0, None));
    refused.push(("feature tag", tag));
    let mut inverted = latin();
    inverted.features.push(feature(*b"kern", 0, Some(2..1)));
    refused.push(("inverted range", inverted));
    let mut outside = latin();
    outside.features.push(feature(*b"kern", 0, Some(0..3)));
    refused.push(("range past the text", outside));
    refused.push(("script", TextShapingConfig::new(*b"La1n")));
    for (name, configuration) in refused {
        assert!(
            matches!(
                ShapedTextRun::from_text(font.clone(), "AV", shaped_options(), &configuration),
                Err(TextRunError::ShapingConfiguration(_))
            ),
            "{name}"
        );
    }
    let mut middle = latin();
    middle.features.push(feature(*b"kern", 0, Some(0..1)));
    assert!(
        matches!(
            ShapedTextRun::from_text(font.clone(), "\u{e9}V", shaped_options(), &middle),
            Err(TextRunError::ShapingConfiguration(_))
        ),
        "a range ending inside a scalar"
    );
    assert_eq!(
        Arc::strong_count(&font),
        owners,
        "refusals retain no font owner"
    );
    let mut empty_range = latin();
    empty_range.features.push(feature(*b"kern", 0, Some(1..1)));
    let kept = ShapedTextRun::from_text(font, "AV", shaped_options(), &empty_range).unwrap();
    assert_eq!(
        advances(&kept),
        [ADVANCE_A as i32 + KERN_A_V as i32, ADVANCE_V as i32],
        "an empty feature range disables nothing"
    );
}

#[test]
fn shaping_failures_publish_nothing_and_leave_font_and_configuration_reusable() {
    let font = dejavu();
    let configuration = latin();
    let owners = Arc::strong_count(&font);
    let failures = [
        ("control", "A\u{7}V"),
        ("missing glyph", "A\u{e000}"),
        ("line feed", "A\nV"),
    ];
    for (name, text) in failures {
        let result = ShapedTextRun::from_text(font.clone(), text, shaped_options(), &configuration);
        match (name, result) {
            ("control", Err(TextRunError::ControlCharacter { byte_offset, .. })) => {
                assert_eq!(byte_offset, 1)
            }
            ("missing glyph", Err(TextRunError::MissingGlyphCluster { byte_start })) => {
                assert_eq!(byte_start, 1)
            }
            ("line feed", Err(TextRunError::ControlCharacter { byte_offset, .. })) => {
                assert_eq!(byte_offset, 1)
            }
            (name, other) => panic!("{name}: {:?}", other.map(|run| run.glyphs().len())),
        }
    }
    let mut size = shaped_options();
    size.font_size = f64::NAN;
    assert!(matches!(
        ShapedTextRun::from_text(font.clone(), "AV", size, &configuration),
        Err(TextRunError::InvalidSize)
    ));
    assert_eq!(Arc::strong_count(&font), owners, "no partial run survives");
    let run =
        ShapedTextRun::from_text(font.clone(), "AV", shaped_options(), &configuration).unwrap();
    assert_eq!(
        advances(&run),
        [ADVANCE_A as i32 + KERN_A_V as i32, ADVANCE_V as i32],
        "the next shaping after failures is complete and kerned"
    );
    assert_eq!(run.shaping_configuration(), Some(&configuration));
    let mut notdef = shaped_options();
    notdef.missing_glyphs = MissingGlyphPolicy::Notdef;
    let kept = ShapedTextRun::from_text(font.clone(), "A\u{e000}", notdef, &configuration).unwrap();
    assert_eq!(
        kept.glyphs()[1].source.glyph.value(),
        0,
        "Notdef keeps glyph zero"
    );
    drop((run, kept));
    assert_eq!(Arc::strong_count(&font), owners);
}

#[test]
fn shaped_output_admission_refuses_out_of_text_clusters_and_unrepresentable_pens() {
    let font = dejavu();
    let options = shaped_options();
    let accepted = |text: &str, output: &[ShapedGlyphInput]| {
        ShapedTextRun::from_glyphs(font.clone(), text, options, output)
    };
    assert!(
        accepted("", &[]).unwrap().glyphs().is_empty(),
        "empty output for empty text"
    );
    assert!(matches!(
        accepted("", &[glyph(GLYPH_A, 0, 0)]),
        Err(TextRunError::InvalidShapedOutput)
    ));
    assert!(matches!(
        accepted("ab", &[glyph(GLYPH_A, 2, 0)]),
        Err(TextRunError::InvalidShapedOutput)
    ));
    let negative = accepted("AV", &[glyph(GLYPH_A, 0, -1401), glyph(GLYPH_V, 1, -1401)]).unwrap();
    assert_eq!(
        negative.advance_units(),
        [-2802, 0],
        "signed advances stay signed"
    );
    assert_eq!(
        negative.glyphs()[1].baseline.x(),
        -exact(1401.0),
        "a negative advance moves the pen backward"
    );
    let ends: Vec<usize> = accepted(
        "AVl",
        &[
            glyph(GLYPH_A, 0, 1),
            glyph(GLYPH_V, 0, 1),
            glyph(GLYPH_A, 2, 1),
        ],
    )
    .unwrap()
    .glyphs()
    .iter()
    .map(|glyph| glyph.byte_end)
    .collect();
    assert_eq!(
        ends,
        [2, 2, 3],
        "a repeated cluster ends at the next distinct start"
    );
    let mut huge = options;
    huge.font_size = 1.0e9;
    let far = [glyph(GLYPH_A, 0, i32::MAX), glyph(GLYPH_V, 1, 0)];
    assert!(
        (1.0e9 / 2048.0) * f64::from(i32::MAX) > MAX_PATH_COORDINATE,
        "the scenario pen lies beyond the path domain"
    );
    assert!(matches!(
        ShapedTextRun::from_glyphs(font.clone(), "AV", huge, &far),
        Err(TextRunError::Path(_))
    ));
    let mut zero = options;
    zero.missing_glyphs = MissingGlyphPolicy::Notdef;
    let notdef = ShapedTextRun::from_glyphs(font, "A", zero, &[glyph(0, 0, 10)]).unwrap();
    assert_eq!(notdef.glyphs()[0].source.glyph.value(), 0);
}

#[test]
fn physical_curves_scale_once_by_rational_factors_and_refuse_out_of_domain_geometry() {
    let font = dejavu();
    let options = TextRunOptions::new(point(BASELINE.0, BASELINE.1), EXACT_SIZE);
    let run = TextRun::from_text(font.clone(), "l", options).unwrap();
    let color = srgb(INK);
    let flat = FlattenOptions::default();
    let identity = run
        .physical_vector_fills(ScaleFactor::new(4, 4).unwrap(), flat, color)
        .unwrap();
    assert_eq!(
        render(40, 60, &identity).pixels(),
        render(40, 60, &run.vector_fills(flat, color).unwrap()).pixels(),
        "a reduced 1/1 factor is the logical geometry"
    );
    let [left, _, right, _] = LOWER_L_INK;
    let ratio = 3.0 / 2.0;
    let fractional = run
        .physical_vector_fills(ScaleFactor::new(6, 4).unwrap(), flat, color)
        .unwrap();
    let surface = render(40, 90, &fractional);
    let expected = covered(
        ratio * (BASELINE.0 + exact(left)),
        ratio * (BASELINE.0 + exact(right)),
        40,
    );
    assert_eq!(
        expected,
        (12..=20).collect::<Vec<u32>>(),
        "12.05..20.67 physical: no vertex or grid snapping"
    );
    assert_eq!(ink_columns(&surface, 60), expected);
    let half = run
        .physical_vector_fills(ScaleFactor::new(1, 2).unwrap(), flat, color)
        .unwrap();
    let surface = render(20, 40, &half);
    assert_eq!(
        ink_columns(&surface, 20),
        covered(
            0.5 * (BASELINE.0 + exact(left)),
            0.5 * (BASELINE.0 + exact(right)),
            20
        ),
        "downscaling divides the logical geometry exactly once"
    );
    let distant = TextRun::from_text(
        font,
        "l",
        TextRunOptions::new(point(1.0e9, BASELINE.1), EXACT_SIZE),
    )
    .unwrap();
    assert!(
        matches!(
            distant.physical_vector_fills(ScaleFactor::new(2000, 1).unwrap(), flat, color),
            Err(_)
        ),
        "physical coordinates past the path domain are refused"
    );
    assert!(ScaleFactor::new(0, 1).is_err() && ScaleFactor::new(1, 0).is_err());
}

#[test]
fn whitespace_runs_are_consumed_at_breaks_but_never_displayed_past_the_width() {
    let plain = latin();
    let kerned = exact(ADVANCE_A + KERN_A_V + ADVANCE_V);
    let space = exact(ADVANCE_SPACE);
    let width = kerned + space + 1.0;
    let layout = ShapedTextLayout::from_text(
        dejavu(),
        "AV  AV",
        layout_options(width, ShapedTextWrapMode::Word),
        &plain,
    )
    .unwrap();
    let lines: Vec<_> = layout
        .lines()
        .iter()
        .map(|line| (line.source_range(), line.width()))
        .collect();
    assert_eq!(
        lines,
        [(0..4, kerned + space), (4..6, kerned)],
        "the break consumes both spaces but omits only the final one from display"
    );
    assert!(
        matches!(
            ShapedTextLayout::from_text(
                dejavu(),
                "AV  AV",
                layout_options(kerned + 1.0, ShapedTextWrapMode::Word),
                &plain,
            ),
            Err(TextLayoutError::LineTooWide)
        ),
        "a displayed inner space still counts against the strict width"
    );
    let exact_fit = ShapedTextLayout::from_text(
        dejavu(),
        "AV AV",
        layout_options(kerned, ShapedTextWrapMode::Word),
        &plain,
    )
    .unwrap();
    assert_eq!(
        exact_fit.lines().len(),
        2,
        "a line exactly at the width fits; the space never forces overflow"
    );
    assert_eq!(exact_fit.lines()[0].width(), kerned);
    let blank = ShapedTextLayout::from_text(
        dejavu(),
        "",
        layout_options(width, ShapedTextWrapMode::Word),
        &plain,
    )
    .unwrap();
    assert_eq!(blank.lines().len(), 1, "empty text keeps one empty line");
    assert_eq!(blank.lines()[0].source_range(), 0..0);
    let unwrapped = ShapedTextLayout::from_text(
        dejavu(),
        "AV  AV",
        layout_options(width, ShapedTextWrapMode::None),
        &plain,
    );
    assert!(
        unwrapped.is_err(),
        "without wrapping the strict width refuses"
    );
}

#[test]
fn ellipsis_feature_overrides_cover_the_marker_or_nothing_and_refuse_foreign_ranges() {
    let width = exact(ADVANCE_A + ADVANCE_V + ADVANCE_ELLIPSIS) + 1.0;
    let ellipsized = |configuration: &TextShapingConfig| {
        ShapedTextLayout::from_text_ellipsized(
            dejavu(),
            "AVAVAVAV",
            layout_options(width, ShapedTextWrapMode::None),
            configuration,
            TextEllipsisOptions {
                mode: TextEllipsizeMode::End,
                maximum_lines_per_paragraph: None,
            },
        )
    };
    let mut whole = latin();
    whole.features.push(feature(*b"kern", 0, None));
    let layout = ellipsized(&whole).unwrap();
    let line = &layout.lines()[0];
    let ids: Vec<u16> = line
        .run()
        .glyphs()
        .iter()
        .map(|glyph| glyph.source.glyph.value())
        .collect();
    assert_eq!(ids, [GLYPH_A, GLYPH_V, GLYPH_ELLIPSIS]);
    assert_eq!(
        advances(line.run()),
        [ADVANCE_A as i32, ADVANCE_V as i32, ADVANCE_ELLIPSIS as i32],
        "a whole-run override reaches the retained prefix and the marker"
    );
    assert_eq!(line.ellipsis().unwrap().omitted, 2..8);
    let mut empty = latin();
    empty.features.push(feature(*b"kern", 0, Some(4..4)));
    let plain = ellipsized(&latin()).unwrap();
    let with_empty = ellipsized(&empty).unwrap();
    assert_eq!(
        with_empty.lines()[0].ellipsis(),
        plain.lines()[0].ellipsis(),
        "an empty override stays empty and changes nothing"
    );
    let mut foreign = latin();
    foreign.features.push(feature(*b"kern", 0, Some(0..9)));
    assert!(ellipsized(&foreign).is_err(), "a range past the document");
    let mut bad_tag = latin();
    bad_tag.features.push(feature(*b"k\x7fen", 0, None));
    assert!(ellipsized(&bad_tag).is_err());
}

fn label(text: &str) -> Label {
    let label = Label::new(text);
    label.widget().set_visible(true).unwrap();
    label.set_xalign(0.0).unwrap();
    label.set_yalign(0.0).unwrap();
    label
}

fn paint_label(label: &Label, width: u32) -> hex_toolkit::widget_paint::WidgetPaint {
    WidgetPaintSnapshot::capture_label(label, rect(0, 0, width, 200))
        .unwrap()
        .paint_wrapped(
            dejavu(),
            text_style(BLACK),
            FlattenOptions::default(),
            hex_toolkit::text_layout::TextWrapMode::None,
            0.0,
        )
        .unwrap()
}

#[test]
fn multiline_and_wrapped_label_paint_keeps_original_byte_lines_and_glyph_fills() {
    let single = paint_label(&label("ll"), 200);
    assert!(single.text_run().is_some(), "one line exposes its run");
    let lines = label("ll\r\nll");
    let paint = paint_label(&lines, 200);
    assert!(
        paint.text_run().is_none(),
        "multiline paint has no single run"
    );
    let layout = paint.text_layout().unwrap();
    let spans: Vec<_> = layout
        .lines()
        .iter()
        .map(|line| (line.source_range(), line.hard_break_range()))
        .collect();
    assert_eq!(spans, [(0..2, Some(2..4)), (4..6, None)]);
    let baselines: Vec<f64> = layout
        .lines()
        .iter()
        .map(|line| line.run().options().baseline.y())
        .collect();
    assert_eq!(
        baselines[1] - baselines[0],
        LINE_HEIGHT,
        "one DejaVu line apart"
    );
    assert_eq!(
        paint.fills().len(),
        2 * single.fills().len(),
        "each line paints its own glyph fills"
    );
    let surface = raster(&paint, 200, 200);
    assert!(count(&surface, BLACK) > count(&raster(&single, 200, 200), BLACK));

    let wrapped = label("ll ll");
    wrapped.set_line_wrap(true).unwrap();
    wrapped.set_line_wrap_mode(LabelWrapMode::Word).unwrap();
    let narrow = (2.0 * ADVANCE_LOWER_L / 64.0).ceil() as u32 + 4;
    let paint = paint_label(&wrapped, narrow);
    let ranges: Vec<_> = paint
        .text_layout()
        .unwrap()
        .lines()
        .iter()
        .map(|line| line.source_range())
        .collect();
    assert_eq!(
        ranges,
        [0..3, 3..5],
        "the opted-in Label wraps at the space"
    );
    let unwrapped = label("ll ll");
    assert_eq!(
        paint_label(&unwrapped, narrow)
            .text_layout()
            .unwrap()
            .lines()
            .len(),
        1,
        "without the Label opt-in the paint keeps one line"
    );
}

#[test]
fn label_paint_refuses_bad_spacing_and_survives_its_source() {
    let source = label("ll\nll");
    let snapshot = WidgetPaintSnapshot::capture_label(&source, rect(0, 0, 200, 200)).unwrap();
    for spacing in [f64::NAN, f64::INFINITY] {
        assert!(
            snapshot
                .clone()
                .paint_wrapped(
                    dejavu(),
                    text_style(BLACK),
                    FlattenOptions::default(),
                    hex_toolkit::text_layout::TextWrapMode::None,
                    spacing,
                )
                .is_err(),
            "line spacing {spacing}"
        );
    }
    let empty = paint_label(&label(""), 200);
    assert!(empty.text_layout().is_none() && empty.fills().is_empty());
    let spaced = snapshot
        .clone()
        .paint_wrapped(
            dejavu(),
            text_style(BLACK),
            FlattenOptions::default(),
            hex_toolkit::text_layout::TextWrapMode::None,
            5.0,
        )
        .unwrap();
    let baselines: Vec<f64> = spaced
        .text_layout()
        .unwrap()
        .lines()
        .iter()
        .map(|line| line.run().options().baseline.y())
        .collect();
    assert_eq!(baselines[1] - baselines[0], LINE_HEIGHT + 5.0);
    let before = raster(&paint_label(&source, 200), 200, 200)
        .pixels()
        .to_vec();
    source.set_text("x").unwrap();
    source.widget().destroy();
    drop(source);
    let after = snapshot
        .paint_wrapped(
            dejavu(),
            text_style(BLACK),
            FlattenOptions::default(),
            hex_toolkit::text_layout::TextWrapMode::None,
            0.0,
        )
        .unwrap();
    assert_eq!(
        after.text_layout().unwrap().lines().len(),
        2,
        "the owned snapshot keeps the captured text"
    );
    assert_eq!(raster(&after, 200, 200).pixels(), before.as_slice());
}
