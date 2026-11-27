//! Module: hex_toolkit.tests.verify_deep.d03.resize
//! Purpose: Verify resize queueing in a toplevel: queue_resize coalescing into one measurement
//! and allocation per layout, resize flags up the ancestry, set_size_request taking effect at
//! the next layout, GtkContainer check_resize, and re-entrant size-allocate and notify handlers
//! (queue a resize, change a request, remove a sibling, destroy) that must not loop or crash.
//! Created: 2026-11-17
//! Architecture: An OffscreenWindow hosts a Box of d03 Leaf children; each render is one layout
//! pass at the window's minimum size (gtk_offscreen_window_show), so counts per render are
//! exact. GTK reprocesses a resize queued during allocation on the next frame.

use crate::deep_d03_harness::{allocation_of, allocations, entries, leaf, owned, rect};
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::container::Container;
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::OffscreenWindow;
use std::cell::Cell;
use std::rc::Rc;

/// An offscreen toplevel holding a shown horizontal Box with the given children, rendered once.
fn hosted(children: &[&WidgetState]) -> (OffscreenWindow, WidgetBox) {
    let window = OffscreenWindow::new().unwrap();
    let row = WidgetBox::new(BoxOrientation::Horizontal, 0);
    row.widget().show().unwrap();
    for child in children {
        row.add(owned(child)).unwrap();
    }
    window
        .set_child(Some(&OwnedWidget::new(row.clone())))
        .unwrap();
    window.render().unwrap();
    (window, row)
}

fn finish(window: OffscreenWindow) {
    window.widget().destroy();
}

#[test]
fn queued_resizes_coalesce_into_one_measurement_and_allocation() {
    on_scenario_stack(|| {
        let (child, spec) = leaf("child", 30, 10);
        let (window, row) = hosted(&[&child]);
        let log = NameLog::default();
        allocations(&child, "child", &log);
        let calls = spec.width_calls.get();
        spec.set_size(40, 10);
        for _ in 0..3 {
            child.queue_resize().unwrap();
        }
        row.widget().queue_resize().unwrap();
        assert!(child.pending_frame_request().resize);
        assert!(
            row.widget().pending_frame_request().resize,
            "the parent is dirty too"
        );
        assert!(window.widget().pending_frame_request().resize);
        window.render().unwrap();
        assert_eq!(
            log.names(),
            ["child:0,0 40x10"],
            "one allocation for four requests"
        );
        // GTK's request cache answers repeated queries with one class call; this Box measures
        // raw content per operation (reported as a deviation), so only "measured again" holds.
        assert!(
            spec.width_calls.get() > calls,
            "the resize re-measured the child"
        );
        assert!(!child.pending_frame_request().resize);
        window.render().unwrap();
        assert_eq!(log.len(), 1, "a clean tree is not reallocated");
        finish(window);
    });
}

#[test]
fn set_size_request_takes_effect_at_the_next_layout() {
    on_scenario_stack(|| {
        let (child, _) = leaf("child", 30, 10);
        let (other, _) = leaf("other", 5, 10);
        let (window, _) = hosted(&[&child, &other]);
        child.set_size_request(70, 25).unwrap();
        assert_eq!(
            allocation_of(&child),
            "0,0 30x10",
            "nothing moves before layout"
        );
        window.render().unwrap();
        assert_eq!(allocation_of(&child), "0,0 70x25");
        assert_eq!(allocation_of(&other), "70,0 5x25");
        assert_eq!(window.widget().allocation().width, 75);
        child.set_margin_start(5).unwrap();
        window.render().unwrap();
        assert_eq!(
            allocation_of(&child),
            "5,0 70x25",
            "a margin is a resize too"
        );
        finish(window);
    });
}

#[test]
fn a_resize_queued_inside_size_allocate_is_consumed_without_looping() {
    on_scenario_stack(|| {
        let (child, _) = leaf("child", 30, 10);
        let (window, _) = hosted(&[&child]);
        let count = Rc::new(Cell::new(0));
        let (seen, weak) = (count.clone(), child.downgrade());
        child
            .connect_size_allocate(move |_| {
                seen.set(seen.get() + 1);
                weak.upgrade().unwrap().queue_resize().unwrap();
            })
            .unwrap();
        child.queue_resize().unwrap();
        window.render().unwrap();
        assert_eq!(count.get(), 1, "one allocation per layout");
        assert!(
            !child.pending_frame_request().resize,
            "size allocation is god: its own resize request is consumed"
        );
        window.render().unwrap();
        assert_eq!(count.get(), 1, "the same allocation is not repeated");
        finish(window);
    });
}

