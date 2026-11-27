//! Module: hex_toolkit.tests.verify_hex.h06.paint
//! Purpose: Prove widget paint captures, box/indicator/text primitives, batches, clips and
//! scaled scenes with exact rendered pixels.
//! Created: 2026-11-18
//! Architecture: Real widgets are captured into immutable WidgetPaintSnapshots and painted with
//! explicit palettes and DejaVu Sans; scenes render on the CPU with center coverage, so every
//! expected pixel follows from the rectangle edges or font-unit metrics listed below.

use crate::hex_h06_support::{
    BLACK, BLUE, GRAY, GREEN, RED, WHITE, YELLOW, coverage, dejavu, dims, palette, picture, pixel,
    raster, raster_batch, rect, render, srgb, state_style, uniform_style,
};
use hex_toolkit::check_button::CheckButton;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::entry::Entry;
use hex_toolkit::progress_bar::{ProgressBar, ProgressBarLayoutMetrics};
use hex_toolkit::radio_button::RadioButton;
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::separator::Separator;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::text_layout::TextUnderlineSource;
use hex_toolkit::vector_path::{FlattenOptions, PathFillRule};
use hex_toolkit::vector_render::VectorClipRect;
use hex_toolkit::vector_transform::VectorTransform;
use hex_toolkit::widget::{Button, Label, LabelJustification, ToggleButton};
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use hex_toolkit::widget_paint::{
    WidgetIndicatorMetrics, WidgetLabelSelectionPolicy, WidgetMnemonicPolicy, WidgetPaintBatch,
    WidgetPaintError, WidgetPaintKind, WidgetPaintSnapshot, WidgetPaintStyle,
};

/// DejaVu Sans at 32 px: one font unit is 1/64 px. The l glyph advances 569 units with ink
/// from 193 to 377 horizontally and 0 to 1556 vertically; ascent 1901, descent 483.
const TEXT_SIZE: f64 = 32.0;
const UNITS_PER_PIXEL: f64 = 64.0;
const L_ADVANCE: f64 = 569.0 / UNITS_PER_PIXEL;
const ASCENT: f64 = 1901.0 / UNITS_PER_PIXEL;
const LINE_HEIGHT: f64 = (1901.0 + 483.0) / UNITS_PER_PIXEL;
const L_INK_LEFT: f64 = 193.0 / UNITS_PER_PIXEL;
const L_INK_RIGHT: f64 = 377.0 / UNITS_PER_PIXEL;
const L_INK_HEIGHT: f64 = 1556.0 / UNITS_PER_PIXEL;
const INDICATOR: WidgetIndicatorMetrics = WidgetIndicatorMetrics {
    size: 12,
    gap: 4,
    outline: 1,
    mark_inset: 3,
};

fn text_style(text: RgbaPixel) -> WidgetPaintStyle {
    let mut style = uniform_style(WHITE, WHITE, text, 0);
    style.font_size = TEXT_SIZE;
    style
}

fn shown_label(text: &str) -> Label {
    let label = Label::new(text);
    label.widget().set_visible(true).unwrap();
    label.set_xalign(0.0).unwrap();
    label.set_yalign(0.0).unwrap();
    label
}

/// Pixel columns whose centers fall inside [left, right).
fn columns(left: f64, right: f64) -> std::ops::Range<u32> {
    (left - 0.5).ceil() as u32..(right - 0.5).ceil() as u32
}

/// Ink columns of each row band, as sets of x for which the row has the color.
fn ink_columns(surface: &CpuSurface, y: u32, color: RgbaPixel) -> Vec<u32> {
    (0..surface.dimensions().width())
        .filter(|x| pixel(surface, *x, y) == color)
        .collect()
}

