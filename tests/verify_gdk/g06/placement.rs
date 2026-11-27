//! Module: hex_toolkit.tests.verify_gdk.g06.placement
//! Purpose: Prove gdk_window_move_to_rect and its moved-to-rect signal without a window manager:
//! anchoring, offsets, flipping, sliding and resizing against the monitor work area, handler
//! order and reentrancy, and the refusals.
//! Created: 2026-11-21
//! Architecture: Each test opens its own 640x480 FakeX and FakeSession with a shown transient
//! parent at (100, 100) 200x100 and a 50x40 temporary popup. Every expected rectangle comes from
//! V/probes/g06/place_probe.c run against GTK 3.24.52 on the same screen size.

use crate::fakes::{FakeSession, FakeX};
use crate::gdk_g02_support::shown_toplevel;
use crate::gdk_g06_support::{Rect, child, window_in};
use hex_toolkit::GdkWindow;
use hex_toolkit::gdk_window::{
    GdkAnchorHints, GdkGravity, GdkNativeWindowType, GdkWindowError, GdkWindowMovedToRect,
    GdkWindowWindowClass,
};
use hex_toolkit::geometry::GdkRectangle;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// What one moved-to-rect emission reported: flipped and final rectangles and the flip flags.
type Placement = (Rect, Rect, bool, bool);

fn as_rect(area: hex_toolkit::geometry::PixelRect) -> Rect {
    (area.x(), area.y(), area.width(), area.height())
}

struct Scene {
    fake: FakeX,
    session: FakeSession,
    parent: GdkWindow,
    popup: GdkWindow,
    seen: Rc<RefCell<Vec<Placement>>>,
}

fn scene() -> Scene {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let parent = shown_toplevel(&session, 100, 100, 200, 100);
    let popup = window_in(
        &session,
        None,
        GdkWindowWindowClass::InputOutput,
        GdkNativeWindowType::Temporary,
        (0, 0, 50, 40),
    );
    session.run(popup.set_transient_for(Some(&parent))).unwrap();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let record = seen.clone();
    popup.connect_moved_to_rect(move |moved: &GdkWindowMovedToRect| {
        record.borrow_mut().push((
            as_rect(moved.flipped_rect),
            as_rect(moved.final_rect),
            moved.flipped_x,
            moved.flipped_y,
        ));
    });
    Scene {
        fake,
        session,
        parent,
        popup,
        seen,
    }
}

impl Scene {
    fn place(
        &self,
        area: (i32, i32, i32, i32),
        anchors: (GdkGravity, GdkGravity),
        hints: GdkAnchorHints,
        offset: (i32, i32),
    ) -> Result<(), GdkWindowError> {
        let rect = GdkRectangle {
            x: area.0,
            y: area.1,
            width: area.2,
            height: area.3,
        };
        self.session.run(
            self.popup
                .move_to_rect(rect, anchors.0, anchors.1, hints, offset.0, offset.1),
        )
    }

    fn last(&self) -> Placement {
        *self.seen.borrow().last().expect("an emission")
    }

    fn geometry(&self) -> Rect {
        self.session.run(self.session.display.sync()).unwrap();
        let geometry = self.session.run(self.popup.get_geometry()).unwrap();
        (
            geometry.x as i64,
            geometry.y as i64,
            geometry.width as u32,
            geometry.height as u32,
        )
    }
}

fn none() -> GdkAnchorHints {
    GdkAnchorHints::default()
}

#[test]
fn popups_anchor_below_the_rectangle_with_offsets_and_centres() {
    let scene = scene();
    use GdkGravity::*;
    scene
        .place((10, 10, 20, 10), (SouthWest, NorthWest), none(), (0, 0))
        .unwrap();
    let expected = (110, 120, 50, 40);
    assert_eq!(scene.last(), (expected, expected, false, false));
    assert_eq!(scene.geometry(), expected);
    scene
        .place((10, 10, 20, 10), (SouthWest, NorthWest), none(), (3, 4))
        .unwrap();
    assert_eq!(scene.last().1, (113, 124, 50, 40));
    assert_eq!(scene.geometry(), (113, 124, 50, 40));
    scene
        .place((10, 10, 20, 10), (Center, Center), none(), (0, 0))
        .unwrap();
    assert_eq!(scene.last().1, (95, 95, 50, 40));
    // An empty rectangle is a point anchor.
    scene
        .place((10, 10, 0, 0), (NorthWest, NorthWest), none(), (0, 0))
        .unwrap();
    assert_eq!(scene.last().1, (110, 110, 50, 40));
    assert_eq!(scene.seen.borrow().len(), 4, "one emission per call");
    // Without hints a popup may leave the screen (GTK: 110,460 on a 480-line screen).
    scene
        .place((10, 350, 20, 10), (SouthWest, NorthWest), none(), (0, 0))
        .unwrap();
    assert_eq!(
        scene.last(),
        ((110, 460, 50, 40), (110, 460, 50, 40), false, false)
    );
    drop(scene.fake);
}

