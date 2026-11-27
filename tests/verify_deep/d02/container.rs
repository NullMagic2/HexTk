//! Module: hex_toolkit.tests.verify_deep.d02.container
//! Purpose: Verify GtkContainer add and remove signals around parent-set, refused adds and
//! removals, foreach and forall while removing, child-notify freeze and thaw batching,
//! check-resize run order and border-width.
//! Created: 2026-11-17
//! Architecture: Plain Containers (GtkBox bodies) and an offscreen host. add and remove are
//! RUN_FIRST (the class add or remove, hence parent-set, precedes user handlers); check-resize
//! is RUN_LAST; a g_return_if_fail refusal emits nothing.

use crate::deep_d02_harness::{button, container, entries};
use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::container::{
    Container, ContainerChildProperty, ContainerChildValue, ContainerClass, ContainerError,
};
use hex_toolkit::widget::WidgetParentLifecycleKind as P;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;

const BORDER: u16 = 7;
const BORDER_EDGES: i32 = 2;

fn parent_set_trace(child: &OwnedWidget, log: &NameLog) {
    let (sink, name) = (log.clone(), child.widget_state().get_name().to_string());
    child
        .widget_state()
        .connect_parent_lifecycle(P::ParentSet, false, move |_| {
            sink.push(&format!("{name}:parent-set"))
        })
        .unwrap();
}

fn signal_trace(column: &Container, log: &NameLog) {
    for (after, label) in [(false, "add"), (true, "add-after")] {
        let sink = log.clone();
        let callback = move |child: &OwnedWidget| {
            sink.push(&format!("{label}:{}", child.widget_state().get_name()));
        };
        if after {
            column.connect_add_after(callback);
        } else {
            column.connect_add(callback);
        }
    }
    for (after, label) in [(false, "remove"), (true, "remove-after")] {
        let sink = log.clone();
        let callback = move |child: &OwnedWidget| {
            sink.push(&format!("{label}:{}", child.widget_state().get_name()));
        };
        if after {
            column.connect_remove_after(callback);
        } else {
            column.connect_remove(callback);
        }
    }
}

#[test]
fn add_and_remove_run_the_class_and_parent_set_before_handlers() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let column = container("column");
        signal_trace(&column, &log);
        let leaf = OwnedWidget::new(button("leaf"));
        parent_set_trace(&leaf, &log);
        column.add(&leaf).unwrap();
        column.remove(&leaf).unwrap();
        assert_eq!(
            log.names(),
            entries(&[
                "leaf:parent-set",
                "add:leaf",
                "add-after:leaf",
                "leaf:parent-set",
                "remove:leaf",
                "remove-after:leaf",
            ])
        );
        column.widget().destroy();
    });
}

#[test]
fn stopping_the_add_emission_skips_later_handlers_but_keeps_the_child() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let column = container("column");
        let target = column.downgrade();
        column.connect_add(move |_| {
            assert!(target.upgrade().unwrap().stop_add_emission());
        });
        signal_trace(&column, &log);
        let leaf = OwnedWidget::new(button("leaf"));
        column.add(&leaf).unwrap();
        assert!(log.names().is_empty(), "{:?}", log.names());
        assert_eq!(
            column.children().unwrap().len(),
            1,
            "the RUN_FIRST class already ran"
        );
        assert!(!column.stop_add_emission(), "no emission is running");
        column.widget().destroy();
    });
}

#[test]
fn refused_adds_and_removals_emit_nothing() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let (column, other) = (container("column"), container("other"));
        signal_trace(&column, &log);
        let leaf = OwnedWidget::new(button("leaf"));
        other.add(&leaf).unwrap();
        parent_set_trace(&leaf, &log);
        assert!(column.add(&leaf).is_err(), "a parented child is refused");
        assert!(
            matches!(column.remove(&leaf), Err(ContainerError::NotChild)),
            "another container's child is refused"
        );
        let stranger = OwnedWidget::new(button("stranger"));
        assert!(column.remove(&stranger).is_err());
        assert!(
            log.names().is_empty(),
            "g_return_if_fail: {:?}",
            log.names()
        );
        assert!(
            leaf.widget_state()
                .container_parent()
                .is_some_and(|parent| &*parent.get_name() == "other")
        );
        column.widget().destroy();
        other.widget().destroy();
        stranger.widget_state().destroy();
    });
}

