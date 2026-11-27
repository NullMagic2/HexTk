//! Module: hex_toolkit.tests.verify_gdk.g06.shapes
//! Purpose: Prove window shapes and regions: bounding and input SHAPE regions, shaped-ness, the
//! child shape and child input shape aggregation, the visible and clip regions and the opaque
//! region hint.
//! Created: 2026-11-21
//! Architecture: Each test opens its own FakeX and FakeSession; the server's SHAPE rectangles are
//! read back on the session connection and compared as pixel sets. GTK facts from
//! V/probes/g06/win_probe.c, native_probe.c and opaque_probe.c (GTK 3.24.52): toplevel clip
//! regions ignore the screen, children are clipped by their parents, the paint narrows the clip.

use crate::fakes::{FakeSession, FakeX};
use crate::gdk_g02_support::{pump_for, shown_toplevel};
use crate::gdk_g03_support::{click_at, drain_events};
use crate::gdk_g06_support::{
    Rect, assert_covers, assert_server_shape, child, rect, region, shown_child, window_in, xprop,
};
use hex_toolkit::GdkWindow;
use hex_toolkit::gdk_event::{GdkEventMask, GdkEventType};
use hex_toolkit::gdk_window::{GdkNativeWindowType, GdkWindowError, GdkWindowWindowClass};
use hex_toolkit::x11::X11ShapeKind;
use std::time::Duration;

const SETTLE: Duration = Duration::from_millis(150);
const BOUNDING: X11ShapeKind = X11ShapeKind::Bounding;
const INPUT: X11ShapeKind = X11ShapeKind::Input;

fn shape(
    session: &FakeSession,
    window: &GdkWindow,
    kind: X11ShapeKind,
    areas: Option<&[Rect]>,
    offset: (f64, f64),
) -> Result<(), GdkWindowError> {
    let rectangles: Option<Vec<_>> = areas.map(|areas| areas.iter().map(|a| rect(*a)).collect());
    let future = match kind {
        X11ShapeKind::Input => session.run(window.input_shape_combine_region(
            rectangles.as_deref(),
            offset.0,
            offset.1,
        )),
        _ => session.run(window.shape_combine_region(rectangles.as_deref(), offset.0, offset.1)),
    };
    future
}

#[test]
fn bounding_shapes_reach_the_server_and_is_shaped_follows_them() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = shown_toplevel(&session, 0, 0, 50, 40);
    assert!(!session.run(window.is_shaped()).unwrap());
    assert_server_shape(&session, &window, BOUNDING, &[(0, 0, 50, 40)]);
    shape(
        &session,
        &window,
        BOUNDING,
        Some(&[(0, 0, 10, 10)]),
        (2.0, 3.0),
    )
    .unwrap();
    assert!(session.run(window.is_shaped()).unwrap());
    assert_server_shape(&session, &window, BOUNDING, &[(2, 3, 10, 10)]);
    assert_covers(
        &session.run(window.get_visible_region()).unwrap(),
        &[(2, 3, 10, 10)],
        "the visible region follows the shape",
    );
    // A second shape replaces the first; several rectangles make one region.
    shape(
        &session,
        &window,
        BOUNDING,
        Some(&[(0, 0, 5, 5), (10, 0, 5, 5)]),
        (0.0, 0.0),
    )
    .unwrap();
    assert_server_shape(&session, &window, BOUNDING, &[(0, 0, 5, 5), (10, 0, 5, 5)]);
    // An empty shape hides every pixel; None restores the rectangle.
    shape(&session, &window, BOUNDING, Some(&[]), (0.0, 0.0)).unwrap();
    assert!(session.run(window.is_shaped()).unwrap());
    assert_server_shape(&session, &window, BOUNDING, &[]);
    shape(&session, &window, BOUNDING, None, (0.0, 0.0)).unwrap();
    assert!(!session.run(window.is_shaped()).unwrap());
    assert_server_shape(&session, &window, BOUNDING, &[(0, 0, 50, 40)]);
    shape(&session, &window, BOUNDING, None, (0.0, 0.0)).unwrap();
    // Children are shaped the same way; offsets beyond the X11 range refuse.
    let inner = shown_child(&session, &window, (5, 5, 20, 20));
    shape(
        &session,
        &inner,
        BOUNDING,
        Some(&[(0, 0, 10, 10)]),
        (4.0, 4.0),
    )
    .unwrap();
    assert_server_shape(&session, &inner, BOUNDING, &[(4, 4, 10, 10)]);
    assert!(matches!(
        shape(
            &session,
            &inner,
            BOUNDING,
            Some(&[(0, 0, 1, 1)]),
            (1.0e6, 0.0)
        ),
        Err(GdkWindowError::CoordinateRange)
    ));
    assert_server_shape(&session, &inner, BOUNDING, &[(4, 4, 10, 10)]);
    session.run(inner.destroy()).unwrap();
    assert!(matches!(
        shape(&session, &inner, BOUNDING, None, (0.0, 0.0)),
        Err(GdkWindowError::Destroyed)
    ));
    assert!(session.run(inner.is_shaped()).is_err());
}

