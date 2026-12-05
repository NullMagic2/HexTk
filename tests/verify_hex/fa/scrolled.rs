//! Module: hex_toolkit.tests.verify_hex.fa.scrolled
//! Purpose: Verify ScrolledWindow allocation: settled scrollbar visibility before the final
//! child and bar allocations, guessing boundaries, tiny views, interrupted allocations and
//! reentrant direction synchronization with explicit repair.
//! Created: 2026-12-02
//! Architecture: Non-overlay scrolled windows without shadow hold a support Leaf through
//! add_with_viewport and are allocated directly. Bar thickness and spacing are read from the
//! internal scrollbars so expectations follow the arithmetic GTK's allocate code uses.

use crate::hex_h07_support::{Log, leaf, owned, rect};
use hex_toolkit::frame::FrameShadowType;
use hex_toolkit::geometry::{GdkRectangle, PixelRect};
use hex_toolkit::range::RangeTextDirection;
use hex_toolkit::scrolled_window::{
    MIN_SCROLLED_WINDOW_VIEW_EXTENT, ScrolledWindow, ScrolledWindowAllocation,
    ScrolledWindowPolicies, ScrolledWindowPolicy,
};
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use std::cell::Cell;
use std::rc::Rc;

use ScrolledWindowPolicy::{Always, Automatic, Never};

/// GtkScrolledWindow's default scrollbar-spacing style property.
const SPACING: u32 = 3;

fn scrolled(
    horizontal: ScrolledWindowPolicy,
    vertical: ScrolledWindowPolicy,
    content: (i32, i32),
) -> ScrolledWindow {
    let scrolled = ScrolledWindow::new().unwrap();
    scrolled.set_overlay_scrolling(false).unwrap();
    scrolled.set_shadow_type(FrameShadowType::None).unwrap();
    scrolled
        .set_policies(ScrolledWindowPolicies {
            horizontal,
            vertical,
        })
        .unwrap();
    scrolled
        .add_with_viewport(owned(&leaf("content", content.0, content.1)))
        .unwrap();
    scrolled.widget().show_all().unwrap();
    scrolled
}

fn allocate(scrolled: &ScrolledWindow, width: i32, height: i32) -> ScrolledWindowAllocation {
    scrolled
        .widget()
        .size_allocate(rect(0, 0, width, height))
        .unwrap();
    scrolled.allocation().unwrap().unwrap()
}

/// Vertical bar width plus spacing, and horizontal bar height plus spacing.
fn costs(scrolled: &ScrolledWindow) -> (u32, u32) {
    let width = scrolled
        .vscrollbar()
        .widget()
        .get_preferred_width()
        .unwrap();
    let height = scrolled
        .hscrollbar()
        .widget()
        .get_preferred_height()
        .unwrap();
    (
        width.minimum as u32 + SPACING,
        height.minimum as u32 + SPACING,
    )
}

fn gdk(rectangle: PixelRect) -> GdkRectangle {
    GdkRectangle {
        x: rectangle.x() as i32,
        y: rectangle.y() as i32,
        width: rectangle.width() as i32,
        height: rectangle.height() as i32,
    }
}

fn visible(allocation: &ScrolledWindowAllocation) -> (bool, bool) {
    (
        allocation.visibility.horizontal,
        allocation.visibility.vertical,
    )
}

#[test]
fn settled_visibility_precedes_one_final_viewport_and_bar_allocation() {
    let scrolled = scrolled(Automatic, Automatic, (300, 200));
    let (vcost, hcost) = costs(&scrolled);
    let log = Log::default();
    let sink = log.clone();
    scrolled.connect_changed(move |kind| sink.push(format!("{kind:?}")));
    let allocation = allocate(&scrolled, 200, 150);
    assert_eq!(visible(&allocation), (true, true));
    let slot = allocation.viewport_slot;
    assert_eq!(
        (slot.width(), slot.height()),
        (200 - vcost, 150 - hcost),
        "the child slot leaves both bars and their spacing"
    );
    let hbar = allocation.horizontal_scrollbar.unwrap();
    let vbar = allocation.vertical_scrollbar.unwrap();
    assert_eq!(hbar.y(), slot.bottom() + i64::from(SPACING));
    assert_eq!(vbar.x(), slot.right() + i64::from(SPACING));
    assert_eq!(
        (hbar.bottom(), vbar.right()),
        (150, 200),
        "bars fill the edges"
    );
    assert_eq!(
        allocation.junction,
        Some(PixelRect::new(vbar.x(), hbar.y(), vbar.width(), hbar.height()).unwrap())
    );
    let viewport = scrolled.viewport().unwrap();
    assert_eq!(
        viewport.widget().allocation(),
        gdk(slot),
        "final child slot"
    );
    assert_eq!(scrolled.hscrollbar().widget().allocation(), gdk(hbar));
    assert_eq!(scrolled.vscrollbar().widget().allocation(), gdk(vbar));
    let horizontal = scrolled.hadjustment().snapshot();
    let vertical = scrolled.vadjustment().snapshot();
    assert_eq!(
        (horizontal.upper, horizontal.page_size),
        (300.0, f64::from(slot.width()))
    );
    assert_eq!(
        (vertical.upper, vertical.page_size),
        (200.0, f64::from(slot.height()))
    );
    assert_eq!(
        log.take()
            .iter()
            .filter(|kind| *kind == "Allocated")
            .count(),
        1,
        "one owner allocation commit per size_allocate"
    );
    let again = allocate(&scrolled, 200, 150);
    assert_eq!(
        again, allocation,
        "an equal allocation reproduces the layout"
    );
    scrolled.widget().destroy();
}

