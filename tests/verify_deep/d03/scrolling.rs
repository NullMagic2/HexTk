//! Module: hex_toolkit.tests.verify_deep.d03.scrolling
//! Purpose: Verify GtkAdjustment clamps, changed versus value-changed emission and order,
//! configure, clamp_page, frozen batches and re-entrant handlers; GtkViewport's adjustment
//! configuration from its allocation and scrolling; GtkScrolledWindow content sizes.
//! Created: 2026-11-17
//! Architecture: Adjustments are standalone or owned by a Viewport/ScrolledWindow allocated
//! directly. gtk_adjustment_set_value clamps to upper - page_size first, then lower, emits
//! value-changed then notify::value; property setters notify then emit changed.

use crate::deep_d03_harness::{entries, leaf, owned, rect, width_of};
use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::scrolled_window::{ScrolledWindow, ScrolledWindowPolicies, ScrolledWindowPolicy};
use hex_toolkit::viewport::Viewport;
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;

/// Records changed, value-changed and every notify of the adjustment, in order.
fn trace(adjustment: &Adjustment, log: &NameLog) {
    let sink = log.clone();
    adjustment.connect_changed(move |_| sink.push("changed"));
    let sink = log.clone();
    adjustment.connect_value_changed(move |snapshot| {
        sink.push(&format!("value-changed:{}", snapshot.value))
    });
    let sink = log.clone();
    adjustment.connect_property_notify(move |event| {
        sink.push(&format!("notify::{}", event.property.name()))
    });
}

#[test]
fn set_value_clamps_page_end_first_then_lower_and_emits_before_notify() {
    on_scenario_stack(|| {
        let adjustment = Adjustment::new(0.0, 0.0, 100.0, 1.0, 10.0, 20.0).unwrap();
        let log = NameLog::default();
        trace(&adjustment, &log);
        adjustment.set_value(95.0).unwrap();
        assert_eq!(adjustment.get_value(), 80.0, "upper - page_size");
        assert_eq!(log.names(), entries(&["value-changed:80", "notify::value"]));
        log.clear();
        adjustment.set_value(80.0).unwrap();
        adjustment.set_value(500.0).unwrap();
        assert_eq!(log.len(), 0, "an equal clamped value emits nothing");
        adjustment.set_page_size(200.0).unwrap();
        adjustment.set_value(5.0).unwrap();
        assert_eq!(
            adjustment.get_value(),
            0.0,
            "a page larger than the range collapses to lower"
        );
        assert!(adjustment.set_value(f64::NAN).is_err());
        assert_eq!(adjustment.get_value(), 0.0);
    });
}

#[test]
fn bound_setters_notify_then_emit_changed_and_never_clamp_the_value() {
    on_scenario_stack(|| {
        let adjustment = Adjustment::new(50.0, 0.0, 100.0, 1.0, 10.0, 0.0).unwrap();
        let log = NameLog::default();
        trace(&adjustment, &log);
        adjustment.set_upper(40.0).unwrap();
        assert_eq!(log.names(), entries(&["notify::upper", "changed"]));
        assert_eq!(
            adjustment.get_value(),
            50.0,
            "set_upper leaves the value alone"
        );
        log.clear();
        adjustment.set_upper(40.0).unwrap();
        adjustment.set_lower(0.0).unwrap();
        assert_eq!(log.len(), 0, "equal bounds emit nothing");
        adjustment.set_step_increment(2.0).unwrap();
        adjustment.set_page_increment(5.0).unwrap();
        adjustment.set_page_size(3.0).unwrap();
        assert_eq!(
            log.names(),
            entries(&[
                "notify::step-increment",
                "changed",
                "notify::page-increment",
                "changed",
                "notify::page-size",
                "changed",
            ])
        );
        assert_eq!(adjustment.get_minimum_increment(), 2.0);
    });
}

#[test]
fn configure_emits_changed_once_before_value_changed() {
    on_scenario_stack(|| {
        let adjustment = Adjustment::new(10.0, 0.0, 100.0, 1.0, 10.0, 10.0).unwrap();
        let log = NameLog::default();
        trace(&adjustment, &log);
        adjustment
            .configure(70.0, 0.0, 50.0, 1.0, 10.0, 10.0)
            .unwrap();
        assert_eq!(
            adjustment.get_value(),
            40.0,
            "clamped to the new upper - page"
        );
        let names = log.names();
        let changed = names.iter().position(|name| name == "changed").unwrap();
        let value = names
            .iter()
            .position(|name| name == "value-changed:40")
            .unwrap();
        assert!(changed < value, "changed precedes value-changed: {names:?}");
        assert_eq!(log.count("changed"), 1);
        assert_eq!(names.last().map(String::as_str), Some("notify::value"));
        log.clear();
        adjustment
            .configure(40.0, 0.0, 50.0, 1.0, 10.0, 10.0)
            .unwrap();
        assert_eq!(log.count("changed"), 1, "configure always emits changed");
        assert_eq!(
            log.count("value-changed:40"),
            0,
            "an equal value is not emitted"
        );
    });
}

