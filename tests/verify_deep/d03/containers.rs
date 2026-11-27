//! Module: hex_toolkit.tests.verify_deep.d03.containers
//! Purpose: Verify single-purpose layout containers against GTK 3.24 arithmetic: GtkFixed put
//! and move (minimum size, child-notify x/y), GtkOverlay's default get-child-position and a
//! handler override, GtkPaned position, min/max position, resize/shrink and notify, GtkAlignment
//! scale/align/padding and GtkAspectFrame's ratio.
//! Created: 2026-11-17
//! Architecture: Containers hold d03 Leaf children and are allocated directly. The paned handle
//! comes from the theme, so expectations derive it from the second child's position.

use crate::deep_d03_harness::{
    allocation_of, entries, horizontal, leaf, leaf_sized, notify_log, owned, rect, size, vertical,
    width_of,
};
use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack};
use hex_toolkit::alignment::Alignment;
use hex_toolkit::fixed::Fixed;
use hex_toolkit::frame::{AspectFrame, AspectFramePolicy};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::overlay::Overlay;
use hex_toolkit::paned::Paned;
use hex_toolkit::paned_layout::PanedChildPolicy;
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_layout::{WidgetAlignment, WidgetLayoutDirection};
use hex_toolkit::widget_object::OwnedWidget;

fn child_notify_log(widget: &WidgetState, log: &NameLog) {
    let sink = log.clone();
    widget
        .connect_child_notify(move |event| sink.push(&event.property))
        .unwrap();
}

#[test]
fn fixed_places_children_at_their_minimum_size_and_moves_them() {
    on_scenario_stack(|| {
        let fixed = Fixed::new();
        fixed.widget().show().unwrap();
        let (a, _) = leaf_sized("a", size(10, 40), size(5, 15));
        let (b, _) = leaf("b", 20, 20);
        fixed.put(&owned(&a), 30, 7).unwrap();
        let b_id = fixed.put(&owned(&b), 0, 50).unwrap();
        assert_eq!(width_of(&fixed.widget()), (40, 70), "max of x + child size");
        fixed
            .widget()
            .size_allocate(rect(100, 200, 300, 300))
            .unwrap();
        assert_eq!(allocation_of(&a), "130,207 10x5", "minimum size at x, y");
        assert_eq!(allocation_of(&b), "100,250 20x20");
        let log = NameLog::default();
        child_notify_log(&b, &log);
        fixed.move_child(b_id, 0, 60).unwrap();
        assert_eq!(log.names(), ["y"], "only the changed coordinate");
        log.clear();
        fixed.move_child(b_id, 8, 9).unwrap();
        let mut names = log.names();
        names.sort();
        assert_eq!(names, ["x", "y"]);
        assert_eq!(fixed.child_position(b_id).unwrap(), (8, 9));
        fixed
            .widget()
            .size_allocate(rect(100, 200, 300, 300))
            .unwrap();
        assert_eq!(allocation_of(&b), "108,209 20x20");
        fixed.widget().destroy();
    });
}

#[test]
fn overlay_places_overlays_by_their_alignment_over_the_main_child() {
    on_scenario_stack(|| {
        let overlay = Overlay::new();
        overlay.widget().show().unwrap();
        let (main, _) = leaf("main", 100, 60);
        let (corner, _) = leaf("corner", 20, 10);
        let (middle, _) = leaf("middle", 20, 10);
        let (cover, _) = leaf("cover", 20, 10);
        overlay.add(&owned(&main)).unwrap();
        for child in [&corner, &middle, &cover] {
            overlay.add_overlay(&owned(child)).unwrap();
        }
        corner
            .set_alignment(horizontal(), WidgetAlignment::End)
            .unwrap();
        corner
            .set_alignment(vertical(), WidgetAlignment::Start)
            .unwrap();
        middle
            .set_alignment(horizontal(), WidgetAlignment::Center)
            .unwrap();
        middle
            .set_alignment(vertical(), WidgetAlignment::End)
            .unwrap();
        assert_eq!(
            width_of(&overlay.widget()),
            (100, 100),
            "the main child sizes it"
        );
        let host = OffscreenHost::new();
        host.map(&OwnedWidget::new(overlay.clone()));
        overlay.widget().size_allocate(rect(0, 0, 100, 60)).unwrap();
        assert_eq!(allocation_of(&main), "0,0 100x60");
        // Each overlay is allocated at 0,0 inside its own window placed by get-child-position.
        let origin = |child: &WidgetState| {
            child
                .translate_coordinates(&overlay.widget(), 0, 0)
                .unwrap()
                .unwrap()
        };
        assert_eq!(allocation_of(&corner), "0,0 20x10");
        assert_eq!(origin(&corner), (80, 0));
        assert_eq!(allocation_of(&middle), "0,0 20x10");
        assert_eq!(origin(&middle), (40, 50));
        assert_eq!(
            allocation_of(&cover),
            "0,0 100x60",
            "FILL covers the main child"
        );
        corner
            .set_direction(Some(WidgetLayoutDirection::RightToLeft))
            .unwrap();
        overlay.widget().size_allocate(rect(0, 0, 100, 61)).unwrap();
        assert_eq!(origin(&corner), (0, 0), "END is the left edge in RTL");
        host.unmap_and_destroy(&OwnedWidget::new(overlay.clone()));
    });
}

