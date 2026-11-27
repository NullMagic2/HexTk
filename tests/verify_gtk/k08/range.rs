//! Module: hex_toolkit.tests.verify_gtk.k08.range
//! Purpose: Sweep GtkAdjustment members and properties, GtkRange and GtkScale members,
//! properties, guarded inputs, constructors and signals in every phase against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/range.out (V/probes/gtk-k08/range.c). Adjustment rows run
//! on a fresh Adjustment::new(5, 0, 100, 1, 10, 0) and log notify names ("n:value") with changed
//! and value-changed. Range rows run on a fresh Scale::with_range(H, 0, 100, 1) (the twin of
//! gtk_scale_new_with_range) and log the scale's notify names with the range's value-changed,
//! adjust-bounds, change-value and move-slider and its adjustment's changed ("adj-changed").
//! Scroll actions print as GtkScrollType integers, as the probe does.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{KEY_FIELDS, Log, SignalCase, check_signal, destroyed_or, refused};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::adjustment::{Adjustment, AdjustmentProperty};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::range::{
    RangeAction, RangeModel, RangeProperty, RangePropertyValue, RangeSensitivity,
};
use hex_toolkit::scale::{Scale, ScalePosition, ScaleProperty, ScalePropertyValue};
use hex_toolkit::scrollbar::Scrollbar;
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/range.out");
const UPPER: f64 = 100.0;
/// Destroyed rows under terminal destroy: the range keeps its adjustment and refuses writes
/// (GTK's drops it, reads 0 and builds a new one); a destroyed get_layout reads null.
const DESTROYED_ROWS: [(&str, &str); 23] = [
    ("set_range", "0.000 100.000 0.000|[]"),
    ("set_increments", "1.000 10.000|[]"),
    ("set_inverted", "0|[]"),
    ("set_flippable", "1|[]"),
    ("set_fill_level", "max|[]"),
    ("set_show_fill_level", "0|[]"),
    ("set_restrict_to_fill_level", "1|[]"),
    ("set_round_digits", "0|[]"),
    ("set_lower_stepper_sensitivity", "0|[]"),
    ("set_upper_stepper_sensitivity", "0|[]"),
    ("set_min_slider_size", "1|[]"),
    ("set_slider_size_fixed", "1|[]"),
    ("set_adjustment", "other 0.000|[]"),
    ("change-value", "0 0.000|[]"),
    ("move-slider", "0.000|[]"),
    ("move-slider page", "0.000|[]"),
    ("move-slider end", "0.000|[]"),
    ("set_digits", "0 0|[]"),
    ("set_draw_value", "1 0 null|[]"),
    ("scale getters", "0 1 1 2 null|[]"),
    ("set_has_origin", "1|[]"),
    ("set_value_pos", "2|[]"),
    ("mark stop", "0.000|[]"),
];

fn fraction(value: f64) -> String {
    format!("{value:.3}")
}

/// G_MAXDOUBLE, the unset fill level, prints as "max" (the probe's level()).
fn level(value: f64) -> String {
    if value >= f64::MAX {
        "max".to_owned()
    } else {
        fraction(value)
    }
}

fn b01(value: bool) -> &'static str {
    if value { "1" } else { "0" }
}

fn scroll_type(action: RangeAction) -> i32 {
    match action {
        RangeAction::None => 0,
        RangeAction::Jump => 1,
        RangeAction::StepBackward => 2,
        RangeAction::StepForward => 3,
        RangeAction::PageBackward => 4,
        RangeAction::PageForward => 5,
        RangeAction::StepUp => 6,
        RangeAction::StepDown => 7,
        RangeAction::PageUp => 8,
        RangeAction::PageDown => 9,
        RangeAction::StepLeft => 10,
        RangeAction::StepRight => 11,
        RangeAction::PageLeft => 12,
        RangeAction::PageRight => 13,
        RangeAction::Start => 14,
        RangeAction::End => 15,
    }
}

fn sensitivity(value: RangeSensitivity) -> i32 {
    match value {
        RangeSensitivity::Auto => 0,
        RangeSensitivity::On => 1,
        RangeSensitivity::Off => 2,
    }
}

fn sensitivity_nick(value: RangeSensitivity) -> &'static str {
    match value {
        RangeSensitivity::Auto => "auto",
        RangeSensitivity::On => "on",
        RangeSensitivity::Off => "off",
    }
}

fn position(value: ScalePosition) -> i32 {
    match value {
        ScalePosition::Left => 0,
        ScalePosition::Right => 1,
        ScalePosition::Top => 2,
        ScalePosition::Bottom => 3,
    }
}