#[test]
fn constraints_flip_slide_and_resize_at_the_screen_edges() {
    let scene = scene();
    use GdkGravity::*;
    let near_bottom = (10, 350, 20, 10);
    scene
        .place(
            near_bottom,
            (SouthWest, NorthWest),
            GdkAnchorHints::FLIP_Y,
            (0, 0),
        )
        .unwrap();
    assert_eq!(
        scene.last(),
        ((110, 410, 50, 40), (110, 410, 50, 40), false, true)
    );
    scene
        .place(
            near_bottom,
            (SouthWest, NorthWest),
            GdkAnchorHints::SLIDE_Y,
            (0, 0),
        )
        .unwrap();
    assert_eq!(
        scene.last(),
        ((110, 460, 50, 40), (110, 440, 50, 40), false, false)
    );
    assert_eq!(scene.geometry(), (110, 440, 50, 40));
    let near_right = (520, 10, 20, 10);
    scene
        .place(
            near_right,
            (NorthEast, NorthWest),
            GdkAnchorHints::FLIP_X,
            (0, 0),
        )
        .unwrap();
    assert_eq!(
        scene.last(),
        ((570, 110, 50, 40), (570, 110, 50, 40), true, false)
    );
    scene
        .place(
            near_right,
            (NorthEast, NorthWest),
            GdkAnchorHints::SLIDE_X,
            (0, 0),
        )
        .unwrap();
    assert_eq!(
        scene.last(),
        ((640, 110, 50, 40), (590, 110, 50, 40), false, false)
    );
    // Resizing shrinks to nothing; the window itself keeps one pixel (GTK: 640,110 1x40).
    scene
        .place(
            near_right,
            (NorthEast, NorthWest),
            GdkAnchorHints::RESIZE_X,
            (0, 0),
        )
        .unwrap();
    assert_eq!(scene.last().1, (640, 110, 0, 40));
    assert_eq!(scene.geometry(), (640, 110, 1, 40));
    // Sliding back in from the left edge.
    scene.session.run(scene.popup.resize(50.0, 40.0)).unwrap();
    scene
        .place(
            (-150, 10, 20, 10),
            (NorthWest, NorthEast),
            GdkAnchorHints::SLIDE_X,
            (0, 0),
        )
        .unwrap();
    assert_eq!(
        scene.last(),
        ((-100, 110, 50, 40), (0, 110, 50, 40), false, false)
    );
    // The work area published by a window manager bounds the popup.
    scene.session.pose_as_window_manager(&["_NET_WORKAREA"]);
    scene
        .session
        .set_root_words("_NET_WORKAREA", "CARDINAL", &[0, 0, 640, 400]);
    scene.session.refresh();
    scene
        .place(
            near_bottom,
            (SouthWest, NorthWest),
            GdkAnchorHints::SLIDE_Y,
            (0, 0),
        )
        .unwrap();
    assert_eq!(scene.last().1, (110, 360, 50, 40));
    let both = GdkAnchorHints::FLIP.union(GdkAnchorHints::SLIDE);
    assert!(both.contains(GdkAnchorHints::FLIP_X));
    assert!(!GdkAnchorHints::FLIP.contains(both));
}

