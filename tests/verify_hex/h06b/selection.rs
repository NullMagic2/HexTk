//! Module: hex_toolkit.tests.verify_hex.h06b.selection
//! Purpose: Prove Label and Entry selection paint: one-shot application, refusals, shaped
//! cluster unions, foreground partitions with LinearSamples, mnemonic recoloring and the
//! Entry prefix order, from immutable captures.
//! Created: 2026-11-24
//! Architecture: DejaVu Sans at 32 px (1/64 px per font unit). Selections are made on real
//! widgets, captured, then the source selection is changed or destroyed before painting, so
//! every assertion proves the capture's own historical endpoints drive the fills.

use crate::hex_h05_support::{ADVANCE_A, ADVANCE_LOWER_L, ADVANCE_V, KERN_A_V};
use crate::hex_h06b_support::{
    BLACK, BLUE, GRAY, GREEN, RED, UNITS_PER_PIXEL, WHITE, columns, count, coverage, dejavu, dims,
    identity_scale, pixel, raster, raster_batch, rect, render, row_columns, srgb, text_style,
    uniform_style,
};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::entry::Entry;
use hex_toolkit::text_layout::{TextEllipsizeMode, TextUnderlineSource};
use hex_toolkit::text_run::{TextShapeDirection, TextShapingConfig};
use hex_toolkit::vector_path::FlattenOptions;
use hex_toolkit::vector_render::VectorCompositing;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use hex_toolkit::widget_paint::{
    WidgetLabelSelectionPolicy, WidgetMnemonicPolicy, WidgetPaintBatch, WidgetPaintError,
    WidgetPaintSnapshot,
};

fn flat() -> FlattenOptions {
    FlattenOptions::default()
}

fn px(units: f64) -> f64 {
    units / UNITS_PER_PIXEL
}

fn latin() -> TextShapingConfig {
    TextShapingConfig::new(*b"Latn")
}

fn selected(text: &str, start: i32, end: i32) -> Label {
    let label = Label::new(text);
    label.widget().set_visible(true).unwrap();
    label.set_xalign(0.0).unwrap();
    label.set_yalign(0.0).unwrap();
    label.set_selectable(true).unwrap();
    label.select_region(start, end).unwrap();
    label
}

fn background() -> WidgetLabelSelectionPolicy {
    WidgetLabelSelectionPolicy::Background(srgb(BLUE))
}

fn both() -> WidgetLabelSelectionPolicy {
    WidgetLabelSelectionPolicy::BackgroundAndForeground {
        background: srgb(BLUE),
        foreground: srgb(GREEN),
    }
}

/// Glyph ink row of a 32 px line: the l ink spans 0..24.3 px above the baseline at 29.7.
const INK_ROW: u32 = 20;

#[test]
fn label_selection_applies_once_and_refuses_rtl_scalar_and_ellipsized_sources() {
    let label = selected("ll", 0, 2);
    let snapshot = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 40, 40)).unwrap();
    label.select_region(0, 0).unwrap();
    let painted = snapshot
        .clone()
        .paint(dejavu(), text_style(BLACK), flat())
        .unwrap()
        .with_label_selection(background(), flat())
        .unwrap();
    let plain = snapshot
        .clone()
        .paint(dejavu(), text_style(BLACK), flat())
        .unwrap();
    assert_eq!(
        painted.fills().len(),
        plain.fills().len() + 1,
        "one union background for the whole selected line"
    );
    let surface = raster(&painted, 40, 40);
    assert_eq!(
        row_columns(&surface, 1, BLUE),
        columns(0.0, px(2.0 * ADVANCE_LOWER_L)).collect::<Vec<_>>()
    );
    assert!(matches!(
        painted.with_label_selection(background(), flat()),
        Err(WidgetPaintError::LabelSelectionAlreadyPainted)
    ));
    let hidden = snapshot
        .clone()
        .paint(dejavu(), text_style(BLACK), flat())
        .unwrap()
        .with_label_selection(WidgetLabelSelectionPolicy::Hidden, flat())
        .unwrap();
    assert_eq!(
        hidden.fills().len(),
        plain.fills().len(),
        "Hidden adds nothing"
    );
    assert!(
        matches!(
            hidden.with_label_selection(background(), flat()),
            Err(WidgetPaintError::LabelSelectionAlreadyPainted)
        ),
        "even a Hidden application uses up the one-shot selection pass"
    );
    let rtl = WidgetPaintSnapshot::capture_label_with_direction(
        &selected("ll", 0, 2),
        rect(0, 0, 40, 40),
        WidgetLayoutDirection::RightToLeft,
    )
    .unwrap();
    assert!(matches!(
        rtl.clone().paint_label_with_selection(
            dejavu(),
            text_style(BLACK),
            flat(),
            0.0,
            background()
        ),
        Err(WidgetPaintError::LabelSelectionDirectionUnsupported)
    ));
    let shaped_rtl = rtl
        .paint_label_shaped_with_selection(
            dejavu(),
            text_style(BLACK),
            flat(),
            TextShapeDirection::LeftToRight,
            &latin(),
            0.0,
            background(),
        )
        .expect("shaped right-to-left layout selects whole clusters");
    assert!(count(&raster(&shaped_rtl, 40, 40), BLUE) > 0);
    let ellipsized = selected("ll", 0, 1);
    ellipsized.set_ellipsize(TextEllipsizeMode::End).unwrap();
    assert!(matches!(
        WidgetPaintSnapshot::capture_label(&ellipsized, rect(0, 0, 40, 40))
            .unwrap()
            .paint_label_with_selection(dejavu(), text_style(BLACK), flat(), 0.0, background()),
        Err(WidgetPaintError::LabelSelectionEllipsisUnsupported)
    ));
    let unselectable = selected("ll", 0, 2);
    unselectable.set_selectable(false).unwrap();
    let none = WidgetPaintSnapshot::capture_label(&unselectable, rect(0, 0, 40, 40))
        .unwrap()
        .paint_label_with_selection(dejavu(), text_style(BLACK), flat(), 0.0, background())
        .unwrap();
    assert_eq!(
        count(&raster(&none, 40, 40), BLUE),
        0,
        "nonselectable labels paint none"
    );
    label.widget().destroy();
    let late = snapshot
        .paint_label_with_selection(dejavu(), text_style(BLACK), flat(), 0.0, background())
        .unwrap();
    assert_eq!(raster(&late, 40, 40).pixels(), surface.pixels());
}