#[test]
fn a_frozen_batch_of_bound_changes_emits_changed_once_at_thaw() {
    on_scenario_stack(|| {
        let adjustment = Adjustment::new(0.0, 0.0, 100.0, 1.0, 10.0, 0.0).unwrap();
        let log = NameLog::default();
        trace(&adjustment, &log);
        adjustment.freeze_notify();
        adjustment.set_upper(200.0).unwrap();
        adjustment.set_lower(-5.0).unwrap();
        adjustment.set_upper(300.0).unwrap();
        assert_eq!(log.len(), 0, "nothing while frozen");
        adjustment.thaw_notify();
        assert_eq!(
            log.count("notify::upper"),
            1,
            "notifications are deduplicated"
        );
        assert_eq!(log.count("notify::lower"), 1);
        assert_eq!(log.names().last().map(String::as_str), Some("changed"));
        assert_eq!(log.count("changed"), 1);
        adjustment.thaw_notify();
        assert_eq!(log.len(), 3, "an unbalanced thaw is ignored");
    });
}

#[test]
fn clamp_page_scrolls_the_range_into_view_and_emits_only_when_moving() {
    on_scenario_stack(|| {
        let adjustment = Adjustment::new(0.0, 0.0, 100.0, 1.0, 10.0, 20.0).unwrap();
        let log = NameLog::default();
        trace(&adjustment, &log);
        adjustment.clamp_page(50.0, 60.0).unwrap();
        assert_eq!(adjustment.get_value(), 40.0, "the page end moves to 60");
        adjustment.clamp_page(45.0, 55.0).unwrap();
        assert_eq!(
            log.count("value-changed:40"),
            1,
            "already visible: no emission"
        );
        adjustment.clamp_page(10.0, 15.0).unwrap();
        assert_eq!(adjustment.get_value(), 10.0, "the start moves back to 10");
        adjustment.clamp_page(90.0, 150.0).unwrap();
        assert_eq!(
            adjustment.get_value(),
            80.0,
            "the end clips to upper; a page shorter than the range leaves the start out"
        );
        assert!(adjustment.clamp_page(5.0, 1.0).is_err());
        assert_eq!(adjustment.get_value(), 80.0);
    });
}

#[test]
fn a_value_changed_handler_that_sets_the_value_reenters_and_settles() {
    on_scenario_stack(|| {
        let adjustment = Rc::new(Adjustment::new(0.0, 0.0, 100.0, 1.0, 10.0, 0.0).unwrap());
        let log = NameLog::default();
        // Handlers read the live value, as a GTK handler calls gtk_adjustment_get_value.
        let (sink, target) = (log.clone(), Rc::downgrade(&adjustment));
        adjustment.connect_value_changed(move |_| {
            let adjustment = target.upgrade().unwrap();
            sink.push(&format!("first:{}", adjustment.get_value()));
            if adjustment.get_value() > 50.0 {
                adjustment.set_value(50.0).unwrap();
            }
        });
        let (sink, target) = (log.clone(), Rc::downgrade(&adjustment));
        adjustment.connect_value_changed(move |_| {
            sink.push(&format!("second:{}", target.upgrade().unwrap().get_value()));
        });
        adjustment.set_value(70.0).unwrap();
        assert_eq!(adjustment.get_value(), 50.0);
        // GTK 3.24 (gtk-k08 range probe): value-changed is G_SIGNAL_NO_RECURSE, so the nested
        // emission waits and restarts once the outer one has run every handler.
        assert_eq!(
            log.names(),
            entries(&["first:70", "second:50", "first:50", "second:50"]),
            "the nested emission restarts after the outer one finishes"
        );
    });
}

