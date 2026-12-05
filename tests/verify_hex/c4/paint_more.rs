//! Module: hex_toolkit.tests.verify_hex.c4.paint_more
//! Purpose: Prove foreground and shaped selection refusals and their lifetime, and gadget
//! capture boundaries of expanders, scales and scrollbars with intrinsic clips.
//! Created: 2026-11-30
//! Architecture: Real Label, Entry, Expander, Scale and Scrollbar bodies are captured and
//! painted with explicit caller styles at DejaVu Sans 32 px; refusals are typed errors and
//! accepted paints are rendered on the CPU and compared before and after destroy.

use crate::hex_h06b_support::{
    BLACK, BLUE, GRAY, GREEN, WHITE, count, dejavu, dims, identity_scale, palette, pixel, raster,
    rect, render, srgb, state_style, text_style, uniform_style,
};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::{BoxMeasurement, BoxOrientation};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::entry::Entry;
use hex_toolkit::expander::{Expander, ExpanderArrowMetrics, ExpanderError, ExpanderRequest};
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::scale::{Scale, ScaleLayoutInput, ScaleLayoutMetrics, ScaleSize};
use hex_toolkit::scrollbar::{Scrollbar, ScrollbarLayoutInput, ScrollbarLayoutMetrics};
use hex_toolkit::text_layout::{TextEllipsizeMode, TextUnderlineSource};
use hex_toolkit::text_run::{TextShapeDirection, TextShapingConfig};
use hex_toolkit::vector_path::FlattenOptions;
use hex_toolkit::vector_render::VectorClipRect;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use hex_toolkit::widget_paint::{
    WidgetLabelSelectionPolicy, WidgetMnemonicPolicy, WidgetPaintError, WidgetPaintSnapshot,
};

fn flat() -> FlattenOptions {
    FlattenOptions::default()
}

fn latin() -> TextShapingConfig {
    TextShapingConfig::new(*b"Latn")
}