#[test]
fn boxes_use_state_palettes_with_even_odd_border_rings() {
    let style = state_style(
        [
            palette(BLUE, RED, WHITE),
            palette(YELLOW, GREEN, WHITE),
            palette(GRAY, BLACK, WHITE),
            palette(GREEN, BLUE, WHITE),
        ],
        1,
    );
    let toggle = ToggleButton::new("");
    toggle.widget().set_visible(true).unwrap();
    let expected = |fill: char, ring: char| -> Vec<String> {
        (0..4)
            .map(|y| {
                (0..6)
                    .map(|x| {
                        if x == 0 || y == 0 || x == 5 || y == 3 {
                            ring
                        } else {
                            fill
                        }
                    })
                    .collect()
            })
            .collect()
    };
    let legend = [
        (BLUE, 'b'),
        (RED, 'r'),
        (YELLOW, 'y'),
        (GREEN, 'g'),
        (GRAY, 'a'),
        (BLACK, 'k'),
    ];
    let mut rendered = Vec::new();
    for (active, sensitive) in [(false, true), (false, false), (true, true), (true, false)] {
        toggle.set_active(active).unwrap();
        toggle.widget().set_sensitive(sensitive).unwrap();
        let snapshot = WidgetPaintSnapshot::capture_toggle(&toggle, rect(0, 0, 6, 4)).unwrap();
        assert_eq!(snapshot.kind(), WidgetPaintKind::ToggleButton);
        assert_eq!(
            (snapshot.is_active(), snapshot.is_sensitive()),
            (active, sensitive)
        );
        let paint = snapshot
            .paint(dejavu(), style, FlattenOptions::default())
            .unwrap();
        assert_eq!(paint.fills().len(), 2);
        assert_eq!(
            paint.fills()[1].rule,
            PathFillRule::EvenOdd,
            "the ring is an even-odd fill"
        );
        rendered.push(picture(&raster(&paint, 6, 4), &legend));
    }
    assert_eq!(rendered[0], expected('b', 'r'), "normal");
    assert_eq!(rendered[1], expected('y', 'g'), "disabled");
    assert_eq!(rendered[2], expected('a', 'k'), "active");
    assert_eq!(rendered[3], expected('g', 'b'), "active and disabled");
    let snapshot = WidgetPaintSnapshot::capture_toggle(&toggle, rect(0, 0, 6, 4)).unwrap();
    toggle.widget().destroy();
    let late = snapshot
        .paint(dejavu(), style, FlattenOptions::default())
        .unwrap();
    assert_eq!(
        picture(&raster(&late, 6, 4), &legend),
        expected('g', 'b'),
        "captures own their state"
    );
    let wide = uniform_style(RED, RED, RED, 4);
    let narrow =
        WidgetPaintSnapshot::capture_toggle(&ToggleButton::new(""), rect(0, 0, 6, 4)).unwrap();
    let hidden = narrow
        .paint(dejavu(), wide, FlattenOptions::default())
        .unwrap();
    assert!(
        hidden.fills().is_empty(),
        "hidden captures skip all primitives"
    );
    let shown = Button::new("");
    shown.widget().set_visible(true).unwrap();
    let oversized = WidgetPaintSnapshot::capture_button(&shown, rect(0, 0, 6, 4))
        .unwrap()
        .paint(dejavu(), wide, FlattenOptions::default());
    assert!(oversized.is_err(), "a border wider than the box refuses");
}

#[test]
fn label_glyphs_fill_exact_font_unit_ink_and_overflow_refuses() {
    let label = shown_label("l");
    let paint = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 20, 40))
        .unwrap()
        .paint(dejavu(), text_style(BLACK), FlattenOptions::default())
        .unwrap();
    let surface = raster(&paint, 20, 40);
    let ink = columns(L_INK_LEFT, L_INK_RIGHT);
    let top = ASCENT - L_INK_HEIGHT;
    for y in 0..40 {
        let expected: Vec<u32> = if (y as f64 + 0.5) > top && (y as f64 + 0.5) < ASCENT {
            ink.clone().collect()
        } else {
            Vec::new()
        };
        assert_eq!(ink_columns(&surface, y, BLACK), expected, "row {y}");
    }
    let button = Button::new("llll");
    button.widget().set_visible(true).unwrap();
    let mut style = text_style(BLACK);
    style.horizontal = hex_toolkit::widget_paint::WidgetPaintAlignment::Start;
    let wide = WidgetPaintSnapshot::capture_button(&button, rect(0, 0, 20, 40))
        .unwrap()
        .paint(dejavu(), style, FlattenOptions::default());
    assert!(
        matches!(wide, Err(WidgetPaintError::TextOutsideBounds)),
        "caption pen overflow refuses: {:?}",
        wide.as_ref().err()
    );
    let missing = Button::new("\u{10FFFD}");
    missing.widget().set_visible(true).unwrap();
    let refused = WidgetPaintSnapshot::capture_button(&missing, rect(0, 0, 60, 40))
        .unwrap()
        .paint(dejavu(), text_style(BLACK), FlattenOptions::default());
    assert!(refused.is_err(), "missing glyphs reject by policy");
}