#[test]
fn moved_to_rect_handlers_run_in_order_and_may_rewire_themselves() {
    let scene = scene();
    use GdkGravity::*;
    let order = Rc::new(RefCell::new(Vec::new()));
    let first_log = order.clone();
    let first = scene.popup.connect_moved_to_rect(move |moved| {
        assert!(!moved.window.is_destroyed());
        first_log.borrow_mut().push("first");
    });
    let second_log = order.clone();
    let target = scene.popup.clone();
    let handle = Rc::new(Cell::new(None));
    let own = handle.clone();
    let added = Rc::new(Cell::new(0));
    let count = added.clone();
    let second = scene.popup.connect_moved_to_rect(move |_| {
        second_log.borrow_mut().push("second");
        // Disconnect itself and connect a new handler during the emission.
        if let Some(id) = own.take() {
            assert!(target.disconnect_moved_to_rect(id));
            let count = count.clone();
            target.connect_moved_to_rect(move |_| count.set(count.get() + 1));
        }
    });
    handle.set(Some(second));
    scene
        .place((10, 10, 20, 10), (SouthWest, NorthWest), none(), (0, 0))
        .unwrap();
    assert_eq!(*order.borrow(), ["first", "second"]);
    assert_eq!(added.get(), 0, "connected during the emission: next time");
    scene
        .place((10, 10, 20, 10), (SouthWest, NorthWest), none(), (0, 0))
        .unwrap();
    assert_eq!(*order.borrow(), ["first", "second", "first"]);
    assert_eq!(added.get(), 1);
    assert!(scene.popup.disconnect_moved_to_rect(first));
    assert!(!scene.popup.disconnect_moved_to_rect(first));
    assert!(!scene.popup.disconnect_moved_to_rect(second));
    assert_eq!(
        scene.seen.borrow().len(),
        2,
        "the scene's own handler saw both"
    );
}

#[test]
fn placement_refuses_children_untethered_popups_and_destroyed_windows() {
    let scene = scene();
    use GdkGravity::*;
    let rect = (10, 10, 20, 10);
    let place = |window: &GdkWindow, area: (i32, i32, i32, i32)| {
        scene.session.run(window.move_to_rect(
            GdkRectangle {
                x: area.0,
                y: area.1,
                width: area.2,
                height: area.3,
            },
            SouthWest,
            NorthWest,
            none(),
            0,
            0,
        ))
    };
    let inner = child(&scene.session, &scene.parent, (0, 0, 5, 5));
    assert!(matches!(
        place(&inner, rect),
        Err(GdkWindowError::WrongWindowType)
    ));
    let loose = scene.session.toplevel(0, 0, 10, 10);
    assert!(matches!(
        place(&loose, rect),
        Err(GdkWindowError::WrongWindowType)
    ));
    assert!(matches!(
        place(&scene.popup, (10, 10, -1, 10)),
        Err(GdkWindowError::CoordinateRange)
    ));
    assert!(scene.seen.borrow().is_empty(), "refusals emit nothing");
    // A destroyed parent no longer anchors; a destroyed popup refuses.
    scene.session.run(scene.parent.destroy()).unwrap();
    assert!(place(&scene.popup, rect).is_err());
    scene.session.run(scene.popup.destroy()).unwrap();
    assert!(matches!(
        place(&scene.popup, rect),
        Err(GdkWindowError::Destroyed)
    ));
    assert!(scene.seen.borrow().is_empty());
}

#[test]
fn every_anchor_gravity_pair_places_the_popup_like_gtk() {
    let scene = scene();
    use GdkGravity::*;
    let gravities = [
        NorthWest, North, NorthEast, West, Center, East, SouthWest, South, SouthEast, Static,
    ];
    // V/probes/g06/misc_probe.c: the rectangle (10,10 20x10) of the parent at 100,100 and a
    // 50x40 popup; window anchors move the popup by 0, a half or all of its size.
    let rect_points = [
        (110, 110),
        (120, 110),
        (130, 110),
        (110, 115),
        (120, 115),
        (130, 115),
        (110, 120),
        (120, 120),
        (130, 120),
        (110, 110),
    ];
    let window_shift = [
        (0, 0),
        (25, 0),
        (50, 0),
        (0, 20),
        (25, 20),
        (50, 20),
        (0, 40),
        (25, 40),
        (50, 40),
        (0, 0),
    ];
    for (rect_anchor, point) in gravities.iter().zip(rect_points) {
        for (window_anchor, shift) in gravities.iter().zip(window_shift) {
            scene
                .place(
                    (10, 10, 20, 10),
                    (*rect_anchor, *window_anchor),
                    none(),
                    (0, 0),
                )
                .unwrap();
            let expected = (point.0 - shift.0, point.1 - shift.1, 50, 40);
            assert_eq!(
                scene.last().1,
                expected,
                "{rect_anchor:?} to {window_anchor:?}"
            );
        }
    }
    assert_eq!(scene.seen.borrow().len(), gravities.len() * gravities.len());
    assert_eq!(scene.geometry(), (110, 110, 50, 40), "the last placement");
}
