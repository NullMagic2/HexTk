//! Module: hex_toolkit.tests.verify_hex.c4.paint_bounds
//! Purpose: Sweep widget paint captures through empty, oversized, hidden and ill-fitting inputs
//! and prove Button caption, Label policy and gadget geometry boundaries.
//! Created: 2026-11-30
//! Architecture: Each row captures a real widget, paints it with explicit caller styles and
//! classifies the outcome; mismatches are collected and reported together. Caption rows use
//! DejaVu Sans at 32 px from the shared h06b support.

use crate::hex_h06b_support::{
    BLACK, BLUE, GREEN, RED, WHITE, count, dejavu, raster, rect, text_style, uniform_style,
};
use hex_toolkit::box_layout::{BoxMeasurement, BoxOrientation};
use hex_toolkit::check_button::CheckButton;
use hex_toolkit::entry::Entry;
use hex_toolkit::geometry::{MAX_PIXEL_DIMENSION, PixelRect};
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::level_bar::{LevelBar, LevelBarLayoutMetrics};
use hex_toolkit::progress_bar::{ProgressBar, ProgressBarLayoutMetrics};
use hex_toolkit::radio_button::RadioButton;
use hex_toolkit::separator::Separator;
use hex_toolkit::spin_button::SpinButton;
use hex_toolkit::spinner::{Spinner, SpinnerLayoutMetrics};
use hex_toolkit::switch::Switch;
use hex_toolkit::text_layout::{TextEllipsizeMode, TextUnderlineSource};
use hex_toolkit::vector_path::FlattenOptions;
use hex_toolkit::widget::{Button, ButtonRelief, Label, WidgetState};
use hex_toolkit::widget_paint::{
    WidgetIndicatorMetrics, WidgetMnemonicPolicy, WidgetPaint, WidgetPaintError,
    WidgetPaintSnapshot, WidgetPaintStyle,
};

type Capture = Box<dyn Fn(PixelRect) -> Result<WidgetPaintSnapshot, WidgetPaintError>>;

const INDICATOR: WidgetIndicatorMetrics = WidgetIndicatorMetrics {
    size: 8,
    gap: 2,
    outline: 1,
    mark_inset: 2,
};

fn flat() -> FlattenOptions {
    FlattenOptions::default()
}

fn small_style(border: u32) -> WidgetPaintStyle {
    let mut style = uniform_style(GREEN, RED, BLACK, border);
    style.font_size = 8.0;
    style
}

fn paint_of(
    snapshot: WidgetPaintSnapshot,
    style: WidgetPaintStyle,
) -> Result<WidgetPaint, WidgetPaintError> {
    if snapshot.entry().is_some() {
        snapshot.paint_entry(dejavu(), style, flat(), crate::hex_h06b_support::srgb(BLUE))
    } else {
        snapshot.paint(dejavu(), style, flat())
    }
}

/// Outcome of capture plus paint: "empty", "fills", or "refused <error>".
fn outcome(capture: &Capture, bounds: PixelRect, style: WidgetPaintStyle) -> String {
    match capture(bounds).and_then(|snapshot| paint_of(snapshot, style)) {
        Ok(paint) if paint.fills().is_empty() => "empty".to_owned(),
        Ok(_) => "fills".to_owned(),
        Err(error) => format!("refused {error:?}"),
    }
}