#[test]
fn label_lines_justify_inside_the_block_and_mirror_for_right_to_left() {
    let label = shown_label("l\nll");
    label.set_justify(LabelJustification::Right).unwrap();
    let block = 2.0 * L_ADVANCE;
    let first_baseline = ASCENT;
    let second_baseline = ASCENT + LINE_HEIGHT;
    let row = |baseline: f64| (baseline - L_INK_HEIGHT / 2.0) as u32;
    let render_with = |direction: WidgetLayoutDirection| {
        let paint = WidgetPaintSnapshot::capture_label_with_direction(
            &label,
            rect(0, 0, 60, 80),
            direction,
        )
        .unwrap()
        .paint(dejavu(), text_style(BLACK), FlattenOptions::default())
        .unwrap();
        raster(&paint, 60, 80)
    };
    let ltr = render_with(WidgetLayoutDirection::LeftToRight);
    let first: Vec<u32> = columns(L_ADVANCE + L_INK_LEFT, L_ADVANCE + L_INK_RIGHT).collect();
    assert_eq!(
        ink_columns(&ltr, row(first_baseline), BLACK),
        first,
        "right-justified short line"
    );
    let both: Vec<u32> = columns(L_INK_LEFT, L_INK_RIGHT)
        .chain(columns(L_ADVANCE + L_INK_LEFT, L_ADVANCE + L_INK_RIGHT))
        .collect();
    assert_eq!(ink_columns(&ltr, row(second_baseline), BLACK), both);
    label.set_justify(LabelJustification::Left).unwrap();
    let rtl = render_with(WidgetLayoutDirection::RightToLeft);
    let origin = 60.0 - block;
    let mirrored: Vec<u32> = columns(
        origin + L_ADVANCE + L_INK_LEFT,
        origin + L_ADVANCE + L_INK_RIGHT,
    )
    .collect();
    assert_eq!(
        ink_columns(&rtl, row(first_baseline), BLACK),
        mirrored,
        "xalign 0 mirrors to the right edge and Left justification ends lines in right-to-left"
    );
    label.set_justify(LabelJustification::Fill).unwrap();
    let fill = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 60, 80))
        .unwrap()
        .paint(dejavu(), text_style(BLACK), FlattenOptions::default());
    assert!(matches!(
        fill,
        Err(WidgetPaintError::LabelFillJustificationUnsupported)
    ));
    label.set_justify(LabelJustification::Left).unwrap();
    label.set_single_line_mode(true).unwrap();
    let single = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 60, 80))
        .unwrap()
        .paint(dejavu(), text_style(BLACK), FlattenOptions::default());
    assert!(matches!(
        single,
        Err(WidgetPaintError::LabelSingleParagraphUnsupported)
    ));
}