#[test]
fn foreground_selection_partitions_glyphs_into_disjoint_clips_requiring_linear_samples() {
    let label = selected("ll", 1, 2);
    let snapshot = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 40, 40)).unwrap();
    let plain = snapshot
        .clone()
        .paint(dejavu(), text_style(BLACK), flat())
        .unwrap();
    assert!(
        !plain.requires_linear_samples(),
        "ordinary text keeps the default"
    );
    let background_only = snapshot
        .clone()
        .paint_label_with_selection(dejavu(), text_style(BLACK), flat(), 0.0, background())
        .unwrap();
    assert!(!background_only.requires_linear_samples());
    let paint = snapshot
        .clone()
        .paint_label_with_selection(dejavu(), text_style(BLACK), flat(), 0.0, both())
        .unwrap();
    assert!(paint.requires_linear_samples());
    let glyphs = plain.fills().len();
    let fragments = paint.fills().len() - 1;
    assert!(
        fragments >= glyphs,
        "each glyph splits into selected and unselected fragments"
    );
    let surface = raster(&paint, 40, 40);
    let first: Vec<u32> = columns(px(193.0), px(377.0)).collect();
    let second: Vec<u32> =
        columns(px(ADVANCE_LOWER_L + 193.0), px(ADVANCE_LOWER_L + 377.0)).collect();
    assert_eq!(
        row_columns(&surface, INK_ROW, BLACK),
        first,
        "unselected ink keeps its color"
    );
    assert_eq!(
        row_columns(&surface, INK_ROW, GREEN),
        second,
        "selected ink is recolored"
    );
    assert_eq!(
        row_columns(&surface, 1, BLUE),
        columns(px(ADVANCE_LOWER_L), px(2.0 * ADVANCE_LOWER_L)).collect::<Vec<_>>()
    );
    for compositing in [VectorCompositing::QuantizedLayers] {
        assert!(matches!(
            paint.prepare_scene_with_compositing(
                dims(40, 40),
                srgb(WHITE),
                identity_scale(),
                RgbProfile::Srgb,
                coverage(),
                compositing,
            ),
            Err(WidgetPaintError::LinearSamplesRequired)
        ));
    }
    assert!(
        paint
            .prepare_scene_with_compositing(
                dims(40, 40),
                srgb(WHITE),
                identity_scale(),
                RgbProfile::Srgb,
                coverage(),
                VectorCompositing::LinearSamples,
            )
            .is_ok()
    );
    let mut batch = WidgetPaintBatch::new();
    batch.append(&paint).unwrap();
    assert!(
        batch.requires_linear_samples(),
        "batches inherit the requirement"
    );
    assert_eq!(raster_batch(&batch, 40, 40).pixels(), surface.pixels());
    let mut plain_batch = WidgetPaintBatch::new();
    plain_batch.append(&background_only).unwrap();
    assert!(!plain_batch.requires_linear_samples());
    label.widget().destroy();
    let late = snapshot
        .paint_label_with_selection(dejavu(), text_style(BLACK), flat(), 0.0, both())
        .unwrap();
    assert_eq!(raster(&late, 40, 40).pixels(), surface.pixels());
}

