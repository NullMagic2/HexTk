//! Module: hex_toolkit.tests.verify_hex.h06b.text
//! Purpose: Prove shaped and scalar caption paint of Labels, Buttons and Entries: distinct run
//! accessors, wrapping provenance, ellipsis, alignment, placeholders, frames and progress.
//! Created: 2026-11-24
//! Architecture: Real widgets are captured and painted with DejaVu Sans at 32 px, where one
//! font unit is 1/64 px; GPOS kerning shortens A before V by 131 units. Expected positions
//! follow from font-unit advances; rendered rows check where ink and fills land.

use crate::hex_h05_support::{ADVANCE_A, ADVANCE_LOWER_L, ADVANCE_SPACE, ADVANCE_V, KERN_A_V};
use crate::hex_h06b_support::{
    BLACK, BLUE, GRAY, GREEN, LINE_HEIGHT, RED, TEXT_SIZE, UNITS_PER_PIXEL, WHITE, columns, count,
    dejavu, pixel, raster, raster_batch, rect, row_columns, srgb, text_style, uniform_style,
};
use hex_toolkit::entry::{Entry, EntryDisplayKind, EntryError, EntryProgressLayout};
use hex_toolkit::text_layout::{ShapedTextWrapMode, TextEllipsizeMode};
use hex_toolkit::text_run::{TextShapeDirection, TextShapeFeature, TextShapingConfig};
use hex_toolkit::vector_path::FlattenOptions;
use hex_toolkit::vector_render::VectorClipRect;
use hex_toolkit::vector_transform::VectorTransform;
use hex_toolkit::widget::{Button, Label, LabelWrapMode};
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use hex_toolkit::widget_paint::{
    WidgetMnemonicPolicy, WidgetPaintAlignment, WidgetPaintBatch, WidgetPaintError,
    WidgetPaintSnapshot,
};

const LATIN: [u8; 4] = *b"Latn";

fn flat() -> FlattenOptions {
    FlattenOptions::default()
}

fn px(units: f64) -> f64 {
    units / UNITS_PER_PIXEL
}

fn latin() -> TextShapingConfig {
    TextShapingConfig::new(LATIN)
}

fn shown_label(text: &str) -> Label {
    let label = Label::new(text);
    label.widget().set_visible(true).unwrap();
    label.set_xalign(0.0).unwrap();
    label.set_yalign(0.0).unwrap();
    label
}

fn ltr() -> TextShapeDirection {
    TextShapeDirection::LeftToRight
}

/// Rightmost x of a color in the surface, if any.
fn right_edge(
    surface: &hex_toolkit::surface::CpuSurface,
    color: hex_toolkit::surface::RgbaPixel,
) -> Option<u32> {
    let height = surface.dimensions().height();
    (0..height)
        .filter_map(|y| row_columns(surface, y, color).last().copied())
        .max()
}

fn left_edge(
    surface: &hex_toolkit::surface::CpuSurface,
    color: hex_toolkit::surface::RgbaPixel,
) -> Option<u32> {
    let height = surface.dimensions().height();
    (0..height)
        .filter_map(|y| row_columns(surface, y, color).first().copied())
        .min()
}

