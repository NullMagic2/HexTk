//! Module: hex_toolkit.tests.verify_deep.d02.reentrancy
//! Purpose: Verify GTK 3.24 behaviour when realize, map, unmap, show, destroy, parent-set and
//! hierarchy-changed handlers hide, destroy, remove or re-add the emitting widget, add children
//! to it or destroy its toplevel, and when handlers disconnect or connect others mid-emission.
//! Created: 2026-11-17
//! Architecture: Offscreen hosts and plain containers; each handler mutates the tree once
//! (guarded by a Cell) and the test asserts the trace and the final state. GObject captures the
//! handler list at emission start but skips handlers disconnected before their turn.

use crate::deep_d02_harness::{Nest, button, container, entries, only, trace};
use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack};
use hex_toolkit::widget::{
    WidgetLifecycleKind, WidgetNativeLifecycleKind as N, WidgetParentLifecycleKind as P,
};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

fn once() -> Rc<Cell<bool>> {
    Rc::new(Cell::new(false))
}

#[test]
fn map_handler_that_hides_the_widget_unmaps_it_again() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let nest = Nest::new(&log);
        let fired = once();
        let guard = fired.clone();
        nest.leaf
            .widget()
            .connect_native_lifecycle(N::Map, false, move |event| {
                if !guard.replace(true) {
                    event.widget.hide().unwrap();
                }
            })
            .unwrap();
        log.clear();
        let owned = nest.owned();
        let toplevel = hex_toolkit::window::OffscreenWindow::new().unwrap();
        toplevel.set_child(Some(&owned)).unwrap();
        toplevel.render().unwrap();
        assert!(fired.get());
        assert_eq!(
            only(&log, &["map", "unmap", "hide"]),
            entries(&[
                "leaf:map",
                "leaf:unmap",
                "leaf:hide",
                "inner:map",
                "outer:map"
            ])
        );
        let leaf = nest.leaf.widget();
        assert!(!leaf.get_mapped() && !leaf.is_visible() && leaf.get_realized());
        assert!(nest.inner.widget().get_mapped());
        toplevel.widget().destroy();
    });
}

#[test]
fn map_handler_that_destroys_the_widget_leaves_the_parent_mapping() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let nest = Nest::new(&log);
        nest.leaf
            .widget()
            .connect_native_lifecycle(N::Map, false, |event| event.widget.destroy())
            .unwrap();
        log.clear();
        let host = OffscreenHost::new();
        host.map(&nest.owned());
        let leaf = nest.leaf.widget();
        assert!(leaf.is_destroyed() && !leaf.get_mapped() && !leaf.get_realized());
        assert!(nest.inner.children().unwrap().is_empty());
        let names = log.names();
        let position = |entry: &str| names.iter().position(|seen| seen == entry);
        assert!(position("leaf:destroy") < position("inner:map"));
        assert_eq!(
            log.count("leaf:hide"),
            0,
            "a parented widget is removed, not hidden"
        );
        host.unmap_and_destroy(&nest.owned());
    });
}

#[test]
fn unmap_handler_that_destroys_the_toplevel_finishes_the_teardown() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let nest = Nest::new(&log);
        let host = OffscreenHost::new();
        host.map(&nest.owned());
        let toplevel = nest.outer.widget().get_toplevel().unwrap();
        let fired = once();
        let (guard, target) = (fired.clone(), toplevel.downgrade());
        nest.leaf
            .widget()
            .connect_native_lifecycle(N::Unmap, false, move |_| {
                if !guard.replace(true) {
                    if let Some(toplevel) = target.upgrade() {
                        toplevel.destroy();
                    }
                }
            })
            .unwrap();
        nest.inner.widget().hide().unwrap();
        assert!(fired.get());
        assert!(toplevel.is_destroyed());
        for widget in nest.widgets() {
            assert!(widget.is_destroyed() && !widget.get_realized());
        }
        assert_eq!(log.count("leaf:destroy"), 1);
    });
}