fn position_nick(value: ScalePosition) -> &'static str {
    ["left", "right", "top", "bottom"][position(value) as usize]
}

fn adjustment() -> Adjustment {
    Adjustment::new(5.0, 0.0, UPPER, 1.0, 10.0, 0.0).unwrap()
}

fn adj_state(a: &Adjustment) -> String {
    let s = a.snapshot();
    format!(
        "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3}",
        s.value, s.lower, s.upper, s.step_increment, s.page_increment, s.page_size
    )
}

fn watch_adjustment(a: &Adjustment, log: &Log) {
    let sink = log.clone();
    a.connect_property_notify(move |event| sink.push(&format!("n:{}", event.property.name())));
    let sink = log.clone();
    a.connect_changed(move |_| sink.push("changed"));
    let sink = log.clone();
    a.connect_value_changed(move |_| sink.push("value-changed"));
}

type AdjStep = fn(&Adjustment, &Log);

fn adjustment_steps() -> Vec<(&'static str, AdjStep)> {
    vec![
        ("new", |_, _| {}),
        ("set_value", |a, _| {
            let _ = a.set_value(50.0);
            let _ = a.set_value(50.0);
        }),
        ("set_value high", |a, _| {
            let _ = a.set_value(200.0);
        }),
        ("set_value low", |a, _| {
            let _ = a.set_value(-5.0);
        }),
        ("set_value page", |a, log| {
            let _ = a.set_page_size(10.0);
            log.take();
            let _ = a.set_value(200.0);
        }),
        ("set_lower", |a, _| {
            let _ = a.set_lower(10.0);
            let _ = a.set_lower(10.0);
        }),
        ("set_upper", |a, _| {
            let _ = a.set_upper(2.0);
            let _ = a.set_upper(2.0);
        }),
        ("set_step_increment", |a, _| {
            let _ = a.set_step_increment(3.0);
            let _ = a.set_step_increment(3.0);
        }),
        ("set_page_increment", |a, _| {
            let _ = a.set_page_increment(30.0);
            let _ = a.set_page_increment(30.0);
        }),
        ("set_page_size", |a, _| {
            let _ = a.set_page_size(20.0);
            let _ = a.set_page_size(20.0);
        }),
        ("configure same", |a, _| {
            let _ = a.configure(5.0, 0.0, UPPER, 1.0, 10.0, 0.0);
        }),
        ("configure", |a, _| {
            let _ = a.configure(40.0, 10.0, 50.0, 2.0, 5.0, 5.0);
        }),
        ("configure value", |a, _| {
            let _ = a.configure(40.0, 0.0, UPPER, 1.0, 10.0, 0.0);
        }),
        ("configure clamp", |a, _| {
            let _ = a.configure(500.0, 0.0, UPPER, 1.0, 10.0, 10.0);
        }),
        ("clamp_page", |a, log| {
            let _ = a.set_page_size(10.0);
            log.take();
            let _ = a.clamp_page(20.0, 30.0);
        }),
        ("clamp_page inside", |a, log| {
            let _ = a.set_page_size(10.0);
            let _ = a.set_value(20.0);
            log.take();
            let _ = a.clamp_page(22.0, 25.0);
        }),
        ("clamp_page low", |a, log| {
            let _ = a.set_page_size(10.0);
            let _ = a.set_value(50.0);
            log.take();
            let _ = a.clamp_page(10.0, 15.0);
        }),
        ("clamp_page outside", |a, log| {
            let _ = a.set_page_size(10.0);
            log.take();
            let _ = a.clamp_page(-50.0, 500.0);
        }),
        ("changed", |a, _| a.changed()),
        ("value_changed", |a, _| a.value_changed()),
        ("freeze", |a, log| {
            a.freeze_notify();
            let _ = a.set_lower(1.0);
            let _ = a.set_value(7.0);
            let _ = a.set_upper(90.0);
            log.push("thaw");
            a.thaw_notify();
        }),
        ("reentrant set_value", |a, _| {
            let weak = a.downgrade();
            a.connect_value_changed(move |_| {
                if let Some(a) = weak.upgrade() {
                    if a.get_value() > 60.0 {
                        let _ = a.set_value(60.0);
                    }
                }
            });
            let _ = a.set_value(80.0);
        }),
        ("set_lower above value", |a, _| {
            let _ = a.set_lower(50.0);
        }),
        ("crossed bounds", |a, log| {
            let _ = a.set_lower(200.0);
            log.take();
            let _ = a.set_value(70.0);
        }),
        ("negative page size", |a, log| {
            let _ = a.set_page_size(-10.0);
            log.take();
            let _ = a.set_value(200.0);
        }),
    ]
}

