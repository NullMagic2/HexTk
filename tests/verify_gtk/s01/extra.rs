//! Module: hex_toolkit.tests.verify_gtk.s01.extra
//! Purpose: Sweep remaining GtkWidget and GtkRange limits against GTK 3.24: gtk_widget_new with
//! complete, unknown, duplicate and out-of-range property lists and a non-widget class,
//! set_realized repeated in every phase, reset_style in every phase, get_slider_range at the
//! value limits and inverted, and modifier RcStyle color flags after modify_style/modify_base.
//! Created: 2026-11-30
//! Architecture: probes/extra3.out (V/probes/gtk3-s01/extra3.c). HexTk's gtk_widget_new is the
//! builder's new_widget with string values; an error result stands for GTK's critical.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::builder::{Builder, BuilderClass};
use hex_toolkit::gdk_values::GdkColor;
use hex_toolkit::legacy_style::RcStyle;
use hex_toolkit::scale::Scale;
use hex_toolkit::widget::{Label, WidgetLegacyState, WidgetPropertyValue, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/extra3.out");
const KEY_FIELDS: usize = 2;
const SETTLE: Duration = Duration::from_millis(60);
const SLIDER_SETTLE: Duration = Duration::from_millis(50);
const NORMAL: usize = 0;
const INSENSITIVE: usize = 4;
/// Terminal destroy: a destroyed widget refuses the raw realized flag GTK's disposed one takes.
const DESTROYED_REALIZED: &str = "0 0|crit=2";

fn label_state(widget: Result<OwnedWidget, impl std::fmt::Debug>) -> (String, usize) {
    let Ok(widget) = widget else {
        return ("null".to_owned(), 1);
    };
    let text = widget
        .downcast_ref::<Label>()
        .map_or_else(|| "?".to_owned(), Label::text);
    let request = match widget.widget_state().property("width-request") {
        Some(WidgetPropertyValue::Integer(value)) => value,
        _ => i32::MIN,
    };
    (format!("label={text} width-request={request}"), 0)
}

#[test]
fn widget_new_takes_property_lists_at_their_limits_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("gtk_widget_new at its limits");
        let builder = Builder::new();
        let label = BuilderClass::builtin("GtkLabel").expect("GtkLabel is a builder class");
        let cases: [(&str, &[(&str, &str)]); 2] = [
            ("two properties", &[("label", "x"), ("width-request", "30")]),
            ("no properties", &[]),
        ];
        for (name, properties) in cases {
            let (state, crit) = label_state(builder.new_widget(&label, properties));
            let got = format!("{state}|crit={crit}");
            let key = format!("new|{name}");
            sweep.check(&key, "new", got.as_str(), table.want(&key));
        }
        let adjustment = BuilderClass::builtin("GtkAdjustment").expect("GtkAdjustment is known");
        let got = match builder.new_widget(&adjustment, &[]) {
            Ok(_) => "object|crit=0",
            Err(_) => "null|crit=1",
        };
        let key = "new|not a widget type";
        sweep.check(key, "new", got, table.want(key));
        sweep.finish();
    });
}

#[test]
fn set_realized_writes_the_raw_flag_in_every_phase_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("set_realized repeated");
        for phase in Phase::ALL {
            let widget = WidgetState::new();
            let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
            let target = matches!(phase, Phase::Unrealized | Phase::Destroyed);
            let first = widget.set_realized(target);
            let second = widget.set_realized(target);
            let crit = usize::from(first.is_err()) + usize::from(second.is_err());
            let got = format!(
                "{} {}|crit={crit}",
                u8::from(widget.get_realized()),
                u8::from(widget.get_mapped())
            );
            let key = format!("realized|{} set {} twice", phase.label(), u8::from(target));
            let mut want = table.want(&key);
            if phase == Phase::Destroyed {
                want = DESTROYED_REALIZED;
            }
            sweep.check(&key, phase.label(), got.as_str(), want);
            if phase != Phase::Destroyed {
                let _ = widget.set_realized(!target);
            }
        }
        sweep.finish();
    });
}

#[test]
fn widget_new_keeps_the_widget_when_a_property_fails_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("gtk_widget_new with failing properties");
        let builder = Builder::new();
        let label = BuilderClass::builtin("GtkLabel").expect("GtkLabel is a builder class");
        let cases: [(&str, &[(&str, &str)]); 3] = [
            (
                "unknown property",
                &[("label", "x"), ("s01-nope", "1"), ("width-request", "30")],
            ),
            ("duplicate property", &[("label", "a"), ("label", "b")]),
            ("out of range", &[("label", "x"), ("width-request", "-5")]),
        ];
        for (name, properties) in cases {
            let (state, _) = label_state(builder.new_widget(&label, properties));
            let key = format!("new|{name}");
            let want = table
                .want(&key)
                .split('|')
                .next()
                .unwrap_or_default()
                .to_owned();
            sweep.check(&key, "new", state, want);
        }
        sweep.finish();
    });
}

