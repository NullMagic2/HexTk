//! Module: hex_toolkit.tests.verify_gtk.k01.container_signals
//! Purpose: Verify GtkContainer signal dispatch, reentrancy and destroy, its properties and the
//! child property notifications against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: A vertical Container (GtkBox in the probe) holding one child is shown in a
//! mapped toplevel. Signal rows follow widget_signals (live, self-off, destroy, after); property
//! rows record the value and notify names; child rows record padding and child-notify names.
//! Expected rows: probes/container_signals.out from V/probes/gtk-k01/container_signals.c.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Notes, ProbeTable, Scene, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::container::{
    Container, ContainerChildProperty, ContainerChildValue, ContainerProperty, ContainerResizeMode,
    ContainerValue,
};
use hex_toolkit::signal::HandlerId;
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/container_signals.out");
const KEY_FIELDS: usize = 2;
const RAW_BORDER: u32 = 70_000;

type Action = Rc<dyn Fn()>;
type Connect = fn(&Container, Action) -> HandlerId;
type Disconnect = fn(&Container, HandlerId) -> bool;
type Trigger = fn(&Container, &OwnedWidget);

struct Row {
    name: &'static str,
    connect: Connect,
    disconnect: Disconnect,
    trigger: Trigger,
}

fn plain() -> OwnedWidget {
    OwnedWidget::new(WidgetState::new())
}

fn rows() -> [Row; 4] {
    [
        Row {
            name: "add",
            connect: |container, action| container.connect_add(move |_| action()),
            disconnect: |container, id| container.disconnect_add(id),
            trigger: |container, _| {
                let _ = container.add(&plain());
            },
        },
        Row {
            name: "remove",
            connect: |container, action| container.connect_remove(move |_| action()),
            disconnect: |container, id| container.disconnect_remove(id),
            trigger: |container, _| {
                let extra = plain();
                if container.add(&extra).is_ok() {
                    let _ = container.remove(&extra);
                }
            },
        },
        Row {
            name: "check-resize",
            connect: |container, action| container.connect_check_resize(move || action()),
            disconnect: |container, id| container.disconnect_check_resize(id),
            trigger: |container, _| {
                let _ = container.check_resize();
            },
        },
        Row {
            name: "set-focus-child",
            connect: |container, action| container.connect_focus_child(move |_| action()),
            disconnect: |container, id| container.disconnect_focus_child(id),
            trigger: |container, child| {
                let next = if container.focus_child().is_some() {
                    None
                } else {
                    Some(child)
                };
                let _ = container.set_focus_child(next);
            },
        },
    ]
}

/// A box with one child shown in a mapped toplevel (the probe's fresh()).
fn fresh(scene: &Scene) -> (Window, Container, OwnedWidget) {
    let window = scene.window();
    let container = Container::new(BoxOrientation::Vertical);
    let child = plain();
    container.add(&child).unwrap();
    window
        .set_child(Some(&OwnedWidget::new(container.clone())))
        .unwrap();
    window.widget().show_all().unwrap();
    assert!(scene.settle_until(|| container.widget().get_mapped()));
    (window, container, child)
}

fn counter(runs: &Rc<Cell<usize>>) -> Action {
    let runs = runs.clone();
    Rc::new(move || runs.set(runs.get() + 1))
}

fn drive(scene: &Scene, row: &Row) -> Vec<(String, String)> {
    let (window, container, child) = fresh(scene);
    let key = |step: &str| format!("{}|{step}", row.name);
    let mut out = Vec::new();
    let runs = Rc::new(Cell::new(0));
    let id = (row.connect)(&container, counter(&runs));
    (row.trigger)(&container, &child);
    out.push((key("live"), runs.replace(0).to_string()));
    (row.disconnect)(&container, id);
    let own: Rc<RefCell<Option<HandlerId>>> = Rc::default();
    let (weak, slot, disconnect, count) = (
        container.downgrade(),
        own.clone(),
        row.disconnect,
        runs.clone(),
    );
    let id = (row.connect)(
        &container,
        Rc::new(move || {
            count.set(count.get() + 1);
            if let (Some(container), Some(id)) = (weak.upgrade(), slot.borrow_mut().take()) {
                disconnect(&container, id);
            }
        }),
    );
    own.replace(Some(id));
    (row.trigger)(&container, &child);
    (row.trigger)(&container, &child);
    out.push((key("self-off"), runs.replace(0).to_string()));
    let second = Rc::new(Cell::new(0));
    let (weak, count) = (container.downgrade(), runs.clone());
    (row.connect)(
        &container,
        Rc::new(move || {
            count.set(count.get() + 1);
            if let Some(container) = weak.upgrade() {
                container.widget().destroy();
            }
        }),
    );
    (row.connect)(&container, counter(&second));
    (row.trigger)(&container, &child);
    out.push((
        key("destroy"),
        format!("{},{}", runs.replace(0), second.replace(0)),
    ));
    (row.trigger)(&container, &child);
    out.push((key("after"), format!("{},{}", runs.get(), second.get())));
    window.widget().destroy();
    out
}

