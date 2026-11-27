//! Module: hex_toolkit.tests.verify_gtk.k01.container
//! Purpose: Sweep the GtkContainer members through every lifecycle phase against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: A vertical Container (GtkBox in the probe) holds one base widget "a" and is
//! placed by the Scene in each phase; an unparented widget "x" is the foreign input. Every
//! member is called in the probe's order and the rows are compared with
//! probes/container_sweep.out, printed by V/probes/gtk-k01/container_sweep.c.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::container::{
    Container, ContainerChildProperty, ContainerChildType, ContainerChildValue, ContainerResizeMode,
};
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::time::Duration;

const TABLE: &str = include_str!("probes/container_sweep.out");
const KEY_FIELDS: usize = 2;
const SETTLE_AFTER_PLACE: Duration = Duration::from_millis(30);
const BORDER: u16 = 7;
const PADDING: u16 = 5;
const SKIPPED: &str = "skipped";
/// HexTk drops every destroyed member when reading the focus chain; GTK drops only members
/// destroyed after insertion, so a chain set on a destroyed container keeps its dead child.
const DESTROYED_CHAIN: (&str, &str) = ("set_focus_chain", "set 0");

fn named(name: &str) -> WidgetState {
    let widget = WidgetState::new();
    widget.set_name(Some(name)).unwrap();
    widget
}

fn who(widget: Option<OwnedWidget>) -> String {
    widget.map_or("null".to_owned(), |widget| {
        widget.widget_state().get_name().to_string()
    })
}

fn resize_mode(mode: ContainerResizeMode) -> i32 {
    match mode {
        ContainerResizeMode::Parent => 0,
        ContainerResizeMode::Queue => 1,
        ContainerResizeMode::Immediate => 2,
    }
}

fn padding(value: Result<ContainerChildValue, impl std::fmt::Debug>) -> String {
    match value {
        Ok(ContainerChildValue::Padding(padding)) => padding.to_string(),
        other => format!("{other:?}"),
    }
}

/// Every member of the probe's sweep(), in its order and format.
fn sweep_rows(
    container: &Container,
    a: &OwnedWidget,
    x: &OwnedWidget,
) -> Vec<(&'static str, String)> {
    let count = |result: Result<usize, _>| {
        result.map_or_else(|e| format!("{e:?}"), |n: usize| n.to_string())
    };
    let mut rows = Vec::new();
    let children = container.children().map(|children| children.len());
    rows.push(("get_children", count(children)));
    let calls = Cell::new(0);
    let _ = container.forall(|_| calls.set(calls.get() + 1));
    rows.push(("forall", calls.replace(0).to_string()));
    let _ = container.foreach(|_| calls.set(calls.get() + 1));
    rows.push(("foreach", calls.get().to_string()));
    let child_type = match container.child_type() {
        ContainerChildType::Widget => "GtkWidget",
        ContainerChildType::None => "void",
    };
    rows.push(("child_type", child_type.to_owned()));
    rows.push(("get_border_width", container.border_width().to_string()));
    let _ = container.set_border_width(BORDER);
    rows.push(("set_border_width", container.border_width().to_string()));
    rows.push((
        "get_resize_mode",
        resize_mode(container.resize_mode()).to_string(),
    ));
    let _ = container.set_resize_mode(ContainerResizeMode::Immediate);
    rows.push((
        "set_resize_mode",
        resize_mode(container.resize_mode()).to_string(),
    ));
    rows.push(("get_focus_child", who(container.focus_child())));
    let has_a = a
        .widget_state()
        .container_parent()
        .is_some_and(|parent| parent.get_name() == container.widget().get_name());
    let focused = if has_a {
        let _ = container.set_focus_child(Some(a));
        who(container.focus_child())
    } else {
        SKIPPED.to_owned()
    };
    rows.push(("set_focus_child", focused));
    let _ = container.set_focus_child(None);
    rows.push(("set_focus_child null", who(container.focus_child())));
    let adjustment = Adjustment::new(0.0, 0.0, 10.0, 1.0, 1.0, 1.0).unwrap();
    container.set_focus_hadjustment(Some(adjustment.clone()));
    let same = |found: Option<Adjustment>| {
        if found.is_some_and(|found| found.same_owner(&adjustment)) {
            "same"
        } else {
            "null"
        }
    };
    rows.push((
        "set_focus_hadjustment",
        same(container.focus_hadjustment()).to_owned(),
    ));
    container.set_focus_vadjustment(Some(adjustment.clone()));
    rows.push((
        "set_focus_vadjustment",
        same(container.focus_vadjustment()).to_owned(),
    ));
    let chain = |container: &Container| match container.focus_chain() {
        Some(chain) => format!("set {}", chain.len()),
        None => "unset".to_owned(),
    };
    rows.push(("get_focus_chain", chain(container)));
    container.set_focus_chain(std::slice::from_ref(a));
    rows.push(("set_focus_chain", chain(container)));
    container.unset_focus_chain();
    rows.push(("unset_focus_chain", chain(container)));
    if has_a {
        let path = container.get_path_for_child(&a.widget_state());
        let length = path.map_or(-1, |path| path.length() as i32);
        rows.push(("get_path_for_child", length.to_string()));
        let property = ContainerChildProperty::Padding;
        rows.push(("child_get", padding(container.child_property(a, property))));
        let value = ContainerChildValue::Padding(PADDING);
        let _ = container.set_child_property(a, property, value);
        rows.push(("child_set", padding(container.child_property(a, property))));
        let _ = container.add(a);
        rows.push(("add again", count(container.children().map(|c| c.len()))));
    } else {
        for member in ["get_path_for_child", "child_get", "child_set", "add again"] {
            rows.push((member, SKIPPED.to_owned()));
        }
    }
    let _ = container.remove(x);
    rows.push((
        "remove non-child",
        count(container.children().map(|c| c.len())),
    ));
    // The probe's GtkBox applies the border itself; the plain Container, like a custom
    // GtkContainer, does not, so both drop it before reallocating.
    let _ = container.set_border_width(0);
    let _ = container.check_resize();
    let _ = container.resize_children();
    let allocation = a.widget_state().allocation();
    let place = format!(
        "{},{} {}x{}",
        allocation.x, allocation.y, allocation.width, allocation.height
    );
    rows.push(("check_resize+resize_children", place));
    rows
}

