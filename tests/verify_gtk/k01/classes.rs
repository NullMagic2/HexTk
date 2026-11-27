//! Module: hex_toolkit.tests.verify_gtk.k01.classes
//! Purpose: Verify GtkWidgetClass CSS names and style properties, as the class and as seen by an
//! instance in every lifecycle phase, against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: A WidgetStyleClass named like the probe's StyledWidget gets the CSS name
//! "probe-node" and a numeric style property "probe-gap" (default 7) before any instance; then
//! instances placed by the Scene read them. Rows "phase|member" are compared with
//! probes/widget_class.out printed by V/probes/gtk-k01/widget_class.c.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::style_values::{StylePropertySpec, StyleValue};
use hex_toolkit::widget::{WidgetClass, WidgetState, WidgetStyleClass};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::widget_path::WidgetPathTypes;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/widget_class.out");
const KEY_FIELDS: usize = 2;
const CSS_NAME: &str = "probe-node";
const GAP: &str = "probe-gap";
const GAP_DEFAULT: f64 = 7.0;
/// A destroyed widget retires its style context in HexTk, so style reads are refused there.
const DESTROYED_STYLE: &str = "error";

struct Base;

impl WidgetClass for Base {}

fn number(value: Result<StyleValue, impl std::fmt::Debug>) -> String {
    match value {
        Ok(StyleValue::Number(number)) => format!("{number}"),
        Ok(other) => format!("{other:?}"),
        Err(_) => "error".to_owned(),
    }
}

#[test]
fn class_css_name_and_style_property_reach_instances_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let types = WidgetPathTypes::new();
        let plain = WidgetStyleClass::new(&types, "PlainWidget", "plain", None).unwrap();
        let class = WidgetStyleClass::new(&types, "StyledWidget", "styled", None).unwrap();
        class.set_css_name(CSS_NAME).unwrap();
        let spec = StylePropertySpec {
            name: GAP.to_owned(),
            default: StyleValue::Number(GAP_DEFAULT),
        };
        class.install_style_property(spec).unwrap();
        let mut rows = Vec::new();
        let added = class.list_style_properties().len() - plain.list_style_properties().len();
        rows.push((
            "class|list_style_properties".to_owned(),
            format!("+{added}"),
        ));
        rows.push(("class|get_css_name".to_owned(), class.get_css_name()));
        let found = class
            .find_style_property(GAP)
            .map(|spec| number(Ok::<_, ()>(spec.default)));
        rows.push((
            "class|find_style_property".to_owned(),
            found.unwrap_or_else(|| "-1".to_owned()),
        ));
        let missing = class.find_style_property("probe-none");
        let missing = if missing.is_some() { "object" } else { "null" };
        rows.push((
            "class|find_style_property missing".to_owned(),
            missing.to_owned(),
        ));
        let scene = Scene::open();
        for phase in Phase::ALL {
            let widget = WidgetState::with_style_class(Rc::new(Base), class.clone());
            let _placed = scene.place(&OwnedWidget::new(widget.clone()), phase);
            let key = |member: &str| format!("{}|{member}", phase.label());
            rows.push((
                key("style_get_property"),
                number(widget.style_get_property(GAP)),
            ));
            let node = widget
                .get_path()
                .ok()
                .and_then(|path| path.iter_get_object_name(-1).ok().flatten())
                .map_or(DESTROYED_STYLE.to_owned(), |name| name.as_str().to_owned());
            rows.push((key("css node name"), node));
            rows.push((key("class css name"), widget.style_class().get_css_name()));
        }
        let mut sweep = Sweep::new("widget class");
        for (key, got) in rows {
            let destroyed = key.starts_with(Phase::Destroyed.label())
                && (key.ends_with("style_get_property") || key.ends_with("css node name"));
            let want = if destroyed {
                DESTROYED_STYLE
            } else {
                table.want(&key)
            };
            sweep.check(&key, "class", got.as_str(), want);
        }
        sweep.finish();
    });
}
