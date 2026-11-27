//! Module: hex_toolkit.tests.verify_gtk.k01.props
//! Purpose: Sweep the GtkWidget properties through every lifecycle phase against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: For each phase and property a fresh base widget is placed by the Scene, read,
//! set to a new value and set to that value again through the generic property API; the value
//! and the ordered notify names of each step are compared with probes/widget_props.out, printed
//! by V/probes/gtk-k01/widget_props.c. The only expected rows not taken from GTK are the
//! documented terminal-destroy refusals (see destroyed_policy).

use crate::fixture::on_scenario_stack;
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::gdk_event::GdkEventMask;
use hex_toolkit::widget::{WidgetPropertyValue, WidgetState};
use hex_toolkit::widget_layout::WidgetAlignment;
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/widget_props.out");
const KEY_FIELDS: usize = 3;
/// HexTk keeps these writable on a destroyed widget, like GTK; every other write is refused.
const WRITABLE_AFTER_DESTROY: [&str; 3] = ["app-paintable", "double-buffered", "can-focus"];

/// The new value each property is set to, as in the probe's ROWS.
fn new_value(property: &str) -> WidgetPropertyValue {
    use WidgetPropertyValue as V;
    match property {
        "name" => V::Name(Some(Rc::from("probe"))),
        "tooltip-text" => V::Name(Some(Rc::from("tip"))),
        "tooltip-markup" => V::Name(Some(Rc::from("<b>tip</b>"))),
        "can-focus" | "can-default" | "receives-default" | "app-paintable" | "has-tooltip"
        | "no-show-all" | "hexpand" | "vexpand" | "hexpand-set" | "vexpand-set" | "expand" => {
            V::Bool(true)
        }
        "focus-on-click" | "double-buffered" | "sensitive" => V::Bool(false),
        "opacity" => V::Float(0.5),
        "halign" => V::Alignment(WidgetAlignment::Center),
        "valign" => V::Alignment(WidgetAlignment::End),
        "margin" => V::Integer(4),
        "width-request" => V::Integer(30),
        "height-request" => V::Integer(20),
        "events" => V::Events(GdkEventMask::BUTTON_PRESS),
        margin if margin.starts_with("margin-") => V::Integer(7),
        other => panic!("no sweep value for {other}"),
    }
}

/// A property value in the probe's show_value format.
fn show(value: Option<WidgetPropertyValue>) -> String {
    use WidgetPropertyValue as V;
    match value {
        None => "<unknown>".to_owned(),
        Some(V::Bool(value)) => value.to_string(),
        Some(V::Integer(value)) => value.to_string(),
        Some(V::Float(value)) => format!("{value:.3}"),
        Some(V::Name(value)) => value.as_deref().unwrap_or("null").to_owned(),
        Some(V::Events(mask)) => format!("0x{:x}", mask.bits()),
        Some(V::Alignment(alignment)) => format!("{alignment:?}").to_lowercase(),
        Some(V::Window(window)) => if window.is_some() { "object" } else { "null" }.to_owned(),
        Some(V::Widget(widget)) => if widget.is_some() { "object" } else { "null" }.to_owned(),
        Some(V::Style(style)) => if style.is_some() { "object" } else { "null" }.to_owned(),
    }
}

/// HexTk refuses writes to a destroyed widget (WidgetError::Destroyed) where GTK still applies
/// them; such rows keep the value read before the write and notify nothing.
fn destroyed_policy(property: &str, step: &str, default_row: &str) -> Option<String> {
    if WRITABLE_AFTER_DESTROY.contains(&property) || step == "default" {
        return None;
    }
    let (value, _) = default_row.split_once('|').unwrap();
    Some(format!("{value}|[]"))
}

/// Runs the default, set and same steps of each property in each phase against the table.
fn sweep_properties(title: &str, properties: &[&str]) {
    let title = title.to_owned();
    let properties: Vec<String> = properties.iter().map(|name| (*name).to_owned()).collect();
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(&title);
        for phase in Phase::ALL {
            for property in &properties {
                let widget = WidgetState::new();
                let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
                let notes = Notes::watch(&widget);
                let mut rows = vec![(
                    "default",
                    format!("{}|{}", show(widget.property(property)), notes.take()),
                )];
                for step in ["set", "same"] {
                    // GTK's g_object_set has no result; a refusal shows as an unchanged row.
                    let _ = widget.set_property(property, new_value(property));
                    let row = format!("{}|{}", show(widget.property(property)), notes.take());
                    rows.push((step, row));
                }
                let default_key = format!("{}|{property}|default", phase.label());
                for (step, got) in rows {
                    let key = format!("{}|{property}|{step}", phase.label());
                    let mut want = table.want(&key).to_owned();
                    if phase == Phase::Destroyed {
                        let default_row = table.want(&default_key);
                        want = destroyed_policy(property, step, default_row).unwrap_or(want);
                    }
                    sweep.check(property, &format!("{} {step}", phase.label()), got, want);
                }
            }
        }
        sweep.finish();
    });
}

#[test]
fn boolean_policy_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_properties(
        "boolean widget properties",
        &[
            "can-focus",
            "can-default",
            "receives-default",
            "focus-on-click",
            "app-paintable",
            "double-buffered",
            "no-show-all",
            "sensitive",
        ],
    );
}

#[test]
fn name_and_tooltip_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_properties(
        "name and tooltip properties",
        &["name", "has-tooltip", "tooltip-text", "tooltip-markup"],
    );
}

#[test]
fn alignment_and_expand_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_properties(
        "alignment and expand properties",
        &[
            "halign",
            "valign",
            "hexpand",
            "vexpand",
            "hexpand-set",
            "vexpand-set",
            "expand",
        ],
    );
}

#[test]
fn margin_and_size_request_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_properties(
        "margin and size request properties",
        &[
            "margin-left",
            "margin-right",
            "margin-top",
            "margin-bottom",
            "margin-start",
            "margin-end",
            "margin",
            "width-request",
            "height-request",
        ],
    );
}

#[test]
fn opacity_and_events_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    sweep_properties("opacity and events properties", &["opacity", "events"]);
}