#[test]
fn adjustment_members_clamp_signal_and_notify_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("adjustment members");
        for (name, step) in adjustment_steps() {
            let a = adjustment();
            let log = Log::default();
            watch_adjustment(&a, &log);
            step(&a, &log);
            let got = format!("{}|{}", adj_state(&a), log.take());
            sweep.check(
                name,
                "adj",
                got.as_str(),
                table.want(&format!("adj|{name}")),
            );
        }
        for (step, page) in [
            (1.0, 10.0),
            (0.0, 10.0),
            (0.0, 0.0),
            (-3.0, 2.0),
            (5.0, 5.0),
            (4.0, 0.0),
        ] {
            let a = Adjustment::new(0.0, 0.0, UPPER, step, page, 0.0).unwrap();
            let key = format!("adj|minimum_increment {step} {page}");
            let got = format!("{}|[]", fraction(a.get_minimum_increment()));
            sweep.check(&key, "adj", got.as_str(), table.want(&key));
        }
        sweep.finish();
    });
}

#[test]
#[ignore = "question: GTK's gtk_adjustment_clamp_page has no lower <= upper guard and moves the \
            page (value 10); HexTk refuses reversed bounds with InvertedPage, which the original \
            tests/core adjustment test requires"]
fn adjustment_clamp_page_with_reversed_bounds_moves_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let a = adjustment();
        let log = Log::default();
        watch_adjustment(&a, &log);
        let _ = a.set_page_size(10.0);
        log.take();
        let _ = a.clamp_page(30.0, 20.0);
        let got = format!("{}|{}", adj_state(&a), log.take());
        assert_eq!(got, table.want("adj|clamp_page reversed"));
    });
}

#[test]
fn adjustment_properties_round_trip_and_notify_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("adjustment properties");
        let samples = [
            (AdjustmentProperty::Value, 42.0),
            (AdjustmentProperty::Lower, -10.0),
            (AdjustmentProperty::Upper, 300.0),
            (AdjustmentProperty::StepIncrement, 2.0),
            (AdjustmentProperty::PageIncrement, 20.0),
            (AdjustmentProperty::PageSize, 5.0),
        ];
        for (property, value) in samples {
            let a = adjustment();
            let log = Log::default();
            watch_adjustment(&a, &log);
            let default = fraction(a.property(property));
            let _ = a.set_numeric_property(property, value);
            let after = fraction(a.property(property));
            let first = log.take();
            let _ = a.set_numeric_property(property, value);
            let got = format!("{default}|{after}|{first}|{}", log.take());
            let key = format!("adjprop|{}", property.name());
            sweep.check(&key, "adjprop", got.as_str(), table.want(&key));
        }
        sweep.finish();
    });
}

fn scale() -> Scale {
    Scale::with_range(BoxOrientation::Horizontal, 0.0, UPPER, 1.0).unwrap()
}

fn watch_range(scale: &Scale, log: &Log) {
    let range = scale.range();
    let sink = log.clone();
    scale
        .widget()
        .connect_notify(None, move |event| sink.push(&format!("n:{}", event.name)));
    let sink = log.clone();
    range.connect_value_changed(move |_| sink.push("value-changed"));
    let sink = log.clone();
    range.connect_adjust_bounds(move |value| sink.push(&format!("adjust-bounds {value:.3}")));
    let sink = log.clone();
    range.connect_change_value(move |request| {
        let action = scroll_type(request.action);
        sink.push(&format!("change-value {action} {:.3}", request.value));
        false
    });
    let sink = log.clone();
    range.connect_move_slider(move |action| {
        sink.push(&format!("move-slider {}", scroll_type(*action)))
    });
    let sink = log.clone();
    range
        .adjustment()
        .connect_changed(move |_| sink.push("adj-changed"));
}

fn getters(r: &RangeModel) -> String {
    format!(
        "{:.3} {} {} {} {} {} {} {} {} {} {}",
        r.get_value(),
        b01(r.get_inverted()),
        b01(r.get_flippable()),
        level(r.get_fill_level()),
        b01(r.get_show_fill_level()),
        b01(r.get_restrict_to_fill_level()),
        r.get_round_digits(),
        sensitivity(r.get_lower_stepper_sensitivity()),
        sensitivity(r.get_upper_stepper_sensitivity()),
        r.get_min_slider_size(),
        b01(r.get_slider_size_fixed())
    )
}

