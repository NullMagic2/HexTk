//! Module: hex_toolkit.tests.verify_deep.d02.gdk
//! Purpose: Verify GDK 3.24 window trees under Xvfb: child creation, children order, parent and
//! toplevel, show, hide and withdraw viewability, move_resize, raise and lower, reparent,
//! destroy of a parent and use after destroy, events mask, user data, state and invalidation.
//! Created: 2026-11-17
//! Architecture: The smoke NativeFixture opens the display; GdkWindowDisplay::from_native gives
//! the window registry. Async GDK calls run through the harness block_on (the display worker
//! answers); windows are compared by their native XID.

use crate::deep_d02_harness::{SETTLE_DEADLINE, block_on};
use crate::fixture::{NativeFixture, on_scenario_stack};
use hex_toolkit::color::GdkRgba;
use hex_toolkit::gdk_event::GdkEventMask;
use hex_toolkit::gdk_window::{GdkNativeWindowType, GdkWindowAttr, GdkWindowParent};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::{GdkWindow, GdkWindowDisplay};
use std::rc::Rc;
use std::time::Instant;

const TOPLEVEL_SIZE: i32 = 200;
const CHILD_SIZE: i32 = 40;
const CHILD_ORIGIN: i32 = 10;
const MOVED: (f64, f64, f64, f64) = (25.0, 30.0, 60.0, 50.0);
const DAMAGE: (i64, i64, u32, u32) = (2, 3, 8, 9);
const USER_DATA: u32 = 0xD02;

struct Tree {
    _fixture: NativeFixture,
    windows: GdkWindowDisplay,
}

impl Tree {
    fn open() -> Self {
        let fixture = NativeFixture::open();
        let windows = GdkWindowDisplay::from_native(fixture.display()).unwrap();
        Self {
            _fixture: fixture,
            windows,
        }
    }

    fn toplevel(&self) -> GdkWindow {
        let attributes = GdkWindowAttr {
            width: TOPLEVEL_SIZE,
            height: TOPLEVEL_SIZE,
            event_mask: GdkEventMask::STRUCTURE,
            window_type: GdkNativeWindowType::Toplevel,
            ..GdkWindowAttr::default()
        };
        block_on(GdkWindow::new(&self.windows, None, &attributes)).unwrap()
    }

    fn child(&self, parent: &GdkWindow) -> GdkWindow {
        let attributes = GdkWindowAttr {
            x: Some(CHILD_ORIGIN),
            y: Some(CHILD_ORIGIN),
            width: CHILD_SIZE,
            height: CHILD_SIZE,
            window_type: GdkNativeWindowType::Child,
            ..GdkWindowAttr::default()
        };
        let parent = GdkWindowParent::Window(parent.clone());
        block_on(GdkWindow::new(&self.windows, Some(&parent), &attributes)).unwrap()
    }
}

fn id(window: &GdkWindow) -> u32 {
    window.native_window().id()
}

fn ids(windows: &[GdkWindow]) -> Vec<u32> {
    windows.iter().map(id).collect()
}

fn children(window: &GdkWindow) -> Vec<u32> {
    ids(&block_on(window.get_children()).unwrap())
}

/// Polls an async condition until it holds or the settle deadline passes.
fn eventually(mut condition: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < SETTLE_DEADLINE {
        if condition() {
            return true;
        }
        std::thread::yield_now();
    }
    condition()
}