#[test]
fn shaped_label_runs_stay_distinct_from_scalar_runs_and_outlive_the_label() {
    let label = shown_label("AV");
    let snapshot = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 200, 60)).unwrap();
    let style = text_style(BLACK);
    let scalar = snapshot.clone().paint(dejavu(), style, flat()).unwrap();
    assert!(scalar.text_run().is_some() && scalar.shaped_text_run().is_none());
    assert_eq!(scalar.text_run().unwrap().text(), "AV");
    let shaped = snapshot
        .clone()
        .paint_shaped(dejavu(), style, flat(), ltr(), &latin())
        .unwrap();
    assert!(
        shaped.text_run().is_none(),
        "shaped paint never substitutes a scalar run"
    );
    let run = shaped.shaped_text_run().expect("shaped run");
    assert_eq!(run.text(), "AV");
    let glyphs = run.glyphs();
    assert_eq!(glyphs.len(), 2);
    assert_eq!(
        glyphs[1].baseline.x() - glyphs[0].baseline.x(),
        px(ADVANCE_A + KERN_A_V),
        "GPOS kerning moves V by -131 units"
    );
    assert_eq!(
        (glyphs[0].byte_end, glyphs[1].byte_end),
        (1, 2),
        "cluster provenance"
    );
    assert_eq!(shaped.fills().len(), scalar.fills().len());
    let kerned = right_edge(&raster(&shaped, 200, 60), BLACK).unwrap();
    let plain = right_edge(&raster(&scalar, 200, 60), BLACK).unwrap();
    assert_eq!(plain - kerned, 2, "the kerned V ends about 2 px earlier");

    let mut bad = latin();
    bad.features.push(TextShapeFeature {
        tag: *b"kern",
        value: 0,
        bytes: Some(0..5),
    });
    assert!(
        snapshot
            .clone()
            .paint_shaped(dejavu(), style, flat(), ltr(), &bad)
            .is_err(),
        "a feature range past the caption refuses"
    );
    // Labels clip overflow to their frame, as GTK labels clip to their allocation.
    let narrow = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 200, 20))
        .unwrap()
        .paint_shaped(dejavu(), style, flat(), ltr(), &latin())
        .unwrap();
    let frame = Some(VectorClipRect::from_rect(rect(0, 0, 200, 20)).unwrap());
    assert!(narrow.clips().unwrap().iter().all(|clip| *clip == frame));
    let clipped = raster(&narrow, 200, 60);
    assert!(
        row_columns(&clipped, 25, BLACK).is_empty(),
        "nothing below the frame"
    );
    assert!(!row_columns(&clipped, 15, BLACK).is_empty());
    let empty = WidgetPaintSnapshot::capture_label(&shown_label(""), rect(0, 0, 200, 60))
        .unwrap()
        .paint_shaped(dejavu(), style, flat(), ltr(), &bad)
        .expect("empty captions skip shaping, even with an unusable feature range");
    assert!(empty.fills().is_empty() && empty.shaped_text_run().is_none());

    label.widget().destroy();
    let late = snapshot
        .clone()
        .paint_shaped(dejavu(), style, flat(), ltr(), &latin())
        .unwrap();
    assert_eq!(
        raster(&late, 200, 60).pixels(),
        raster(&shaped, 200, 60).pixels(),
        "the capture owns its bytes after destroy"
    );
    let after = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 200, 60))
        .unwrap()
        .paint_shaped(dejavu(), style, flat(), ltr(), &latin())
        .unwrap();
    assert!(after.fills().is_empty(), "a destroyed label is not drawn");
}

