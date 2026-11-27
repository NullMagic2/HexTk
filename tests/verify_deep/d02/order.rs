//! Module: hex_toolkit.tests.verify_deep.d02.order
//! Purpose: Verify GTK 3.24 emission order of realize, map, unmap, unrealize, show, hide,
//! map-event and destroy across a nested tree, offscreen and under Xvfb.
//! Created: 2026-11-17
//! Architecture: A traced outer container, inner container and button leaf (harness Nest) go
//! through an OffscreenWindow or a native Window of the d02 Stage. GTK realizes a parent before
//! its child, maps children inside the parent's class map (so their map handlers run first),
//! unmaps before unrealizing, and delivers the toplevel's map-event after every map handler.

use crate::deep_d02_harness::{
    Nest, QUIET_PERIOD, Stage, block_on, button, container, entries, event_box, only, trace,
};
use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack};
use hex_toolkit::gdk_event::GdkEventMask;
use hex_toolkit::widget_object::OwnedWidget;

const NATIVE: [&str; 4] = ["realize", "map", "unmap", "unrealize"];

fn mapped_entry(log: &NameLog, entry: &str) -> bool {
    log.names().iter().any(|seen| seen == entry)
}

#[test]
fn offscreen_map_realizes_parents_first_and_maps_children_first() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let nest = Nest::new(&log);
        log.clear();
        let host = OffscreenHost::new();
        host.map(&nest.owned());
        assert_eq!(
            only(&log, &["realize", "map"]),
            entries(&[
                "outer:realize",
                "inner:realize",
                "leaf:realize",
                "leaf:map",
                "inner:map",
                "outer:map",
            ])
        );
        assert_eq!(
            only(&log, &["parent-set", "hierarchy-changed"]),
            entries(&[
                "outer:parent-set",
                "outer:hierarchy-changed",
                "inner:hierarchy-changed",
                "leaf:hierarchy-changed",
            ]),
            "only the added widget hears parent-set; anchoring reaches the subtree pre-order"
        );
        for widget in nest.widgets() {
            assert!(widget.get_realized() && widget.get_mapped());
        }
        host.unmap_and_destroy(&nest.owned());
    });
}

#[test]
fn offscreen_hide_and_show_map_inside_the_class_handler_before_notify() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let nest = Nest::new(&log);
        let host = OffscreenHost::new();
        host.map(&nest.owned());
        let inner = nest.inner.widget();
        log.clear();
        inner.hide().unwrap();
        assert_eq!(
            log.names(),
            entries(&[
                "leaf:unmap",
                "inner:unmap",
                "inner:hide",
                "inner:notify::visible"
            ])
        );
        assert!(!inner.get_mapped() && inner.get_realized() && !inner.is_visible());
        assert!(!nest.leaf.widget().get_mapped(), "the subtree unmaps");
        assert!(
            nest.leaf.widget().is_visible(),
            "hide does not touch children"
        );
        log.clear();
        inner.show().unwrap();
        assert_eq!(
            log.names(),
            entries(&[
                "leaf:map",
                "inner:map",
                "inner:show",
                "inner:notify::visible"
            ])
        );
        // A hidden leaf stays unmapped when its parent maps again.
        nest.leaf.widget().hide().unwrap();
        inner.hide().unwrap();
        log.clear();
        inner.show().unwrap();
        assert_eq!(
            log.names(),
            entries(&["inner:map", "inner:show", "inner:notify::visible"])
        );
        assert!(!nest.leaf.widget().get_mapped() && nest.leaf.widget().get_realized());
        host.unmap_and_destroy(&nest.owned());
    });
}

#[test]
fn offscreen_removal_unmaps_then_unrealizes_before_parent_set() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let nest = Nest::new(&log);
        let host = OffscreenHost::new();
        host.map(&nest.owned());
        log.clear();
        nest.outer
            .remove(&OwnedWidget::new(nest.inner.clone()))
            .unwrap();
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
            ])
        );
        assert!(!nest.inner.widget().get_realized() && !nest.leaf.widget().get_realized());
        assert!(nest.inner.widget().container_parent().is_none());
        assert!(nest.inner.widget().is_visible(), "removal keeps visibility");
        log.clear();
        nest.outer
            .add(&OwnedWidget::new(nest.inner.clone()))
            .unwrap();
        assert_eq!(
            log.names(),
            entries(&[
                "inner:parent-set",
                "inner:hierarchy-changed",
                "leaf:hierarchy-changed",
                "inner:realize",
                "leaf:realize",
                "leaf:map",
                "inner:map",
            ]),
            "set_parent signals precede the realize and map of a mapped parent"
        );
        host.unmap_and_destroy(&nest.owned());
    });
}