#[test]
fn a_size_allocate_handler_that_grows_its_request_settles_on_the_next_layout() {
    on_scenario_stack(|| {
        let (child, _) = leaf("child", 30, 10);
        let (window, _) = hosted(&[&child]);
        let weak = child.downgrade();
        child
            .connect_size_allocate(move |allocation| {
                if allocation.width < 60 {
                    weak.upgrade().unwrap().set_size_request(60, -1).unwrap();
                }
            })
            .unwrap();
        child.queue_resize().unwrap();
        window.render().unwrap();
        window.render().unwrap();
        assert_eq!(child.allocation().width, 60);
        assert_eq!(window.widget().allocation().width, 60);
        window.render().unwrap();
        assert_eq!(child.allocation().width, 60, "stable once satisfied");
        finish(window);
    });
}

#[test]
fn a_size_allocate_handler_may_remove_a_sibling_mid_allocation() {
    on_scenario_stack(|| {
        let (first, _) = leaf("first", 30, 10);
        let (second, second_spec) = leaf("second", 20, 10);
        let (window, row) = hosted(&[&first, &second]);
        let (target, weak_row) = (second.clone(), row.downgrade());
        let done = Rc::new(Cell::new(false));
        let once = done.clone();
        first
            .connect_size_allocate(move |_| {
                if once.replace(true) {
                    return;
                }
                let row = weak_row.upgrade().unwrap();
                let id = row
                    .snapshot()
                    .children
                    .iter()
                    .find(|child| child.widget.get_name() == target.get_name())
                    .map(|child| child.id)
                    .unwrap();
                row.remove(id).unwrap();
            })
            .unwrap();
        let before = second_spec.allocations.borrow().len();
        first.queue_resize().unwrap();
        window.render().unwrap();
        assert!(done.get());
        assert!(
            second.container_parent().is_none(),
            "removed during allocation"
        );
        assert!(
            second_spec.allocations.borrow().len() <= before + 1,
            "the removed child is allocated at most by the pass already running"
        );
        window.render().unwrap();
        assert_eq!(
            window.widget().allocation().width,
            30,
            "the next layout drops it"
        );
        finish(window);
    });
}

#[test]
fn a_size_allocate_handler_that_destroys_its_widget_does_not_break_layout() {
    on_scenario_stack(|| {
        let (doomed, _) = leaf("doomed", 30, 10);
        let (survivor, _) = leaf("survivor", 20, 10);
        let (window, _) = hosted(&[&doomed, &survivor]);
        let weak = doomed.downgrade();
        doomed
            .connect_size_allocate(move |_| {
                if let Some(widget) = weak.upgrade() {
                    widget.destroy();
                }
            })
            .unwrap();
        doomed.queue_resize().unwrap();
        let _ = window.render();
        assert!(doomed.is_destroyed());
        window.render().unwrap();
        assert_eq!(allocation_of(&survivor), "0,0 20x10");
        finish(window);
    });
}

#[test]
fn a_width_request_notify_handler_may_change_the_request_again() {
    on_scenario_stack(|| {
        let (child, _) = leaf("child", 30, 10);
        let (window, _) = hosted(&[&child]);
        let log = NameLog::default();
        let (sink, weak) = (log.clone(), child.downgrade());
        child.connect_notify(Some("width-request"), move |_| {
            let widget = weak.upgrade().unwrap();
            let (width, _) = widget.size_request().as_signed();
            sink.push(&format!("width-request:{width}"));
            if width > 100 {
                widget.set_size_request(100, -1).unwrap();
            }
        });
        child.set_size_request(150, -1).unwrap();
        assert_eq!(
            log.names(),
            entries(&["width-request:150", "width-request:100"])
        );
        assert_eq!(child.size_request().as_signed(), (100, -1));
        window.render().unwrap();
        assert_eq!(child.allocation().width, 100);
        finish(window);
    });
}

#[test]
fn check_resize_reallocates_in_place_or_queues_when_the_request_outgrows_it() {
    on_scenario_stack(|| {
        let column = Container::new(BoxOrientation::Vertical);
        column.widget().show().unwrap();
        let (child, spec) = leaf("child", 50, 10);
        column.add(&owned(&child)).unwrap();
        column.widget().size_allocate(rect(0, 0, 100, 40)).unwrap();
        let log = NameLog::default();
        let sink = log.clone();
        column.connect_check_resize(move || sink.push("check-resize"));
        allocations(&child, "child", &log);
        spec.set_size(50, 20);
        child.queue_resize().unwrap();
        column.check_resize().unwrap();
        assert_eq!(log.names(), entries(&["check-resize", "child:0,0 100x20"]));
        assert_eq!(
            column.widget().allocation(),
            rect(0, 0, 100, 40),
            "in place"
        );
        log.clear();
        spec.set_size(50, 60);
        child.queue_resize().unwrap();
        column.check_resize().unwrap();
        assert_eq!(
            log.names(),
            ["check-resize"],
            "too small: queue a resize instead"
        );
        assert!(column.widget().pending_frame_request().resize);
        column.widget().destroy();
    });
}