#[test]
fn shaped_label_wrapping_keeps_source_bytes_and_feature_ranges_per_line() {
    let label = shown_label("AV AV");
    label.set_line_wrap(true).unwrap();
    label.set_line_wrap_mode(LabelWrapMode::Word).unwrap();
    let raw_pair = px(ADVANCE_A + ADVANCE_V);
    let kerned_pair = px(ADVANCE_A + KERN_A_V + ADVANCE_V);
    let width = (raw_pair + 2.0).ceil() as u32;
    let mut config = latin();
    config.features.push(TextShapeFeature {
        tag: *b"kern",
        value: 0,
        bytes: Some(3..5),
    });
    let style = text_style(BLACK);
    let snapshot = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, width, 80)).unwrap();
    let captured = snapshot.label().unwrap();
    assert!(captured.wrap);
    assert_eq!(captured.wrap_mode, LabelWrapMode::Word);
    let paint = snapshot
        .clone()
        .paint_shaped(dejavu(), style, flat(), ltr(), &config)
        .unwrap();
    let layout = paint.shaped_text_layout().expect("wrapped shaped layout");
    let lines: Vec<_> = layout
        .lines()
        .iter()
        .map(|line| (line.source_range(), line.width()))
        .collect();
    assert_eq!(
        lines,
        [(0..3, kerned_pair), (3..5, raw_pair)],
        "the second line keeps the document-byte feature that disables kerning"
    );
    assert_eq!(layout.lines()[1].glyph_source_range(0), Some(3..4));
    let surface = raster(&paint, width, 80);
    let second_row = (LINE_HEIGHT + 20.0) as u32;
    assert!(
        !row_columns(&surface, second_row, BLACK).is_empty(),
        "two painted lines"
    );
    let short = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, width, 60))
        .unwrap()
        .paint_shaped(dejavu(), style, flat(), ltr(), &config)
        .unwrap();
    assert_eq!(short.shaped_text_layout().unwrap().lines().len(), 2);
    let cut = raster(&short, width, 80);
    assert!(
        row_columns(&cut, 65, BLACK).is_empty(),
        "the second line is clipped at 60"
    );
    label.set_line_wrap(false).unwrap();
    let single = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, width, 80))
        .unwrap()
        .paint_shaped(dejavu(), style, flat(), ltr(), &config)
        .unwrap();
    assert_eq!(
        single.shaped_text_layout().unwrap().lines().len(),
        1,
        "an unwrapped label keeps one line"
    );
    let edge = right_edge(&raster(&single, width + 40, 80), BLACK).unwrap();
    assert!(edge < width, "and clips it at the frame ({edge})");
    assert_eq!(
        snapshot
            .paint_shaped_wrapped(
                dejavu(),
                style,
                flat(),
                ltr(),
                &config,
                ShapedTextWrapMode::None,
                0.0
            )
            .unwrap()
            .shaped_text_layout()
            .unwrap()
            .lines()
            .len(),
        2,
        "the stored label wrap overrides the caller's caption policy"
    );
    let caption = Button::new_with_label("AV AV");
    caption.widget().set_visible(true).unwrap();
    let mut start = style;
    start.horizontal = WidgetPaintAlignment::Start;
    let button = WidgetPaintSnapshot::capture_button(&caption, rect(0, 0, width, 80))
        .unwrap()
        .paint_shaped(dejavu(), start, flat(), ltr(), &config);
    assert!(
        matches!(button, Err(WidgetPaintError::TextOutsideBounds)),
        "label wrapping is not applied to other widgets"
    );
}

#[test]
fn label_ellipsis_shortens_scalar_and_shaped_captions_inside_the_allocation() {
    let text = "llllllllll";
    let label = shown_label(text);
    let full = px(10.0 * ADVANCE_LOWER_L);
    assert!(full > 60.0);
    let style = text_style(BLACK);
    let plain = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 60, 40))
        .unwrap()
        .paint(dejavu(), style, flat())
        .unwrap();
    let edge = right_edge(&raster(&plain, 100, 40), BLACK).unwrap();
    assert!(
        (52..60).contains(&edge),
        "without ellipsis an overwide label is clipped at its frame ({edge})"
    );
    label.set_ellipsize(TextEllipsizeMode::End).unwrap();
    let snapshot = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 60, 40)).unwrap();
    assert_eq!(snapshot.label().unwrap().ellipsize, TextEllipsizeMode::End);
    label.set_ellipsize(TextEllipsizeMode::None).unwrap();
    let scalar = snapshot.clone().paint(dejavu(), style, flat()).unwrap();
    let shaped = snapshot
        .clone()
        .paint_shaped(dejavu(), style, flat(), ltr(), &latin())
        .unwrap();
    for (name, paint) in [("scalar", &scalar), ("shaped", &shaped)] {
        let surface = raster(paint, 60, 40);
        let edge = right_edge(&surface, BLACK).expect("ink");
        assert!(edge < 60, "{name}: ink stays inside");
        assert!(
            edge > 40,
            "{name}: the ellipsis follows the kept glyphs near the end ({edge})"
        );
    }
    let layout = shaped.shaped_text_layout().unwrap();
    let line = &layout.lines()[0];
    assert!(
        line.ellipsis().is_some(),
        "the captured End policy ellipsized"
    );
    assert!(line.width() <= 60.0);
    label.set_ellipsize(TextEllipsizeMode::Start).unwrap();
    let start = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 60, 40))
        .unwrap()
        .paint_shaped(dejavu(), style, flat(), ltr(), &latin())
        .unwrap();
    let start_layout = start.shaped_text_layout().unwrap();
    assert!(start_layout.lines()[0].ellipsis().is_some());
    assert_eq!(
        start_layout.lines()[0].source_range().end,
        text.len(),
        "start ellipsis keeps the trailing bytes"
    );
    label.widget().destroy();
    assert_eq!(
        snapshot
            .paint_shaped(dejavu(), style, flat(), ltr(), &latin())
            .unwrap()
            .fills()
            .len(),
        shaped.fills().len()
    );
}