fn presses(session: &FakeSession, window: &GdkWindow) -> usize {
    drain_events(session, SETTLE)
        .iter()
        .filter(|event| {
            event.get_event_type() == GdkEventType::ButtonPress
                && event
                    .get_window()
                    .is_some_and(|got| got.native_id() == u64::from(window.native_window().id()))
        })
        .count()
}

#[test]
fn input_shapes_limit_where_clicks_land() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = shown_toplevel(&session, 0, 0, 50, 40);
    session
        .run(window.set_events(GdkEventMask::BUTTON_PRESS))
        .unwrap();
    pump_for(&session, SETTLE);
    shape(
        &session,
        &window,
        INPUT,
        Some(&[(0, 0, 10, 10)]),
        (5.0, 5.0),
    )
    .unwrap();
    assert_server_shape(&session, &window, INPUT, &[(5, 5, 10, 10)]);
    assert_server_shape(&session, &window, BOUNDING, &[(0, 0, 50, 40)]);
    assert!(!session.run(window.is_shaped()).unwrap(), "only input");
    click_at(&fake, 30, 30, 1);
    assert_eq!(presses(&session, &window), 0, "outside the input shape");
    click_at(&fake, 8, 8, 1);
    assert_eq!(presses(&session, &window), 1);
    shape(&session, &window, INPUT, None, (0.0, 0.0)).unwrap();
    assert_server_shape(&session, &window, INPUT, &[(0, 0, 50, 40)]);
    click_at(&fake, 30, 30, 1);
    assert_eq!(presses(&session, &window), 1);
    // An empty input shape lets every click through.
    shape(&session, &window, INPUT, Some(&[]), (0.0, 0.0)).unwrap();
    click_at(&fake, 8, 8, 1);
    assert_eq!(presses(&session, &window), 0);
    session.run(window.destroy()).unwrap();
    assert!(matches!(
        shape(&session, &window, INPUT, None, (0.0, 0.0)),
        Err(GdkWindowError::Destroyed)
    ));
}

/// A toplevel with two mapped children, one unmapped child and one input-only child.
fn family(session: &FakeSession) -> (GdkWindow, GdkWindow, GdkWindow) {
    let parent = shown_toplevel(session, 0, 0, 60, 60);
    let first = shown_child(session, &parent, (10, 10, 10, 10));
    let second = shown_child(session, &parent, (30, 30, 20, 20));
    child(session, &parent, (0, 0, 60, 5));
    let catcher = window_in(
        session,
        Some(&parent),
        GdkWindowWindowClass::InputOnly,
        GdkNativeWindowType::Child,
        (0, 50, 60, 10),
    );
    session.run(catcher.show()).unwrap();
    (parent, first, second)
}

#[test]
fn child_shapes_union_the_mapped_children_and_merge_keeps_the_own_shape() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let (parent, first, second) = family(&session);
    session.run(parent.set_child_shapes()).unwrap();
    assert_server_shape(
        &session,
        &parent,
        BOUNDING,
        &[(10, 10, 10, 10), (30, 30, 20, 20)],
    );
    assert!(session.run(parent.is_shaped()).unwrap());
    // A shaped child contributes only its shape, clipped to the parent.
    shape(
        &session,
        &second,
        BOUNDING,
        Some(&[(0, 0, 5, 5)]),
        (0.0, 0.0),
    )
    .unwrap();
    session.run(first.move_window(55.0, 0.0)).unwrap();
    session.run(parent.set_child_shapes()).unwrap();
    assert_server_shape(
        &session,
        &parent,
        BOUNDING,
        &[(55, 0, 5, 10), (30, 30, 5, 5)],
    );
    // Merging keeps the parent's own shape and adds the children.
    shape(
        &session,
        &parent,
        BOUNDING,
        Some(&[(0, 40, 10, 10)]),
        (0.0, 0.0),
    )
    .unwrap();
    session.run(parent.merge_child_shapes()).unwrap();
    assert_server_shape(
        &session,
        &parent,
        BOUNDING,
        &[(0, 40, 10, 10), (55, 0, 5, 10), (30, 30, 5, 5)],
    );
    // Setting (not merging) drops the parent's own part again.
    session.run(parent.set_child_shapes()).unwrap();
    assert_server_shape(
        &session,
        &parent,
        BOUNDING,
        &[(55, 0, 5, 10), (30, 30, 5, 5)],
    );
    // Without mapped children the window has no visible pixel left.
    session.run(first.hide()).unwrap();
    session.run(second.hide()).unwrap();
    session.run(parent.set_child_shapes()).unwrap();
    assert_server_shape(&session, &parent, BOUNDING, &[]);
    session.run(parent.destroy()).unwrap();
    assert!(session.run(parent.set_child_shapes()).is_err());
    assert!(session.run(parent.merge_child_shapes()).is_err());
}