#[test]
fn visibility_guesses_flip_at_the_exact_bar_cost_and_policies_force_or_hide_bars() {
    let probe = scrolled(Automatic, Automatic, (1, 1));
    let (vcost, _) = costs(&probe);
    probe.widget().destroy();
    let fits = 200 - vcost as i32;
    for (width, expected) in [(fits, (false, true)), (fits + 1, (true, true))] {
        let scrolled = scrolled(Automatic, Automatic, (width, 300));
        let allocation = allocate(&scrolled, 200, 150);
        assert_eq!(
            visible(&allocation),
            expected,
            "content width {width} beside a needed vertical bar"
        );
        scrolled.widget().destroy();
    }
    let exact = scrolled(Automatic, Automatic, (200, 150));
    let allocation = allocate(&exact, 200, 150);
    assert_eq!(
        visible(&allocation),
        (false, false),
        "an exact fit shows no bar"
    );
    assert_eq!(allocation.viewport_slot, allocation.bounds);
    assert_eq!(allocation.junction, None);
    exact.widget().destroy();
    let never = scrolled(Never, Never, (900, 900));
    let allocation = allocate(&never, 200, 150);
    assert_eq!(visible(&allocation), (false, false));
    assert_eq!(
        (
            allocation.horizontal_scrollbar,
            allocation.vertical_scrollbar
        ),
        (None, None)
    );
    never.widget().destroy();
    let always = scrolled(Always, Always, (10, 10));
    let allocation = allocate(&always, 200, 150);
    assert_eq!(
        visible(&allocation),
        (true, true),
        "Always shows unneeded bars"
    );
    always.widget().destroy();
}

#[test]
fn tiny_allocations_keep_a_one_pixel_view_and_let_bars_overflow_the_bounds() {
    let scrolled = scrolled(Always, Always, (300, 200));
    let (vcost, hcost) = costs(&scrolled);
    let width = vcost as i32 - 1;
    let height = hcost as i32 - 1;
    let allocation = allocate(&scrolled, width, height);
    let slot = allocation.viewport_slot;
    assert_eq!(
        (slot.width(), slot.height()),
        (
            MIN_SCROLLED_WINDOW_VIEW_EXTENT,
            MIN_SCROLLED_WINDOW_VIEW_EXTENT
        ),
        "GTK floors the child slot at one pixel"
    );
    let vbar = allocation.vertical_scrollbar.unwrap();
    let hbar = allocation.horizontal_scrollbar.unwrap();
    assert_eq!(vbar.x(), slot.right() + i64::from(SPACING));
    assert!(
        vbar.right() > i64::from(width) && hbar.bottom() > i64::from(height),
        "bars keep their thickness past the bounds: {vbar:?} {hbar:?}"
    );
    let empty = allocate(&scrolled, 0, 0);
    assert_eq!(
        (empty.bounds.width(), empty.bounds.height()),
        (1, 1),
        "an empty allocation is raised to GTK's 1x1"
    );
    assert_eq!(empty.viewport_slot.width(), MIN_SCROLLED_WINDOW_VIEW_EXTENT);
    scrolled.widget().destroy();
}