#[test]
fn show_handler_that_hides_ends_hidden_with_two_visible_notifications() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let widget = button("solo").widget().clone();
        trace(&widget, "solo", &log);
        let fired = once();
        let guard = fired.clone();
        widget
            .connect_lifecycle(move |event| {
                if event.kind == WidgetLifecycleKind::Show && !guard.replace(true) {
                    event.widget.hide().unwrap();
                }
            })
            .unwrap();
        widget.show().unwrap();
        assert!(!widget.is_visible());
        assert_eq!(
            log.names(),
            entries(&[
                "solo:show",
                "solo:hide",
                "solo:notify::visible",
                "solo:notify::visible",
            ]),
            "the nested hide completes inside the show emission"
        );
        widget.destroy();
    });
}

#[test]
fn realize_handler_that_adds_a_child_realizes_and_maps_it() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let column = container("column");
        column.widget().show().unwrap();
        let extra = button("extra");
        extra.widget().show().unwrap();
        trace(extra.widget(), "extra", &log);
        let fired = once();
        let (guard, target, child) = (fired.clone(), column.downgrade(), extra.clone());
        column
            .widget()
            .connect_native_lifecycle(N::Realize, false, move |_| {
                if !guard.replace(true) {
                    let column = target.upgrade().unwrap();
                    column.add(&OwnedWidget::new(child.clone())).unwrap();
                }
            })
            .unwrap();
        let host = OffscreenHost::new();
        let owned = OwnedWidget::new(column.clone());
        host.map(&owned);
        assert!(fired.get());
        assert!(extra.widget().get_realized() && extra.widget().get_mapped());
        assert_eq!(
            only(&log, &["parent-set", "realize", "map"]),
            entries(&["extra:parent-set", "extra:realize", "extra:map"])
        );
        host.unmap_and_destroy(&owned);
    });
}

#[test]
fn parent_set_handler_that_removes_the_widget_again_leaves_it_unparented() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let column = container("column");
        let leaf = button("leaf");
        trace(leaf.widget(), "leaf", &log);
        let (target, owned) = (column.downgrade(), OwnedWidget::new(leaf.clone()));
        let removing = owned.clone();
        leaf.widget()
            .connect_parent_lifecycle(P::ParentSet, false, move |event| {
                if event.previous_widget.is_none() {
                    target.upgrade().unwrap().remove(&removing).unwrap();
                }
            })
            .unwrap();
        column.add(&owned).unwrap();
        assert_eq!(
            log.names(),
            entries(&["leaf:parent-set", "leaf:parent-set"])
        );
        assert!(leaf.widget().container_parent().is_none());
        assert!(column.children().unwrap().is_empty());
        column.widget().destroy();
        assert!(
            !leaf.widget().is_destroyed(),
            "the removed child outlives the parent"
        );
        leaf.widget().destroy();
    });
}

#[test]
fn parent_set_handler_that_adds_children_to_the_moved_container() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let (outer, inner) = (container("outer"), container("inner"));
        let late = button("late");
        late.widget().show().unwrap();
        inner.widget().show().unwrap();
        trace(late.widget(), "late", &log);
        let (target, child) = (inner.downgrade(), late.clone());
        inner
            .widget()
            .connect_parent_lifecycle(P::ParentSet, false, move |_| {
                let inner = target.upgrade().unwrap();
                if inner.children().unwrap().is_empty() {
                    inner.add(&OwnedWidget::new(child.clone())).unwrap();
                }
            })
            .unwrap();
        let host = OffscreenHost::new();
        let owned = OwnedWidget::new(outer.clone());
        host.map(&owned);
        log.clear();
        outer.add(&OwnedWidget::new(inner.clone())).unwrap();
        assert!(late.widget().get_mapped());
        assert_eq!(
            only(&log, &["parent-set", "hierarchy-changed", "realize", "map"]),
            entries(&[
                "late:parent-set",
                "late:hierarchy-changed",
                "late:realize",
                "late:map"
            ]),
            "the late child joins the anchored subtree and maps with its parent"
        );
        host.unmap_and_destroy(&owned);
    });
}