fn both() -> WidgetLabelSelectionPolicy {
    WidgetLabelSelectionPolicy::BackgroundAndForeground {
        background: srgb(BLUE),
        foreground: srgb(GREEN),
    }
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

#[test]
fn foreground_selection_refuses_ellipsis_scalar_rtl_and_partial_clusters_and_outlives_sources() {
    // Accepted: scalar LTR whole selection recolors every glyph and needs LinearSamples.
    let all = selected("ll", 0, 2);
    let snapshot = WidgetPaintSnapshot::capture_label(&all, rect(0, 0, 40, 40)).unwrap();
    let recolored = snapshot
        .clone()
        .paint_label_with_selection(dejavu(), text_style(BLACK), flat(), 0.0, both())
        .unwrap();
    assert!(recolored.requires_linear_samples());
    let surface = raster(&recolored, 40, 40);
    assert!(count(&surface, GREEN) > 0);
    assert_eq!(count(&surface, BLACK), 0, "no unselected ink remains");
    // An empty selection partitions nothing: all ink keeps the original foreground.
    let empty = selected("ll", 1, 1);
    let untouched = WidgetPaintSnapshot::capture_label(&empty, rect(0, 0, 40, 40))
        .unwrap()
        .paint_label_with_selection(dejavu(), text_style(BLACK), flat(), 0.0, both())
        .unwrap();
    let plain_surface = raster(&untouched, 40, 40);
    assert_eq!(count(&plain_surface, GREEN), 0);
    assert!(count(&plain_surface, BLACK) > 0);

    // Refusals: active ellipsis, scalar right-to-left and a partial shaped cluster.
    let ellipsized = selected("llll", 0, 1);
    ellipsized.set_ellipsize(TextEllipsizeMode::End).unwrap();
    assert!(matches!(
        WidgetPaintSnapshot::capture_label(&ellipsized, rect(0, 0, 40, 40))
            .unwrap()
            .paint_label_with_selection(dejavu(), text_style(BLACK), flat(), 0.0, both()),
        Err(WidgetPaintError::LabelSelectionEllipsisUnsupported)
    ));
    let rtl = WidgetPaintSnapshot::capture_label_with_direction(
        &selected("ll", 0, 1),
        rect(0, 0, 40, 40),
        WidgetLayoutDirection::RightToLeft,
    )
    .unwrap();
    assert!(matches!(
        rtl.paint_label_with_selection(dejavu(), text_style(BLACK), flat(), 0.0, both()),
        Err(WidgetPaintError::LabelSelectionDirectionUnsupported)
    ));
    let mark = selected("e\u{301}x", 0, 1);
    let partial = WidgetPaintSnapshot::capture_label(&mark, rect(0, 0, 80, 40))
        .unwrap()
        .paint_label_shaped_with_selection(
            dejavu(),
            text_style(BLACK),
            flat(),
            TextShapeDirection::LeftToRight,
            &latin(),
            0.0,
            both(),
        );
    assert!(
        matches!(
            partial,
            Err(WidgetPaintError::LabelSelectionPartialCluster { ref selection, ref cluster })
                if *selection == (0..1) && *cluster == (0..3)
        ),
        "{:?}",
        partial.as_ref().err()
    );

    // Two shaped lines: each line's selected interval is its own background fill.
    let lines = selected("AV\nAV", 0, 5);
    let lines_snapshot = WidgetPaintSnapshot::capture_label(&lines, rect(0, 0, 80, 90)).unwrap();
    let shaped_plain = lines_snapshot
        .clone()
        .paint_shaped(
            dejavu(),
            text_style(BLACK),
            flat(),
            TextShapeDirection::LeftToRight,
            &latin(),
        )
        .unwrap();
    let shaped_selected = lines_snapshot
        .clone()
        .paint_label_shaped_with_selection(
            dejavu(),
            text_style(BLACK),
            flat(),
            TextShapeDirection::LeftToRight,
            &latin(),
            0.0,
            WidgetLabelSelectionPolicy::Background(srgb(BLUE)),
        )
        .unwrap();
    assert_eq!(
        shaped_selected.fills().len(),
        shaped_plain.fills().len() + 2,
        "one union background per selected line"
    );

    // A selected visible mnemonic underline recolors with the glyphs and stays after destroy.
    let mnemonic = selected("_ll", 0, 0);
    mnemonic.set_use_underline(true).unwrap();
    mnemonic.select_region(0, 1).unwrap();
    let mnemonic_snapshot =
        WidgetPaintSnapshot::capture_label(&mnemonic, rect(0, 0, 40, 40)).unwrap();
    let visible = WidgetMnemonicPolicy::Visible(TextUnderlineSource::Font);
    let underlined = |snapshot: WidgetPaintSnapshot| {
        raster(
            &snapshot
                .paint_with_mnemonics(dejavu(), text_style(BLACK), flat(), visible)
                .unwrap()
                .with_label_selection(both(), flat())
                .unwrap(),
            40,
            40,
        )
    };
    let first = underlined(mnemonic_snapshot.clone()).pixels().to_vec();
    mnemonic.set_text_with_mnemonic("x").unwrap();
    mnemonic.widget().destroy();
    all.widget().destroy();
    assert_eq!(underlined(mnemonic_snapshot).pixels(), first.as_slice());
    assert_eq!(
        raster(
            &snapshot
                .paint_label_with_selection(dejavu(), text_style(BLACK), flat(), 0.0, both())
                .unwrap(),
            40,
            40
        )
        .pixels(),
        surface.pixels()
    );

    // Entry foreground selection: accepted for scalar LTR text and kept after destroy.
    let entry = Entry::new("ll").unwrap();
    entry.widget().set_visible(true).unwrap();
    entry.editable().select_region(0, Some(1));
    let entry_snapshot = WidgetPaintSnapshot::capture_entry(&entry, rect(0, 0, 60, 44)).unwrap();
    let mut style = uniform_style(WHITE, GRAY, BLACK, 2);
    style.font_size = crate::hex_h06b_support::TEXT_SIZE;
    let entry_paint = || {
        entry_snapshot
            .clone()
            .paint_entry_with_selection(dejavu(), style, flat(), srgb(GRAY), both())
            .unwrap()
    };
    let before = raster(&entry_paint(), 60, 44);
    assert!(count(&before, GREEN) > 0 && count(&before, BLACK) > 0);
    entry.widget().destroy();
    assert_eq!(raster(&entry_paint(), 60, 44).pixels(), before.pixels());
}

fn scrollbar_input() -> ScrollbarLayoutInput {
    ScrollbarLayoutInput {
        widget: rect(0, 5, 100, 10),
        contents_margin: rect(0, 5, 100, 10),
        trough: rect(10, 5, 80, 10),
        steppers: [
            Some(rect(0, 5, 10, 10)),
            None,
            None,
            Some(rect(90, 5, 10, 10)),
        ],
    }
}

#[test]
fn gadget_captures_handle_empty_unfit_and_clipped_geometry_without_partial_paint() {
    let style = state_style(
        [
            palette(GRAY, BLACK, BLUE),
            palette(GRAY, BLACK, BLUE),
            palette(GREEN, BLACK, BLUE),
            palette(GREEN, BLACK, BLUE),
        ],
        0,
    );
    // Expander: an empty allocation has no disclosure primitives; a border that cannot fit
    // the box refuses the whole paint; a hidden expander paints nothing.
    let expander = Expander::new(None).unwrap();
    expander.widget().set_visible(true).unwrap();
    let arrow = ExpanderRequest::new(10, 10, None, false).unwrap();
    let metrics = ExpanderArrowMetrics {
        horizontal: arrow,
        vertical: arrow,
    };
    let geometry = expander
        .allocate(rect(0, 0, 40, 20), metrics, &mut |_| {
            Err(ExpanderError::InvalidRequest)
        })
        .unwrap();
    let unfit = WidgetPaintSnapshot::capture_expander(&expander, &geometry)
        .unwrap()
        .paint(dejavu(), uniform_style(GRAY, BLACK, BLUE, 15), flat());
    assert!(unfit.is_err(), "{:?}", unfit.err());
    match expander.allocate(rect(0, 0, 0, 0), metrics, &mut |_| {
        Err(ExpanderError::InvalidRequest)
    }) {
        Ok(empty) => {
            let paint = WidgetPaintSnapshot::capture_expander(&expander, &empty)
                .unwrap()
                .paint(dejavu(), style, flat())
                .unwrap();
            assert!(paint.fills().is_empty(), "an empty expander paints nothing");
        }
        Err(_) => {}
    }
    expander.widget().set_visible(false).unwrap();
    assert!(
        WidgetPaintSnapshot::capture_expander(&expander, &geometry)
            .unwrap()
            .paint(dejavu(), style, flat())
            .unwrap()
            .fills()
            .is_empty()
    );

    // Scale: the highlight stops at the slider; a slider taller than the widget refuses the
    // whole paint.
    let scale = Scale::new(
        BoxOrientation::Horizontal,
        Some(Adjustment::new(10.0, 0.0, 100.0, 1.0, 10.0, 0.0).unwrap()),
    )
    .unwrap();
    scale.widget().set_visible(true).unwrap();
    scale.set_draw_value(false).unwrap();
    let scale_metrics = ScaleLayoutMetrics {
        slider: ScaleSize {
            width: 10,
            height: 20,
        },
        value: ScaleSize::default(),
        highlight_minimum_length: 0,
        mark_separation: 0,
        marks: Vec::new(),
        marks_insets: Default::default(),
    };
    let input = ScaleLayoutInput {
        widget_bounds: rect(0, 0, 100, 20),
        range_margin: rect(0, 0, 100, 20),
        contents_margin: rect(0, 0, 100, 20),
        trough_content: rect(0, 8, 100, 4),
    };
    let at_start = WidgetPaintSnapshot::capture_scale(&scale, input, &scale_metrics).unwrap();
    let slider = at_start.scale().unwrap().geometry.slider.unwrap();
    assert_eq!(slider.x(), 5, "value 10 centers the 10 px slider on x = 10");
    let surface = raster(&at_start.paint(dejavu(), style, flat()).unwrap(), 100, 20);
    assert_eq!(
        pixel(&surface, 80, 9),
        GRAY,
        "no highlight beyond the slider"
    );
    let mut tall = input;
    tall.widget_bounds = rect(0, 0, 100, 10);
    tall.range_margin = rect(0, 0, 100, 10);
    tall.contents_margin = rect(0, 0, 100, 10);
    tall.trough_content = rect(0, 4, 100, 2);
    let refused = WidgetPaintSnapshot::capture_scale(&scale, tall, &scale_metrics)
        .and_then(|snapshot| snapshot.paint(dejavu(), style, flat()));
    assert!(refused.is_err());

    // Scrollbar intrinsic clips: an empty external clip leaves nothing, and a clip covering
    // only a stepper keeps the trough's own clip out of it.
    let scrollbar = Scrollbar::new(
        BoxOrientation::Horizontal,
        Some(Adjustment::new(0.0, 0.0, 100.0, 1.0, 10.0, 25.0).unwrap()),
    )
    .unwrap();
    scrollbar.widget().set_visible(true).unwrap();
    let request = RequestedSize::new(4, 4).unwrap();
    let paint = WidgetPaintSnapshot::capture_scrollbar(
        &scrollbar,
        scrollbar_input(),
        ScrollbarLayoutMetrics {
            slider: BoxMeasurement {
                horizontal: request,
                vertical: RequestedSize::new(20, 20).unwrap(),
            },
        },
    )
    .unwrap()
    .paint(dejavu(), style, flat())
    .unwrap();
    let clipped = |clip: VectorClipRect| {
        render(
            &paint
                .prepare_scene_clipped(
                    dims(100, 20),
                    srgb(WHITE),
                    identity_scale(),
                    RgbProfile::Srgb,
                    crate::hex_h06b_support::coverage(),
                    clip,
                )
                .unwrap(),
        )
    };
    let none = clipped(VectorClipRect::new(50.0, 10.0, 50.0, 10.0).unwrap());
    assert_eq!(count(&none, WHITE), 2000);
    let stepper = clipped(VectorClipRect::new(0.0, 0.0, 10.0, 20.0).unwrap());
    assert!(
        count(&stepper, WHITE) < 2000,
        "the stepper paints inside the clip"
    );
    assert_eq!(pixel(&stepper, 15, 9), WHITE, "nothing beyond the clip");
}

#[test]
fn single_line_and_wrapped_scalar_captures_keep_policy_and_rtl_entry_foreground_refuses() {
    // A single-line capture keeps its policy and pixels after the source changes and dies.
    let single = Label::new("one two");
    single.widget().set_visible(true).unwrap();
    single.set_single_line_mode(true).unwrap();
    let captured = WidgetPaintSnapshot::capture_label(&single, rect(0, 0, 200, 48)).unwrap();
    let first = raster(
        &captured
            .clone()
            .paint(dejavu(), text_style(BLACK), flat())
            .unwrap(),
        200,
        48,
    );
    single.set_single_line_mode(false).unwrap();
    single.set_text("a\nb").unwrap();
    single.widget().destroy();
    assert!(captured.label().unwrap().single_line_mode);
    assert_eq!(
        raster(
            &captured.paint(dejavu(), text_style(BLACK), flat()).unwrap(),
            200,
            48
        )
        .pixels(),
        first.pixels()
    );

    // Scalar wrapping boundaries: empty and whitespace-only text draw no ink; a word wider
    // than the allocation breaks only in the character modes and stays inside the frame.
    let height_of = |text: &str, mode: Option<hex_toolkit::widget::LabelWrapMode>| {
        let label = Label::new(text);
        label.widget().set_visible(true).unwrap();
        label.set_xalign(0.0).unwrap();
        label.set_yalign(0.0).unwrap();
        if let Some(mode) = mode {
            label.set_line_wrap(true).unwrap();
            label.set_line_wrap_mode(mode).unwrap();
        }
        let surface = raster(
            &WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 30, 140))
                .unwrap()
                .paint(dejavu(), text_style(BLACK), flat())
                .unwrap(),
            60,
            140,
        );
        let rows: Vec<u32> = (0..140)
            .filter(|y| (0..60).any(|x| pixel(&surface, x, *y) == BLACK))
            .collect();
        let outside = (0..140u32)
            .flat_map(|y| (30..60u32).map(move |x| (x, y)))
            .filter(|(x, y)| pixel(&surface, *x, *y) == BLACK)
            .count();
        (rows.last().copied(), outside)
    };
    use hex_toolkit::widget::LabelWrapMode as Mode;
    assert_eq!(height_of("", Some(Mode::Word)), (None, 0));
    assert_eq!(height_of("   ", Some(Mode::Character)), (None, 0));
    let (word_bottom, word_outside) = height_of("llllllll", Some(Mode::Word));
    let (char_bottom, char_outside) = height_of("llllllll", Some(Mode::Character));
    let (mixed_bottom, _) = height_of("llllllll", Some(Mode::WordCharacter));
    assert_eq!(
        (word_outside, char_outside),
        (0, 0),
        "ink stays in the frame"
    );
    assert!(
        char_bottom > word_bottom,
        "character wrapping breaks the long word"
    );
    assert_eq!(
        mixed_bottom, char_bottom,
        "word-char falls back to characters"
    );

    // An Entry captured right-to-left refuses scalar foreground selection explicitly.
    let entry = Entry::new("ll").unwrap();
    entry.widget().set_visible(true).unwrap();
    entry.editable().select_region(0, Some(1));
    let rtl = WidgetPaintSnapshot::capture_entry_with_context(
        &entry,
        rect(0, 0, 60, 44),
        false,
        WidgetLayoutDirection::RightToLeft,
    )
    .unwrap();
    let mut style = uniform_style(WHITE, GRAY, BLACK, 2);
    style.font_size = crate::hex_h06b_support::TEXT_SIZE;
    let refused = rtl.paint_entry_with_selection(dejavu(), style, flat(), srgb(GRAY), both());
    assert!(
        matches!(
            refused,
            Err(WidgetPaintError::LabelSelectionDirectionUnsupported)
        ),
        "{:?}",
        refused.err()
    );
}