#[test]
fn container_signals_dispatch_once_honor_self_disconnect_and_die_with_the_container() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("container signals");
        for row in rows() {
            for (key, got) in drive(&scene, &row) {
                sweep.check(&key, "signal", got.as_str(), table.want(&key));
            }
        }
        sweep.finish();
    });
}

fn padding(container: &Container, child: &OwnedWidget) -> String {
    match container.child_property(child, ContainerChildProperty::Padding) {
        Ok(ContainerChildValue::Padding(value)) => value.to_string(),
        Ok(other) => format!("{other:?}"),
        Err(_) => "error".to_owned(),
    }
}

#[test]
fn container_properties_and_child_properties_notify_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let (window, container, child) = fresh(&scene);
        let notes = Notes::watch(&container.widget());
        let mut got = Vec::new();
        let border = ContainerValue::BorderWidth(7);
        let _ = container.set_property(ContainerProperty::BorderWidth, border.clone());
        got.push((
            "border-width|set",
            format!("{}|{}", container.border_width(), notes.take()),
        ));
        let _ = container.set_property(ContainerProperty::BorderWidth, border);
        got.push((
            "border-width|same",
            format!("{}|{}", container.border_width(), notes.take()),
        ));
        let _ = container.set_border_width_raw(RAW_BORDER);
        got.push((
            "border-width|raw 70000",
            format!("{}|{}", container.border_width(), notes.take()),
        ));
        let mode = |container: &Container| {
            if container.resize_mode() == ContainerResizeMode::Immediate {
                "immediate"
            } else {
                "other"
            }
        };
        let immediate = ContainerValue::ResizeMode(ContainerResizeMode::Immediate);
        let _ = container.set_property(ContainerProperty::ResizeMode, immediate.clone());
        got.push((
            "resize-mode|set",
            format!("{}|{}", mode(&container), notes.take()),
        ));
        let _ = container.set_property(ContainerProperty::ResizeMode, immediate);
        got.push((
            "resize-mode|same",
            format!("{}|{}", mode(&container), notes.take()),
        ));
        let _ = container.set_property(ContainerProperty::Child, ContainerValue::Child(plain()));
        let count = container.children().map_or(0, |children| children.len());
        got.push(("child|set", format!("{count}|{}", notes.take())));
        let log: Rc<RefCell<Vec<String>>> = Rc::default();
        let stranger = plain();
        for widget in [&child, &stranger] {
            let sink = log.clone();
            widget
                .widget_state()
                .connect_child_notify(move |event| {
                    sink.borrow_mut().push(event.property.to_string())
                })
                .unwrap();
        }
        let take = || format!("[{}]", std::mem::take(&mut *log.borrow_mut()).join(","));
        let set = |target: &OwnedWidget, property, value| {
            let _ = container.set_child_property(target, property, value);
        };
        let pad = ContainerChildProperty::Padding;
        set(&child, pad, ContainerChildValue::Padding(5));
        got.push((
            "child|set padding",
            format!("{}|{}", padding(&container, &child), take()),
        ));
        set(&child, pad, ContainerChildValue::Padding(5));
        got.push((
            "child|same padding",
            format!("{}|{}", padding(&container, &child), take()),
        ));
        set(&stranger, pad, ContainerChildValue::Padding(6));
        let row = format!("{}|{}", padding(&container, &stranger), take());
        got.push(("child|stranger padding", row));
        child.widget_state().freeze_child_notify();
        set(&child, pad, ContainerChildValue::Padding(8));
        set(&child, pad, ContainerChildValue::Padding(9));
        let expand = ContainerChildProperty::Expand;
        set(&child, expand, ContainerChildValue::Boolean(true));
        got.push((
            "child|frozen sets",
            format!("{}|{}", padding(&container, &child), take()),
        ));
        child.widget_state().thaw_child_notify().unwrap();
        got.push((
            "child|thawed",
            format!("{}|{}", padding(&container, &child), take()),
        ));
        let _ = container.notify_child(&child, pad);
        got.push((
            "child|child_notify",
            format!("{}|{}", padding(&container, &child), take()),
        ));
        let _ = child.widget_state().child_notify("padding");
        let row = format!("{}|{}", padding(&container, &child), take());
        got.push(("child|widget child_notify", row));
        let _ = stranger.widget_state().child_notify("padding");
        let row = format!("{}|{}", padding(&container, &stranger), take());
        got.push(("child|stranger child_notify", row));
        window.widget().destroy();
        let mut sweep = Sweep::new("container properties");
        for (key, row) in got {
            sweep.check(key, "property", row.as_str(), table.want(key));
        }
        sweep.finish();
    });
}