#[test]
fn offscreen_unrealize_of_a_mapped_widget_unmaps_first_and_recurses_after_its_handler() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let nest = Nest::new(&log);
        let host = OffscreenHost::new();
        host.map(&nest.owned());
        log.clear();
        block_on(nest.inner.widget().unrealize()).unwrap();
        assert_eq!(
            only(&log, &NATIVE),
            entries(&[
                "leaf:unmap",
                "inner:unmap",
                "inner:unrealize",
                "leaf:unrealize"
            ]),
            "unrealize is RUN_LAST: the handler precedes the class unrealize of children"
        );
        assert!(!nest.inner.widget().get_mapped() && !nest.inner.widget().get_realized());
        assert!(nest.outer.widget().get_mapped(), "the parent stays mapped");
        log.clear();
        block_on(nest.inner.widget().unrealize()).unwrap();
        block_on(nest.inner.widget().unmap()).unwrap();
        assert!(log.names().is_empty(), "repeated calls emit nothing");
        host.unmap_and_destroy(&nest.owned());
    });
}

#[test]
fn double_show_hide_realize_and_map_calls_emit_once() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let nest = Nest::new(&log);
        let host = OffscreenHost::new();
        host.map(&nest.owned());
        let leaf = nest.leaf.widget().clone();
        log.clear();
        leaf.show().unwrap();
        leaf.set_visible(true).unwrap();
        leaf.realize().unwrap();
        block_on(leaf.map()).unwrap();
        assert!(log.names().is_empty(), "no transition, no emission");
        leaf.hide().unwrap();
        leaf.hide().unwrap();
        leaf.set_visible(false).unwrap();
        assert_eq!(
            log.names(),
            entries(&["leaf:unmap", "leaf:hide", "leaf:notify::visible"])
        );
        log.clear();
        assert!(
            block_on(leaf.map()).is_err(),
            "a hidden widget cannot be mapped"
        );
        block_on(leaf.unmap()).unwrap();
        assert!(log.names().is_empty());
        host.unmap_and_destroy(&nest.owned());
    });
}

#[test]
fn notify_visible_follows_show_and_hide_handlers_and_their_after_handlers() {
    on_scenario_stack(|| {
        let widget = button("solo").widget().clone();
        let log = NameLog::default();
        trace(&widget, "solo", &log);
        let sink = log.clone();
        widget
            .connect_lifecycle_after(move |event| {
                let visible = event.widget.is_visible();
                sink.push(&format!("after:{visible}"));
            })
            .unwrap();
        let sink = log.clone();
        let observed = widget.clone();
        widget.connect_notify(Some("visible"), move |_| {
            sink.push(&format!("value:{}", observed.is_visible()));
        });
        widget.show().unwrap();
        widget.hide().unwrap();
        assert_eq!(
            log.names(),
            entries(&[
                "solo:show",
                "after:true",
                "solo:notify::visible",
                "value:true",
                "solo:hide",
                "after:false",
                "solo:notify::visible",
                "value:false",
            ])
        );
        widget.destroy();
    });
}

#[test]
fn explicit_realize_of_a_leaf_realizes_its_ancestors_parent_first_under_xvfb() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let log = NameLog::default();
        let nest = Nest::new(&log);
        let window = stage.window("window");
        trace(&window.widget(), "window", &log);
        window.set_child(Some(&nest.owned())).unwrap();
        log.clear();
        nest.leaf.widget().realize().unwrap();
        assert_eq!(
            log.names(),
            entries(&[
                "window:realize",
                "outer:realize",
                "inner:realize",
                "leaf:realize"
            ])
        );
        for widget in nest.widgets() {
            assert!(widget.get_realized() && !widget.get_mapped());
        }
        assert!(!window.widget().get_mapped() && !window.widget().is_visible());
        window.widget().destroy();
    });
}