#[test]
fn label_captures_retain_raw_and_display_text_policy_after_source_changes() {
    let label = shown_label("_ll");
    label.set_use_underline(true).unwrap();
    label.set_xalign(1.0).unwrap();
    label.set_line_wrap(true).unwrap();
    label
        .set_line_wrap_mode(LabelWrapMode::WordCharacter)
        .unwrap();
    let snapshot = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 60, 40)).unwrap();
    let captured = snapshot.label().unwrap().clone();
    assert_eq!(captured.source, "_ll");
    assert_eq!(snapshot.display_text(), "ll");
    assert!(captured.use_underline);
    assert_eq!(captured.underline_positions, [0]);
    assert_eq!(captured.mnemonic, Some('l'));
    assert_eq!((captured.xalign, captured.wrap), (1.0, true));
    assert_eq!(captured.wrap_mode, LabelWrapMode::WordCharacter);
    label.set_text("other").unwrap();
    label.set_xalign(0.0).unwrap();
    label.widget().destroy();
    assert_eq!(snapshot.label().unwrap().source, "_ll");
    assert_eq!(snapshot.display_text(), "ll");
    let paint = snapshot.paint(dejavu(), text_style(BLACK), flat()).unwrap();
    let surface = raster(&paint, 60, 40);
    let width = px(2.0 * ADVANCE_LOWER_L);
    assert_eq!(
        left_edge(&surface, BLACK),
        Some(columns(60.0 - width, 60.0).start),
        "xalign 1 places the block, led by the visible mnemonic underline, at the right edge"
    );
    let rtl = shown_label("ll");
    let mirrored = WidgetPaintSnapshot::capture_label_with_direction(
        &rtl,
        rect(0, 0, 60, 40),
        WidgetLayoutDirection::RightToLeft,
    )
    .unwrap();
    assert_eq!(
        mirrored.label().unwrap().direction,
        WidgetLayoutDirection::RightToLeft
    );
    let surface = raster(
        &mirrored
            .paint_shaped(dejavu(), text_style(BLACK), flat(), ltr(), &latin())
            .unwrap(),
        60,
        40,
    );
    assert_eq!(
        left_edge(&surface, BLACK),
        Some(columns(60.0 - width + px(193.0), 60.0).start),
        "xalign 0 mirrors to the right in right-to-left shaped paint too"
    );
}

fn shown_entry(text: &str) -> Entry {
    let entry = Entry::new(text).unwrap();
    entry.widget().set_visible(true).unwrap();
    entry
}

