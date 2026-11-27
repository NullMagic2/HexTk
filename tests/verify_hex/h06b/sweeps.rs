//! Module: hex_toolkit.tests.verify_hex.h06b.sweeps
//! Purpose: Sweep paint captures of every simple widget kind, Label policy setters and the
//! shared base selectors through live, equal, invalid and destroyed states.
//! Created: 2026-11-24
//! Architecture: Each row names a member and the step; mismatches are collected and reported
//! together. Paint rows compare rendered pixels of a capture taken before destroy with the same
//! capture painted after destroy, and a capture of the destroyed source with an empty paint.

use crate::hex_h06b_support::{
    BLACK, BLUE, GREEN, RED, WHITE, dejavu, raster, rect, text_style, uniform_style,
};
use hex_toolkit::box_layout::{BoxMeasurement, BoxOrientation};
use hex_toolkit::check_button::CheckButton;
use hex_toolkit::entry::Entry;
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::progress_bar::{ProgressBar, ProgressBarLayoutMetrics};
use hex_toolkit::radio_button::RadioButton;
use hex_toolkit::separator::Separator;
use hex_toolkit::spin_button::SpinButton;
use hex_toolkit::switch::Switch;
use hex_toolkit::text_layout::TextEllipsizeMode;
use hex_toolkit::vector_path::FlattenOptions;
use hex_toolkit::widget::{
    Button, ButtonRelief, Label, LabelJustification, LabelPolicyError, ToggleButton, WidgetError,
    WidgetState,
};
use hex_toolkit::widget_paint::{
    WidgetIndicatorMetrics, WidgetPaint, WidgetPaintError, WidgetPaintSnapshot,
};

type Capture = Box<dyn Fn() -> Result<WidgetPaintSnapshot, WidgetPaintError>>;

fn flat() -> FlattenOptions {
    FlattenOptions::default()
}

fn paint_of(snapshot: WidgetPaintSnapshot) -> Result<WidgetPaint, WidgetPaintError> {
    if snapshot.entry().is_some() {
        snapshot.paint_entry(
            dejavu(),
            style(),
            flat(),
            hex_toolkit::color::ProfiledColor::from_pixel(
                BLUE,
                hex_toolkit::color::RgbProfile::Srgb,
            ),
        )
    } else {
        snapshot.paint(dejavu(), style(), flat())
    }
}

fn style() -> hex_toolkit::widget_paint::WidgetPaintStyle {
    let mut style = uniform_style(GREEN, RED, BLACK, 1);
    style.font_size = 10.0;
    style
}

const INDICATOR: WidgetIndicatorMetrics = WidgetIndicatorMetrics {
    size: 12,
    gap: 2,
    outline: 1,
    mark_inset: 3,
};