#[test]
fn hierarchy_changed_handler_that_destroys_the_toplevel() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let nest = Nest::new(&log);
        let host = OffscreenHost::new();
        host.map(&nest.owned());
        let toplevel = nest.outer.widget().get_toplevel().unwrap();
        let extra = button("extra");
        extra.widget().show().unwrap();
        trace(extra.widget(), "extra", &log);
        let target = toplevel.downgrade();
        extra
            .widget()
            .connect_parent_lifecycle(P::HierarchyChanged, false, move |_| {
                if let Some(toplevel) = target.upgrade() {
                    toplevel.destroy();
                }
            })
            .unwrap();
        nest.inner
            .add(&OwnedWidget::new(extra.clone()))
            .unwrap_or_default();
        assert!(toplevel.is_destroyed());
        for widget in nest.widgets() {
            assert!(widget.is_destroyed());
        }
        assert!(extra.widget().is_destroyed() && !extra.widget().get_realized());
    });
}

#[test]
fn destroy_handler_that_adds_a_child_sees_it_destroyed_with_the_container() {
    on_scenario_stack(|| {
        let column = container("column");
        let late = button("late");
        let (target, child) = (column.downgrade(), late.clone());
        column
            .widget()
            .connect_lifecycle(move |event| {
                if event.kind == WidgetLifecycleKind::Destroy {
                    let column = target.upgrade().unwrap();
                    column.add(&OwnedWidget::new(child.clone())).unwrap();
                }
            })
            .unwrap();
        column.widget().destroy();
        assert!(
            late.widget().is_destroyed(),
            "GtkContainer destroys children after the destroy handlers"
        );
    });
}

#[test]
fn destroy_handler_disconnecting_a_later_handler_and_connecting_another() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let widget = button("solo").widget().clone();
        let later = Rc::new(Cell::new(None));
        let (sink, slot, target) = (log.clone(), later.clone(), widget.clone());
        widget
            .connect_lifecycle(move |event| {
                if event.kind != WidgetLifecycleKind::Destroy {
                    return;
                }
                sink.push("first");
                if let Some(id) = slot.take() {
                    assert!(target.disconnect_lifecycle(id));
                }
                let late = sink.clone();
                let _ = target.connect_lifecycle(move |_| late.push("connected-late"));
            })
            .unwrap();
        let sink = log.clone();
        let id = widget
            .connect_lifecycle(move |event| {
                if event.kind == WidgetLifecycleKind::Destroy {
                    sink.push("second");
                }
            })
            .unwrap();
        later.set(Some(id));
        let sink = log.clone();
        widget
            .connect_lifecycle(move |event| {
                if event.kind == WidgetLifecycleKind::Destroy {
                    sink.push("third");
                }
            })
            .unwrap();
        widget.destroy();
        assert_eq!(
            log.names(),
            entries(&["first", "third"]),
            "a handler disconnected mid-emission is skipped; one connected late waits"
        );
    });
}

#[test]
fn parent_set_handler_of_a_removal_readds_the_widget_elsewhere() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let nest = Nest::new(&log);
        let shelf = container("shelf");
        shelf.widget().show().unwrap();
        let toplevel = hex_toolkit::window::OffscreenWindow::new().unwrap();
        let row = container("row");
        row.widget().show().unwrap();
        row.add(&nest.owned()).unwrap();
        row.add(&OwnedWidget::new(shelf.clone())).unwrap();
        toplevel
            .set_child(Some(&OwnedWidget::new(row.clone())))
            .unwrap();
        toplevel.render().unwrap();
        assert!(nest.leaf.widget().get_mapped());
        let fired = once();
        let (guard, target, leaf) = (fired.clone(), shelf.downgrade(), nest.leaf.clone());
        nest.leaf
            .widget()
            .connect_parent_lifecycle(P::ParentSet, false, move |event| {
                if event.previous_widget.is_some() && !guard.replace(true) {
                    let shelf = target.upgrade().unwrap();
                    shelf.add(&OwnedWidget::new(leaf.clone())).unwrap();
                }
            })
            .unwrap();
        nest.inner
            .remove(&OwnedWidget::new(nest.leaf.clone()))
            .unwrap();
        assert!(fired.get());
        let leaf = nest.leaf.widget();
        assert!(
            leaf.container_parent()
                .is_some_and(|parent| &*parent.get_name() == "shelf")
        );
        assert!(leaf.get_realized() && leaf.get_mapped());
        assert!(nest.inner.children().unwrap().is_empty());
        toplevel.widget().destroy();
        assert!(leaf.is_destroyed());
    });
}