#[test]
fn reset_style_of_an_unchanged_mapped_widget_emits_no_style_update_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let widget = WidgetState::new();
        let _placed = scene.place(&OwnedWidget::new(widget.clone()), Phase::Mapped);
        assert_eq!(reset_updates(&scene, &widget), table.want("reset|mapped"));
    });
}

/// The probe's reset row: style-updated emissions after reset_style and a style frame.
fn reset_updates(scene: &Scene, widget: &WidgetState) -> String {
    scene.settle_for(SETTLE);
    let updates = Rc::new(Cell::new(0));
    let sink = updates.clone();
    let _ = widget.connect_style_updated(move |_| sink.set(sink.get() + 1));
    let _ = widget.reset_style();
    scene.settle_for(SETTLE);
    format!("{}|crit=0", updates.get())
}

#[test]
fn reset_style_of_an_unchanged_widget_emits_no_style_update_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("reset_style by phase");
        for phase in [Phase::Unrealized, Phase::Hidden, Phase::Destroyed] {
            let widget = WidgetState::new();
            let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
            let got = reset_updates(&scene, &widget);
            let key = format!("reset|{}", phase.label());
            sweep.check(&key, phase.label(), got.as_str(), table.want(&key));
        }
        sweep.finish();
    });
}

fn slider_at(scene: &Scene, value: f64, inverted: bool) -> (i64, i64) {
    let adjustment = Adjustment::new(value, 0.0, 100.0, 1.0, 10.0, 10.0).unwrap();
    let scale = Scale::new(BoxOrientation::Horizontal, Some(adjustment)).unwrap();
    scale.range().set_inverted(inverted);
    scale.widget().set_size_request(200, 40).unwrap();
    let _placed = scene.place(&OwnedWidget::new(scale.clone()), Phase::Mapped);
    scene.settle_for(SLIDER_SETTLE);
    scale.range().get_slider_range().unwrap()
}

#[test]
fn slider_range_follows_the_value_limits_and_inversion_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("get_slider_range at its limits");
        let lower = slider_at(&scene, 0.0, false);
        let upper = slider_at(&scene, 90.0, false);
        let inverted = slider_at(&scene, 0.0, true);
        let beyond = slider_at(&scene, 500.0, false);
        let rows = [
            (
                "upper value moves right",
                upper.0 > lower.0 && upper.1 > lower.1,
            ),
            ("same length", upper.1 - upper.0 == lower.1 - lower.0),
            ("inverted lower equals upper", inverted == upper),
            ("value beyond upper clamps", beyond == upper),
        ];
        for (name, flag) in rows {
            let key = format!("slider|{name}");
            sweep.check(
                &key,
                "mapped",
                u8::from(flag).to_string().as_str(),
                table.want(&key),
            );
        }
        sweep.finish();
    });
}

fn flags(widget: &WidgetState) -> String {
    let Ok(style) = widget.get_modifier_style() else {
        return "error".to_owned();
    };
    let data = style.data();
    let bits = |state: usize| {
        data.colors[state]
            .iter()
            .enumerate()
            .filter(|(_, color)| color.is_some())
            .map(|(component, _)| 1u32 << component)
            .sum::<u32>()
    };
    format!(
        "normal={:#x} insensitive={:#x}",
        bits(NORMAL),
        bits(INSENSITIVE)
    )
}

#[test]
fn modifier_color_flags_follow_modify_style_and_modify_base_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("modifier flags");
        let widget = WidgetState::new();
        let empty = RcStyle::new();
        let blue = GdkColor {
            pixel: 0,
            red: 0,
            green: 0,
            blue: 0xffff,
        };
        let mut row = |key: &str, result: Result<(), _>| {
            let got = format!("{}|crit={}", flags(&widget), u8::from(result.is_err()));
            sweep.check(
                key,
                "unrealized",
                got.as_str(),
                table.want(&format!("modify|{key}")),
            );
        };
        row("empty style", widget.modify_style(&empty));
        row(
            "base null unset",
            widget.modify_base(WidgetLegacyState::Insensitive, None),
        );
        row(
            "base insensitive",
            widget.modify_base(WidgetLegacyState::Insensitive, Some(blue)),
        );
        let key = "base insensitive cleared";
        row(
            key,
            widget.modify_base(WidgetLegacyState::Insensitive, None),
        );
        row("empty style again", widget.modify_style(&empty));
        sweep.finish();
    });
}