#[test]
fn child_input_shapes_union_the_children_and_merge_keeps_the_own_input() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let (parent, first, second) = family(&session);
    session.run(parent.set_child_input_shapes()).unwrap();
    assert_server_shape(
        &session,
        &parent,
        INPUT,
        &[(10, 10, 10, 10), (30, 30, 20, 20)],
    );
    assert_server_shape(&session, &parent, BOUNDING, &[(0, 0, 60, 60)]);
    // The parent's own input shape is kept by the merge only.
    shape(
        &session,
        &parent,
        INPUT,
        Some(&[(45, 0, 10, 10)]),
        (0.0, 0.0),
    )
    .unwrap();
    session.run(parent.merge_child_input_shapes()).unwrap();
    assert_server_shape(
        &session,
        &parent,
        INPUT,
        &[(45, 0, 10, 10), (10, 10, 10, 10), (30, 30, 20, 20)],
    );
    session.run(second.hide()).unwrap();
    session.run(parent.set_child_input_shapes()).unwrap();
    assert_server_shape(&session, &parent, INPUT, &[(10, 10, 10, 10)]);
    // Clicks follow the aggregated input shape.
    session
        .run(parent.set_events(GdkEventMask::BUTTON_PRESS))
        .unwrap();
    pump_for(&session, SETTLE);
    click_at(&fake, 40, 40, 1);
    assert_eq!(presses(&session, &parent), 0);
    session.run(first.destroy()).unwrap();
    session.run(parent.set_child_input_shapes()).unwrap();
    assert_server_shape(&session, &parent, INPUT, &[]);
    session.run(parent.destroy()).unwrap();
    assert!(session.run(parent.set_child_input_shapes()).is_err());
    assert!(session.run(parent.merge_child_input_shapes()).is_err());
}

#[test]
fn visible_and_clip_regions_follow_mapping_parents_shapes_and_paints() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let toplevel = session.toplevel(30, 40, 50, 40);
    let inner = child(&session, &toplevel, (5, 6, 20, 10));
    session.run(inner.show()).unwrap();
    // Unmapped (or with an unmapped parent): nothing is visible.
    assert!(
        session
            .run(toplevel.get_visible_region())
            .unwrap()
            .is_empty()
    );
    assert!(session.run(inner.get_visible_region()).unwrap().is_empty());
    assert!(session.run(inner.get_clip_region()).unwrap().is_empty());
    session.run(toplevel.show()).unwrap();
    session.run(session.display.sync()).unwrap();
    let visible = |window: &GdkWindow| session.run(window.get_visible_region()).unwrap();
    let clip = |window: &GdkWindow| session.run(window.get_clip_region()).unwrap();
    assert_covers(&visible(&toplevel), &[(0, 0, 50, 40)], "toplevel");
    assert_covers(&clip(&toplevel), &[(0, 0, 50, 40)], "toplevel clip");
    assert_covers(&visible(&inner), &[(0, 0, 20, 10)], "child");
    // A child reaching past its parent is clipped by it (GTK: (0,0 10x10) at 50,40 in 60x50).
    session.run(inner.move_window(40.0, 35.0)).unwrap();
    session.run(session.display.sync()).unwrap();
    assert_covers(&visible(&inner), &[(0, 0, 10, 5)], "clipped by the parent");
    // A toplevel partly off the screen keeps its whole region (GTK: (0,0 50x40) at -20,-10).
    session.run(toplevel.move_window(-20.0, -10.0)).unwrap();
    session.run(session.display.sync()).unwrap();
    assert_covers(
        &visible(&toplevel),
        &[(0, 0, 50, 40)],
        "off-screen toplevel",
    );
    // The shape narrows both regions; a paint narrows only the clip region.
    shape(
        &session,
        &toplevel,
        BOUNDING,
        Some(&[(0, 0, 10, 10)]),
        (2.0, 3.0),
    )
    .unwrap();
    assert_covers(&visible(&toplevel), &[(2, 3, 10, 10)], "shaped");
    shape(&session, &toplevel, BOUNDING, None, (0.0, 0.0)).unwrap();
    let paint = session
        .run(toplevel.begin_paint_rect(rect((0, 0, 4, 4))))
        .unwrap();
    assert_covers(&clip(&toplevel), &[(0, 0, 4, 4)], "clip during the paint");
    assert_covers(
        &visible(&toplevel),
        &[(0, 0, 50, 40)],
        "visible during the paint",
    );
    session.run(toplevel.end_paint(paint)).unwrap();
    assert_covers(&clip(&toplevel), &[(0, 0, 50, 40)], "clip after the paint");
    // Hidden and destroyed windows have empty regions.
    session.run(toplevel.hide()).unwrap();
    assert!(visible(&toplevel).is_empty());
    assert!(clip(&inner).is_empty());
    session.run(inner.destroy()).unwrap();
    assert!(visible(&inner).is_empty());
    assert!(clip(&inner).is_empty());
    let _ = region(&[]);
}

