//! Module: hex_toolkit.tests.verify_deep.d02.visibility
//! Purpose: Verify GTK 3.24 show_all with no_show_all, set_child_visible on a mapped parent,
//! hide_on_delete, and visibility calls on unparented, hidden and destroyed widgets.
//! Created: 2026-11-17
//! Architecture: Offscreen nests record lifecycle traces (harness trace). GTK's show_all skips a
//! no-show-all subtree, child visibility maps and unmaps without show, hide or notify::visible,
//! and calls on a destroyed widget are refused without any emission.

use crate::deep_d02_harness::{Nest, block_on, button, entries, only, trace};
use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack};
use hex_toolkit::widget::{WidgetError, WidgetNativeError};
use hex_toolkit::window::OffscreenWindow;

#[test]
fn show_all_skips_a_no_show_all_subtree_and_notifies_the_flag_once() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let nest = Nest::new(&log);
        for widget in nest.widgets() {
            widget.hide().unwrap();
        }
        let inner = nest.inner.widget();
        let flags = NameLog::default();
        let sink = flags.clone();
        inner.connect_notify(Some("no-show-all"), move |event| sink.push(event.name));
        inner.set_no_show_all(true).unwrap();
        inner.set_no_show_all(true).unwrap();
        assert_eq!(
            flags.count("no-show-all"),
            1,
            "unchanged values do not notify"
        );
        assert!(inner.no_show_all());
        log.clear();
        nest.outer.widget().show_all().unwrap();
        assert_eq!(
            only(&log, &["show"]),
            entries(&["outer:show"]),
            "no-show-all excludes the widget and its children"
        );
        assert!(!inner.is_visible() && !nest.leaf.widget().is_visible());
        log.clear();
        inner.show_all().unwrap();
        assert!(
            log.names().is_empty(),
            "show_all on the excluded widget itself is a no-op"
        );
        inner.set_no_show_all(false).unwrap();
        assert_eq!(flags.count("no-show-all"), 2);
        nest.outer.widget().show_all().unwrap();
        assert_eq!(
            only(&log, &["show"]),
            entries(&["leaf:show", "inner:show"]),
            "show_all shows children before their parent"
        );
        // A plain show ignores the flag.
        inner.set_no_show_all(true).unwrap();
        inner.hide().unwrap();
        inner.show().unwrap();
        assert!(inner.is_visible());
        nest.outer.widget().destroy();
    });
}

#[test]
fn set_child_visible_on_a_mapped_parent_maps_without_show_hide_or_notify() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let nest = Nest::new(&log);
        let host = OffscreenHost::new();
        host.map(&nest.owned());
        let inner = nest.inner.widget();
        log.clear();
        inner.set_child_visible(false).unwrap();
        assert_eq!(log.names(), entries(&["leaf:unmap", "inner:unmap"]));
        assert!(inner.is_visible() && !inner.is_child_visible() && !inner.get_mapped());
        assert!(!inner.is_drawable() && inner.get_realized());
        log.clear();
        inner.set_child_visible(false).unwrap();
        assert!(log.names().is_empty());
        inner.set_child_visible(true).unwrap();
        assert_eq!(log.names(), entries(&["leaf:map", "inner:map"]));
        assert!(inner.get_mapped() && inner.is_child_visible());
        // A hidden child stays unmapped when it becomes child-visible.
        inner.set_child_visible(false).unwrap();
        inner.hide().unwrap();
        log.clear();
        inner.set_child_visible(true).unwrap();
        assert!(only(&log, &["map"]).is_empty() && !inner.get_mapped());
        let offscreen = OffscreenWindow::new().unwrap();
        let toplevel = offscreen.widget();
        assert_eq!(
            toplevel.set_child_visible(false),
            Err(WidgetError::ToplevelParent),
            "a toplevel refuses child visibility"
        );
        assert!(toplevel.is_child_visible());
        host.unmap_and_destroy(&nest.owned());
    });
}

#[test]
fn show_of_a_child_of_an_unmapped_parent_maps_only_when_the_parent_maps() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let nest = Nest::new(&log);
        let leaf = nest.leaf.widget().clone();
        leaf.hide().unwrap();
        log.clear();
        leaf.show().unwrap();
        assert_eq!(
            log.names(),
            entries(&["leaf:show", "leaf:notify::visible"]),
            "nothing maps below an unparented container"
        );
        assert!(!leaf.get_mapped() && !leaf.get_realized());
        log.clear();
        let host = OffscreenHost::new();
        host.map(&nest.owned());
        assert!(leaf.get_mapped());
        assert!(log.count("leaf:map") == 1 && log.count("leaf:show") == 0);
        log.clear();
        leaf.hide().unwrap();
        leaf.hide().unwrap();
        assert_eq!(log.count("leaf:unmap"), 1);
        host.unmap_and_destroy(&nest.owned());
    });
}

#[test]
fn hide_on_delete_hides_and_reports_handled() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let nest = Nest::new(&log);
        let host = OffscreenHost::new();
        host.map(&nest.owned());
        let inner = nest.inner.widget();
        log.clear();
        assert_eq!(inner.hide_on_delete(), Ok(true));
        assert_eq!(
            log.names(),
            entries(&[
                "leaf:unmap",
                "inner:unmap",
                "inner:hide",
                "inner:notify::visible"
            ])
        );
        assert!(!inner.is_destroyed() && !inner.is_visible());
        log.clear();
        assert_eq!(inner.hide_on_delete(), Ok(true), "an already hidden widget");
        assert!(log.names().is_empty());
        host.unmap_and_destroy(&nest.owned());
        assert!(
            inner.hide_on_delete().is_err(),
            "a destroyed widget refuses"
        );
    });
}

#[test]
fn lifecycle_calls_on_a_destroyed_widget_are_refused_without_emissions() {
    on_scenario_stack(|| {
        let log = NameLog::default();
        let leaf = button("leaf");
        let widget = leaf.widget().clone();
        trace(&widget, "leaf", &log);
        widget.show().unwrap();
        widget.destroy();
        assert!(widget.is_destroyed() && !widget.is_in_destruction());
        assert!(!widget.is_visible() && !widget.get_realized() && !widget.get_mapped());
        log.clear();
        assert_eq!(widget.show(), Err(WidgetError::Destroyed));
        assert_eq!(widget.hide(), Err(WidgetError::Destroyed));
        assert_eq!(widget.set_visible(true), Err(WidgetError::Destroyed));
        assert_eq!(widget.show_all(), Err(WidgetError::Destroyed));
        assert_eq!(widget.set_child_visible(true), Err(WidgetError::Destroyed));
        assert_eq!(widget.set_no_show_all(true), Err(WidgetError::Destroyed));
        assert!(matches!(
            widget.realize(),
            Err(WidgetNativeError::Widget(WidgetError::Destroyed))
        ));
        assert!(block_on(widget.map()).is_err());
        assert!(block_on(widget.unrealize()).is_err());
        widget.destroy();
        assert!(
            log.names().is_empty(),
            "nothing is emitted: {:?}",
            log.names()
        );
        assert!(!widget.is_visible() && !widget.get_mapped() && !widget.is_drawable());
        assert!(widget.container_parent().is_none());
        let mut slot = Some(widget.clone());
        widget.destroyed(Some(&mut slot));
        assert!(slot.is_none(), "gtk_widget_destroyed clears the pointer");
    });
}
