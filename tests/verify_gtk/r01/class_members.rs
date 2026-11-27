//! Module: hex_toolkit.tests.verify_gtk.r01.class_members
//! Purpose: Verify class-level members around instance lifecycles: CSS names, accessible roles
//! of accessibles made before and after a class role change and after destroy, composite-child
//! marking inside push/pop and after destroy, and the base constructor's defaults.
//! Created: 2026-11-25
//! Architecture: Rows "part|step" -> result are compared with probes/class_members.out from
//! V/probes/gtk2-r01/class_members.c. A HexTk class always names its CSS node, so the probe's
//! unnamed-subclass row has no twin and is left out.

use crate::fixture::on_scenario_stack;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::accessibility::AccessibleRole;
use hex_toolkit::widget::{WidgetClass, WidgetPropertyValue, WidgetState, WidgetStyleClass};
use hex_toolkit::widget_path::WidgetPathTypes;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/class_members.out");
const KEY_FIELDS: usize = 2;
/// ATK_ROLE_UNKNOWN, the role of a plain widget's accessible.
const UNKNOWN_ROLE: AccessibleRole = AccessibleRole(66);
/// Open (ignored test a_plain_widget_accessible_starts_with_the_unknown_role_like_gtk): a plain
/// widget's accessible starts with the invalid role in HexTk; GTK gives it ATK_ROLE_UNKNOWN.
const OPEN_ROWS: [&str; 2] = ["role|before change", "role|initial is unknown"];

struct Base;

impl WidgetClass for Base {}

fn role(widget: &WidgetState) -> String {
    match widget.get_accessible().map(|a| a.get_role()) {
        Ok(role) if role == AccessibleRole::PANEL => "panel".to_owned(),
        Ok(role) if role == UNKNOWN_ROLE => "unknown".to_owned(),
        Ok(role) if role == AccessibleRole::INVALID => "invalid".to_owned(),
        Ok(role) => format!("role {}", role.0),
        Err(_) => "error".to_owned(),
    }
}

fn composite(widget: &WidgetState) -> String {
    match widget.property("composite-child") {
        Some(WidgetPropertyValue::Bool(value)) => value.to_string(),
        _ => "error".to_owned(),
    }
}

#[test]
fn css_names_accessible_roles_composite_marks_and_defaults_follow_gtk_across_instances() {
    sweep_class(false);
}

#[test]
#[ignore = "open: a plain widget's accessible starts with the invalid role; GTK gives ATK_ROLE_UNKNOWN"]
fn a_plain_widget_accessible_starts_with_the_unknown_role_like_gtk() {
    sweep_class(true);
}

/// Compares every row; open selects only OPEN_ROWS instead of skipping them.
fn sweep_class(open: bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut rows = Vec::new();
        let base = WidgetState::new().style_class();
        rows.push(("css|base", base.get_css_name()));
        let types = WidgetPathTypes::new();
        let class = WidgetStyleClass::new(&types, "RoleWidget", "rolewidget", Some(&base)).unwrap();
        rows.push(("css|subclass with name", class.get_css_name()));
        let instance = || WidgetState::with_style_class(Rc::new(Base), class.clone());
        let before = instance();
        let initial = role(&before);
        class.set_accessible_role(AccessibleRole::PANEL);
        let after = instance();
        rows.push(("role|before change", role(&before)));
        rows.push((
            "role|initial is unknown",
            (initial == "unknown").to_string(),
        ));
        rows.push(("role|after change", role(&after)));
        after.destroy();
        rows.push(("role|after destroy", role(&after)));
        rows.push(("role|later instance", role(&instance())));
        WidgetState::push_composite_child();
        let child = WidgetState::new();
        WidgetState::pop_composite_child();
        let plain = WidgetState::new();
        rows.push(("composite|pushed", composite(&child)));
        child.destroy();
        rows.push(("composite|pushed destroyed", composite(&child)));
        rows.push(("composite|after pop", composite(&plain)));
        let widget = WidgetState::new();
        let parent = |w: &WidgetState| {
            if w.container_parent().is_some() {
                "set"
            } else {
                "null"
            }
            .to_owned()
        };
        rows.push(("new|visible", widget.is_visible().to_string()));
        rows.push(("new|sensitive", widget.is_sensitive().to_string()));
        rows.push(("new|parent", parent(&widget)));
        rows.push(("new|in destruction", widget.is_in_destruction().to_string()));
        widget.destroy();
        rows.push(("new|destroyed parent", parent(&widget)));
        rows.push(("new|destroyed visible", widget.is_visible().to_string()));
        let mut sweep = Sweep::new("class members");
        for (key, got) in rows {
            if OPEN_ROWS.contains(&key) != open {
                continue;
            }
            sweep.check(key, "", got.as_str(), table.want(key));
        }
        sweep.finish();
    });
}
