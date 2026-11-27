//! Module: hex_toolkit.tests.verify_deep.d02.hierarchy
//! Purpose: Verify GTK 3.24 parent-set, hierarchy-changed, screen-changed and notify::parent on
//! add, remove, reparent, nested reparents and moves between toplevels.
//! Created: 2026-11-17
//! Architecture: Handlers record "label:signal:previous" with the previous parent or toplevel
//! name (or "none"). GTK emits parent-set on the moved widget only, hierarchy-changed on its
//! whole subtree pre-order when anchoring changes, screen-changed alongside it under a native
//! toplevel, and notify::parent last; offscreen hosts have no screen.

use crate::deep_d02_harness::{
    Nest, QUIET_PERIOD, Stage, block_on, button, container, entries, only, trace,
};
use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack};
use hex_toolkit::container::Container;
use hex_toolkit::widget::{WidgetParentLifecycleKind as P, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;

/// Records parent-set and hierarchy-changed as "label:signal:previous" and notify::parent as
/// "label:notify::parent"; screen-changed records whether a previous screen was given.
fn trace_previous(widget: &WidgetState, label: &str, log: &NameLog) {
    for (kind, signal) in [
        (P::ParentSet, "parent-set"),
        (P::HierarchyChanged, "hierarchy-changed"),
    ] {
        let (sink, name) = (log.clone(), label.to_owned());
        widget
            .connect_parent_lifecycle(kind, false, move |event| {
                let previous = event
                    .previous_widget
                    .as_ref()
                    .map_or("none".to_owned(), |widget| widget.get_name().to_string());
                sink.push(&format!("{name}:{signal}:{previous}"));
            })
            .unwrap();
    }
    let (sink, name) = (log.clone(), label.to_owned());
    widget
        .connect_parent_lifecycle(P::ScreenChanged, false, move |event| {
            let previous = if event.previous_screen.is_some() {
                "screen"
            } else {
                "none"
            };
            sink.push(&format!("{name}:screen-changed:{previous}"));
        })
        .unwrap();
    let (sink, entry) = (log.clone(), format!("{label}:notify::parent"));
    widget.connect_notify(Some("parent"), move |_| sink.push(&entry));
}

fn trace_nest(nest: &Nest, log: &NameLog) {
    for widget in nest.widgets() {
        trace_previous(&widget, &widget.get_name(), log);
    }
}

#[test]
fn parent_set_without_a_toplevel_skips_hierarchy_changed() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let column = container("column");
        let leaf = button("leaf");
        trace_previous(leaf.widget(), "leaf", &log);
        let owned = OwnedWidget::new(leaf.clone());
        column.add(&owned).unwrap();
        assert_eq!(
            log.names(),
            entries(&["leaf:parent-set:none", "leaf:notify::parent"])
        );
        log.clear();
        column.remove(&owned).unwrap();
        assert_eq!(
            log.names(),
            entries(&["leaf:parent-set:column", "leaf:notify::parent"]),
            "removal passes the old parent"
        );
        column.widget().destroy();
        leaf.widget().destroy();
    });
}

#[test]
fn anchoring_and_removal_pass_previous_parent_and_toplevel_offscreen() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let nest = Nest::new(&NameLog::default());
        trace_nest(&nest, &log);
        let host = OffscreenHost::new();
        host.map(&nest.owned());
        assert_eq!(
            log.names(),
            entries(&[
                "outer:parent-set:none",
                "outer:hierarchy-changed:none",
                "inner:hierarchy-changed:none",
                "leaf:hierarchy-changed:none",
                "outer:notify::parent",
            ])
        );
        let toplevel = nest.outer.widget().get_toplevel().unwrap();
        toplevel.set_name(Some("host")).unwrap();
        log.clear();
        nest.outer
            .remove(&OwnedWidget::new(nest.inner.clone()))
            .unwrap();
        assert_eq!(
            log.names(),
            entries(&[
                "inner:parent-set:outer",
                "inner:hierarchy-changed:host",
                "leaf:hierarchy-changed:host",
                "inner:notify::parent",
            ])
        );
        host.unmap_and_destroy(&nest.owned());
    });
}

#[test]
fn parent_set_handlers_see_the_committed_parent() {
    on_scenario_stack(|| {
        let column = container("column");
        let leaf = button("leaf");
        let seen = NameLog::default();
        let sink = seen.clone();
        leaf.widget()
            .connect_parent_lifecycle(P::ParentSet, false, move |event| {
                let parent = event
                    .widget
                    .container_parent()
                    .map_or("none".to_owned(), |parent| parent.get_name().to_string());
                sink.push(&parent);
            })
            .unwrap();
        let owned = OwnedWidget::new(leaf.clone());
        column.add(&owned).unwrap();
        column.remove(&owned).unwrap();
        assert_eq!(seen.names(), entries(&["column", "none"]));
        column.widget().destroy();
        leaf.widget().destroy();
    });
}