#[test]
fn a_get_child_position_handler_overrides_the_default_placement() {
    on_scenario_stack(|| {
        let overlay = Overlay::new();
        overlay.widget().show().unwrap();
        let (main, _) = leaf("main", 100, 60);
        let (badge, _) = leaf("badge", 20, 10);
        overlay.add(&owned(&main)).unwrap();
        let badge_id = overlay.add_overlay(&owned(&badge)).unwrap();
        let log = NameLog::default();
        let sink = log.clone();
        overlay.connect_get_child_position(move |query| {
            sink.push("first");
            Ok((query.id == badge_id).then(|| PixelRect::new(5, 6, 30, 20).unwrap()))
        });
        let sink = log.clone();
        overlay.connect_get_child_position(move |_| {
            sink.push("second");
            Ok(None)
        });
        overlay.widget().size_allocate(rect(0, 0, 100, 60)).unwrap();
        assert_eq!(
            allocation_of(&badge),
            "0,0 30x20",
            "the handler's size, in its window"
        );
        assert_eq!(log.names(), ["first"], "TRUE stops the emission");
        overlay.widget().destroy();
    });
}

#[test]
fn overlay_reorder_and_pass_through_notify_their_child_properties() {
    on_scenario_stack(|| {
        let overlay = Overlay::new();
        let (main, _) = leaf("main", 10, 10);
        let (a, _) = leaf("a", 1, 1);
        let (b, _) = leaf("b", 1, 1);
        overlay.add(&owned(&main)).unwrap();
        let a_id = overlay.add_overlay(&owned(&a)).unwrap();
        let b_id = overlay.add_overlay(&owned(&b)).unwrap();
        assert_eq!(
            (
                overlay.child_index(a_id).unwrap(),
                overlay.child_index(b_id).unwrap()
            ),
            (0, 1)
        );
        let log = NameLog::default();
        child_notify_log(&a, &log);
        overlay.set_overlay_pass_through(a_id, true).unwrap();
        overlay.set_overlay_pass_through(a_id, true).unwrap();
        assert!(overlay.overlay_pass_through(a_id).unwrap());
        // GTK 3.24 (gtk-k09 probe bins): gtk_container_child_set notifies on an equal value too.
        assert_eq!(
            log.names(),
            ["pass-through", "pass-through"],
            "an equal value notifies again"
        );
        log.clear();
        overlay.reorder_overlay(a_id, -1).unwrap();
        assert_eq!(overlay.child_index(a_id).unwrap(), 1, "-1 moves to the top");
        assert_eq!(overlay.child_index(b_id).unwrap(), 0);
        assert!(log.names().contains(&"index".to_owned()));
        overlay.widget().destroy();
    });
}

/// The pane, its children and the handle width taken from the second child's position.
fn paned_with(first: i32, second: i32) -> (Paned, WidgetState, WidgetState) {
    let paned = Paned::horizontal();
    paned.widget().show().unwrap();
    let (a, _) = leaf("a", first, 10);
    let (b, _) = leaf("b", second, 10);
    paned.add_first(owned(&a)).unwrap();
    paned.add_second(owned(&b)).unwrap();
    (paned, a, b)
}