fn layout(s: &Scale) -> &'static str {
    match s.get_layout() {
        Ok(Some(_)) => "layout",
        _ => "null",
    }
}

type Member = fn(&Scale, &RangeModel, &Log) -> String;

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("get_value", |_, r, _| fraction(r.get_value())),
        ("set_value", |_, r, _| {
            let _ = r.set_value(42.0);
            let _ = r.set_value(42.0);
            fraction(r.get_value())
        }),
        ("set_range", |_, r, _| {
            let _ = r.set_range(10.0, 20.0);
            let _ = r.set_range(10.0, 20.0);
            let a = r.adjustment();
            format!(
                "{:.3} {:.3} {:.3}",
                a.get_lower(),
                a.get_upper(),
                r.get_value()
            )
        }),
        ("set_increments", |_, r, _| {
            let _ = r.set_increments(2.0, 20.0);
            let _ = r.set_increments(2.0, 20.0);
            let a = r.adjustment();
            format!(
                "{:.3} {:.3}",
                a.get_step_increment(),
                a.get_page_increment()
            )
        }),
        ("set_inverted", |_, r, _| {
            r.set_inverted(true);
            r.set_inverted(true);
            b01(r.get_inverted()).to_owned()
        }),
        ("set_flippable", |_, r, _| {
            r.set_flippable(false);
            r.set_flippable(false);
            b01(r.get_flippable()).to_owned()
        }),
        ("set_fill_level", |_, r, _| {
            let _ = r.set_fill_level(50.0);
            let _ = r.set_fill_level(50.0);
            level(r.get_fill_level())
        }),
        ("set_show_fill_level", |_, r, _| {
            r.set_show_fill_level(true);
            r.set_show_fill_level(true);
            b01(r.get_show_fill_level()).to_owned()
        }),
        ("set_restrict_to_fill_level", |_, r, _| {
            let _ = r.set_restrict_to_fill_level(false);
            let _ = r.set_restrict_to_fill_level(false);
            b01(r.get_restrict_to_fill_level()).to_owned()
        }),
        ("set_round_digits", |_, r, _| {
            let _ = r.set_round_digits(2);
            let _ = r.set_round_digits(2);
            r.get_round_digits().to_string()
        }),
        ("set_lower_stepper_sensitivity", |_, r, _| {
            r.set_lower_stepper_sensitivity(RangeSensitivity::Off);
            r.set_lower_stepper_sensitivity(RangeSensitivity::Off);
            sensitivity(r.get_lower_stepper_sensitivity()).to_string()
        }),
        ("set_upper_stepper_sensitivity", |_, r, _| {
            r.set_upper_stepper_sensitivity(RangeSensitivity::On);
            r.set_upper_stepper_sensitivity(RangeSensitivity::On);
            sensitivity(r.get_upper_stepper_sensitivity()).to_string()
        }),
        ("set_min_slider_size", |_, r, _| {
            let _ = r.set_min_slider_size(30);
            let _ = r.set_min_slider_size(30);
            r.get_min_slider_size().to_string()
        }),
        ("set_slider_size_fixed", |_, r, _| {
            r.set_slider_size_fixed(false);
            r.set_slider_size_fixed(false);
            b01(r.get_slider_size_fixed()).to_owned()
        }),
        ("set_adjustment", |_, r, _| {
            let a = Adjustment::new(7.0, 0.0, 10.0, 1.0, 2.0, 0.0).unwrap();
            r.set_adjustment(a.clone());
            r.set_adjustment(a.clone());
            let same = if r.adjustment().same_owner(&a) {
                "same"
            } else {
                "other"
            };
            format!("{same} {:.3}", r.get_value())
        }),
        ("getters", |_, r, _| getters(r)),
        ("restrict value", |_, r, log| {
            let _ = r.set_fill_level(50.0);
            log.take();
            let _ = r.set_value(80.0);
            fraction(r.get_value())
        }),
        ("change-value", |_, r, _| {
            let _ = r.change_value(RangeAction::Jump, 30.4);
            format!("0 {:.3}", r.get_value())
        }),
        ("move-slider", |_, r, _| {
            let _ = r.move_slider(RangeAction::StepForward);
            fraction(r.get_value())
        }),
        ("move-slider page", |_, r, _| {
            let _ = r.move_slider(RangeAction::PageForward);
            fraction(r.get_value())
        }),
        ("move-slider end", |_, r, _| {
            let _ = r.move_slider(RangeAction::End);
            fraction(r.get_value())
        }),
        ("set_digits", |s, r, _| {
            let _ = s.set_digits(2);
            let _ = s.set_digits(2);
            format!("{} {}", s.digits(), r.get_round_digits())
        }),
        ("set_draw_value", |s, r, _| {
            let _ = s.set_draw_value(false);
            let _ = s.set_draw_value(false);
            format!(
                "{} {} {}",
                b01(s.draw_value()),
                r.get_round_digits(),
                layout(s)
            )
        }),
        ("set_has_origin", |s, _, _| {
            s.set_has_origin(false);
            s.set_has_origin(false);
            b01(s.has_origin()).to_owned()
        }),
        ("set_value_pos", |s, _, _| {
            s.set_value_position(ScalePosition::Bottom);
            s.set_value_position(ScalePosition::Bottom);
            position(s.value_position()).to_string()
        }),
        ("marks", |s, _, _| {
            let _ = s.add_mark(30.0, ScalePosition::Top, Some("x"));
            let _ = s.add_mark(70.0, ScalePosition::Bottom, None);
            s.clear_marks();
            "-".to_owned()
        }),
        ("mark stop", |s, r, _| {
            let _ = s.add_mark(30.0, ScalePosition::Top, None);
            for _ in 0..4 {
                let _ = r.move_slider(RangeAction::PageForward);
            }
            fraction(r.get_value())
        }),
        ("scale getters", |s, _, _| {
            format!(
                "{} {} {} {} {}",
                s.digits(),
                b01(s.draw_value()),
                b01(s.has_origin()),
                position(s.value_position()),
                layout(s)
            )
        }),
    ]
}