#[test]
fn selection_backgrounds_cover_selected_advances_below_original_glyphs() {
    let label = shown_label("ll");
    label.set_selectable(true).unwrap();
    label.select_region(1, 2).unwrap();
    let snapshot = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 30, 40)).unwrap();
    let captured = snapshot.label().unwrap();
    assert!(captured.selectable);
    assert_eq!(
        captured.selection.bounds(),
        1..2,
        "captures keep the directional endpoints"
    );
    label.select_region(0, 0).unwrap();
    let paint = snapshot
        .clone()
        .paint_label_with_selection(
            dejavu(),
            text_style(BLACK),
            FlattenOptions::default(),
            0.0,
            WidgetLabelSelectionPolicy::Background(srgb(BLUE)),
        )
        .unwrap();
    let surface = raster(&paint, 30, 40);
    let selected: Vec<u32> = columns(L_ADVANCE, 2.0 * L_ADVANCE).collect();
    assert_eq!(
        ink_columns(&surface, 1, BLUE),
        selected,
        "above the ink, the whole advance"
    );
    assert_eq!(
        ink_columns(&surface, (LINE_HEIGHT - 1.0) as u32, BLUE),
        selected,
        "raw font height"
    );
    assert!(ink_columns(&surface, LINE_HEIGHT.ceil() as u32 + 1, BLUE).is_empty());
    let glyph_row = (ASCENT - 2.0) as u32;
    let glyph = columns(L_ADVANCE + L_INK_LEFT, L_ADVANCE + L_INK_RIGHT);
    for x in glyph {
        assert_eq!(
            pixel(&surface, x, glyph_row),
            BLACK,
            "glyph ink stays above the background"
        );
    }
    let hidden = snapshot
        .paint_label_with_selection(
            dejavu(),
            text_style(BLACK),
            FlattenOptions::default(),
            0.0,
            WidgetLabelSelectionPolicy::Hidden,
        )
        .unwrap();
    let plain = raster(&hidden, 30, 40);
    assert!(
        ink_columns(&plain, 1, BLUE).is_empty(),
        "the default policy paints no selection"
    );
}

#[test]
fn visible_mnemonics_add_underlines_only_on_request() {
    let label = shown_label("_l");
    label.set_use_underline(true).unwrap();
    let snapshot = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 20, 40)).unwrap();
    assert_eq!(snapshot.display_text(), "l");
    let underline_rows = |paint: &hex_toolkit::widget_paint::WidgetPaint| -> usize {
        let surface = raster(paint, 20, 40);
        (ASCENT.ceil() as u32..LINE_HEIGHT as u32)
            .filter(|y| !ink_columns(&surface, *y, BLACK).is_empty())
            .count()
    };
    let hidden = snapshot
        .clone()
        .paint_with_mnemonics(
            dejavu(),
            text_style(BLACK),
            FlattenOptions::default(),
            WidgetMnemonicPolicy::Hidden,
        )
        .unwrap();
    assert_eq!(underline_rows(&hidden), 0);
    let visible = snapshot
        .clone()
        .paint_with_mnemonics(
            dejavu(),
            text_style(BLACK),
            FlattenOptions::default(),
            WidgetMnemonicPolicy::Visible(TextUnderlineSource::Font),
        )
        .unwrap();
    assert_eq!(
        visible.fills().len(),
        hidden.fills().len() + 1,
        "one underline fill"
    );
    assert!(
        underline_rows(&visible) >= 1,
        "the underline sits below the baseline"
    );
    let ordinary = snapshot
        .paint(dejavu(), text_style(BLACK), FlattenOptions::default())
        .unwrap();
    assert_eq!(
        ordinary.fills().len(),
        visible.fills().len(),
        "the window policy follows the label's own mnemonic visibility, initially on as in GTK"
    );
    let plain = shown_label("l");
    let refused = WidgetPaintSnapshot::capture_separator(
        &{
            let separator = Separator::new(hex_toolkit::box_layout::BoxOrientation::Horizontal);
            separator.widget().set_visible(true).unwrap();
            separator
        },
        rect(0, 0, 10, 4),
        hex_toolkit::box_layout::BoxMeasurement {
            horizontal: hex_toolkit::layout::RequestedSize::new(1, 1).unwrap(),
            vertical: hex_toolkit::layout::RequestedSize::new(1, 1).unwrap(),
        },
    )
    .unwrap()
    .paint_with_mnemonics(
        dejavu(),
        text_style(BLACK),
        FlattenOptions::default(),
        WidgetMnemonicPolicy::Visible(TextUnderlineSource::Font),
    );
    assert!(matches!(
        refused,
        Err(WidgetPaintError::MnemonicCaptionRequired)
    ));
    drop(plain);
}