/// The handle width is the theme's separator size: whatever the children leave of the pane.
fn handle(total: i32, a: &WidgetState, b: &WidgetState) -> i32 {
    total - a.allocation().width - b.allocation().width
}

#[test]
fn paned_without_a_position_gives_the_extra_space_to_the_resizing_child() {
    on_scenario_stack(|| {
        let (paned, a, b) = paned_with(30, 50);
        let log = NameLog::default();
        notify_log(
            &paned.widget(),
            &["position", "position-set", "min-position", "max-position"],
            &log,
        );
        paned.widget().size_allocate(rect(0, 0, 200, 10)).unwrap();
        let handle = handle(200, &a, &b);
        assert!(handle >= 0, "the theme's handle width");
        assert_eq!(
            a.allocation().width,
            30,
            "child1 resize=FALSE keeps its request"
        );
        assert_eq!(b.allocation().width, 200 - 30 - handle);
        assert_eq!(paned.position(), 30);
        assert_eq!(paned.snapshot().minimum_position, 0, "child1 shrinks");
        assert_eq!(paned.snapshot().maximum_position, 200 - handle);
        let mut names = log.names();
        names.sort();
        assert_eq!(names, ["max-position", "position"], "min-position stayed 0");
        assert!(!paned.snapshot().history.explicitly_set);
        paned.widget().destroy();
    });
}

#[test]
fn paned_set_position_notifies_position_set_and_clamps_at_allocation() {
    on_scenario_stack(|| {
        let (paned, a, b) = paned_with(30, 50);
        paned.widget().size_allocate(rect(0, 0, 200, 10)).unwrap();
        let handle = handle(200, &a, &b);
        let log = NameLog::default();
        notify_log(&paned.widget(), &["position", "position-set"], &log);
        paned.set_position(70).unwrap();
        let mut names = log.names();
        names.sort();
        assert_eq!(names, ["position", "position-set"]);
        paned.widget().size_allocate(rect(0, 0, 200, 10)).unwrap();
        assert_eq!(a.allocation().width, 70);
        log.clear();
        paned.set_position(500).unwrap();
        assert_eq!(paned.position(), 500, "set_position does not clamp");
        paned.widget().size_allocate(rect(0, 0, 200, 10)).unwrap();
        assert_eq!(
            paned.position(),
            200 - handle,
            "allocation clamps to max-position"
        );
        assert_eq!(log.names(), entries(&["position", "position"]));
        log.clear();
        paned.set_position(-1).unwrap();
        assert_eq!(
            log.names(),
            ["position-set"],
            "-1 only releases the override"
        );
        paned.widget().destroy();
    });
}

#[test]
fn paned_shrink_false_bounds_the_position_by_the_child_minimums() {
    on_scenario_stack(|| {
        let paned = Paned::horizontal();
        paned.widget().show().unwrap();
        let (a, _) = leaf("a", 30, 10);
        let (b, _) = leaf("b", 50, 10);
        paned.pack_first(owned(&a), false, false).unwrap();
        paned.pack_second(owned(&b), true, false).unwrap();
        paned.set_position(10).unwrap();
        paned.widget().size_allocate(rect(0, 0, 200, 10)).unwrap();
        let handle = handle(200, &a, &b);
        assert_eq!(
            paned.position(),
            30,
            "child1 cannot shrink below its minimum"
        );
        assert_eq!(paned.snapshot().minimum_position, 30);
        assert_eq!(paned.snapshot().maximum_position, 200 - handle - 50);
        paned.set_position(190).unwrap();
        paned.widget().size_allocate(rect(0, 0, 200, 10)).unwrap();
        assert_eq!(paned.position(), 200 - handle - 50);
        assert_eq!(b.allocation().width, 50);
        paned.widget().destroy();
    });
}