#[test]
fn opaque_regions_publish_net_wm_opaque_region_like_gdk() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = session.toplevel(0, 0, 50, 50);
    let words = |window: &GdkWindow| -> Option<Vec<i64>> {
        let text = xprop(&fake, window, "_NET_WM_OPAQUE_REGION");
        let (_, values) = text.split_once('=')?;
        Some(
            values
                .split(',')
                .filter_map(|value| value.trim().parse().ok())
                .collect(),
        )
    };
    let rects = |words: Vec<i64>| -> Vec<Rect> {
        words
            .chunks(4)
            .map(|c| (c[0], c[1], c[2] as u32, c[3] as u32))
            .collect()
    };
    let areas = [rect((0, 0, 10, 10)), rect((20, 0, 5, 5))];
    session.run(window.set_opaque_region(Some(&areas))).unwrap();
    let published = rects(words(&window).expect("the property"));
    assert_eq!(
        crate::gdk_g06_support::pixels_of(&published),
        crate::gdk_g06_support::pixels_of(&[(0, 0, 10, 10), (20, 0, 5, 5)])
    );
    // GTK writes an empty CARDINAL list for both an empty region and no region.
    session.run(window.set_opaque_region(Some(&[]))).unwrap();
    assert_eq!(words(&window), Some(Vec::new()));
    session.run(window.set_opaque_region(Some(&areas))).unwrap();
    session.run(window.set_opaque_region(None)).unwrap();
    assert_eq!(words(&window), Some(Vec::new()));
    // Children may carry the hint too; destroyed windows refuse.
    session.run(window.show()).unwrap();
    session
        .run(window.set_opaque_region(Some(&areas[..1])))
        .unwrap();
    assert_eq!(words(&window), Some(vec![0, 0, 10, 10]));
    session.run(window.destroy()).unwrap();
    assert!(matches!(
        session.run(window.set_opaque_region(None)),
        Err(GdkWindowError::Destroyed)
    ));
}

#[test]
fn shaped_children_clip_their_visible_region_inside_the_parent() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let parent = shown_toplevel(&session, 0, 0, 40, 40);
    let inner = shown_child(&session, &parent, (30, 30, 20, 20));
    let grandchild = shown_child(&session, &inner, (0, 0, 15, 15));
    let visible = |window: &GdkWindow| session.run(window.get_visible_region()).unwrap();
    assert_covers(&visible(&inner), &[(0, 0, 10, 10)], "clipped by the parent");
    // The child's own shape and every ancestor's shape clip the grandchild.
    shape(
        &session,
        &inner,
        BOUNDING,
        Some(&[(0, 0, 5, 20)]),
        (0.0, 0.0),
    )
    .unwrap();
    assert_covers(&visible(&inner), &[(0, 0, 5, 10)], "shape and parent");
    assert_covers(&visible(&grandchild), &[(0, 0, 5, 10)], "through the chain");
    shape(
        &session,
        &parent,
        BOUNDING,
        Some(&[(0, 0, 33, 40)]),
        (0.0, 0.0),
    )
    .unwrap();
    assert_covers(
        &visible(&grandchild),
        &[(0, 0, 3, 10)],
        "the parent's shape too",
    );
    // Shapes survive hiding and showing.
    session.run(inner.hide()).unwrap();
    assert!(visible(&grandchild).is_empty());
    session.run(inner.show()).unwrap();
    session.run(session.display.sync()).unwrap();
    assert_server_shape(&session, &inner, BOUNDING, &[(0, 0, 5, 20)]);
    assert_covers(&visible(&grandchild), &[(0, 0, 3, 10)], "after show");
}