#[test]
fn add_to_a_realized_unmapped_toplevel_realizes_only_the_added_widget_under_xvfb() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let log = NameLog::default();
        let nest = Nest::new(&log);
        let window = stage.window("window");
        window.widget().realize().unwrap();
        log.clear();
        window.set_child(Some(&nest.owned())).unwrap();
        assert_eq!(
            only(&log, &NATIVE),
            entries(&["outer:realize"]),
            "gtk_widget_set_parent realizes the child only; containers realize children on map"
        );
        assert!(!nest.inner.widget().get_realized() && !nest.leaf.widget().get_realized());
        window.widget().destroy();
    });
}

#[test]
fn toplevel_show_maps_children_first_and_map_event_comes_last_under_xvfb() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let log = NameLog::default();
        let nest = Nest::new(&log);
        let window = stage.window("window");
        trace(&window.widget(), "window", &log);
        window.set_child(Some(&nest.owned())).unwrap();
        log.clear();
        window.widget().show().unwrap();
        assert!(
            stage.settle_until(|| {
                mapped_entry(&log, "window:map-event") && mapped_entry(&log, "window:map")
            }),
            "toplevel maps and receives map-event: {:?}",
            log.names()
        );
        stage.settle_for(QUIET_PERIOD);
        assert_eq!(
            only(&log, &["realize", "map"]),
            entries(&[
                "window:realize",
                "outer:realize",
                "inner:realize",
                "leaf:realize",
                "leaf:map",
                "inner:map",
                "outer:map",
                "window:map",
            ])
        );
        // gtk_window_show maps synchronously: map-event follows the toplevel's own map handler.
        let names = log.names();
        let position = |entry: &str| names.iter().position(|seen| seen == entry).unwrap();
        assert!(position("window:map") < position("window:map-event"));
        assert_eq!(
            only(&log, &["map-event"]),
            entries(&["window:map-event"]),
            "the button's input-only window selects no structure events and gets no map-event"
        );
        assert_eq!(log.count("window:show"), 1);
        assert_eq!(log.count("window:notify::visible"), 1);
        for widget in nest.widgets() {
            assert!(widget.get_mapped() && widget.is_drawable());
        }
        window.widget().destroy();
    });
}

#[test]
fn toplevel_show_maps_before_its_show_handler_under_xvfb() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let log = NameLog::default();
        let window = stage.window("window");
        trace(&window.widget(), "window", &log);
        window.widget().show().unwrap();
        assert!(
            window.widget().get_mapped(),
            "gtk_widget_show maps a toplevel at once"
        );
        assert_eq!(
            only(&log, &["realize", "map", "show"]),
            entries(&["window:realize", "window:map", "window:show"])
        );
        assert!(stage.settle_until(|| mapped_entry(&log, "window:map-event")));
        assert_eq!(
            only(&log, &["map", "map-event"]),
            entries(&["window:map", "window:map-event"]),
            "map-event arrives after the whole map emission"
        );
        window.widget().hide().unwrap();
        assert!(
            !window.widget().get_mapped(),
            "gtk_widget_hide unmaps at once"
        );
        window.widget().destroy();
    });
}

#[test]
fn toplevel_hide_unmaps_children_first_then_unmap_event_under_xvfb() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let log = NameLog::default();
        let nest = Nest::new(&log);
        let window = stage.window("window");
        trace(&window.widget(), "window", &log);
        window.set_child(Some(&nest.owned())).unwrap();
        window.widget().show().unwrap();
        assert!(stage.settle_until(|| mapped_entry(&log, "window:map-event")));
        stage.settle_for(QUIET_PERIOD);
        log.clear();
        window.widget().hide().unwrap();
        assert!(
            stage.settle_until(|| {
                mapped_entry(&log, "window:unmap-event") && mapped_entry(&log, "window:unmap")
            }),
            "toplevel receives unmap-event: {:?}",
            log.names()
        );
        stage.settle_for(QUIET_PERIOD);
        assert_eq!(
            only(&log, &["unmap", "unrealize"]),
            entries(&["leaf:unmap", "inner:unmap", "outer:unmap", "window:unmap"])
        );
        let names = log.names();
        let position = |entry: &str| names.iter().position(|seen| seen == entry).unwrap();
        assert!(position("outer:unmap") < position("window:unmap-event"));
        assert_eq!(
            only(&log, &["unmap-event", "map-event"]),
            entries(&["window:unmap-event"]),
            "only the toplevel selects structure events"
        );
        for widget in nest.widgets() {
            assert!(!widget.get_mapped() && widget.get_realized());
        }
        window.widget().destroy();
    });
}