#[test]
fn source_callbacks_that_interrupt_an_allocation_keep_their_effects() {
    let scrolled = scrolled(Automatic, Automatic, (300, 200));
    let weak = scrolled.downgrade();
    let fired = Rc::new(Cell::new(false));
    let once = fired.clone();
    scrolled.hadjustment().connect_changed(move |_| {
        if !once.replace(true) {
            let scrolled = weak.upgrade().unwrap();
            scrolled
                .set_policies(ScrolledWindowPolicies {
                    horizontal: Never,
                    vertical: Never,
                })
                .unwrap();
        }
    });
    let interrupted = allocate(&scrolled, 200, 150);
    assert!(fired.get(), "the source callback ran inside the allocation");
    assert_eq!(
        scrolled.policies(),
        ScrolledWindowPolicies {
            horizontal: Never,
            vertical: Never
        },
        "the callback's policy commit is retained"
    );
    assert!(scrolled.viewport().unwrap().widget().allocation().width > 0);
    // As GTK, a resize queued during size_allocate is cleared when the allocation finishes.
    scrolled.widget().queue_resize().unwrap();
    let next = allocate(&scrolled, 200, 150);
    assert_eq!(
        visible(&next),
        (false, false),
        "the next allocation honors it"
    );
    assert_eq!(next.viewport_slot, next.bounds);
    assert_ne!(interrupted.viewport_slot, next.viewport_slot);

    let doomed = Rc::new(Cell::new(false));
    let flag = doomed.clone();
    let weak = scrolled.downgrade();
    scrolled.connect_changed(move |kind| {
        if format!("{kind:?}") == "Allocated" && !flag.replace(true) {
            weak.upgrade().unwrap().widget().destroy();
        }
    });
    let _ = scrolled.widget().size_allocate(rect(0, 0, 120, 90));
    assert!(doomed.get() && scrolled.widget().is_destroyed());
    assert!(
        scrolled.allocation().unwrap().is_none(),
        "destruction inside the commit releases the layout"
    );
    assert!(scrolled.hscrollbar().widget().is_destroyed());
}

#[test]
fn child_removal_and_reallocation_replace_the_committed_geometry() {
    let scrolled = scrolled(Automatic, Automatic, (300, 200));
    assert!(
        ScrolledWindow::new()
            .unwrap()
            .allocation()
            .unwrap()
            .is_none(),
        "no geometry before the first allocation"
    );
    let first = allocate(&scrolled, 200, 150);
    assert!(first.viewport.is_some());
    let wide = allocate(&scrolled, 400, 150);
    assert_eq!(
        visible(&wide),
        (false, true),
        "a wide view hides the horizontal bar"
    );
    assert_eq!(wide.horizontal_scrollbar, None);
    scrolled.remove(&scrolled.child().unwrap()).unwrap();
    let bare = allocate(&scrolled, 200, 150);
    assert_eq!(bare.viewport, None, "no child, no viewport geometry");
    assert_eq!(
        visible(&bare),
        (false, false),
        "without a child only Always bars show"
    );
    scrolled
        .set_policies(ScrolledWindowPolicies {
            horizontal: Always,
            vertical: Automatic,
        })
        .unwrap();
    let forced = allocate(&scrolled, 200, 150);
    assert_eq!(visible(&forced), (true, false));
    scrolled.widget().destroy();
    assert!(
        scrolled.allocation().unwrap().is_none(),
        "destroy clears it"
    );
    assert!(
        scrolled
            .widget()
            .size_allocate(rect(0, 0, 200, 150))
            .is_err()
            || scrolled.allocation().unwrap().is_none(),
        "a destroyed owner commits no new geometry"
    );
}

#[test]
fn reentrant_direction_changes_keep_partial_effects_and_explicit_repair_completes() {
    let scrolled = scrolled(Automatic, Automatic, (300, 200));
    let viewport = scrolled.viewport().unwrap();
    let weak = scrolled.downgrade();
    let fired = Rc::new(Cell::new(false));
    let once = fired.clone();
    scrolled.hscrollbar().connect_changed(move |_| {
        if !once.replace(true) {
            weak.upgrade()
                .unwrap()
                .set_direction(WidgetLayoutDirection::LeftToRight)
                .unwrap();
        }
    });
    scrolled
        .set_direction(WidgetLayoutDirection::RightToLeft)
        .unwrap();
    assert!(fired.get());
    let direction = |scrolled: &ScrolledWindow| {
        (
            scrolled.direction(),
            scrolled.viewport().unwrap().direction(),
            scrolled.hscrollbar().range().get_text_direction(),
            scrolled.vscrollbar().range().get_text_direction(),
        )
    };
    assert_eq!(
        direction(&scrolled),
        (
            WidgetLayoutDirection::LeftToRight,
            WidgetLayoutDirection::LeftToRight,
            RangeTextDirection::LeftToRight,
            RangeTextDirection::RightToLeft
        ),
        "the nested call wins where it ran last; nothing is rolled back"
    );
    let log = Log::default();
    let sink = log.clone();
    scrolled.connect_changed(move |kind| sink.push(format!("{kind:?}")));
    scrolled
        .set_direction(WidgetLayoutDirection::LeftToRight)
        .unwrap();
    assert_eq!(
        direction(&scrolled),
        (
            WidgetLayoutDirection::LeftToRight,
            WidgetLayoutDirection::LeftToRight,
            RangeTextDirection::LeftToRight,
            RangeTextDirection::LeftToRight
        ),
        "an explicit repeat repairs every part"
    );
    assert!(
        !log.take().iter().any(|kind| kind == "Direction"),
        "the owner direction was already committed"
    );
    assert_eq!(viewport.direction(), WidgetLayoutDirection::LeftToRight);
    scrolled.widget().destroy();
}
