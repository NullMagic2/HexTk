//! Module: hex_toolkit.tests.verify_deep.d03.request
//! Purpose: Verify GTK 3.24's size request pipeline: adjust_size_request (size request clamp,
//! natural raise, margins), the request cache, request modes, contextual for_size conversion
//! through adjust_size_allocation, get_preferred_size, baselines and hidden widgets.
//! Created: 2026-11-17
//! Architecture: Custom Leaf classes from the d03 harness report known sizes and count class
//! calls; arithmetic follows gtksizerequest.c (gtk_widget_query_size_for_orientation) and
//! gtkwidget.c (gtk_widget_real_adjust_size_request, adjust_for_align, adjust_for_margin).

use crate::deep_d03_harness::{
    height_of, hfw_leaf, horizontal, leaf, leaf_sized, notify_log, size, vertical, width_of,
};
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::widget_layout::{Requisition, WidgetAlignment, WidgetMargins, WidgetRequestMode};

#[test]
fn margins_and_size_request_adjust_the_class_request() {
    on_scenario_stack(|| {
        let (widget, _) = leaf_sized("leaf", size(10, 40), size(20, 20));
        widget
            .set_margins(WidgetMargins {
                left: 3,
                right: 5,
                top: 2,
                bottom: 4,
            })
            .unwrap();
        assert_eq!(width_of(&widget), (18, 48), "margins add to both values");
        assert_eq!(height_of(&widget), (26, 26));
        widget.set_size_request(25, -1).unwrap();
        assert_eq!(
            width_of(&widget),
            (33, 48),
            "an explicit width raises only the minimum below it"
        );
        widget.set_size_request(60, -1).unwrap();
        assert_eq!(
            width_of(&widget),
            (68, 68),
            "natural is raised to the explicit minimum before margins"
        );
        assert_eq!(height_of(&widget), (26, 26), "height-request -1 is unset");
        widget.destroy();
    });
}

#[test]
fn size_request_zero_normalizes_to_one_and_below_minus_one_is_refused() {
    on_scenario_stack(|| {
        let (widget, _) = leaf("leaf", 0, 0);
        widget.set_size_request(0, 0).unwrap();
        assert_eq!(widget.size_request().as_signed(), (1, 1));
        assert_eq!(width_of(&widget), (1, 1));
        let log = NameLog::default();
        notify_log(&widget, &["width-request", "height-request"], &log);
        assert!(widget.set_size_request(-2, 5).is_err());
        assert!(widget.set_size_request(5, -7).is_err());
        assert_eq!(
            widget.size_request().as_signed(),
            (1, 1),
            "refusal keeps both"
        );
        assert_eq!(log.len(), 0, "a refused request notifies nothing");
        widget.destroy();
    });
}

#[test]
fn set_size_request_notifies_each_changed_dimension_once() {
    on_scenario_stack(|| {
        let (widget, _) = leaf("leaf", 10, 10);
        let log = NameLog::default();
        notify_log(&widget, &["width-request", "height-request"], &log);
        widget.set_size_request(40, -1).unwrap();
        assert_eq!(log.names(), ["width-request"]);
        log.clear();
        widget.set_size_request(40, 30).unwrap();
        assert_eq!(log.names(), ["height-request"]);
        log.clear();
        widget.set_size_request(40, 30).unwrap();
        assert_eq!(log.len(), 0, "an equal request notifies nothing");
        widget.set_size_request(-1, -1).unwrap();
        let mut names = log.names();
        names.sort();
        assert_eq!(names, ["height-request", "width-request"]);
        assert_eq!(widget.size_request().as_signed(), (-1, -1));
        widget.destroy();
    });
}

#[test]
fn hidden_widget_requests_zero_without_measuring_its_class() {
    on_scenario_stack(|| {
        let (widget, spec) = leaf("leaf", 30, 20);
        widget.set_size_request(50, 50).unwrap();
        widget.hide().unwrap();
        assert_eq!(width_of(&widget), (0, 0));
        assert_eq!(height_of(&widget), (0, 0));
        assert_eq!(
            widget.get_preferred_size().unwrap(),
            (Requisition::new(), Requisition::new())
        );
        assert_eq!(
            spec.width_calls.get(),
            0,
            "a hidden widget is never measured"
        );
        widget.show().unwrap();
        assert_eq!(width_of(&widget), (50, 50));
        assert_eq!(spec.width_calls.get(), 1);
        widget.destroy();
    });
}

#[test]
fn request_cache_reuses_measurements_until_queue_resize() {
    on_scenario_stack(|| {
        let (widget, spec) = leaf("leaf", 30, 20);
        assert_eq!(width_of(&widget), (30, 30));
        assert_eq!(width_of(&widget), (30, 30));
        assert_eq!(spec.width_calls.get(), 1, "the second query hits the cache");
        spec.set_size(45, 20);
        assert_eq!(width_of(&widget), (30, 30), "a stale cache until a resize");
        widget.queue_resize().unwrap();
        assert_eq!(width_of(&widget), (45, 45));
        assert_eq!(spec.width_calls.get(), 2);
        widget.set_margin_start(1).unwrap();
        assert_eq!(width_of(&widget), (46, 46), "a margin change invalidates");
        widget.destroy();
    });
}