#[test]
fn entry_placeholders_paint_in_the_caller_color_and_ellipsize_at_the_end() {
    let entry = shown_entry("");
    entry.set_placeholder_text(Some("ll")).unwrap();
    let snapshot = WidgetPaintSnapshot::capture_entry(&entry, rect(0, 0, 100, 40)).unwrap();
    assert_eq!(
        snapshot.entry().unwrap().kind,
        EntryDisplayKind::Placeholder
    );
    assert_eq!(snapshot.display_text(), "ll");
    let style = text_style(BLACK);
    let paint = snapshot
        .clone()
        .paint_entry(dejavu(), style, flat(), srgb(GRAY))
        .unwrap();
    let surface = raster(&paint, 100, 40);
    assert!(
        count(&surface, GRAY) > 0,
        "placeholder glyphs use the explicit color"
    );
    assert_eq!(count(&surface, BLACK), 0, "not the text color");
    let shaped = snapshot
        .clone()
        .paint_entry_shaped(dejavu(), style, flat(), srgb(GRAY), ltr(), &latin())
        .unwrap();
    assert!(shaped.shaped_text_run().is_some());
    assert_eq!(
        raster(&shaped, 100, 40).pixels(),
        surface.pixels(),
        "unkerned l glyphs place identically through both engines"
    );
    entry.set_placeholder_text(Some(&"l".repeat(40))).unwrap();
    let long = WidgetPaintSnapshot::capture_entry(&entry, rect(0, 0, 100, 40))
        .unwrap()
        .paint_entry(dejavu(), style, flat(), srgb(GRAY))
        .expect("an overwide placeholder ellipsizes at the end");
    let edge = right_edge(&raster(&long, 100, 40), GRAY).unwrap();
    assert!(edge < 100);
    entry.set_text(&"l".repeat(40)).unwrap();
    let text = WidgetPaintSnapshot::capture_entry(&entry, rect(0, 0, 100, 40))
        .unwrap()
        .paint_entry(dejavu(), style, flat(), srgb(GRAY))
        .expect("overwide entry text scrolls and clips like a GTK entry");
    let scrolled = raster(&text, 140, 40);
    assert_eq!(count(&scrolled, GRAY), 0, "real text uses the text color");
    let edge = right_edge(&scrolled, BLACK).unwrap();
    assert!(
        (90..100).contains(&edge),
        "clipped at the content edge ({edge})"
    );
    let label = WidgetPaintSnapshot::capture_label(&shown_label("l"), rect(0, 0, 100, 40))
        .unwrap()
        .paint_entry(dejavu(), style, flat(), srgb(GRAY));
    assert!(matches!(label, Err(WidgetPaintError::ExpectedEntry)));
    entry.widget().destroy();
    let late = snapshot
        .paint_entry(dejavu(), style, flat(), srgb(GRAY))
        .unwrap();
    assert_eq!(raster(&late, 100, 40).pixels(), surface.pixels());
}

#[test]
fn entry_policy_mirrors_alignment_and_frame_suppression_removes_the_border() {
    let entry = shown_entry("l");
    let style = uniform_style(WHITE, RED, BLACK, 2);
    let mut style = style;
    style.font_size = TEXT_SIZE;
    let framed = WidgetPaintSnapshot::capture_entry(&entry, rect(0, 0, 100, 44)).unwrap();
    assert!(framed.entry().unwrap().has_frame);
    let surface = raster(
        &framed
            .paint_entry(dejavu(), style, flat(), srgb(GRAY))
            .unwrap(),
        100,
        44,
    );
    assert_eq!(pixel(&surface, 0, 0), RED, "framed entries draw the border");
    let ink = left_edge(&surface, BLACK).unwrap();
    assert!(ink < 20, "xalign 0 starts at the left");
    entry.set_has_frame(false);
    let bare = WidgetPaintSnapshot::capture_entry(&entry, rect(0, 0, 100, 44)).unwrap();
    assert!(!bare.entry().unwrap().has_frame);
    let surface = raster(
        &bare
            .paint_entry(dejavu(), style, flat(), srgb(GRAY))
            .unwrap(),
        100,
        44,
    );
    assert_eq!(
        count(&surface, RED),
        0,
        "has-frame false suppresses the border"
    );
    let rtl = WidgetPaintSnapshot::capture_entry_with_context(
        &entry,
        rect(0, 0, 100, 44),
        false,
        WidgetLayoutDirection::RightToLeft,
    )
    .unwrap();
    assert_eq!(rtl.entry().unwrap().xalign, 0.0, "stored before mirroring");
    let surface = raster(
        &rtl.paint_entry(dejavu(), style, flat(), srgb(GRAY))
            .unwrap(),
        100,
        44,
    );
    assert!(
        left_edge(&surface, BLACK).unwrap() > 80,
        "mirrored to the right edge"
    );
    entry.set_alignment(0.5).unwrap();
    let centered = WidgetPaintSnapshot::capture_entry(&entry, rect(0, 0, 100, 44)).unwrap();
    let surface = raster(
        &centered
            .paint_entry(dejavu(), style, flat(), srgb(GRAY))
            .unwrap(),
        100,
        44,
    );
    let edge = left_edge(&surface, BLACK).unwrap();
    assert!(
        (45..=52).contains(&edge),
        "centered ink starts near the middle ({edge})"
    );
    entry.set_text("l\u{2028}l").unwrap();
    let separator = WidgetPaintSnapshot::capture_entry(&entry, rect(0, 0, 100, 44))
        .unwrap()
        .paint_entry(dejavu(), style, flat(), srgb(GRAY));
    assert!(matches!(
        separator,
        Err(WidgetPaintError::EntrySingleParagraphUnsupported)
    ));
}