#[test]
fn paned_resize_flags_decide_who_takes_a_growing_allocation() {
    on_scenario_stack(|| {
        let (paned, a, b) = paned_with(30, 50);
        let ids: Vec<_> = paned
            .snapshot()
            .children
            .iter()
            .map(|child| child.as_ref().unwrap().id)
            .collect();
        for id in &ids {
            paned
                .set_child_policy(
                    *id,
                    PanedChildPolicy {
                        resize: true,
                        shrink: true,
                    },
                )
                .unwrap();
        }
        paned.widget().size_allocate(rect(0, 0, 200, 10)).unwrap();
        let space = 200 - handle(200, &a, &b);
        let expected = (f64::from(space) * 30.0 / 80.0 + 0.5) as i32;
        assert_eq!(
            paned.position(),
            expected,
            "split in proportion to the requests"
        );
        paned.set_position(60).unwrap();
        paned.widget().size_allocate(rect(0, 0, 200, 10)).unwrap();
        paned.widget().size_allocate(rect(0, 0, 300, 10)).unwrap();
        let grown = 300 - handle(300, &a, &b);
        let scaled = (f64::from(grown) * 60.0 / f64::from(space) + 0.5) as i32;
        assert_eq!(paned.position(), scaled, "both resize: the position scales");
        paned
            .set_child_policy(
                ids[0],
                PanedChildPolicy {
                    resize: false,
                    shrink: true,
                },
            )
            .unwrap();
        paned.widget().size_allocate(rect(0, 0, 400, 10)).unwrap();
        assert_eq!(
            paned.position(),
            scaled,
            "only child2 resizes: child1 keeps it"
        );
        paned.widget().destroy();
    });
}

#[test]
fn alignment_scales_and_aligns_its_child_inside_the_padding() {
    on_scenario_stack(|| {
        let alignment = Alignment::new(0.25, 1.0, 0.5, 0.0).unwrap();
        alignment.widget().show().unwrap();
        let (child, _) = leaf("child", 20, 10);
        alignment.set_child(Some(owned(&child))).unwrap();
        alignment.set_padding(2, 4, 6, 8).unwrap();
        assert_eq!(
            width_of(&alignment.widget()),
            (34, 34),
            "child plus left/right padding"
        );
        alignment
            .widget()
            .size_allocate(rect(0, 0, 114, 66))
            .unwrap();
        // width 100, height 60: child 20 + (100 - 20) * 0.5 = 60 wide, x = 0.25 * 40 + 6;
        // height 10 (yscale 0), y = 1.0 * 50 + 2.
        assert_eq!(allocation_of(&child), "16,52 60x10");
        alignment
            .widget()
            .set_direction(Some(WidgetLayoutDirection::RightToLeft))
            .unwrap();
        alignment
            .widget()
            .size_allocate(rect(0, 0, 114, 67))
            .unwrap();
        assert_eq!(
            allocation_of(&child),
            "38,53 60x10",
            "RTL uses 1 - xalign from the right padding"
        );
        alignment.widget().destroy();
    });
}

#[test]
fn aspect_frame_keeps_the_ratio_of_its_child_allocation() {
    on_scenario_stack(|| {
        let policy = AspectFramePolicy::new(0.5, 0.5, 2.0, false).unwrap();
        let frame = AspectFrame::new(None, policy).unwrap();
        frame.widget().show().unwrap();
        let (child, _) = leaf("child", 10, 10);
        frame.frame().set_content(Some(owned(&child))).unwrap();
        frame.widget().size_allocate(rect(0, 0, 300, 300)).unwrap();
        let allocation = child.allocation();
        assert!(
            (allocation.width - 2 * allocation.height).abs() <= 1,
            "2:1 inside a square: {allocation:?}"
        );
        let centre = allocation.y + allocation.height / 2;
        assert!(
            (centre - 150).abs() <= 2,
            "yalign 0.5 centres it: {allocation:?}"
        );
        frame.set(0.5, 0.0, 0.5, false).unwrap();
        frame.widget().size_allocate(rect(0, 0, 300, 301)).unwrap();
        let allocation = child.allocation();
        assert!(
            (2 * allocation.width - allocation.height).abs() <= 1,
            "{allocation:?}"
        );
        frame.set(0.5, 0.5, 1.0, true).unwrap();
        frame.widget().size_allocate(rect(0, 0, 300, 200)).unwrap();
        let allocation = child.allocation();
        assert_eq!(
            allocation.width, allocation.height,
            "obey-child uses the child's 10x10 ratio"
        );
        frame.widget().destroy();
    });
}