#[test]
fn a_changed_handler_may_disconnect_itself_and_reconfigure() {
    on_scenario_stack(|| {
        let adjustment = Rc::new(Adjustment::new(0.0, 0.0, 100.0, 1.0, 10.0, 0.0).unwrap());
        let log = NameLog::default();
        let handler = Rc::new(std::cell::Cell::new(None));
        let (sink, target, own) = (log.clone(), Rc::downgrade(&adjustment), handler.clone());
        let id = adjustment.connect_changed(move |_| {
            sink.push("once");
            let adjustment = target.upgrade().unwrap();
            assert!(adjustment.disconnect_changed(own.get().unwrap()));
            adjustment.set_page_size(5.0).unwrap();
        });
        handler.set(Some(id));
        let sink = log.clone();
        adjustment.connect_changed(move |_| sink.push("later"));
        adjustment.set_upper(90.0).unwrap();
        assert_eq!(
            log.names(),
            entries(&["once", "later", "later"]),
            "the nested changed runs to completion inside the outer emission"
        );
        assert_eq!(adjustment.get_page_size(), 5.0);
        adjustment.set_upper(80.0).unwrap();
        assert_eq!(log.count("once"), 1, "the handler is gone");
    });
}

#[test]
fn viewport_configures_its_adjustments_from_the_view_and_child_sizes() {
    on_scenario_stack(|| {
        let viewport = Viewport::new(None, None);
        let (child, child_spec) = leaf("child", 300, 200);
        viewport.set_child(Some(owned(&child))).unwrap();
        let host = OffscreenHost::new();
        host.map(&OwnedWidget::new(viewport.clone()));
        viewport
            .widget()
            .size_allocate(rect(0, 0, 100, 50))
            .unwrap();
        let horizontal = viewport.hadjustment();
        let snapshot = horizontal.snapshot();
        let view = f64::from(viewport.widget().allocation().width);
        assert_eq!(snapshot.upper, 300.0, "upper is the child's natural width");
        assert_eq!(snapshot.page_size, view);
        assert!((snapshot.step_increment - view * 0.1).abs() < 1e-9);
        assert!((snapshot.page_increment - view * 0.9).abs() < 1e-9);
        assert_eq!(
            child.allocation().width,
            300,
            "the child gets the full upper"
        );
        horizontal.set_value(150.0).unwrap();
        let origin = child
            .translate_coordinates(&viewport.widget(), 0, 0)
            .unwrap();
        assert_eq!(
            origin.map(|(x, _)| x),
            Some(-150),
            "scrolling moves the bin"
        );
        let log = NameLog::default();
        trace(&horizontal, &log);
        child_spec.set_size(120, 200);
        child.queue_resize().unwrap();
        viewport
            .widget()
            .size_allocate(rect(0, 0, 100, 50))
            .unwrap();
        assert_eq!(
            horizontal.get_value(),
            20.0,
            "a shrunken child clamps the value"
        );
        let names = log.names();
        let changed = names.iter().position(|name| name == "changed");
        let value = names.iter().position(|name| name == "value-changed:20");
        assert!(changed.is_some() && changed < value, "{names:?}");
        host.unmap_and_destroy(&OwnedWidget::new(viewport.clone()));
    });
}

#[test]
fn scrolled_window_content_sizes_bound_the_request_of_a_scrolling_axis() {
    on_scenario_stack(|| {
        let window = ScrolledWindow::new().unwrap();
        window.widget().show().unwrap();
        let (child, child_spec) = leaf("child", 100, 80);
        window.add(owned(&child)).unwrap();
        assert!(window.viewport().is_some(), "a plain child gets a viewport");
        window
            .set_policies(ScrolledWindowPolicies {
                horizontal: ScrolledWindowPolicy::Never,
                vertical: ScrolledWindowPolicy::Never,
            })
            .unwrap();
        let viewport = window.viewport().unwrap().widget();
        assert_eq!(
            width_of(&window.widget()),
            width_of(&viewport),
            "NEVER: the child"
        );
        window
            .set_policies(ScrolledWindowPolicies {
                horizontal: ScrolledWindowPolicy::Automatic,
                vertical: ScrolledWindowPolicy::Never,
            })
            .unwrap();
        window.set_min_content_width(150).unwrap();
        assert_eq!(width_of(&window.widget()), (150, 150), "min-content-width");
        window.set_propagate_natural_width(true).unwrap();
        child_spec.set_size(300, 80);
        child.queue_resize().unwrap();
        let viewport_natural = width_of(&viewport).1;
        assert_eq!(
            width_of(&window.widget()),
            (150, viewport_natural),
            "propagate-natural-width passes the child's natural width"
        );
        window.set_max_content_width(200).unwrap();
        assert_eq!(
            width_of(&window.widget()),
            (150, 200),
            "max-content-width caps it"
        );
        window.set_propagate_natural_width(false).unwrap();
        assert_eq!(width_of(&window.widget()), (150, 150));
        window.widget().destroy();
    });
}