fn progress_layout(direction: WidgetLayoutDirection) -> EntryProgressLayout {
    EntryProgressLayout {
        allocation: rect(0, 36, 100, 4),
        clip: rect(0, 36, 100, 4),
        minimum_width: 1,
        direction,
    }
}

#[test]
fn entry_progress_fills_precede_glyphs_and_keep_their_clip_through_transforms() {
    let entry = shown_entry("l");
    entry.set_progress_fraction(0.5).unwrap();
    let style = text_style(BLACK);
    let missing = WidgetPaintSnapshot::capture_entry(&entry, rect(0, 0, 100, 40))
        .unwrap()
        .paint_entry(dejavu(), style, flat(), srgb(GRAY));
    assert!(matches!(
        missing,
        Err(WidgetPaintError::EntryProgressGeometryRequired)
    ));
    let snapshot = WidgetPaintSnapshot::capture_entry_with_progress(
        &entry,
        rect(0, 0, 100, 40),
        false,
        WidgetLayoutDirection::LeftToRight,
        progress_layout(WidgetLayoutDirection::LeftToRight),
        srgb(GREEN),
    )
    .unwrap();
    let policy = snapshot.entry_progress_policy().unwrap();
    // One minimum pixel plus 99 * 0.5 = 49.5, rounded to even: 51 px.
    assert_eq!(policy.geometry().progress(), Some(rect(0, 36, 51, 4)));
    let paint = snapshot
        .clone()
        .paint_entry(dejavu(), style, flat(), srgb(GRAY))
        .unwrap();
    let surface = raster(&paint, 100, 40);
    assert_eq!(pixel(&surface, 10, 38), GREEN);
    assert_eq!(pixel(&surface, 60, 38), WHITE, "half of the gadget");
    let first_glyph = paint
        .fills()
        .iter()
        .position(|fill| fill.color == srgb(BLACK))
        .unwrap();
    let progress = paint
        .fills()
        .iter()
        .position(|fill| fill.color == srgb(GREEN))
        .unwrap();
    assert!(progress < first_glyph, "progress paints before the glyphs");
    let shaped = snapshot
        .clone()
        .paint_entry_shaped(dejavu(), style, flat(), srgb(GRAY), ltr(), &latin())
        .unwrap();
    assert_eq!(pixel(&raster(&shaped, 100, 40), 10, 38), GREEN);
    let mut batch = WidgetPaintBatch::new();
    batch
        .append_transformed_clipped(
            &paint,
            VectorTransform::translation(0.0, -10.0).unwrap(),
            VectorClipRect::new(0.0, 0.0, 100.0, 40.0).unwrap(),
        )
        .unwrap();
    let moved = raster_batch(&batch, 100, 40);
    assert_eq!(
        pixel(&moved, 10, 28),
        GREEN,
        "the intrinsic clip moves with the fill"
    );
    assert_eq!(pixel(&moved, 10, 38), WHITE);
    let rtl = WidgetPaintSnapshot::capture_entry_with_progress(
        &entry,
        rect(0, 0, 100, 40),
        false,
        WidgetLayoutDirection::LeftToRight,
        progress_layout(WidgetLayoutDirection::RightToLeft),
        srgb(GREEN),
    );
    assert!(matches!(
        rtl,
        Err(WidgetPaintError::Entry(EntryError::InvalidProgressGeometry))
    ));
    let mut outside = progress_layout(WidgetLayoutDirection::LeftToRight);
    outside.allocation = rect(0, 38, 100, 4);
    assert!(matches!(
        WidgetPaintSnapshot::capture_entry_with_progress(
            &entry,
            rect(0, 0, 100, 40),
            false,
            WidgetLayoutDirection::LeftToRight,
            outside,
            srgb(GREEN),
        ),
        Err(WidgetPaintError::TextOutsideBounds)
    ));
    entry.widget().destroy();
    assert_eq!(
        raster(
            &snapshot
                .paint_entry(dejavu(), style, flat(), srgb(GRAY))
                .unwrap(),
            100,
            40
        )
        .pixels(),
        surface.pixels()
    );
}