#[test]
fn reparent_inside_one_toplevel_keeps_windows_and_reports_both_halves_under_xvfb() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let log = NameLog::default();
        let column = container("column");
        let (first, second) = (container("first"), container("second"));
        column.add(&OwnedWidget::new(first.clone())).unwrap();
        column.add(&OwnedWidget::new(second.clone())).unwrap();
        let leaf = button("leaf");
        first.add(&OwnedWidget::new(leaf.clone())).unwrap();
        let window = stage.window("window");
        window
            .set_child(Some(&OwnedWidget::new(column.clone())))
            .unwrap();
        window.widget().show_all().unwrap();
        // gtk_window_show maps the whole tree before show_all returns.
        assert!(second.widget().get_mapped() && leaf.widget().get_mapped());
        let event_window = leaf.widget().get_window().expect("realized button");
        trace_previous(leaf.widget(), "leaf", &log);
        trace(leaf.widget(), "leaf", &log);
        log.clear();
        block_on(leaf.widget().reparent(&second.widget())).unwrap();
        assert_eq!(
            only(
                &log,
                &[
                    "unmap",
                    "unrealize",
                    "realize",
                    "map",
                    "parent-set:first",
                    "parent-set:none",
                    "hierarchy-changed:window",
                    "hierarchy-changed:none",
                    "screen-changed:screen",
                    "screen-changed:none",
                    "notify::parent",
                ]
            ),
            entries(&[
                "leaf:unmap",
                "leaf:parent-set:first",
                "leaf:hierarchy-changed:window",
                "leaf:screen-changed:screen",
                "leaf:notify::parent",
                "leaf:parent-set:none",
                "leaf:hierarchy-changed:none",
                "leaf:screen-changed:none",
                "leaf:notify::parent",
                "leaf:map",
                "leaf:notify::parent",
            ]),
            "in_reparent: unmap only, no unrealize or realize"
        );
        assert!(leaf.widget().get_realized() && leaf.widget().get_mapped());
        assert!(
            leaf.widget()
                .container_parent()
                .is_some_and(|parent| &*parent.get_name() == "second")
        );
        assert!(
            !event_window.is_destroyed(),
            "the event window moved, not recreated"
        );
        window.widget().destroy();
    });
}

#[test]
fn nested_reparent_moves_a_subtree_and_anchoring_reaches_every_descendant_under_xvfb() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let log = NameLog::default();
        let column = container("column");
        let target = container("target");
        let nest = Nest::new(&NameLog::default());
        column.add(&nest.owned()).unwrap();
        column.add(&OwnedWidget::new(target.clone())).unwrap();
        let window = stage.window("window");
        window
            .set_child(Some(&OwnedWidget::new(column.clone())))
            .unwrap();
        window.widget().show_all().unwrap();
        assert!(
            stage.settle_until(|| target.widget().get_mapped() && nest.leaf.widget().get_mapped())
        );
        trace_nest(&nest, &log);
        block_on(nest.outer.widget().reparent(&target.widget())).unwrap();
        assert_eq!(
            only(&log, &["parent-set:column", "parent-set:none"]),
            entries(&["outer:parent-set:column", "outer:parent-set:none"]),
            "descendants keep their parents"
        );
        assert_eq!(
            only(
                &log,
                &["hierarchy-changed:window", "hierarchy-changed:none"]
            ),
            entries(&[
                "outer:hierarchy-changed:window",
                "inner:hierarchy-changed:window",
                "leaf:hierarchy-changed:window",
                "outer:hierarchy-changed:none",
                "inner:hierarchy-changed:none",
                "leaf:hierarchy-changed:none",
            ])
        );
        for widget in nest.widgets() {
            assert!(widget.get_realized() && widget.get_mapped());
        }
        log.clear();
        // A second reparent back into the column.
        block_on(nest.outer.widget().reparent(&column.widget())).unwrap();
        assert_eq!(log.count("outer:notify::parent"), 3);
        assert!(nest.leaf.widget().get_mapped());
        window.widget().destroy();
    });
}