#[test]
fn children_are_listed_topmost_first_and_follow_raise_and_lower() {
    on_scenario_stack(|| {
        let tree = Tree::open();
        let top = tree.toplevel();
        let (first, second) = (tree.child(&top), tree.child(&top));
        assert_eq!(children(&top), vec![id(&second), id(&first)]);
        block_on(first.raise()).unwrap();
        assert_eq!(children(&top), vec![id(&first), id(&second)]);
        block_on(first.lower()).unwrap();
        assert_eq!(children(&top), vec![id(&second), id(&first)]);
        assert_eq!(
            block_on(first.get_window_type()).unwrap(),
            GdkNativeWindowType::Child
        );
        assert_eq!(
            block_on(top.get_window_type()).unwrap(),
            GdkNativeWindowType::Toplevel
        );
        let parent = block_on(first.get_parent()).unwrap().unwrap();
        assert_eq!(parent.as_window().map(|window| id(&window)), Some(id(&top)));
        assert_eq!(id(&block_on(first.get_toplevel()).unwrap()), id(&top));
        assert_eq!(id(&block_on(top.get_toplevel()).unwrap()), id(&top));
        let grandchild = tree.child(&first);
        assert_eq!(id(&block_on(grandchild.get_toplevel()).unwrap()), id(&top));
        assert!(children(&grandchild).is_empty());
        block_on(top.destroy()).unwrap();
    });
}

#[test]
fn show_hide_and_withdraw_follow_parent_viewability() {
    on_scenario_stack(|| {
        let tree = Tree::open();
        let top = tree.toplevel();
        let child = tree.child(&top);
        assert!(!block_on(child.is_visible()).unwrap());
        block_on(child.show()).unwrap();
        assert!(block_on(child.is_visible()).unwrap());
        assert!(
            !block_on(child.is_viewable()).unwrap(),
            "a shown child of a hidden parent is not viewable"
        );
        block_on(top.show()).unwrap();
        assert!(block_on(top.is_viewable()).unwrap() && block_on(child.is_viewable()).unwrap());
        block_on(child.hide()).unwrap();
        assert!(!block_on(child.is_visible()).unwrap() && !block_on(child.is_viewable()).unwrap());
        block_on(child.show()).unwrap();
        block_on(top.withdraw()).unwrap();
        assert!(!block_on(top.is_visible()).unwrap());
        assert!(
            !block_on(child.is_viewable()).unwrap(),
            "withdrawing the toplevel hides the subtree"
        );
        assert!(
            block_on(child.is_visible()).unwrap(),
            "the child keeps its own flag"
        );
        block_on(top.destroy()).unwrap();
    });
}

#[test]
fn move_resize_and_reparent_update_geometry_and_the_tree() {
    on_scenario_stack(|| {
        let tree = Tree::open();
        let (left, right) = (tree.toplevel(), tree.toplevel());
        let child = tree.child(&left);
        let geometry = block_on(child.get_geometry()).unwrap();
        assert_eq!(
            (geometry.x, geometry.y, geometry.width, geometry.height),
            (
                f64::from(CHILD_ORIGIN),
                f64::from(CHILD_ORIGIN),
                f64::from(CHILD_SIZE),
                f64::from(CHILD_SIZE)
            )
        );
        let (x, y, width, height) = MOVED;
        block_on(child.move_resize(x, y, width, height)).unwrap();
        let geometry = block_on(child.get_geometry()).unwrap();
        assert_eq!(
            (geometry.x, geometry.y, geometry.width, geometry.height),
            MOVED
        );
        assert_eq!(block_on(child.get_position()).unwrap(), (x, y));
        block_on(child.reparent(&right, 0.0, 0.0)).unwrap();
        assert!(children(&left).is_empty());
        assert_eq!(children(&right), vec![id(&child)]);
        assert_eq!(id(&block_on(child.get_toplevel()).unwrap()), id(&right));
        let geometry = block_on(child.get_geometry()).unwrap();
        assert_eq!((geometry.x, geometry.y), (0.0, 0.0));
        assert_eq!((geometry.width, geometry.height), (width, height));
        block_on(left.destroy()).unwrap();
        assert!(
            !child.is_destroyed(),
            "the moved child left the destroyed tree"
        );
        block_on(right.destroy()).unwrap();
        assert!(child.is_destroyed());
    });
}