#[test]
fn shaped_selection_unions_whole_clusters_and_refuses_partial_mark_clusters() {
    let label = selected("AV", 0, 2);
    let snapshot = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 80, 40)).unwrap();
    let shaped = |snapshot: WidgetPaintSnapshot, policy| {
        snapshot.paint_label_shaped_with_selection(
            dejavu(),
            text_style(BLACK),
            flat(),
            TextShapeDirection::LeftToRight,
            &latin(),
            0.0,
            policy,
        )
    };
    let plain = snapshot
        .clone()
        .paint_shaped(
            dejavu(),
            text_style(BLACK),
            flat(),
            TextShapeDirection::LeftToRight,
            &latin(),
        )
        .unwrap();
    let whole = shaped(snapshot.clone(), background()).unwrap();
    assert_eq!(
        whole.fills().len(),
        plain.fills().len() + 1,
        "touching A and V intervals share one background"
    );
    let surface = raster(&whole, 80, 40);
    let kerned = px(ADVANCE_A + KERN_A_V + ADVANCE_V);
    assert_eq!(
        row_columns(&surface, 1, BLUE),
        columns(0.0, kerned).collect::<Vec<_>>(),
        "pen extrema of the kerned pair"
    );
    let first = selected("AV", 0, 1);
    let one = shaped(
        WidgetPaintSnapshot::capture_label(&first, rect(0, 0, 80, 40)).unwrap(),
        background(),
    )
    .unwrap();
    assert_eq!(
        row_columns(&raster(&one, 80, 40), 1, BLUE),
        columns(0.0, px(ADVANCE_A + KERN_A_V)).collect::<Vec<_>>(),
        "the A cluster ends at the kerned pen position"
    );
    let mark = selected("e\u{301}", 0, 1);
    let partial = shaped(
        WidgetPaintSnapshot::capture_label(&mark, rect(0, 0, 80, 40)).unwrap(),
        background(),
    );
    assert!(
        matches!(
            partial,
            Err(WidgetPaintError::LabelSelectionPartialCluster { ref selection, ref cluster })
                if *selection == (0..1) && *cluster == (0..3)
        ),
        "selecting the base without its mark refuses: {:?}",
        partial.as_ref().err()
    );
    let whole_mark = selected("e\u{301}", 0, 2);
    assert!(
        shaped(
            WidgetPaintSnapshot::capture_label(&whole_mark, rect(0, 0, 80, 40)).unwrap(),
            background()
        )
        .is_ok()
    );
    let recolored = shaped(snapshot.clone(), both()).unwrap();
    assert!(recolored.requires_linear_samples());
    let colors = raster(&recolored, 80, 40);
    assert!(
        count(&colors, GREEN) > 0 && count(&colors, BLACK) == 0,
        "all ink selected"
    );
    label.widget().destroy();
    assert_eq!(
        raster(&shaped(snapshot, background()).unwrap(), 80, 40).pixels(),
        surface.pixels()
    );
}

#[test]
fn visible_mnemonic_underlines_split_with_selected_foreground() {
    let label = selected("_ll", 1, 2);
    label.set_use_underline(true).unwrap();
    assert!(
        label.selection_bounds().is_none(),
        "changing the processed display text clears the selection"
    );
    label.select_region(1, 2).unwrap();
    let snapshot = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 40, 40)).unwrap();
    assert_eq!(snapshot.display_text(), "ll");
    let underline_row = 31;
    let visible = WidgetMnemonicPolicy::Visible(TextUnderlineSource::Font);
    let plain = snapshot
        .clone()
        .paint_with_mnemonics(dejavu(), text_style(BLACK), flat(), visible)
        .unwrap();
    let plain_surface = raster(&plain, 40, 40);
    let underline = row_columns(&plain_surface, underline_row, BLACK);
    assert_eq!(
        underline,
        columns(0.0, px(ADVANCE_LOWER_L)).collect::<Vec<_>>(),
        "the mnemonic underlines the first glyph advance"
    );
    let selected_all = selected("_ll", 0, 0);
    selected_all.set_use_underline(true).unwrap();
    selected_all.select_region(0, 2).unwrap();
    let all = WidgetPaintSnapshot::capture_label(&selected_all, rect(0, 0, 40, 40))
        .unwrap()
        .paint_with_mnemonics(dejavu(), text_style(BLACK), flat(), visible)
        .unwrap()
        .with_label_selection(both(), flat());
    match all {
        Ok(paint) => {
            assert!(paint.requires_linear_samples());
            let surface = raster(&paint, 40, 40);
            assert_eq!(
                row_columns(&surface, underline_row, GREEN),
                underline,
                "the selected underline takes the selected foreground"
            );
            assert!(row_columns(&surface, underline_row, BLACK).is_empty());
        }
        Err(error) => panic!("underlines partition with the glyphs: {error:?}"),
    }
    let partial = snapshot
        .paint_with_mnemonics(dejavu(), text_style(BLACK), flat(), visible)
        .unwrap()
        .with_label_selection(both(), flat())
        .unwrap();
    let surface = raster(&partial, 40, 40);
    assert_eq!(
        row_columns(&surface, underline_row, BLACK),
        underline,
        "an unselected mnemonic keeps the original foreground"
    );
}