fn sweep_members(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (name, run) in members().into_iter().filter(|(n, _)| names.contains(n)) {
                let scale = scale();
                let _placed = scene.place(&OwnedWidget::new(scale.clone()), phase);
                let log = Log::default();
                watch_range(&scale, &log);
                let result = run(&scale, &scale.range(), &log);
                let got = format!("{result}|{}", log.take());
                let mut want = table.want(&format!("{}|{name}", phase.label()));
                if phase == Phase::Destroyed {
                    want = destroyed_or(&DESTROYED_ROWS, name, want);
                }
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn range_value_members_act_like_gtk_in_every_phase() {
    sweep_members(
        "range values",
        &[
            "get_value",
            "set_value",
            "set_range",
            "set_increments",
            "set_adjustment",
            "restrict value",
        ],
    );
}

#[test]
fn range_policy_members_act_like_gtk_in_every_phase() {
    sweep_members(
        "range policies",
        &[
            "set_inverted",
            "set_flippable",
            "set_fill_level",
            "set_show_fill_level",
            "set_restrict_to_fill_level",
            "set_round_digits",
            "set_lower_stepper_sensitivity",
            "set_upper_stepper_sensitivity",
            "set_min_slider_size",
            "set_slider_size_fixed",
            "getters",
        ],
    );
}

#[test]
fn range_actions_emit_change_value_and_move_slider_like_gtk_in_every_phase() {
    sweep_members(
        "range actions",
        &[
            "change-value",
            "move-slider",
            "move-slider page",
            "move-slider end",
            "mark stop",
        ],
    );
}

#[test]
fn scale_members_act_like_gtk_in_every_phase() {
    sweep_members(
        "scale members",
        &[
            "set_digits",
            "set_draw_value",
            "set_has_origin",
            "set_value_pos",
            "marks",
            "scale getters",
        ],
    );
}

enum Write {
    Range(RangeProperty, fn() -> RangePropertyValue),
    Scale(ScaleProperty, ScalePropertyValue),
}

fn writes() -> Vec<(&'static str, Write)> {
    use RangePropertyValue as R;
    vec![
        (
            "adjustment",
            Write::Range(RangeProperty::Adjustment, || {
                R::Adjustment(Some(
                    Adjustment::new(5.0, 0.0, 50.0, 5.0, 10.0, 0.0).unwrap(),
                ))
            }),
        ),
        (
            "fill-level",
            Write::Range(RangeProperty::FillLevel, || R::Float(40.0)),
        ),
        (
            "inverted",
            Write::Range(RangeProperty::Inverted, || R::Bool(true)),
        ),
        (
            "lower-stepper-sensitivity",
            Write::Range(RangeProperty::LowerStepperSensitivity, || {
                R::Sensitivity(RangeSensitivity::Off)
            }),
        ),
        (
            "restrict-to-fill-level",
            Write::Range(RangeProperty::RestrictToFillLevel, || R::Bool(false)),
        ),
        (
            "round-digits",
            Write::Range(RangeProperty::RoundDigits, || R::I32(3)),
        ),
        (
            "show-fill-level",
            Write::Range(RangeProperty::ShowFillLevel, || R::Bool(true)),
        ),
        (
            "upper-stepper-sensitivity",
            Write::Range(RangeProperty::UpperStepperSensitivity, || {
                R::Sensitivity(RangeSensitivity::On)
            }),
        ),
        (
            "digits",
            Write::Scale(ScaleProperty::Digits, ScalePropertyValue::I32(3)),
        ),
        (
            "draw-value",
            Write::Scale(ScaleProperty::DrawValue, ScalePropertyValue::Bool(false)),
        ),
        (
            "has-origin",
            Write::Scale(ScaleProperty::HasOrigin, ScalePropertyValue::Bool(false)),
        ),
        (
            "value-pos",
            Write::Scale(
                ScaleProperty::ValuePosition,
                ScalePropertyValue::Position(ScalePosition::Left),
            ),
        ),
    ]
}

fn show(scale: &Scale, write: &Write) -> String {
    match write {
        Write::Range(property, _) => match scale.range().property(*property) {
            RangePropertyValue::Adjustment(value) => {
                if value.is_some() { "object" } else { "null" }.to_owned()
            }
            RangePropertyValue::Float(value) => level(value),
            RangePropertyValue::Bool(value) => value.to_string(),
            RangePropertyValue::I32(value) => value.to_string(),
            RangePropertyValue::Sensitivity(value) => sensitivity_nick(value).to_owned(),
        },
        Write::Scale(property, _) => match scale.property(*property) {
            ScalePropertyValue::I32(value) => value.to_string(),
            ScalePropertyValue::Bool(value) => value.to_string(),
            ScalePropertyValue::Position(value) => position_nick(value).to_owned(),
        },
    }
}

fn apply(scale: &Scale, write: &Write, sample: &Option<RangePropertyValue>) {
    match write {
        Write::Range(property, _) => {
            let _ = scale
                .range()
                .set_property(*property, sample.clone().unwrap());
        }
        Write::Scale(property, value) => {
            let _ = scale.set_property(*property, *value);
        }
    }
}

#[test]
fn range_and_scale_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("range and scale properties");
        for phase in Phase::ALL {
            for (name, write) in writes() {
                let scale = scale();
                let _placed = scene.place(&OwnedWidget::new(scale.clone()), phase);
                let log = Log::default();
                let sink = log.clone();
                scale
                    .widget()
                    .connect_notify(None, move |event| sink.push(&format!("n:{}", event.name)));
                let sample = match &write {
                    Write::Range(_, make) => Some(make()),
                    Write::Scale(..) => None,
                };
                let default = show(&scale, &write);
                apply(&scale, &write, &sample);
                let after = show(&scale, &write);
                let first = log.take();
                apply(&scale, &write, &sample);
                let got = format!("{default}|{after}|{first}|{}", log.take());
                let mut want = table
                    .want(&format!("{}|prop:{name}", phase.label()))
                    .to_owned();
                if phase == Phase::Destroyed {
                    // GTK's disposed range reads its dropped adjustment as null.
                    want = if name == "adjustment" {
                        "object|object|[]|[]".to_owned()
                    } else {
                        refused(&want)
                    };
                }
                sweep.check(name, phase.label(), got.as_str(), want.as_str());
            }
        }
        sweep.finish();
    });
}