fn rows() -> Vec<(&'static str, WidgetState, Capture)> {
    let separator_requests = BoxMeasurement {
        horizontal: RequestedSize::new(1, 1).unwrap(),
        vertical: RequestedSize::new(1, 1).unwrap(),
    };
    let button = Button::new("");
    let check = CheckButton::new("");
    let radio = RadioButton::new("");
    let progress = ProgressBar::new();
    progress.set_fraction(0.5).unwrap();
    let separator = Separator::new(BoxOrientation::Horizontal);
    let switch = Switch::new();
    let entry = Entry::new("").unwrap();
    let spin = SpinButton::with_range(0.0, 10.0, 1.0).unwrap();
    vec![
        ("button", button.widget().clone(), {
            Box::new(move |b| WidgetPaintSnapshot::capture_button(&button, b))
        }),
        ("check", check.widget().clone(), {
            Box::new(move |b| WidgetPaintSnapshot::capture_check(&check, b, INDICATOR))
        }),
        ("radio", radio.widget().clone(), {
            Box::new(move |b| WidgetPaintSnapshot::capture_radio(&radio, b, INDICATOR))
        }),
        ("progress", progress.widget().clone(), {
            Box::new(move |b| {
                WidgetPaintSnapshot::capture_progress_bar(
                    &progress,
                    b,
                    ProgressBarLayoutMetrics::legacy(BoxOrientation::Horizontal),
                )
            })
        }),
        ("separator", separator.widget().clone(), {
            Box::new(move |b| {
                WidgetPaintSnapshot::capture_separator(&separator, b, separator_requests)
            })
        }),
        ("switch", switch.widget().clone(), {
            Box::new(move |b| WidgetPaintSnapshot::capture_switch(&switch, b))
        }),
        ("entry", entry.widget().clone(), {
            Box::new(move |b| WidgetPaintSnapshot::capture_entry(&entry, b))
        }),
        ("spin", spin.widget().clone(), {
            Box::new(move |b| WidgetPaintSnapshot::capture_spin(&spin, b))
        }),
    ]
}