#[test]
fn button_captions_clamp_mirror_and_underline_from_frozen_snapshots() {
    let button = Button::new_with_mnemonic("_l");
    button.widget().set_visible(true).unwrap();
    button.set_alignment(0.0, 0.0).unwrap();
    let snapshot = WidgetPaintSnapshot::capture_button(&button, rect(0, 0, 60, 40)).unwrap();
    let captured = snapshot.button().unwrap().clone();
    assert_eq!(captured.source, "_l");
    assert!(captured.use_underline);
    assert_eq!(captured.underline_positions, [0]);
    assert_eq!(captured.mnemonic, Some('l'));
    assert_eq!(
        (captured.alignment.xalign, captured.alignment.explicit),
        (0.0, true)
    );
    assert_eq!(snapshot.display_text(), "l");
    let style = text_style(BLACK);
    let start = raster(
        &snapshot.clone().paint(dejavu(), style, flat()).unwrap(),
        60,
        40,
    );
    assert!(
        left_edge(&start, BLACK).unwrap() < 10,
        "xalign 0 at the left"
    );
    let mirrored = WidgetPaintSnapshot::capture_button_with_direction(
        &button,
        rect(0, 0, 60, 40),
        WidgetLayoutDirection::RightToLeft,
    )
    .unwrap();
    let end = raster(
        &mirrored.clone().paint(dejavu(), style, flat()).unwrap(),
        60,
        40,
    );
    assert!(
        left_edge(&end, BLACK).unwrap() > 50,
        "right-to-left mirrors xalign"
    );
    let shaped_end = raster(
        &mirrored
            .paint_shaped(dejavu(), style, flat(), ltr(), &latin())
            .unwrap(),
        60,
        40,
    );
    assert_eq!(
        shaped_end.pixels(),
        end.pixels(),
        "both engines place the block alike"
    );
    let hidden = snapshot
        .clone()
        .paint_with_mnemonics(dejavu(), style, flat(), WidgetMnemonicPolicy::Hidden)
        .unwrap();
    let visible = snapshot
        .clone()
        .paint_with_mnemonics(
            dejavu(),
            style,
            flat(),
            WidgetMnemonicPolicy::Visible(hex_toolkit::text_layout::TextUnderlineSource::Font),
        )
        .unwrap();
    assert_eq!(
        visible.fills().len(),
        hidden.fills().len() + 1,
        "one underline"
    );
    let shaped_visible = snapshot
        .clone()
        .paint_shaped_with_mnemonics(
            dejavu(),
            style,
            flat(),
            ltr(),
            &latin(),
            WidgetMnemonicPolicy::Visible(hex_toolkit::text_layout::TextUnderlineSource::Font),
        )
        .unwrap();
    assert_eq!(shaped_visible.fills().len(), visible.fills().len());
    button.set_alignment(1.0, 1.0).unwrap();
    button.set_label("other").unwrap();
    button.widget().destroy();
    assert_eq!(snapshot.button().unwrap().alignment.xalign, 0.0);
    assert_eq!(
        raster(&snapshot.paint(dejavu(), style, flat()).unwrap(), 60, 40).pixels(),
        start.pixels(),
        "captures keep the caption and alignment after destroy"
    );
    let after = WidgetPaintSnapshot::capture_button(&button, rect(0, 0, 60, 40)).unwrap();
    assert!(after.button().unwrap().destroyed);
    assert!(
        after
            .paint(dejavu(), style, flat())
            .unwrap()
            .fills()
            .is_empty()
    );
    let _ = (BLUE, ADVANCE_SPACE);
}