#[test]
fn captures_of_every_simple_kind_outlive_their_source_and_destroyed_sources_paint_nothing() {
    let bounds = rect(0, 0, 60, 20);
    let requests = BoxMeasurement {
        horizontal: RequestedSize::new(1, 1).unwrap(),
        vertical: RequestedSize::new(1, 1).unwrap(),
    };
    let label = Label::new("lab");
    let button = Button::new("btn");
    let toggle = ToggleButton::new("tog");
    let check = CheckButton::new("chk");
    let radio = RadioButton::new("rad");
    let progress = ProgressBar::new();
    progress.set_fraction(0.5).unwrap();
    let separator = Separator::new(BoxOrientation::Horizontal);
    let switch = Switch::new();
    let entry = Entry::new("ent").unwrap();
    let spin = SpinButton::with_range(0.0, 10.0, 1.0).unwrap();
    spin.set_value(3.0).unwrap();
    let rows: Vec<(&str, WidgetState, Capture)> = vec![
        ("label", label.widget().clone(), {
            let label = label.clone();
            Box::new(move || WidgetPaintSnapshot::capture_label(&label, bounds))
        }),
        ("button", button.widget().clone(), {
            let button = button.clone();
            Box::new(move || WidgetPaintSnapshot::capture_button(&button, bounds))
        }),
        ("toggle", toggle.widget().clone(), {
            let toggle = toggle.clone();
            Box::new(move || WidgetPaintSnapshot::capture_toggle(&toggle, bounds))
        }),
        ("check", check.widget().clone(), {
            let check = check.clone();
            Box::new(move || WidgetPaintSnapshot::capture_check(&check, bounds, INDICATOR))
        }),
        ("radio", radio.widget().clone(), {
            let radio = radio.clone();
            Box::new(move || WidgetPaintSnapshot::capture_radio(&radio, bounds, INDICATOR))
        }),
        ("progress", progress.widget().clone(), {
            let progress = progress.clone();
            Box::new(move || {
                WidgetPaintSnapshot::capture_progress_bar(
                    &progress,
                    rect(0, 0, 160, 20),
                    ProgressBarLayoutMetrics::legacy(BoxOrientation::Horizontal),
                )
            })
        }),
        ("separator", separator.widget().clone(), {
            let separator = separator.clone();
            Box::new(move || WidgetPaintSnapshot::capture_separator(&separator, bounds, requests))
        }),
        ("switch", switch.widget().clone(), {
            let switch = switch.clone();
            Box::new(move || WidgetPaintSnapshot::capture_switch(&switch, bounds))
        }),
        ("entry", entry.widget().clone(), {
            let entry = entry.clone();
            Box::new(move || WidgetPaintSnapshot::capture_entry(&entry, bounds))
        }),
        ("spin", spin.widget().clone(), {
            let spin = spin.clone();
            Box::new(move || WidgetPaintSnapshot::capture_spin(&spin, bounds))
        }),
    ];
    let mut failures = Vec::new();
    for (name, widget, capture) in &rows {
        widget.set_visible(true).unwrap();
        let live = match capture() {
            Ok(snapshot) => snapshot,
            Err(error) => {
                failures.push(format!("{name} live capture: {error:?}"));
                continue;
            }
        };
        if !live.is_visible() {
            failures.push(format!("{name} live capture is not visible"));
        }
        let before = match paint_of(live.clone()) {
            Ok(paint) => paint,
            Err(error) => {
                failures.push(format!("{name} live paint: {error:?}"));
                continue;
            }
        };
        if before.fills().is_empty() {
            failures.push(format!("{name} live paint has no fills"));
        }
        let pixels = raster(&before, 160, 20).pixels().to_vec();
        widget.destroy();
        match paint_of(live) {
            Ok(after) if raster(&after, 160, 20).pixels() == pixels.as_slice() => {}
            other => failures.push(format!("{name} capture after destroy: {:?}", other.err())),
        }
        match capture() {
            Ok(dead) => {
                if dead.is_visible() {
                    failures.push(format!("{name} destroyed capture is visible"));
                }
                match paint_of(dead) {
                    Ok(paint) if paint.fills().is_empty() => {}
                    Ok(_) => failures.push(format!("{name} destroyed capture paints")),
                    Err(error) => failures.push(format!("{name} destroyed paint: {error:?}")),
                }
            }
            Err(error) => failures.push(format!("{name} destroyed capture refused: {error:?}")),
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
    let checker = CheckButton::new("x");
    checker.widget().set_visible(true).unwrap();
    for (case, metrics) in [
        (
            "zero size",
            WidgetIndicatorMetrics {
                size: 0,
                ..INDICATOR
            },
        ),
        (
            "outline over half",
            WidgetIndicatorMetrics {
                outline: 7,
                ..INDICATOR
            },
        ),
        (
            "inset over half",
            WidgetIndicatorMetrics {
                mark_inset: 6,
                ..INDICATOR
            },
        ),
        (
            "taller than content",
            WidgetIndicatorMetrics {
                size: 30,
                ..INDICATOR
            },
        ),
    ] {
        let refused = WidgetPaintSnapshot::capture_check(&checker, rect(0, 0, 60, 20), metrics)
            .and_then(paint_of);
        assert!(
            matches!(refused, Err(WidgetPaintError::IndicatorMetrics)),
            "{case}: {:?}",
            refused.err()
        );
    }
    let empty = WidgetPaintSnapshot::capture_button(&Button::new("x"), rect(0, 0, 0, 0)).unwrap();
    assert!(
        paint_of(empty).unwrap().fills().is_empty(),
        "empty bounds paint nothing"
    );
    let relief = Button::new("r");
    relief.widget().set_visible(true).unwrap();
    relief.set_relief(ButtonRelief::None).unwrap();
    let captured = WidgetPaintSnapshot::capture_button(&relief, bounds).unwrap();
    relief.set_relief(ButtonRelief::Normal).unwrap();
    relief.widget().destroy();
    assert_eq!(
        captured.button().unwrap().relief,
        ButtonRelief::None,
        "relief history is kept"
    );
    let _ = (WHITE, text_style);
}

#[test]
fn label_policy_setters_commit_changed_only_refuse_invalid_values_and_end_at_destroy() {
    let label = Label::new("_Name");
    let changes = std::rc::Rc::new(std::cell::RefCell::new(0));
    let sink = changes.clone();
    label.connect_changed(move |_| *sink.borrow_mut() += 1);
    let mut failures = Vec::new();
    let mut step = |name: &str, apply: &dyn Fn() -> bool, delivered: usize| {
        *changes.borrow_mut() = 0;
        let accepted = apply();
        let count = *changes.borrow();
        if (accepted, count) != (delivered > 0 || name.ends_with("equal"), delivered) {
            failures.push(format!("{name}: accepted={accepted} changes={count}"));
        }
    };
    step(
        "use-underline",
        &|| label.set_use_underline(true).is_ok(),
        1,
    );
    step(
        "use-underline equal",
        &|| label.set_use_underline(true).is_ok(),
        0,
    );
    step(
        "justify",
        &|| label.set_justify(LabelJustification::Center).is_ok(),
        1,
    );
    step(
        "justify equal",
        &|| label.set_justify(LabelJustification::Center).is_ok(),
        0,
    );
    step(
        "ellipsize",
        &|| label.set_ellipsize(TextEllipsizeMode::End).is_ok(),
        1,
    );
    step("width-chars", &|| label.set_width_chars(4).is_ok(), 1);
    step("width-chars equal", &|| label.set_width_chars(4).is_ok(), 0);
    step(
        "max-width-chars",
        &|| label.set_max_width_chars(8).is_ok(),
        1,
    );
    step(
        "single-line",
        &|| label.set_single_line_mode(true).is_ok(),
        1,
    );
    step("lines", &|| label.set_lines(2).is_ok(), 1);
    step(
        "text with mnemonic",
        &|| label.set_text_with_mnemonic("_Other").is_ok(),
        1,
    );
    assert!(failures.is_empty(), "{failures:#?}");
    assert_eq!(label.text(), "Other");
    assert_eq!(
        label.mnemonic_keyval(),
        hex_toolkit::keysym::lower_keyval(u32::from('O'))
    );
    *changes.borrow_mut() = 0;
    // gtk_label_set_lines has no range guard; only the property path refuses below -1.
    assert_eq!(
        label.set_lines_property(-2),
        Err(LabelPolicyError::InvalidLines)
    );
    assert!(
        label.set_xalign(f32::NAN).is_err(),
        "nonfinite alignment refuses"
    );
    assert_eq!(*changes.borrow(), 0, "refused values deliver nothing");
    assert_eq!(label.xalign(), 0.5);
    label.set_xalign(7.0).unwrap();
    assert_eq!(label.xalign(), 1.0, "finite alignments clamp");
    let kept = (
        label.justify(),
        label.ellipsize(),
        label.width_chars(),
        label.text(),
    );
    *changes.borrow_mut() = 0;
    label.widget().destroy();
    let destroyed = [
        label.set_justify(LabelJustification::Fill).is_err(),
        label.set_ellipsize(TextEllipsizeMode::None).is_err(),
        label.set_width_chars(1).is_err(),
        label.set_single_line_mode(false).is_err(),
        label.set_use_underline(false).is_err(),
        label.set_text("late").is_err(),
        label.set_lines(1).is_err(),
    ];
    assert!(destroyed.iter().all(|refused| *refused), "{destroyed:?}");
    assert_eq!(*changes.borrow(), 0, "a destroyed label delivers nothing");
    assert_eq!(
        (
            label.justify(),
            label.ellipsize(),
            label.width_chars(),
            label.text()
        ),
        kept,
        "terminal destroy keeps the last policy"
    );
}

#[test]
fn base_selectors_default_commit_changed_only_and_refuse_after_destroy() {
    let button = Button::new("b");
    let widget = button.widget();
    assert!(widget.focus_on_click(), "focus-on-click defaults on");
    assert!(!widget.can_default(), "can-default defaults off");
    assert!(widget.receives_default(), "GtkButton sets receives-default");
    assert!(!widget.no_show_all());
    let plain = WidgetState::new();
    assert!(!plain.receives_default(), "the base default is off");
    let log = crate::hex_h06b_support::Log::default();
    for (name, connect) in [
        (
            "focus",
            widget.connect_focus_on_click_changed({
                let sink = log.clone();
                move |change| sink.push(format!("focus {}", change.current))
            }),
        ),
        (
            "can",
            widget.connect_can_default_changed({
                let sink = log.clone();
                move |change| sink.push(format!("can {}", change.current))
            }),
        ),
        (
            "receives",
            widget.connect_receives_default_changed({
                let sink = log.clone();
                move |change| sink.push(format!("receives {}", change.current))
            }),
        ),
        (
            "no-show-all",
            widget.connect_no_show_all_changed({
                let sink = log.clone();
                move |change| sink.push(format!("no-show-all {}", change.current))
            }),
        ),
    ] {
        assert!(connect.is_ok(), "{name}");
    }
    button.set_focus_on_click(false).unwrap();
    button.set_focus_on_click(false).unwrap();
    widget.set_can_default(true).unwrap();
    widget.set_can_default(true).unwrap();
    widget.set_receives_default(false).unwrap();
    widget.set_no_show_all(true).unwrap();
    widget.set_no_show_all(true).unwrap();
    assert_eq!(
        log.take(),
        [
            "focus false",
            "can true",
            "receives false",
            "no-show-all true"
        ],
        "each selector commits once per real change"
    );
    assert!(
        !button.focus_on_click(),
        "the Button view shares the base selector"
    );
    widget.destroy();
    assert_eq!(button.set_focus_on_click(true), Err(WidgetError::Destroyed));
    assert_eq!(widget.set_can_default(false), Err(WidgetError::Destroyed));
    assert_eq!(
        widget.set_receives_default(true),
        Err(WidgetError::Destroyed)
    );
    assert!(widget.set_no_show_all(false).is_err());
    assert!(log.take().is_empty());
    assert_eq!(
        (
            widget.focus_on_click(),
            widget.can_default(),
            widget.receives_default(),
            widget.no_show_all()
        ),
        (false, true, false, true),
        "destroyed widgets keep their selectors"
    );
    assert!(
        widget.connect_no_show_all_changed(|_| {}).is_err(),
        "destroyed widgets admit no observers"
    );
}