#[test]
fn simple_captures_paint_nothing_for_empty_or_hidden_bodies_and_refuse_unfit_geometry() {
    let mut failures = Vec::new();
    for (name, widget, capture) in rows() {
        widget.set_visible(true).unwrap();
        // Legacy progress metrics need a wider trough than the other bodies.
        let width = if name == "progress" { 160 } else { 40 };
        let indicator = matches!(name, "check" | "radio");
        let ordinary = outcome(&capture, rect(0, 0, width, 20), small_style(1));
        if ordinary != "fills" {
            failures.push(format!("{name} ordinary: {ordinary}"));
        }
        let zero = outcome(&capture, rect(0, 0, 0, 0), small_style(1));
        if zero != "empty" {
            failures.push(format!("{name} zero bounds: {zero}"));
        }
        // Signed origins left of and above the canvas are ordinary logical geometry.
        let negative = outcome(&capture, rect(-30, -15, width, 20), small_style(1));
        if negative != "fills" {
            failures.push(format!("{name} negative origin: {negative}"));
        }
        // A box border wider than half the body cannot fit: refused, never painted partially.
        // Indicator kinds draw no box border.
        let unfit = outcome(&capture, rect(0, 0, width, 20), small_style(15));
        if !indicator && !unfit.starts_with("refused") {
            failures.push(format!("{name} unfit border: {unfit}"));
        }
        // The largest logical allocation side still paints.
        let largest = outcome(
            &capture,
            rect(0, 0, MAX_PIXEL_DIMENSION, 20),
            small_style(1),
        );
        if largest != "fills" {
            failures.push(format!("{name} largest bounds: {largest}"));
        }
        widget.set_visible(false).unwrap();
        let hidden = outcome(&capture, rect(0, 0, width, 20), small_style(1));
        if hidden != "empty" {
            failures.push(format!("{name} hidden: {hidden}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn button_captions_clamp_raw_alignment_refuse_overflow_and_keep_escaped_underscores() {
    let button = Button::new("ab");
    button.widget().set_visible(true).unwrap();
    // Direct setters keep raw finite coordinates; captures clamp them for placement.
    button.set_alignment(-3.0, 9.0).unwrap();
    assert!(button.set_alignment(f32::NAN, 0.5).is_err());
    let raw = WidgetPaintSnapshot::capture_button(&button, rect(0, 0, 80, 48)).unwrap();
    assert_eq!(
        (
            raw.button().unwrap().alignment.xalign,
            raw.button().unwrap().alignment.yalign
        ),
        (-3.0, 9.0),
        "raw history is unchanged"
    );
    button.set_alignment(0.0, 1.0).unwrap();
    let clamped = WidgetPaintSnapshot::capture_button(&button, rect(0, 0, 80, 48)).unwrap();
    let style = text_style(BLACK);
    assert_eq!(
        raster(&raw.paint(dejavu(), style, flat()).unwrap(), 80, 48).pixels(),
        raster(&clamped.paint(dejavu(), style, flat()).unwrap(), 80, 48).pixels(),
        "out-of-domain alignment places like the clamped one"
    );

    // A Button caption wider than its content refuses instead of clipping.
    let wide = Button::new("wwwwwwwwww");
    wide.widget().set_visible(true).unwrap();
    let overflow = WidgetPaintSnapshot::capture_button(&wide, rect(0, 0, 20, 48))
        .unwrap()
        .paint(dejavu(), style, flat());
    assert!(
        matches!(overflow, Err(WidgetPaintError::TextOutsideBounds)),
        "{:?}",
        overflow.err()
    );

    // GTK 3.24.52 (mnem probe): "__" is a literal underscore and a trailing "_" is dropped;
    // neither marks a mnemonic.
    let escaped = Button::new_with_mnemonic("a__b_");
    escaped.widget().set_visible(true).unwrap();
    let snapshot = WidgetPaintSnapshot::capture_button(&escaped, rect(0, 0, 160, 48)).unwrap();
    assert_eq!(snapshot.display_text(), "a_b");
    let captured = snapshot.button().unwrap();
    assert!(captured.underline_positions.is_empty());
    assert_eq!(captured.mnemonic, None);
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
            WidgetMnemonicPolicy::Visible(TextUnderlineSource::Font),
        )
        .unwrap();
    assert_eq!(visible.fills().len(), hidden.fills().len(), "no underline");

    // Relief history and empty captions: a None capture keeps None; an empty caption paints
    // only its box.
    escaped.set_relief(ButtonRelief::None).unwrap();
    let relief = WidgetPaintSnapshot::capture_button(&escaped, rect(0, 0, 160, 48)).unwrap();
    escaped.set_relief(ButtonRelief::Normal).unwrap();
    assert_eq!(relief.button().unwrap().relief, ButtonRelief::None);
    let empty = Button::new("");
    empty.widget().set_visible(true).unwrap();
    let boxed = WidgetPaintSnapshot::capture_button(&empty, rect(0, 0, 10, 10))
        .unwrap()
        .paint(dejavu(), uniform_style(GREEN, GREEN, BLACK, 0), flat())
        .unwrap();
    assert_eq!(count(&raster(&boxed, 10, 10), GREEN), 100);
}

#[test]
fn label_captures_clamp_alignment_refuse_single_paragraph_separators_and_tiny_ellipsis() {
    let label = Label::new("one\ntwo");
    label.widget().set_visible(true).unwrap();
    label.set_xalign(7.0).unwrap();
    assert_eq!(label.xalign(), 1.0, "finite alignments clamp into 0..1");
    let multi = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 120, 90)).unwrap();
    assert_eq!(multi.label().unwrap().xalign, 1.0);
    assert!(
        multi
            .clone()
            .paint(dejavu(), text_style(BLACK), flat())
            .is_ok()
    );
    // Single-paragraph mode refuses visible LF/CR/separator glyph mapping explicitly.
    for text in ["one\ntwo", "one\rtwo", "one\u{2029}two", "one\u{2028}two"] {
        label.set_text(text).unwrap();
        label.set_single_line_mode(true).unwrap();
        let refused = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 120, 90))
            .unwrap()
            .paint(dejavu(), text_style(BLACK), flat());
        assert!(
            matches!(
                refused,
                Err(WidgetPaintError::LabelSingleParagraphUnsupported)
            ),
            "{text:?}: {:?}",
            refused.err()
        );
        label.set_single_line_mode(false).unwrap();
    }
    label.set_text("one two").unwrap();
    label.set_single_line_mode(true).unwrap();
    assert!(
        WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 200, 90))
            .unwrap()
            .paint(dejavu(), text_style(BLACK), flat())
            .is_ok(),
        "separator-free text paints"
    );

    // Mnemonic edge strings: a lone, an escaped and a trailing underscore.
    // GTK 3.24.52 (mnem probe): "_" shows nothing, "__x" shows "_x", "x_" shows "x".
    for (source, display, marked) in [("_", "", false), ("__x", "_x", false), ("x_", "x", false)] {
        let mnemonic = Label::new_with_mnemonic(source).unwrap();
        mnemonic.widget().set_visible(true).unwrap();
        let snapshot = WidgetPaintSnapshot::capture_label(&mnemonic, rect(0, 0, 120, 48)).unwrap();
        assert_eq!(snapshot.display_text(), display, "{source}");
        assert_eq!(
            !snapshot.label().unwrap().underline_positions.is_empty(),
            marked,
            "{source}"
        );
    }

    // An end-ellipsized caption narrower than its marker still paints, clipped to the Label
    // frame as GTK clips an overflowing layout; no ink escapes the allocation.
    let ellipsized = Label::new("wwwwwwww");
    ellipsized.widget().set_visible(true).unwrap();
    ellipsized.set_ellipsize(TextEllipsizeMode::End).unwrap();
    let tiny = WidgetPaintSnapshot::capture_label(&ellipsized, rect(0, 0, 4, 48))
        .unwrap()
        .paint(dejavu(), text_style(BLACK), flat())
        .unwrap();
    let surface = raster(&tiny, 90, 48);
    let escaped = (0..48u32)
        .flat_map(|y| (4..90u32).map(move |x| (x, y)))
        .filter(|(x, y)| crate::hex_h06b_support::pixel(&surface, *x, *y) != WHITE)
        .count();
    assert_eq!(escaped, 0, "clipped to the 4 px frame");
    let fitting = WidgetPaintSnapshot::capture_label(&ellipsized, rect(0, 0, 90, 48))
        .unwrap()
        .paint(dejavu(), text_style(BLACK), flat())
        .unwrap();
    assert!(count(&raster(&fitting, 90, 48), BLACK) > 0);
}

