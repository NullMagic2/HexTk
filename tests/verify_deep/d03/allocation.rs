//! Module: hex_toolkit.tests.verify_deep.d03.allocation
//! Purpose: Verify gtk_widget_size_allocate_with_baseline: margins and FILL/START/END/CENTER
//! placement from adjust_size_allocation, RTL mirroring, the size-allocate signal after the
//! class, the one pixel floor, skipped unchanged allocations, clips and allocated baselines.
//! Created: 2026-11-17
//! Architecture: Leaves are allocated directly (no parent), so the rectangles are exactly GTK's
//! adjusted allocation of the given one: adjust_for_margin then adjust_for_align with the
//! natural size, START/END swapped for halign in RTL.

use crate::deep_d03_harness::{
    allocation_of, allocations, entries, horizontal, leaf, leaf_sized, notify_log, rect, show,
    size, vertical,
};
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::widget_layout::{WidgetAlignment, WidgetLayoutDirection, WidgetMargins};

const ALIGNMENTS: [WidgetAlignment; 4] = [
    WidgetAlignment::Fill,
    WidgetAlignment::Start,
    WidgetAlignment::End,
    WidgetAlignment::Center,
];

fn placements(
    widget: &hex_toolkit::widget::WidgetState,
    axis: hex_toolkit::widget_layout::WidgetLayoutAxis,
) -> Vec<String> {
    ALIGNMENTS
        .iter()
        .map(|alignment| {
            widget.set_alignment(axis, *alignment).unwrap();
            widget.size_allocate(rect(0, 0, 100, 100)).unwrap();
            allocation_of(widget)
        })
        .collect()
}

#[test]
fn halign_places_the_natural_width_inside_the_margins() {
    on_scenario_stack(|| {
        let (widget, _) = leaf_sized("leaf", size(10, 40), size(100, 100));
        assert_eq!(
            placements(&widget, horizontal()),
            ["0,0 100x100", "0,0 40x100", "60,0 40x100", "30,0 40x100"]
        );
        widget
            .set_margins(WidgetMargins {
                left: 4,
                right: 6,
                top: 0,
                bottom: 0,
            })
            .unwrap();
        assert_eq!(
            placements(&widget, horizontal()),
            ["4,0 90x100", "4,0 40x100", "54,0 40x100", "29,0 40x100"],
            "margins shrink the box first; alignment uses the natural width without them"
        );
        widget.destroy();
    });
}

#[test]
fn valign_and_vertical_margins_ignore_the_direction() {
    on_scenario_stack(|| {
        let (widget, _) = leaf_sized("leaf", size(100, 100), size(5, 30));
        widget.set_margin_top(3).unwrap();
        widget.set_margin_bottom(7).unwrap();
        widget
            .set_direction(Some(WidgetLayoutDirection::RightToLeft))
            .unwrap();
        assert_eq!(
            placements(&widget, vertical()),
            ["0,3 100x90", "0,3 100x30", "0,63 100x30", "0,33 100x30"]
        );
        widget.destroy();
    });
}

#[test]
fn rtl_swaps_start_and_end_alignment_and_logical_margins() {
    on_scenario_stack(|| {
        let (widget, _) = leaf_sized("leaf", size(10, 40), size(100, 100));
        widget
            .set_direction(Some(WidgetLayoutDirection::RightToLeft))
            .unwrap();
        let log = NameLog::default();
        notify_log(
            &widget,
            &["margin-start", "margin-end", "margin-left", "margin-right"],
            &log,
        );
        widget.set_margin_start(7).unwrap();
        assert_eq!(log.names(), ["margin-start", "margin-right"]);
        assert_eq!((widget.margin_left(), widget.margin_right()), (0, 7));
        log.clear();
        widget.set_margin_left(2).unwrap();
        assert_eq!(log.names(), ["margin-left", "margin-end"]);
        assert_eq!(widget.margin_end(), 2);
        assert_eq!(
            placements(&widget, horizontal()),
            ["2,0 91x100", "53,0 40x100", "2,0 40x100", "27,0 40x100"],
            "START hugs the right edge and END the left one"
        );
        widget.destroy();
    });
}

#[test]
fn ltr_margin_start_notifies_the_logical_then_the_physical_property() {
    on_scenario_stack(|| {
        let (widget, _) = leaf("leaf", 10, 10);
        let log = NameLog::default();
        notify_log(
            &widget,
            &["margin-start", "margin-end", "margin-left", "margin-right"],
            &log,
        );
        widget.set_margin_start(3).unwrap();
        widget.set_margin_end(4).unwrap();
        widget.set_margin_right(4).unwrap();
        widget.set_margin_right(5).unwrap();
        assert_eq!(
            log.names(),
            entries(&[
                "margin-start",
                "margin-left",
                "margin-end",
                "margin-right",
                "margin-right",
                "margin-end",
            ]),
            "an equal margin notifies nothing"
        );
        widget.destroy();
    });
}