#[test]
fn moving_between_toplevels_unrealizes_and_realizes_on_the_new_one_under_xvfb() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let log = NameLog::default();
        let nest = Nest::new(&NameLog::default());
        let (first, second) = (stage.window("first"), stage.window("second"));
        let (left, right) = (container("left"), container("right"));
        first
            .set_child(Some(&OwnedWidget::new(left.clone())))
            .unwrap();
        second
            .set_child(Some(&OwnedWidget::new(right.clone())))
            .unwrap();
        left.add(&nest.owned()).unwrap();
        first.widget().show_all().unwrap();
        second.widget().show_all().unwrap();
        assert!(
            stage.settle_until(|| {
                nest.leaf.widget().get_mapped() && right.widget().get_mapped()
            })
        );
        trace_nest(&nest, &log);
        let lifecycle = NameLog::default();
        for widget in nest.widgets() {
            trace(&widget, &widget.get_name(), &lifecycle);
        }
        left.remove(&nest.owned()).unwrap();
        right.add(&nest.owned()).unwrap();
        assert_eq!(
            only(&log, &["hierarchy-changed:first", "hierarchy-changed:none"]),
            entries(&[
                "outer:hierarchy-changed:first",
                "inner:hierarchy-changed:first",
                "leaf:hierarchy-changed:first",
                "outer:hierarchy-changed:none",
                "inner:hierarchy-changed:none",
                "leaf:hierarchy-changed:none",
            ])
        );
        assert_eq!(
            only(&lifecycle, &["unrealize", "realize"]),
            entries(&[
                "outer:unrealize",
                "inner:unrealize",
                "leaf:unrealize",
                "outer:realize",
                "inner:realize",
                "leaf:realize",
            ])
        );
        assert!(
            nest.leaf
                .widget()
                .get_toplevel()
                .is_ok_and(|toplevel| &*toplevel.get_name() == "second")
        );
        assert!(nest.leaf.widget().get_mapped());
        first.widget().destroy();
        second.widget().destroy();
    });
}

#[test]
fn screen_changed_accompanies_anchoring_under_a_native_toplevel() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let log = NameLog::default();
        let nest = Nest::new(&NameLog::default());
        let window = stage.window("window");
        window.widget().realize().unwrap();
        trace_nest(&nest, &log);
        window.set_child(Some(&nest.owned())).unwrap();
        assert_eq!(
            only(&log, &["hierarchy-changed:none", "screen-changed:none"]),
            entries(&[
                "outer:hierarchy-changed:none",
                "outer:screen-changed:none",
                "inner:hierarchy-changed:none",
                "inner:screen-changed:none",
                "leaf:hierarchy-changed:none",
                "leaf:screen-changed:none",
            ]),
            "each node hears hierarchy-changed then screen-changed, pre-order"
        );
        log.clear();
        nest.outer
            .remove(&OwnedWidget::new(nest.inner.clone()))
            .unwrap();
        assert_eq!(
            only(&log, &["screen-changed:screen"]),
            entries(&["inner:screen-changed:screen", "leaf:screen-changed:screen"]),
            "leaving the toplevel passes the old screen"
        );
        log.clear();
        let column = container("column");
        column.add(&OwnedWidget::new(nest.inner.clone())).unwrap();
        assert!(
            only(&log, &["screen-changed:none", "screen-changed:screen"]).is_empty(),
            "an unanchored move changes no screen"
        );
        stage.settle_for(QUIET_PERIOD);
        window.widget().destroy();
        column.widget().destroy();
    });
}

#[test]
fn tree_queries_follow_add_remove_and_destroy() {
    on_scenario_stack(|| {
        let nest = Nest::new(&NameLog::default());
        let (outer, inner, leaf) = (
            nest.outer.widget(),
            nest.inner.widget(),
            nest.leaf.widget().clone(),
        );
        assert!(leaf.is_ancestor(&outer).unwrap() && leaf.is_ancestor(&inner).unwrap());
        assert!(!outer.is_ancestor(&leaf).unwrap() && !leaf.is_ancestor(&leaf).unwrap());
        assert_eq!(&*leaf.get_toplevel().unwrap().get_name(), "outer");
        assert!(
            !outer.is_toplevel(),
            "an unparented container is no toplevel"
        );
        assert!(
            leaf.get_ancestor::<Container>()
                .unwrap()
                .is_some_and(|found| &*found.widget_state().get_name() == "inner"),
            "the nearest ancestor of the type"
        );
        let host = OffscreenHost::new();
        host.map(&nest.owned());
        let toplevel = leaf.get_toplevel().unwrap();
        assert!(toplevel.is_toplevel() && leaf.is_ancestor(&toplevel).unwrap());
        assert!(!leaf.get_has_window() && !inner.get_has_window());
        nest.outer
            .remove(&OwnedWidget::new(nest.inner.clone()))
            .unwrap();
        assert!(!leaf.is_ancestor(&outer).unwrap());
        assert_eq!(&*leaf.get_toplevel().unwrap().get_name(), "inner");
        assert!(inner.container_parent().is_none());
        inner.destroy();
        assert!(
            leaf.is_destroyed(),
            "destroying the parent destroyed the child"
        );
        assert!(leaf.container_parent().is_none() && inner.container_parent().is_none());
        host.unmap_and_destroy(&nest.owned());
    });
}