#[test]
fn masked_entries_capture_only_mask_bytes() {
    let entry = Entry::new("").unwrap();
    entry.widget().set_visible(true).unwrap();
    entry.set_text("secret").unwrap();
    entry.set_visibility(false);
    let snapshot = WidgetPaintSnapshot::capture_entry(&entry, rect(0, 0, 200, 40)).unwrap();
    assert_eq!(snapshot.kind(), WidgetPaintKind::Entry);
    let mask = entry.get_invisible_char();
    assert_eq!(snapshot.display_text(), mask.to_string().repeat(6));
    assert!(
        !format!("{snapshot:?}").contains("secret"),
        "no cleartext in the capture"
    );
    entry.set_visibility(true);
    let visible = WidgetPaintSnapshot::capture_entry(&entry, rect(0, 0, 200, 40)).unwrap();
    assert_eq!(visible.display_text(), "secret");
    assert_eq!(visible.entry().unwrap().character_count, 6);
    let spin = hex_toolkit::spin_button::SpinButton::with_range(0.0, 10.0, 1.0).unwrap();
    spin.widget().set_visible(true).unwrap();
    spin.set_value(7.0).unwrap();
    let numeric = WidgetPaintSnapshot::capture_spin(&spin, rect(0, 0, 100, 40)).unwrap();
    assert_eq!(numeric.kind(), WidgetPaintKind::SpinButton);
    assert_eq!(
        numeric.display_text(),
        "7",
        "the spin body reuses the entry display text"
    );
}

#[test]
fn indicators_place_square_and_round_marks_and_mixed_dashes() {
    let style = uniform_style(WHITE, RED, BLUE, 0);
    let check = CheckButton::new("");
    check.widget().set_visible(true).unwrap();
    check.set_inconsistent(true).unwrap();
    let mixed = WidgetPaintSnapshot::capture_check(&check, rect(0, 0, 12, 12), INDICATOR).unwrap();
    assert_eq!(mixed.indicator().unwrap().metrics, INDICATOR);
    let paint = mixed
        .paint(dejavu(), style, FlattenOptions::default())
        .unwrap();
    let rows = picture(
        &raster(&paint, 12, 12),
        &[(WHITE, '.'), (RED, 'r'), (BLUE, 'b')],
    );
    for (y, row) in rows.iter().enumerate() {
        let expected: String = (0..12)
            .map(|x| {
                if x == 0 || y == 0 || x == 11 || y == 11 {
                    'r'
                } else if (3..9).contains(&x) && (5..7).contains(&y) {
                    'b'
                } else {
                    '.'
                }
            })
            .collect();
        assert_eq!(
            row, &expected,
            "row {y}: outline ring and the inset mixed dash"
        );
    }
    let radio = RadioButton::new("");
    radio.widget().set_visible(true).unwrap();
    radio.set_active(true).unwrap();
    let round = WidgetPaintSnapshot::capture_radio(&radio, rect(0, 0, 12, 12), INDICATOR)
        .unwrap()
        .paint(dejavu(), style, FlattenOptions::default())
        .unwrap();
    let surface = raster(&round, 12, 12);
    assert_eq!(pixel(&surface, 6, 0), RED, "outline on the circle");
    assert_eq!(
        pixel(&surface, 0, 0),
        WHITE,
        "corners stay outside the circle"
    );
    assert_eq!(pixel(&surface, 5, 5), BLUE, "active dot");
    assert_eq!(pixel(&surface, 6, 2), WHITE, "between outline and dot");
    let rtl = CheckButton::new("");
    rtl.widget().set_visible(true).unwrap();
    rtl.set_direction(WidgetLayoutDirection::RightToLeft)
        .unwrap();
    let right = WidgetPaintSnapshot::capture_check(&rtl, rect(0, 0, 30, 12), INDICATOR)
        .unwrap()
        .paint(dejavu(), style, FlattenOptions::default())
        .unwrap();
    let surface = raster(&right, 30, 12);
    assert_eq!(
        pixel(&surface, 18, 0),
        RED,
        "right-to-left places the indicator at the right"
    );
    assert_eq!(pixel(&surface, 17, 0), WHITE);
    assert!(
        WidgetPaintSnapshot::capture_check(
            &check,
            rect(0, 0, 12, 12),
            WidgetIndicatorMetrics {
                size: 12,
                gap: 0,
                outline: 7,
                mark_inset: 3
            }
        )
        .unwrap()
        .paint(dejavu(), style, FlattenOptions::default())
        .is_err(),
        "an outline wider than half the indicator refuses"
    );
    check.set_draw_indicator(false).unwrap();
    let plain = WidgetPaintSnapshot::capture_check(&check, rect(0, 0, 12, 12), INDICATOR)
        .unwrap()
        .paint(
            dejavu(),
            uniform_style(GREEN, GREEN, GREEN, 0),
            FlattenOptions::default(),
        )
        .unwrap();
    assert_eq!(
        pixel(&raster(&plain, 12, 12), 6, 6),
        GREEN,
        "no indicator paints an ordinary box"
    );
    check.widget().set_visible(false).unwrap();
    let concealed = WidgetPaintSnapshot::capture_check(&check, rect(0, 0, 12, 12), INDICATOR)
        .unwrap()
        .paint(dejavu(), style, FlattenOptions::default())
        .unwrap();
    assert!(concealed.fills().is_empty());
}