#[test]
fn size_allocate_runs_the_class_before_handlers_with_the_adjusted_rectangle() {
    on_scenario_stack(|| {
        let (widget, spec) = leaf_sized("leaf", size(10, 40), size(10, 20));
        widget
            .set_alignment(horizontal(), WidgetAlignment::Center)
            .unwrap();
        let log = NameLog::default();
        let (sink, class) = (log.clone(), spec.clone());
        widget
            .connect_size_allocate(move |allocation| {
                sink.push(&format!("class-ran:{}", class.allocations.borrow().len()));
                sink.push(&format!("handler:{}", show(allocation)));
            })
            .unwrap();
        widget.size_allocate(rect(10, 5, 100, 50)).unwrap();
        assert_eq!(log.names(), ["class-ran:1", "handler:40,5 40x50"]);
        assert_eq!(spec.allocations.borrow()[0].0, rect(40, 5, 40, 50));
        assert_eq!(
            widget.allocated_size().0,
            rect(10, 5, 100, 50),
            "the unadjusted one"
        );
        assert_eq!(
            (widget.allocated_width(), widget.allocated_height()),
            (40, 50)
        );
        widget.destroy();
    });
}

#[test]
fn allocation_floors_at_one_pixel_and_refuses_negative_sizes() {
    on_scenario_stack(|| {
        let (widget, _) = leaf("leaf", 10, 10);
        widget.size_allocate(rect(3, 4, 0, 0)).unwrap();
        assert_eq!(allocation_of(&widget), "3,4 1x1");
        widget.set_margin_left(20).unwrap();
        widget.size_allocate(rect(0, 0, 10, 10)).unwrap();
        assert_eq!(
            allocation_of(&widget),
            "20,0 1x10",
            "a margin wider than the box leaves a negative width that floors at one"
        );
        let before = widget.allocation();
        // GTK 3.24.52 (probe gtk-k01/widget_boundary) warns and allocates a negative size like
        // an empty one; it is not refused.
        widget.size_allocate(rect(0, 0, -5, 10)).unwrap();
        assert_eq!(
            widget.allocation(),
            before,
            "a negative width floors at one like the margin-squeezed one"
        );
        widget.destroy();
    });
}

#[test]
fn an_unchanged_allocation_is_skipped_until_a_resize_is_queued() {
    on_scenario_stack(|| {
        let (widget, spec) = leaf("leaf", 10, 10);
        let log = NameLog::default();
        allocations(&widget, "leaf", &log);
        widget.size_allocate(rect(0, 0, 50, 50)).unwrap();
        widget.size_allocate(rect(0, 0, 50, 50)).unwrap();
        assert_eq!(
            log.names(),
            ["leaf:0,0 50x50"],
            "nothing changed, nothing needed"
        );
        widget.queue_resize().unwrap();
        widget.size_allocate(rect(0, 0, 50, 50)).unwrap();
        assert_eq!(log.len(), 2, "alloc_needed forces the class and the signal");
        widget.size_allocate(rect(1, 0, 50, 50)).unwrap();
        assert_eq!(log.len(), 3, "a moved allocation is new");
        assert_eq!(spec.allocations.borrow().len(), 3);
        widget.destroy();
    });
}

#[test]
fn a_hidden_widget_ignores_size_allocate() {
    on_scenario_stack(|| {
        let (widget, spec) = leaf("leaf", 10, 10);
        widget.size_allocate(rect(0, 0, 20, 20)).unwrap();
        widget.hide().unwrap();
        let log = NameLog::default();
        allocations(&widget, "leaf", &log);
        widget.size_allocate(rect(5, 5, 30, 30)).unwrap();
        assert_eq!(log.len(), 0);
        assert_eq!(allocation_of(&widget), "0,0 20x20");
        assert_eq!(spec.allocations.borrow().len(), 1);
        widget.destroy();
    });
}

#[test]
fn clip_follows_the_allocation_and_set_clip_extends_it_until_reallocation() {
    on_scenario_stack(|| {
        let (widget, _) = leaf("leaf", 10, 10);
        widget.size_allocate(rect(5, 6, 20, 30)).unwrap();
        assert_eq!(widget.clip(), widget.allocation());
        widget.set_clip(rect(0, 0, 40, 40)).unwrap();
        assert_eq!(widget.clip(), rect(0, 0, 40, 40));
        widget.size_allocate(rect(5, 6, 22, 30)).unwrap();
        assert_eq!(
            widget.clip(),
            rect(5, 6, 22, 30),
            "set_allocation resets the clip"
        );
        let inside = widget.intersect(&rect(0, 0, 10, 10)).unwrap();
        assert_eq!(inside, Some(rect(5, 6, 5, 4)));
        assert_eq!(widget.intersect(&rect(100, 100, 5, 5)).unwrap(), None);
        widget.destroy();
    });
}

#[test]
fn allocated_baseline_needs_baseline_alignment_and_loses_the_top_margin() {
    on_scenario_stack(|| {
        let (widget, spec) = leaf("leaf", 30, 20);
        spec.baseline.set(Some(15));
        widget
            .size_allocate_with_baseline(rect(0, 0, 30, 40), 10)
            .unwrap();
        assert_eq!(
            widget.allocated_baseline(),
            -1,
            "valign FILL drops the baseline"
        );
        widget
            .set_alignment(vertical(), WidgetAlignment::Baseline)
            .unwrap();
        widget.set_margin_top(3).unwrap();
        widget
            .size_allocate_with_baseline(rect(0, 0, 30, 40), 10)
            .unwrap();
        assert_eq!(widget.allocated_baseline(), 7);
        assert_eq!(spec.allocations.borrow().last().unwrap().1, 7);
        assert_eq!(widget.allocated_size().1, 10, "the unadjusted baseline");
        assert_eq!(
            allocation_of(&widget),
            "0,3 30x37",
            "BASELINE fills like FILL"
        );
        widget.destroy();
    });
}