type Boundary = fn(&Scale, &RangeModel, &Log) -> String;

fn boundaries() -> Vec<(&'static str, Boundary)> {
    vec![
        ("set_range reversed", |_, r, _| {
            let _ = r.set_range(20.0, 10.0);
            let a = r.adjustment();
            format!("{:.3} {:.3}", a.get_lower(), a.get_upper())
        }),
        ("set_range equal", |_, r, _| {
            let _ = r.set_range(10.0, 10.0);
            let a = r.adjustment();
            format!(
                "{:.3} {:.3} {:.3}",
                a.get_lower(),
                a.get_upper(),
                r.get_value()
            )
        }),
        ("set_round_digits below", |_, r, _| {
            let _ = r.set_round_digits(-2);
            r.get_round_digits().to_string()
        }),
        ("set_min_slider_size zero", |_, r, _| {
            let _ = r.set_min_slider_size(0);
            r.get_min_slider_size().to_string()
        }),
        ("set_value high", |_, r, _| {
            let _ = r.set_value(500.0);
            fraction(r.get_value())
        }),
        ("set_value low", |_, r, _| {
            let _ = r.set_value(-500.0);
            fraction(r.get_value())
        }),
        ("fill beyond upper", |_, r, _| {
            let _ = r.set_fill_level(500.0);
            let _ = r.set_value(90.0);
            format!("{} {:.3}", level(r.get_fill_level()), r.get_value())
        }),
        ("set_adjustment null", |_, r, _| {
            let before = r.adjustment();
            let _ = r.set_optional_adjustment(None);
            let same = if r.adjustment().same_owner(&before) {
                "same"
            } else {
                "new"
            };
            format!("{same} {}", adj_state(&r.adjustment()))
        }),
        ("set_digits low", |s, r, _| {
            let _ = s.set_digits(-5);
            format!("{} {}", s.digits(), r.get_round_digits())
        }),
        ("set_digits high", |s, r, _| {
            let _ = s.set_digits(100);
            format!("{} {}", s.digits(), r.get_round_digits())
        }),
        ("set_increments negative", |_, r, _| {
            let _ = r.set_increments(-2.0, -20.0);
            let _ = r.set_increments(2.0, 20.0);
            let _ = r.set_increments(2.0, 20.0);
            let a = r.adjustment();
            format!(
                "{:.3} {:.3}",
                a.get_step_increment(),
                a.get_page_increment()
            )
        }),
        ("change-value rounds", |s, r, log| {
            let _ = s.set_digits(1);
            log.take();
            let _ = r.change_value(RangeAction::Jump, 33.37);
            fraction(r.get_value())
        }),
        ("change-value restrict", |_, r, log| {
            let _ = r.set_fill_level(40.0);
            log.take();
            let _ = r.change_value(RangeAction::Jump, 70.0);
            fraction(r.get_value())
        }),
        ("inverted move", |_, r, log| {
            r.set_inverted(true);
            log.take();
            let _ = r.move_slider(RangeAction::StepLeft);
            fraction(r.get_value())
        }),
    ]
}