fn entry_with(text: &str) -> Entry {
    let entry = Entry::new(text).unwrap();
    entry.widget().set_visible(true).unwrap();
    entry
}

#[test]
fn entry_selection_inserts_backgrounds_after_box_border_and_progress_and_before_glyphs() {
    let entry = entry_with("ll");
    entry.editable().select_region(0, Some(1));
    let snapshot = WidgetPaintSnapshot::capture_entry(&entry, rect(0, 0, 60, 44)).unwrap();
    let policy = snapshot.entry().unwrap();
    assert_eq!(
        (
            policy.selection_anchor,
            policy.cursor,
            policy.character_count
        ),
        (0, 1, 2)
    );
    entry.editable().select_region(0, Some(0));
    let mut style = uniform_style(WHITE, RED, BLACK, 2);
    style.font_size = crate::hex_h06b_support::TEXT_SIZE;
    let plain = snapshot
        .clone()
        .paint_entry(dejavu(), style, flat(), srgb(GRAY))
        .unwrap();
    let paint = snapshot
        .clone()
        .paint_entry_with_selection(dejavu(), style, flat(), srgb(GRAY), background())
        .unwrap();
    assert_eq!(paint.fills().len(), plain.fills().len() + 1);
    let colors: Vec<_> = paint.fills().iter().map(|fill| fill.color).collect();
    assert_eq!(colors[0], srgb(WHITE), "box first");
    assert_eq!(colors[1], srgb(RED), "then the frame border");
    assert_eq!(colors[2], srgb(BLUE), "then the selection background");
    assert!(
        colors[3..].iter().all(|color| *color == srgb(BLACK)),
        "glyphs last"
    );
    let surface = raster(&paint, 60, 44);
    assert_eq!(pixel(&surface, 0, 0), RED, "the border is untouched");
    let blue = row_columns(&surface, 3, BLUE);
    assert_eq!(
        blue.first(),
        Some(&2),
        "selection starts at the content edge"
    );
    assert_eq!(
        blue.len(),
        columns(2.0, 2.0 + px(ADVANCE_LOWER_L)).len(),
        "one glyph advance"
    );
    let recolored = snapshot
        .clone()
        .paint_entry_with_selection(dejavu(), style, flat(), srgb(GRAY), both())
        .unwrap();
    assert!(recolored.requires_linear_samples());
    let recolored_surface = raster(&recolored, 60, 44);
    assert!(count(&recolored_surface, GREEN) > 0 && count(&recolored_surface, BLACK) > 0);
    assert!(matches!(
        paint.with_entry_selection(background(), flat()),
        Err(WidgetPaintError::LabelSelectionAlreadyPainted)
    ));
    entry.set_visibility(false);
    entry.editable().select_region(0, Some(1));
    let masked = WidgetPaintSnapshot::capture_entry(&entry, rect(0, 0, 60, 44)).unwrap();
    assert!(masked.is_text_masked());
    assert_eq!(
        masked.entry().unwrap().cursor,
        1,
        "mask positions mirror text positions"
    );
    let masked_paint = masked
        .paint_entry_with_selection(dejavu(), style, flat(), srgb(GRAY), background())
        .unwrap();
    assert!(count(&raster(&masked_paint, 60, 44), BLUE) > 0);
    let empty = entry_with("");
    empty.set_placeholder_text(Some("ll")).unwrap();
    let placeholder = WidgetPaintSnapshot::capture_entry(&empty, rect(0, 0, 60, 44))
        .unwrap()
        .paint_entry_with_selection(dejavu(), style, flat(), srgb(GRAY), background())
        .unwrap();
    assert_eq!(
        count(&raster(&placeholder, 60, 44), BLUE),
        0,
        "placeholders select nothing"
    );
    let label = WidgetPaintSnapshot::capture_label(&selected("l", 0, 1), rect(0, 0, 60, 44))
        .unwrap()
        .paint(dejavu(), text_style(BLACK), flat())
        .unwrap();
    assert!(matches!(
        label.with_entry_selection(background(), flat()),
        Err(WidgetPaintError::ExpectedEntry)
    ));
    entry.widget().destroy();
    let late = snapshot
        .paint_entry_with_selection(dejavu(), style, flat(), srgb(GRAY), background())
        .unwrap();
    assert_eq!(raster(&late, 60, 44).pixels(), surface.pixels());
    let _ = render;
}