#[test]
fn progress_and_separator_boxes_fill_their_captured_geometry() {
    let progress = ProgressBar::new();
    progress.widget().set_visible(true).unwrap();
    progress.set_fraction(0.5).unwrap();
    let style = state_style(
        [
            palette(WHITE, RED, BLACK),
            palette(WHITE, RED, BLACK),
            palette(BLUE, RED, BLACK),
            palette(BLUE, RED, BLACK),
        ],
        1,
    );
    let metrics =
        ProgressBarLayoutMetrics::legacy(hex_toolkit::box_layout::BoxOrientation::Horizontal);
    let snapshot =
        WidgetPaintSnapshot::capture_progress_bar(&progress, rect(0, 0, 162, 20), metrics).unwrap();
    assert_eq!(snapshot.kind(), WidgetPaintKind::ProgressBar);
    let paint = snapshot
        .paint(dejavu(), style, FlattenOptions::default())
        .unwrap();
    let surface = raster(&paint, 162, 20);
    let middle = (0..20)
        .find(|y| pixel(&surface, 1, *y) == BLUE)
        .expect("a progress row");
    let blue = ink_columns(&surface, middle, BLUE);
    let red = ink_columns(&surface, middle, RED);
    assert_eq!(red.first(), Some(&0), "trough border");
    let inner = red.last().unwrap() - red.first().unwrap() - 1;
    assert_eq!(blue.len() as u32, inner / 2, "half of the trough interior");
    assert_eq!(
        blue.first(),
        Some(&1),
        "progress starts at the trough interior"
    );
    progress.set_inverted(true).unwrap();
    let inverted =
        WidgetPaintSnapshot::capture_progress_bar(&progress, rect(0, 0, 162, 20), metrics)
            .unwrap()
            .paint(dejavu(), style, FlattenOptions::default())
            .unwrap();
    let surface = raster(&inverted, 162, 20);
    let blue = ink_columns(&surface, middle, BLUE);
    assert_eq!(
        blue.last(),
        Some(&(red.last().unwrap() - 1)),
        "inverted fills from the end"
    );
    let separator = Separator::new(hex_toolkit::box_layout::BoxOrientation::Vertical);
    separator.widget().set_visible(true).unwrap();
    let requests = hex_toolkit::box_layout::BoxMeasurement {
        horizontal: hex_toolkit::layout::RequestedSize::new(1, 1).unwrap(),
        vertical: hex_toolkit::layout::RequestedSize::new(1, 1).unwrap(),
    };
    let line = WidgetPaintSnapshot::capture_separator(&separator, rect(0, 0, 3, 5), requests)
        .unwrap()
        .paint(
            dejavu(),
            uniform_style(GREEN, RED, BLACK, 1),
            FlattenOptions::default(),
        )
        .unwrap();
    let rows = picture(&raster(&line, 3, 5), &[(GREEN, 'g'), (RED, 'r')]);
    assert_eq!(
        rows,
        ["rrr", "rgr", "rgr", "rgr", "rrr"],
        "the whole box is the separator"
    );
}