#[test]
fn constant_size_widget_ignores_the_for_size() {
    on_scenario_stack(|| {
        let (widget, spec) = leaf("leaf", 30, 20);
        let height = widget.get_preferred_height_for_width(5).unwrap();
        assert_eq!((height.minimum, height.natural), (20, 20));
        let width = widget.get_preferred_width_for_height(500).unwrap();
        assert_eq!((width.minimum, width.natural), (30, 30));
        assert!(
            spec.for_sizes.borrow().is_empty(),
            "constant size measures the plain vfuncs (for_size -1)"
        );
        assert_eq!(
            widget.request_mode().unwrap(),
            WidgetRequestMode::ConstantSize
        );
        widget.destroy();
    });
}

#[test]
fn height_for_width_converts_the_proposed_width_through_margins_and_halign() {
    on_scenario_stack(|| {
        let (widget, spec) = hfw_leaf("leaf", size(20, 40), 800);
        widget
            .set_margins(WidgetMargins {
                left: 5,
                right: 5,
                top: 1,
                bottom: 1,
            })
            .unwrap();
        spec.for_sizes.borrow_mut().clear();
        let fill = widget.get_preferred_height_for_width(110).unwrap();
        assert_eq!(
            spec.for_sizes.borrow().last(),
            Some(&100),
            "margins removed"
        );
        assert_eq!(
            (fill.minimum, fill.natural),
            (10, 10),
            "800 / 100 + 2 margins"
        );
        widget
            .set_alignment(horizontal(), WidgetAlignment::Start)
            .unwrap();
        let start = widget.get_preferred_height_for_width(110).unwrap();
        assert_eq!(
            spec.for_sizes.borrow().last(),
            Some(&40),
            "a non-fill alignment limits the width to the natural width"
        );
        assert_eq!(start.minimum, 22);
        widget
            .set_alignment(horizontal(), WidgetAlignment::Fill)
            .unwrap();
        let narrow = widget.get_preferred_height_for_width(14).unwrap();
        assert_eq!(
            spec.for_sizes.borrow().last(),
            Some(&20),
            "a width below the minimum is raised to the minimum"
        );
        assert_eq!(narrow.minimum, 42);
        assert_eq!(
            widget.request_mode().unwrap(),
            WidgetRequestMode::HeightForWidth
        );
        widget.destroy();
    });
}

#[test]
fn get_preferred_size_of_height_for_width_measures_width_first() {
    on_scenario_stack(|| {
        let (widget, _) = hfw_leaf("leaf", size(20, 50), 1000);
        let (minimum, natural) = widget.get_preferred_size().unwrap();
        assert_eq!((minimum.width, minimum.height), (20, 50));
        assert_eq!((natural.width, natural.height), (50, 20));
        assert_eq!(widget.get_child_requisition().unwrap(), minimum);
        widget.destroy();
    });
}

#[test]
fn get_preferred_size_of_width_for_height_measures_height_first() {
    on_scenario_stack(|| {
        let (widget, spec) = leaf_sized("leaf", size(0, 0), size(10, 25));
        spec.mode.set(WidgetRequestMode::WidthForHeight);
        spec.area.set(500);
        widget.queue_resize().unwrap();
        let (minimum, natural) = widget.get_preferred_size().unwrap();
        assert_eq!((minimum.width, minimum.height), (50, 10));
        assert_eq!((natural.width, natural.height), (20, 25));
        widget.destroy();
    });
}

#[test]
fn contextual_requests_refuse_sizes_below_minus_one() {
    on_scenario_stack(|| {
        let (widget, _) = hfw_leaf("leaf", size(20, 50), 1000);
        assert!(widget.get_preferred_height_for_width(-1).is_err());
        assert!(widget.get_preferred_width_for_height(-3).is_err());
        let (height, _) = widget
            .get_preferred_height_and_baseline_for_width(-1)
            .unwrap();
        assert_eq!(height.minimum, 20, "-1 asks the unconstrained height");
        assert!(
            widget
                .get_preferred_height_and_baseline_for_width(-2)
                .is_err()
        );
        widget.destroy();
    });
}

#[test]
fn baseline_request_adds_the_top_margin_and_an_explicit_height_drops_it() {
    on_scenario_stack(|| {
        let (widget, spec) = leaf("leaf", 30, 20);
        spec.baseline.set(Some(15));
        widget
            .set_alignment(vertical(), WidgetAlignment::Baseline)
            .unwrap();
        widget.set_margin_top(4).unwrap();
        let (height, baselines) = widget
            .get_preferred_height_and_baseline_for_width(-1)
            .unwrap();
        assert_eq!((height.minimum, height.natural), (24, 24));
        assert_eq!((baselines.minimum, baselines.natural), (19, 19));
        widget.set_size_request(-1, 30).unwrap();
        let (height, baselines) = widget
            .get_preferred_height_and_baseline_for_width(-1)
            .unwrap();
        assert_eq!(height.minimum, 34);
        assert_eq!(
            (baselines.minimum, baselines.natural),
            (-1, -1),
            "an explicitly sized widget has no baseline"
        );
        widget.destroy();
    });
}

#[test]
fn requests_and_allocations_after_destroy_do_not_panic() {
    on_scenario_stack(|| {
        let (widget, spec) = leaf("leaf", 30, 20);
        widget.destroy();
        let _ = widget.get_preferred_width();
        let _ = widget.get_preferred_size();
        let _ = widget.size_allocate(crate::deep_d03_harness::rect(0, 0, 10, 10));
        let _ = widget.queue_resize();
        let _ = widget.set_size_request(5, 5);
        assert!(!widget.is_visible(), "destroy hides the widget");
        assert!(
            spec.allocations.borrow().is_empty(),
            "a destroyed (hidden) widget is not allocated"
        );
    });
}