#[test]
fn destroying_a_parent_destroys_children_and_later_calls_are_safe() {
    on_scenario_stack(|| {
        let tree = Tree::open();
        let top = tree.toplevel();
        let child = tree.child(&top);
        let grandchild = tree.child(&child);
        child.set_user_data(Some(Rc::new(USER_DATA)));
        block_on(child.set_events(GdkEventMask::BUTTON_PRESS)).unwrap();
        block_on(top.show()).unwrap();
        block_on(child.show()).unwrap();
        block_on(top.destroy()).unwrap();
        for window in [&top, &child, &grandchild] {
            assert!(window.is_destroyed());
            assert!(!block_on(window.is_visible()).unwrap());
            assert!(!block_on(window.is_viewable()).unwrap());
            assert_eq!(window.get_events(), GdkEventMask::default());
        }
        assert!(block_on(child.get_children()).is_err() || children(&child).is_empty());
        assert!(
            block_on(child.show()).is_err(),
            "a destroyed window refuses show"
        );
        assert!(block_on(child.move_resize(1.0, 1.0, 2.0, 2.0)).is_err());
        assert_eq!(
            block_on(top.destroy()).unwrap(),
            None,
            "destroy is idempotent"
        );
        assert!(
            child
                .get_user_data()
                .and_then(|data| data.downcast::<u32>().ok())
                .is_some_and(|data| *data == USER_DATA),
            "user data stays readable after destroy"
        );
        child.set_user_data(None);
        assert!(child.get_user_data().is_none());
    });
}

#[test]
fn events_mask_round_trips_and_state_reports_withdrawn_until_mapped() {
    on_scenario_stack(|| {
        let tree = Tree::open();
        let top = tree.toplevel();
        assert_eq!(top.get_events(), GdkEventMask::STRUCTURE);
        let mask = GdkEventMask::STRUCTURE.union(GdkEventMask::KEY_PRESS);
        block_on(top.set_events(mask)).unwrap();
        assert_eq!(top.get_events(), mask);
        let child = tree.child(&top);
        assert_eq!(child.get_events(), GdkEventMask::default());
        assert!(child.get_user_data().is_none());
        assert!(block_on(top.get_state()).unwrap().withdrawn);
        block_on(top.show()).unwrap();
        assert!(eventually(|| !block_on(top.get_state()).unwrap().withdrawn));
        let state = block_on(top.get_state()).unwrap();
        assert!(!state.iconified && !state.maximized && !state.fullscreen);
        block_on(top.withdraw()).unwrap();
        assert!(eventually(|| block_on(top.get_state()).unwrap().withdrawn));
        block_on(top.destroy()).unwrap();
    });
}

#[test]
fn invalidation_collects_damage_only_while_viewable() {
    on_scenario_stack(|| {
        let tree = Tree::open();
        let top = tree.toplevel();
        let (x, y, width, height) = DAMAGE;
        let damage = PixelRect::new(x, y, width, height).unwrap();
        block_on(top.invalidate_rect(Some(damage), false)).unwrap();
        assert!(
            block_on(top.get_update_area()).unwrap().is_empty(),
            "an unmapped window collects no damage"
        );
        block_on(top.show()).unwrap();
        block_on(top.invalidate_rect(Some(damage), false)).unwrap();
        let area = block_on(top.get_update_area()).unwrap();
        assert_eq!(area.rectangles(), [damage]);
        assert!(
            block_on(top.get_update_area()).unwrap().is_empty(),
            "get_update_area takes the region"
        );
        top.set_background_rgba(Some(GdkRgba::new(1.0, 1.0, 1.0, 1.0)))
            .unwrap();
        block_on(top.invalidate_rect(Some(damage), false)).unwrap();
        block_on(top.process_updates(true)).unwrap();
        assert!(
            block_on(top.get_update_area()).unwrap().is_empty(),
            "process_updates consumes the damage"
        );
        block_on(top.destroy()).unwrap();
    });
}