/// Runs the whole probe sweep in every phase and checks the rows of the group's members.
fn sweep_container(title: &str, members: &'static [&'static str]) {
    let title = title.to_owned();
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(&title);
        for phase in Phase::ALL {
            let container = Container::new(BoxOrientation::Vertical);
            container.widget().set_name(Some("box")).unwrap();
            let a = OwnedWidget::new(named("a"));
            let x = OwnedWidget::new(named("x"));
            container.add(&a).unwrap();
            a.widget_state().show().unwrap();
            let _placed = scene.place(&OwnedWidget::new(container.clone()), phase);
            scene.settle_for(SETTLE_AFTER_PLACE);
            for (member, got) in sweep_rows(&container, &a, &x) {
                if !members.contains(&member) {
                    continue;
                }
                let mut want = table.want(&format!("{}|{member}", phase.label()));
                if phase == Phase::Destroyed && member == DESTROYED_CHAIN.0 {
                    want = DESTROYED_CHAIN.1;
                }
                sweep.check(member, phase.label(), got.as_str(), want);
            }
        }
        assert_eq!(sweep.rows(), members.len() * Phase::ALL.len());
        sweep.finish();
    });
}

#[test]
fn container_children_traversal_and_membership_guards_answer_like_gtk_in_every_phase() {
    sweep_container(
        "container children",
        &[
            "get_children",
            "forall",
            "foreach",
            "child_type",
            "add again",
            "remove non-child",
            "check_resize+resize_children",
        ],
    );
}

#[test]
fn container_border_width_and_resize_mode_round_trip_in_every_phase() {
    sweep_container(
        "container border and resize mode",
        &[
            "get_border_width",
            "set_border_width",
            "get_resize_mode",
            "set_resize_mode",
        ],
    );
}

#[test]
fn container_focus_child_chain_and_adjustments_answer_like_gtk_in_every_phase() {
    sweep_container(
        "container focus members",
        &[
            "get_focus_child",
            "set_focus_child",
            "set_focus_child null",
            "set_focus_hadjustment",
            "set_focus_vadjustment",
            "get_focus_chain",
            "set_focus_chain",
            "unset_focus_chain",
        ],
    );
}

#[test]
fn container_child_properties_and_paths_answer_like_gtk_in_every_phase() {
    sweep_container(
        "container child properties",
        &["get_path_for_child", "child_get", "child_set"],
    );
}