#[test]
fn foreach_tolerates_removing_every_child_during_the_walk() {
    on_scenario_stack(|| {
        let column = container("column");
        let children: Vec<OwnedWidget> = ["a", "b", "c"]
            .into_iter()
            .map(|name| OwnedWidget::new(button(name)))
            .collect();
        for child in &children {
            column.add(child).unwrap();
        }
        let visited = NameLog::default();
        let count = column
            .foreach(|child| {
                visited.push(&child.widget_state().get_name());
                column.remove(child).unwrap();
            })
            .unwrap();
        assert_eq!(count, children.len());
        assert_eq!(visited.names(), entries(&["a", "b", "c"]));
        assert!(column.children().unwrap().is_empty());
        for child in &children {
            assert!(child.widget_state().container_parent().is_none());
        }
        column.widget().destroy();
    });
}

#[test]
fn forall_includes_internal_children_and_foreach_skips_them() {
    on_scenario_stack(|| {
        let column = container("column");
        let (public, internal) = (
            OwnedWidget::new(button("public")),
            OwnedWidget::new(button("internal")),
        );
        column.add(&public).unwrap();
        column.add(&internal).unwrap();
        column
            .set_internal_child(&internal.widget_state(), true)
            .unwrap();
        let (each, all) = (NameLog::default(), NameLog::default());
        column
            .foreach(|child| each.push(&child.widget_state().get_name()))
            .unwrap();
        column
            .forall(|child| all.push(&child.widget_state().get_name()))
            .unwrap();
        assert_eq!(each.names(), entries(&["public"]));
        assert_eq!(all.names(), entries(&["public", "internal"]));
        let stranger = button("stranger");
        assert!(
            column
                .set_internal_child(&stranger.widget().clone(), true)
                .is_err()
        );
        column.widget().destroy();
        stranger.widget().destroy();
    });
}

#[test]
fn child_notify_freezes_nest_and_thaw_emits_each_property_once() {
    on_scenario_stack(|| {
        let column = container("column");
        let leaf = OwnedWidget::new(button("leaf"));
        column.add(&leaf).unwrap();
        let widget = leaf.widget_state();
        let log = NameLog::default();
        let sink = log.clone();
        widget
            .connect_child_notify(move |change| sink.push(&change.property))
            .unwrap();
        widget.freeze_child_notify();
        widget.freeze_child_notify();
        for property in ["expand", "fill", "expand", "padding"] {
            widget.child_notify(property).unwrap();
        }
        widget.thaw_child_notify().unwrap();
        assert!(log.names().is_empty(), "still frozen once");
        widget.thaw_child_notify().unwrap();
        assert_eq!(
            log.names(),
            entries(&["padding", "fill", "expand"]),
            "one emission per property, newest first as GObject's notify queue"
        );
        assert!(
            widget.thaw_child_notify().is_err(),
            "thaw without freeze is refused"
        );
        log.clear();
        widget.child_notify("expand").unwrap();
        widget.child_notify("no-such-property").unwrap();
        assert_eq!(log.names(), entries(&["expand"]));
        column.remove(&leaf).unwrap();
        widget.child_notify("expand").unwrap();
        assert_eq!(log.len(), 1, "an unparented widget has no child properties");
        column.widget().destroy();
        widget.destroy();
    });
}