#[test]
fn range_and_scale_inputs_at_their_limits_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("range boundaries");
        for (name, run) in boundaries() {
            let scale = scale();
            let log = Log::default();
            watch_range(&scale, &log);
            let result = run(&scale, &scale.range(), &log);
            let got = format!("{result}|{}", log.take());
            let want = table.want(&format!("boundary|{name}"));
            sweep.check(name, "boundary", got.as_str(), want);
        }
        sweep.finish();
    });
}

fn constructed(name: &str, orientation: BoxOrientation, digits: i32, r: &RangeModel) -> String {
    let horizontal = orientation == BoxOrientation::Horizontal;
    format!(
        "{name}|{}|{digits}|{}|{}|{}",
        if horizontal { 0 } else { 1 },
        adj_state(&r.adjustment()),
        b01(r.get_flippable()),
        b01(r.get_slider_size_fixed())
    )
}

#[test]
fn scale_and_scrollbar_constructors_build_what_gtk_builds() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("range constructors");
        let h = BoxOrientation::Horizontal;
        let v = BoxOrientation::Vertical;
        let scales: Vec<(&str, &str, BoxOrientation, Result<Scale, _>)> = vec![
            ("scale new null", "GtkScale", h, Scale::new(h, None)),
            (
                "scale new_with_range",
                "GtkScale",
                v,
                Scale::with_range(v, 0.0, UPPER, 1.0),
            ),
            (
                "scale new_with_range fraction",
                "GtkScale",
                h,
                Scale::with_range(h, 0.0, 1.0, 0.25),
            ),
            (
                "scale new_with_range tiny",
                "GtkScale",
                h,
                Scale::with_range(h, 0.0, 1.0, 0.000_000_1),
            ),
            (
                "scale new_with_range negative step",
                "GtkScale",
                h,
                Scale::with_range(h, 0.0, 10.0, -0.5),
            ),
            (
                "scale new_with_range reversed",
                "GtkScale",
                h,
                Scale::with_range(h, 10.0, 0.0, 1.0),
            ),
            (
                "scale new_with_range zero step",
                "GtkScale",
                h,
                Scale::with_range(h, 0.0, 10.0, 0.0),
            ),
            ("hscale new null", "GtkHScale", h, Scale::horizontal(None)),
            ("vscale new null", "GtkVScale", v, Scale::vertical(None)),
            (
                "hscale new_with_range",
                "GtkHScale",
                h,
                Scale::horizontal_with_range(0.0, 10.0, 0.5),
            ),
            (
                "vscale new_with_range",
                "GtkVScale",
                v,
                Scale::vertical_with_range(0.0, 10.0, 2.0),
            ),
        ];
        for (name, class, orientation, scale) in scales {
            let got = match scale {
                Ok(scale) => constructed(class, orientation, scale.digits(), &scale.range()),
                Err(_) => "null".to_owned(),
            };
            sweep.check(
                name,
                "ctor",
                got.as_str(),
                table.want(&format!("ctor|{name}")),
            );
        }
        let scrollbar = Scrollbar::vertical(None).unwrap();
        let got = constructed("GtkScrollbar", v, -9, &scrollbar.range());
        sweep.check(
            "scrollbar new null",
            "ctor",
            got.as_str(),
            table.want("ctor|scrollbar new null"),
        );
        sweep.finish();
    });
}