#[test]
fn batches_keep_order_clips_and_transforms_atomically() {
    let make = |x: i64, color: RgbaPixel| {
        let button = Button::new("");
        button.widget().set_visible(true).unwrap();
        WidgetPaintSnapshot::capture_button(&button, rect(x, 0, 4, 4))
            .unwrap()
            .paint(
                dejavu(),
                uniform_style(color, color, color, 0),
                FlattenOptions::default(),
            )
            .unwrap()
    };
    let red = make(0, RED);
    let blue = make(2, BLUE);
    let legend = [(WHITE, '.'), (RED, 'r'), (BLUE, 'b'), (GREEN, 'g')];
    let mut batch = WidgetPaintBatch::new();
    batch.append(&red).unwrap();
    batch.append(&blue).unwrap();
    assert_eq!(
        picture(&raster_batch(&batch, 8, 1), &legend),
        ["rrbbbb.."],
        "later paint wins"
    );
    let mut clipped = WidgetPaintBatch::new();
    clipped.append(&red).unwrap();
    clipped
        .append_clipped(&blue, VectorClipRect::new(0.0, 0.0, 3.0, 4.0).unwrap())
        .unwrap();
    assert_eq!(
        picture(&raster_batch(&clipped, 8, 1), &legend),
        ["rrbr...."],
        "one clip per fill"
    );
    assert_eq!(clipped.clips().len(), clipped.paints().len());
    let mut moved = WidgetPaintBatch::new();
    moved
        .append_transformed_clipped(
            &red,
            VectorTransform::translation(4.0, 0.0).unwrap(),
            VectorClipRect::new(0.0, 0.0, 7.0, 4.0).unwrap(),
        )
        .unwrap();
    assert_eq!(
        picture(&raster_batch(&moved, 8, 1), &legend),
        ["....rrr."],
        "paths move while the destination clip stays"
    );
    let before = moved.paints().len();
    let rotated = moved.append_transformed_clipped(
        &blue,
        VectorTransform::rotation(0.3).unwrap(),
        VectorClipRect::new(0.0, 0.0, 8.0, 4.0).unwrap(),
    );
    if rotated.is_err() {
        assert_eq!(
            moved.paints().len(),
            before,
            "a refused transform publishes nothing"
        );
    }
    assert_eq!(
        moved.fills().unwrap().len(),
        moved.paints().len(),
        "all-solid inventories list"
    );
    let single = red.prepare_scene_clipped(
        dims(8, 1),
        srgb(WHITE),
        ScaleFactor::new(1, 1).unwrap(),
        RgbProfile::Srgb,
        coverage(),
        VectorClipRect::new(1.0, 0.0, 2.0, 1.0).unwrap(),
    );
    let surface = render(&single.unwrap());
    assert_eq!(
        picture(&surface, &legend),
        [".r......"],
        "one logical clip for a single paint"
    );
}

#[test]
fn scaled_scenes_snap_input_bounds_and_scale_box_edges() {
    let button = Button::new("");
    button.widget().set_visible(true).unwrap();
    let snapshot = WidgetPaintSnapshot::capture_button(&button, rect(1, 1, 3, 2)).unwrap();
    let double = ScaleFactor::new(2, 1).unwrap();
    assert_eq!(
        snapshot.physical_input_bounds(double).unwrap(),
        rect(2, 2, 6, 4)
    );
    let three_halves = ScaleFactor::new(3, 2).unwrap();
    assert_eq!(
        snapshot.physical_input_bounds(three_halves).unwrap(),
        rect(2, 2, 4, 3),
        "edges 1.5, 6, 1.5 and 4.5 round half up"
    );
    let paint = snapshot
        .paint(
            dejavu(),
            uniform_style(RED, RED, RED, 0),
            FlattenOptions::default(),
        )
        .unwrap();
    let scene = paint
        .prepare_scene(
            dims(5, 4),
            srgb(WHITE),
            double,
            RgbProfile::Srgb,
            coverage(),
        )
        .unwrap();
    let surface = render(&scene);
    assert_eq!(
        (surface.dimensions().width(), surface.dimensions().height()),
        (10, 8)
    );
    let rows = picture(&surface, &[(WHITE, '.'), (RED, 'r')]);
    assert_eq!(
        rows,
        [
            "..........",
            "..........",
            "..rrrrrr..",
            "..rrrrrr..",
            "..rrrrrr..",
            "..rrrrrr..",
            "..........",
            ".........."
        ]
    );
    assert!(ScaleFactor::new(1, 0).is_err(), "zero denominators refuse");
}