#[test]
fn child_set_batches_container_child_notifications() {
    on_scenario_stack(|| {
        let column = container("column");
        let leaf = OwnedWidget::new(button("leaf"));
        let log = NameLog::default();
        let sink = log.clone();
        column.connect_child_notify(move |change| {
            sink.push(match change.property {
                ContainerChildProperty::Expand => "expand",
                ContainerChildProperty::Fill => "fill",
                ContainerChildProperty::Padding => "padding",
                ContainerChildProperty::PackType => "pack-type",
                ContainerChildProperty::Position => "position",
            })
        });
        column
            .add_with_properties(
                &leaf,
                [
                    (
                        ContainerChildProperty::Expand,
                        ContainerChildValue::Boolean(true),
                    ),
                    (
                        ContainerChildProperty::Padding,
                        ContainerChildValue::Padding(BORDER),
                    ),
                    (
                        ContainerChildProperty::Expand,
                        ContainerChildValue::Boolean(false),
                    ),
                ],
            )
            .unwrap();
        assert_eq!(log.names(), entries(&["padding", "expand"]));
        assert_eq!(
            column
                .child_property(&leaf, ContainerChildProperty::Expand)
                .unwrap(),
            ContainerChildValue::Boolean(false)
        );
        column.widget().destroy();
    });
}

struct RecordingClass(NameLog);

impl ContainerClass for RecordingClass {
    fn check_resize(&self, container: &Container) -> Result<(), ContainerError> {
        self.0.push("class");
        container.check_resize_default()
    }
}

#[test]
fn check_resize_runs_handlers_then_class_then_after_handlers() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let column = Container::with_class(
            BoxOrientation::Vertical,
            Rc::new(RecordingClass(log.clone())),
        );
        let sink = log.clone();
        column.connect_check_resize(move || sink.push("handler"));
        let sink = log.clone();
        column.connect_check_resize_after(move || sink.push("after"));
        column.check_resize().unwrap();
        assert_eq!(log.names(), entries(&["handler", "class", "after"]));
        log.clear();
        let target = column.downgrade();
        let stopper = column.connect_check_resize(move || {
            target.upgrade().unwrap().stop_check_resize_emission();
        });
        column.check_resize().unwrap();
        assert_eq!(
            log.names(),
            entries(&["handler"]),
            "stopping a RUN_LAST emission skips the class and after handlers"
        );
        assert!(column.disconnect_check_resize(stopper));
        assert!(!column.disconnect_check_resize(stopper));
        column.widget().destroy();
    });
}

#[test]
fn border_width_notifies_on_change_and_pads_a_realized_box_request() {
    on_scenario_stack(|| {
        // GtkBox handles border width (gtk_container_class_handle_border_width).
        let column = WidgetBox::new(BoxOrientation::Vertical, 0);
        column.add(OwnedWidget::new(button("leaf"))).unwrap();
        column.widget().show_all().unwrap();
        let log = NameLog::watch_widget(&column.widget());
        // The resize is queued only once realized (gtk_container_set_border_width).
        let host = OffscreenHost::new();
        let owned = OwnedWidget::new(column.clone());
        host.map(&owned);
        let (before, _) = column.widget().get_preferred_size().unwrap();
        column.set_border_width(BORDER).unwrap();
        column.set_border_width(BORDER).unwrap();
        assert_eq!(column.border_width(), BORDER);
        assert_eq!(log.count("border-width"), 1);
        let (after, _) = column.widget().get_preferred_size().unwrap();
        let padding = i32::from(BORDER) * BORDER_EDGES;
        assert_eq!(after.width, before.width + padding);
        assert_eq!(after.height, before.height + padding);
        column.set_border_width(0).unwrap();
        assert_eq!(log.count("border-width"), 2);
        let (reset, _) = column.widget().get_preferred_size().unwrap();
        assert_eq!(reset.width, before.width);
        host.unmap_and_destroy(&owned);
        assert_eq!(
            column.border_width(),
            0,
            "the getter stays safe after destroy"
        );
    });
}