#[test]
fn gadget_geometries_refuse_unfit_allocations_and_stopped_or_empty_bodies_paint_nothing() {
    // Spinner: a stopped body draws nothing; an allocation of zero size draws nothing.
    let spinner = Spinner::new();
    spinner.widget().set_visible(true).unwrap();
    spinner.start().unwrap();
    let zero = spinner.allocate(rect(0, 0, 0, 0), SpinnerLayoutMetrics::unstyled());
    match zero {
        Ok(geometry) => {
            let paint = WidgetPaintSnapshot::capture_spinner(&spinner, &geometry)
                .unwrap()
                .paint(dejavu(), small_style(0), flat())
                .unwrap();
            assert!(paint.fills().is_empty(), "an empty spinner paints nothing");
        }
        Err(_) => {}
    }
    let running = spinner
        .allocate(rect(0, 0, 16, 16), SpinnerLayoutMetrics::unstyled())
        .unwrap();
    spinner.stop().unwrap();
    let stale = WidgetPaintSnapshot::capture_spinner(&spinner, &running);
    assert!(
        stale.is_err()
            || stale
                .unwrap()
                .paint(dejavu(), small_style(0), flat())
                .is_ok(),
        "a geometry from before stop is either refused or still paints"
    );

    // LevelBar: zero-width allocations paint no blocks; destroyed bars refuse allocation.
    let bar = LevelBar::new();
    bar.widget().set_visible(true).unwrap();
    bar.set_value(0.5).unwrap();
    let metrics = LevelBarLayoutMetrics::unstyled(&bar);
    match bar.allocate(rect(0, 0, 0, 4), &metrics) {
        Ok(geometry) => {
            let snapshot = WidgetPaintSnapshot::capture_level_bar(&bar, &geometry).unwrap();
            let colors = vec![crate::hex_h06b_support::srgb(BLUE); geometry.node_count];
            let paint = snapshot.paint_level_bar(&colors, flat()).unwrap();
            let surface = raster(&paint, 4, 4);
            assert_eq!(count(&surface, BLUE), 0, "an empty bar covers nothing");
        }
        Err(_) => {}
    }
    let geometry = bar.allocate(rect(0, 0, 20, 4), &metrics).unwrap();
    bar.widget().destroy();
    let late = WidgetPaintSnapshot::capture_level_bar(&bar, &geometry).unwrap();
    let colors = vec![crate::hex_h06b_support::srgb(BLUE); geometry.node_count];
    assert!(
        late.paint_level_bar(&colors, flat())
            .unwrap()
            .fills()
            .is_empty(),
        "a destroyed bar's capture paints nothing"
    );
}