#[test]
fn range_and_scale_signals_dispatch_and_die_with_the_scale_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("range signals");
        for name in [
            "value-changed",
            "change-value",
            "move-slider",
            "adjust-bounds",
            "format-value",
        ] {
            let scale = scale();
            let _placed = scene.place(&OwnedWidget::new(scale.clone()), Phase::Mapped);
            let range = scale.range();
            let (connect_scale, connect_range) = (scale.downgrade(), range.downgrade());
            let (off_scale, off_range) = (scale.downgrade(), range.downgrade());
            let trigger_range = range.downgrade();
            let trigger_scale = scale.downgrade();
            let case = SignalCase {
                widget: scale.widget(),
                connect: Box::new(move |hook| {
                    let scale = connect_scale.upgrade()?;
                    let range = connect_range.upgrade()?;
                    if scale.widget().is_destroyed() {
                        return None;
                    }
                    Some(match name {
                        "value-changed" => range.connect_value_changed(move |_| hook()),
                        "change-value" => range.connect_change_value(move |_| {
                            hook();
                            false
                        }),
                        "move-slider" => range.connect_move_slider(move |_| hook()),
                        "adjust-bounds" => range.connect_adjust_bounds(move |_| hook()),
                        _ => scale.connect_format_value(move |_| {
                            hook();
                            None
                        }),
                    })
                }),
                disconnect: Rc::new(move |id| {
                    let (Some(scale), Some(range)) = (off_scale.upgrade(), off_range.upgrade())
                    else {
                        return false;
                    };
                    range.disconnect_value_changed(id)
                        || range.disconnect_change_value(id)
                        || range.disconnect_move_slider(id)
                        || range.disconnect_adjust_bounds(id)
                        || scale.disconnect_format_value(id)
                }),
                trigger: Box::new(move || {
                    let (Some(scale), Some(range)) =
                        (trigger_scale.upgrade(), trigger_range.upgrade())
                    else {
                        return;
                    };
                    let value = range.get_value() + 1.0;
                    let _ = match name {
                        "value-changed" => range.set_value(value),
                        "change-value" | "adjust-bounds" => {
                            range.change_value(RangeAction::Jump, value)
                        }
                        "move-slider" => range.move_slider(RangeAction::StepForward),
                        _ => {
                            let _ = scale.emit_format_value(1.0);
                            Ok(())
                        }
                    };
                }),
            };
            check_signal(&mut sweep, &table, name, &case);
        }
        sweep.finish();
    });
}

#[test]
fn an_adjustment_outlives_its_destroyed_scale_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("adjustment lifecycle");
        let a = adjustment();
        let scale = Scale::new(BoxOrientation::Horizontal, Some(a.clone())).unwrap();
        let _placed = scene.place(&OwnedWidget::new(scale.clone()), Phase::Mapped);
        let log = Log::default();
        watch_adjustment(&a, &log);
        let sink = log.clone();
        scale
            .range()
            .connect_value_changed(move |_| sink.push("range-value-changed"));
        let mut row = |name: &str, got: String| {
            sweep.check(
                name,
                "life",
                got.as_str(),
                table.want(&format!("life|{name}")),
            );
        };
        let _ = a.set_value(20.0);
        row("shared", format!("{}|{}", adj_state(&a), log.take()));
        scale.widget().destroy();
        row(
            "destroyed range",
            format!("{}|{}", adj_state(&a), log.take()),
        );
        let _ = a.set_value(30.0);
        row("after destroy", format!("{}|{}", adj_state(&a), log.take()));
        // GTK's disposed range drops the adjustment (reads 0, a new adjustment); HexTk's keeps
        // its last state, so it reads the shared adjustment's value at destroy.
        let same = scale.range().adjustment().same_owner(&a);
        assert!(same, "the destroyed range keeps its adjustment");
        assert_eq!(fraction(scale.range().get_value()), "30.000");
        sweep.finish();
    });
}
