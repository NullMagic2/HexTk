//! Module: hex_toolkit.tests.verify_deep.d02.destroy
//! Purpose: Verify GTK 3.24 gtk_widget_destroy: dispose removes a parented widget or hides an
//! unparented one, in_destruction during the destroy signal, single emission, and the container
//! destroy that removes and destroys each child after the parent's handlers.
//! Created: 2026-11-17
//! Architecture: Offscreen nests and plain containers with lifecycle traces. GtkContainer's
//! destroy runs gtk_widget_destroy on every child, whose dispose removes it from the dying
//! parent (remove signal, parent-set) before its own destroy signal.

use crate::deep_d02_harness::{Nest, button, container, entries, only, trace};
use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack};
use hex_toolkit::widget::WidgetLifecycleKind;
use hex_toolkit::widget_object::OwnedWidget;

#[test]
fn in_destruction_holds_only_during_the_destroy_signal() {
    on_scenario_stack(|| {
        let widget = button("solo").widget().clone();
        let seen = NameLog::default();
        let sink = seen.clone();
        widget
            .connect_lifecycle(move |event| {
                if event.kind == WidgetLifecycleKind::Destroy {
                    let state = (
                        event.widget.is_in_destruction(),
                        event.widget.is_destroyed(),
                    );
                    sink.push(&format!("{state:?}"));
                }
            })
            .unwrap();
        assert!(!widget.is_in_destruction());
        widget.destroy();
        assert_eq!(seen.names(), entries(&["(true, false)"]));
        assert!(!widget.is_in_destruction() && widget.is_destroyed());
    });
}

#[test]
fn destroy_emits_once_even_when_a_handler_destroys_again() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let widget = button("solo").widget().clone();
        trace(&widget, "solo", &log);
        widget
            .connect_lifecycle(move |event| {
                if event.kind == WidgetLifecycleKind::Destroy {
                    event.widget.destroy();
                }
            })
            .unwrap();
        widget.destroy();
        widget.destroy();
        assert_eq!(only(&log, &["destroy"]), entries(&["solo:destroy"]));
    });
}

#[test]
fn destroying_an_unparented_widget_hides_it_first_only_when_visible() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let shown = button("shown").widget().clone();
        let hidden = button("hidden").widget().clone();
        trace(&shown, "shown", &log);
        trace(&hidden, "hidden", &log);
        shown.show().unwrap();
        log.clear();
        shown.destroy();
        hidden.destroy();
        assert_eq!(
            log.names(),
            entries(&[
                "shown:hide",
                "shown:notify::visible",
                "shown:destroy",
                "hidden:destroy"
            ])
        );
    });
}

#[test]
fn destroying_a_parented_widget_removes_it_without_hide() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let nest = Nest::new(&log);
        let host = OffscreenHost::new();
        host.map(&nest.owned());
        let removed = NameLog::default();
        let sink = removed.clone();
        nest.outer.connect_remove(move |child| {
            sink.push(&child.widget_state().get_name());
        });
        log.clear();
        nest.inner.widget().destroy();
        assert_eq!(
            log.names(),
            entries(&[
                "leaf:unmap",
                "inner:unmap",
                "inner:unrealize",
                "leaf:unrealize",
                "inner:parent-set",
                "inner:hierarchy-changed",
                "leaf:hierarchy-changed",
                "inner:destroy",
                "leaf:parent-set",
                "leaf:destroy",
            ])
        );
        assert_eq!(removed.names(), entries(&["inner"]));
        assert!(nest.outer.children().unwrap().is_empty());
        assert!(nest.leaf.widget().is_destroyed());
        assert!(nest.outer.widget().get_mapped(), "the parent is untouched");
        host.unmap_and_destroy(&nest.owned());
    });
}

#[test]
fn container_destroy_removes_and_destroys_children_after_its_handlers() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let column = container("column");
        trace(&column.widget(), "column", &log);
        let (first, second) = (button("first"), button("second"));
        for child in [&first, &second] {
            child.widget().show().unwrap();
            trace(child.widget(), &child.widget().get_name(), &log);
            column.add(&OwnedWidget::new(child.clone())).unwrap();
        }
        let sink = log.clone();
        column.connect_remove(move |child| {
            sink.push(&format!(
                "column:remove:{}",
                child.widget_state().get_name()
            ));
        });
        let sink = log.clone();
        column
            .widget()
            .connect_lifecycle_after(move |event| {
                if event.kind == WidgetLifecycleKind::Destroy {
                    let children = event.widget.get_name();
                    sink.push(&format!("{children}:destroy-after"));
                }
            })
            .unwrap();
        log.clear();
        column.widget().destroy();
        assert_eq!(
            log.names(),
            entries(&[
                "column:destroy",
                "column:destroy-after",
                "first:parent-set",
                "column:remove:first",
                "first:destroy",
                "second:parent-set",
                "column:remove:second",
                "second:destroy",
            ])
        );
        assert!(first.widget().is_destroyed() && second.widget().is_destroyed());
    });
}

#[test]
fn children_are_destroyed_while_the_parent_is_in_destruction() {
    on_scenario_stack(|| {
        let column = container("column");
        let leaf = button("leaf");
        column.add(&OwnedWidget::new(leaf.clone())).unwrap();
        let seen = NameLog::default();
        let (sink, parent) = (seen.clone(), column.widget());
        leaf.widget()
            .connect_lifecycle(move |event| {
                if event.kind == WidgetLifecycleKind::Destroy {
                    let parent_state = (parent.is_in_destruction(), parent.is_destroyed());
                    sink.push(&format!("{parent_state:?}"));
                }
            })
            .unwrap();
        column.widget().destroy();
        assert_eq!(seen.names(), entries(&["(true, false)"]));
    });
}

#[test]
fn offscreen_toplevel_destroy_removes_its_child_with_parent_set_and_hierarchy_changed() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let nest = Nest::new(&log);
        let host = OffscreenHost::new();
        host.map(&nest.owned());
        let toplevel = nest.outer.widget().get_toplevel().unwrap();
        trace(&toplevel, "host", &log);
        log.clear();
        toplevel.destroy();
        assert_eq!(
            only(
                &log,
                &[
                    "unmap",
                    "unrealize",
                    "destroy",
                    "parent-set",
                    "hierarchy-changed",
                    "hide"
                ]
            ),
            entries(&[
                "leaf:unmap",
                "inner:unmap",
                "outer:unmap",
                "host:unmap",
                "host:hide",
                "host:unrealize",
                "outer:unrealize",
                "inner:unrealize",
                "leaf:unrealize",
                "host:destroy",
                "outer:parent-set",
                "outer:hierarchy-changed",
                "inner:hierarchy-changed",
                "leaf:hierarchy-changed",
                "outer:destroy",
                "inner:parent-set",
                "inner:destroy",
                "leaf:parent-set",
                "leaf:destroy",
            ])
        );
        for widget in nest.widgets() {
            assert!(widget.is_destroyed());
        }
    });
}