#[test]
fn toplevel_destroy_unrealizes_then_removes_and_destroys_children_in_order_under_xvfb() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let log = NameLog::default();
        let nest = Nest::new(&log);
        let window = stage.window("window");
        trace(&window.widget(), "window", &log);
        window.set_child(Some(&nest.owned())).unwrap();
        window.widget().show().unwrap();
        assert!(stage.settle_until(|| mapped_entry(&log, "window:map-event")));
        stage.settle_for(QUIET_PERIOD);
        log.clear();
        window.widget().destroy();
        assert_eq!(
            only(
                &log,
                &[
                    "unmap",
                    "unrealize",
                    "destroy",
                    "parent-set",
                    "hierarchy-changed",
                    "screen-changed",
                ]
            ),
            entries(&[
                "leaf:unmap",
                "inner:unmap",
                "outer:unmap",
                "window:unmap",
                "window:unrealize",
                "outer:unrealize",
                "inner:unrealize",
                "leaf:unrealize",
                "window:destroy",
                "outer:parent-set",
                "outer:hierarchy-changed",
                "outer:screen-changed",
                "inner:hierarchy-changed",
                "inner:screen-changed",
                "leaf:hierarchy-changed",
                "leaf:screen-changed",
                "outer:destroy",
                "inner:parent-set",
                "inner:destroy",
                "leaf:parent-set",
                "leaf:destroy",
            ])
        );
        assert_eq!(log.count("window:hide"), 1, "the unparented toplevel hides");
        for name in ["outer", "inner", "leaf"] {
            assert_eq!(
                log.count(&format!("{name}:hide")),
                0,
                "a parented widget is removed, not hidden"
            );
            assert_eq!(log.count(&format!("{name}:notify::visible")), 0);
        }
        for widget in nest.widgets() {
            assert!(widget.is_destroyed() && !widget.get_realized() && !widget.is_visible());
        }
        stage.settle_for(QUIET_PERIOD);
    });
}

#[test]
fn map_event_reaches_child_windows_only_with_structure_mask_under_xvfb() {
    on_scenario_stack(|| {
        let stage = Stage::open();
        let log = NameLog::default();
        let column = container("column");
        let plain = event_box("plain");
        let structured = event_box("structured");
        structured
            .widget()
            .set_events(GdkEventMask::STRUCTURE)
            .unwrap();
        let clicker = button("clicker");
        for child in [
            OwnedWidget::new(plain.clone()),
            OwnedWidget::new(structured.clone()),
            OwnedWidget::new(clicker.clone()),
        ] {
            column.add(&child).unwrap();
        }
        let window = stage.window("window");
        window
            .set_child(Some(&OwnedWidget::new(column.clone())))
            .unwrap();
        trace(&window.widget(), "window", &log);
        trace(&plain.widget(), "plain", &log);
        trace(&structured.widget(), "structured", &log);
        trace(clicker.widget(), "clicker", &log);
        window.widget().show_all().unwrap();
        assert!(stage.settle_until(|| {
            mapped_entry(&log, "window:map-event") && mapped_entry(&log, "structured:map-event")
        }));
        stage.settle_for(QUIET_PERIOD);
        let events = only(&log, &["map-event"]);
        assert!(events.contains(&"structured:map-event".to_owned()));
        assert!(events.contains(&"window:map-event".to_owned()));
        assert_eq!(
            events.len(),
            2,
            "no structure mask, no map-event: {events:?}"
        );
        let names = log.names();
        let position = |entry: &str| names.iter().position(|seen| seen == entry).unwrap();
        assert!(position("structured:map") < position("structured:map-event"));
        log.clear();
        window.widget().hide().unwrap();
        assert!(stage.settle_until(|| {
            mapped_entry(&log, "window:unmap-event") && mapped_entry(&log, "structured:unmap-event")
        }));
        stage.settle_for(QUIET_PERIOD);
        assert_eq!(only(&log, &["unmap-event"]).len(), 2, "{:?}", log.names());
        window.widget().destroy();
    });
}
