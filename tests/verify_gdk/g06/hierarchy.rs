//! Module: hex_toolkit.tests.verify_gdk.g06.hierarchy
//! Purpose: Prove window creation, the logical hierarchy (parents, toplevels, children lists,
//! user data), stacking, reparenting, map state, native identity, input-only class, destroy
//! notification and the small inert or fire-and-forget window requests.
//! Created: 2026-11-21
//! Architecture: Each test opens its own FakeX and FakeSession; the server's own view comes from
//! QueryTree, xwininfo and xprop. GTK facts from V/probes/g06/win_probe.c and native_probe.c
//! (GTK 3.24.52): children are listed topmost first, children_with_user_data bottom first, a
//! toplevel reparented into a window becomes a child and a child reparented to the root a toplevel.

use crate::fakes::{FakeSession, FakeX};
use crate::gdk_g02_support::{pump_for, shown_toplevel};
use crate::gdk_g03_support::next_raw;
use crate::gdk_g06_support::{
    child, ids, logical_children, server_map_state, server_stack, shown_child, window_in, windows,
    xprop,
};
use hex_toolkit::GdkWindow;
use hex_toolkit::gdk_desktop::{GdkCursor, GdkCursorTheme, GdkCursorType};
use hex_toolkit::gdk_event::GdkEventMask;
use hex_toolkit::gdk_window::{
    GdkNativeWindowType, GdkWindowAttr, GdkWindowError, GdkWindowParent, GdkWindowTypeHint,
    GdkWindowWindowClass,
};
use hex_toolkit::x11::{X11Event, X11EventKind};
use std::any::Any;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const SETTLE: Duration = Duration::from_millis(100);

fn attributes(window_type: GdkNativeWindowType) -> GdkWindowAttr {
    GdkWindowAttr {
        x: Some(4),
        y: Some(5),
        width: 30,
        height: 20,
        window_type,
        ..GdkWindowAttr::default()
    }
}

fn create(
    session: &FakeSession,
    parent: Option<&GdkWindow>,
    attributes: &GdkWindowAttr,
) -> Result<GdkWindow, GdkWindowError> {
    let parent = parent.map(|parent| GdkWindowParent::Window(parent.clone()));
    session.run(GdkWindow::new(
        &windows(session),
        parent.as_ref(),
        attributes,
    ))
}

fn override_redirect(fake: &FakeX, window: &GdkWindow) -> bool {
    let id = format!("{:#x}", window.native_window().id());
    fake.tool_ok("xwininfo", &["-all", "-id", &id])
        .contains("Override Redirect State: yes")
}

#[test]
fn new_windows_take_type_class_size_and_hints_from_their_attributes() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = session.display.identity();
    let watch = GdkCursor::new_for_display(
        &display,
        GdkCursorType::from_raw(150).unwrap(),
        &GdkCursorTheme::default(),
    )
    .unwrap();
    let toplevel = create(
        &session,
        None,
        &GdkWindowAttr {
            title: Some("Probe title".to_owned()),
            wmclass: Some(("probe".to_owned(), "Probe".to_owned())),
            event_mask: GdkEventMask::EXPOSURE.union(GdkEventMask::BUTTON_PRESS),
            cursor: Some(watch.clone()),
            type_hint: Some(GdkWindowTypeHint::Utility),
            width: 0,
            height: -4,
            ..attributes(GdkNativeWindowType::Toplevel)
        },
    )
    .unwrap();
    assert_eq!(
        session.run(toplevel.get_window_type()).unwrap(),
        GdkNativeWindowType::Toplevel
    );
    // Sizes below one become one; the position is the requested one.
    let geometry = session.run(toplevel.get_geometry()).unwrap();
    assert_eq!(
        (geometry.x, geometry.y, geometry.width, geometry.height),
        (4.0, 5.0, 1.0, 1.0)
    );
    // GTK: get_events is exactly the attribute mask (0x102 here).
    assert_eq!(
        toplevel.get_events(),
        GdkEventMask::EXPOSURE.union(GdkEventMask::BUTTON_PRESS)
    );
    assert!(
        toplevel
            .get_cursor()
            .unwrap()
            .is_some_and(|got| got.get_cursor_type() == watch.get_cursor_type())
    );
    assert_eq!(
        session.run(toplevel.get_type_hint()).unwrap(),
        GdkWindowTypeHint::Utility
    );
    assert!(xprop(&fake, &toplevel, "WM_NAME").contains("\"Probe title\""));
    assert!(xprop(&fake, &toplevel, "WM_CLASS").contains("\"probe\", \"Probe\""));
    assert!(xprop(&fake, &toplevel, "WM_PROTOCOLS").contains("WM_DELETE_WINDOW"));
    assert!(!override_redirect(&fake, &toplevel));
    assert!(!session.run(toplevel.is_input_only()).unwrap());
    // Children, temporary windows and input-only windows.
    let inner = create(
        &session,
        Some(&toplevel),
        &attributes(GdkNativeWindowType::Child),
    )
    .unwrap();
    assert_eq!(
        session.run(inner.get_window_type()).unwrap(),
        GdkNativeWindowType::Child
    );
    assert!(xprop(&fake, &inner, "WM_PROTOCOLS").contains("not found"));
    let temporary = create(&session, None, &attributes(GdkNativeWindowType::Temporary)).unwrap();
    assert_eq!(
        session.run(temporary.get_window_type()).unwrap(),
        GdkNativeWindowType::Temporary
    );
    assert!(override_redirect(&fake, &temporary), "temporary windows");
    let redirected = create(
        &session,
        None,
        &GdkWindowAttr {
            override_redirect: Some(true),
            ..attributes(GdkNativeWindowType::Toplevel)
        },
    )
    .unwrap();
    assert!(override_redirect(&fake, &redirected));
    // GTK ignores the type of input-only windows: temporary at the root, a child elsewhere.
    let input_only = GdkWindowAttr {
        wclass: GdkWindowWindowClass::InputOnly,
        ..attributes(GdkNativeWindowType::Toplevel)
    };
    let catcher = create(&session, None, &input_only).unwrap();
    assert_eq!(
        session.run(catcher.get_window_type()).unwrap(),
        GdkNativeWindowType::Temporary
    );
    assert!(session.run(catcher.is_input_only()).unwrap());
    let inner_catcher = create(&session, Some(&toplevel), &input_only).unwrap();
    assert_eq!(
        session.run(inner_catcher.get_window_type()).unwrap(),
        GdkNativeWindowType::Child
    );
    assert!(session.run(inner_catcher.is_input_only()).unwrap());
    // Refusals as GTK's g_warning + NULL: toplevels inside windows, foreign windows, destroyed
    // or foreign-display parents.
    assert!(matches!(
        create(
            &session,
            Some(&toplevel),
            &attributes(GdkNativeWindowType::Toplevel)
        ),
        Err(GdkWindowError::WrongWindowType)
    ));
    assert!(matches!(
        create(
            &session,
            Some(&toplevel),
            &attributes(GdkNativeWindowType::Temporary)
        ),
        Err(GdkWindowError::WrongWindowType)
    ));
    assert!(matches!(
        create(&session, None, &attributes(GdkNativeWindowType::Foreign)),
        Err(GdkWindowError::WrongWindowType)
    ));
    let other = FakeSession::open(&fake);
    let stranger = other.toplevel(0, 0, 5, 5);
    assert!(matches!(
        create(
            &session,
            Some(&stranger),
            &attributes(GdkNativeWindowType::Child)
        ),
        Err(GdkWindowError::WrongDisplay)
    ));
    session.run(inner.destroy()).unwrap();
    assert!(matches!(
        create(
            &session,
            Some(&inner),
            &attributes(GdkNativeWindowType::Child)
        ),
        Err(GdkWindowError::Destroyed)
    ));
    // Closing the display ends every window and further creation.
    let registry = windows(&session);
    registry.close();
    assert!(
        session
            .run(GdkWindow::new(
                &registry,
                None,
                &attributes(GdkNativeWindowType::Toplevel)
            ))
            .is_err()
    );
    assert!(session.run(toplevel.get_window_type()).is_err());
    assert!(session.run(catcher.is_input_only()).is_err());
}

#[test]
fn children_are_listed_topmost_first_and_restacked_like_gtk() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let toplevel = shown_toplevel(&session, 0, 0, 60, 50);
    let first = shown_child(&session, &toplevel, (5, 6, 20, 10));
    let second = shown_child(&session, &toplevel, (8, 9, 10, 10));
    let third = shown_child(&session, &toplevel, (12, 2, 10, 10));
    let order = |expected: [&GdkWindow; 3], what: &str| {
        assert_eq!(
            logical_children(&session, &toplevel),
            ids(&expected),
            "{what}"
        );
        let mut bottom_up = ids(&expected);
        bottom_up.reverse();
        assert_eq!(
            server_stack(&session, &toplevel),
            bottom_up,
            "{what} on the server"
        );
    };
    // GTK 3.24.52: C3 C2 C1, raise C1 -> C1 C3 C2, lower C3 -> C1 C2 C3, restack C3 above C2
    // -> C1 C3 C2, restack C1 below everything -> C3 C2 C1.
    order([&third, &second, &first], "creation");
    // Raising the topmost and lowering the bottom window change nothing; leaves have no children.
    session.run(third.raise()).unwrap();
    session.run(first.lower()).unwrap();
    order([&third, &second, &first], "already in place");
    assert!(session.run(first.peek_children()).unwrap().is_empty());
    session.run(first.raise()).unwrap();
    order([&first, &third, &second], "raise");
    session.run(third.lower()).unwrap();
    order([&first, &second, &third], "lower");
    session.run(third.restack(Some(&second), true)).unwrap();
    order([&first, &third, &second], "restack above");
    session.run(first.restack(None, false)).unwrap();
    order([&third, &second, &first], "restack to the bottom");
    session.run(third.restack(Some(&first), false)).unwrap();
    order(
        [&second, &first, &third],
        "restack directly below a sibling",
    );
    // A window is never its own sibling, nor a window of another parent.
    let nephew = shown_child(&session, &first, (0, 0, 2, 2));
    assert!(matches!(
        session.run(first.restack(Some(&first), true)),
        Err(GdkWindowError::WrongWindowType)
    ));
    assert!(matches!(
        session.run(nephew.restack(Some(&second), true)),
        Err(GdkWindowError::WrongWindowType)
    ));
    order([&second, &first, &third], "refusals change nothing");
    // Destroyed children leave the lists; destroyed windows refuse to restack.
    session.run(third.destroy()).unwrap();
    assert_eq!(
        logical_children(&session, &toplevel),
        ids(&[&second, &first])
    );
    assert!(matches!(
        session.run(third.raise()),
        Err(GdkWindowError::Destroyed)
    ));
    assert!(session.run(third.lower()).is_err());
    assert!(session.run(second.restack(Some(&third), true)).is_err());
    assert!(session.run(third.peek_children()).unwrap().is_empty());
}

#[test]
fn user_data_selects_children_bottom_first_and_is_replaced_and_dropped() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let toplevel = session.toplevel(0, 0, 60, 50);
    let first = child(&session, &toplevel, (0, 0, 5, 5));
    let second = child(&session, &toplevel, (5, 0, 5, 5));
    let third = child(&session, &toplevel, (10, 0, 5, 5));
    assert!(first.get_user_data().is_none());
    let owner: Rc<dyn Any> = Rc::new(String::from("owner"));
    second.set_user_data(Some(owner.clone()));
    assert!(
        second
            .get_user_data()
            .is_some_and(|data| Rc::ptr_eq(&data, &owner))
    );
    // GTK prepends while walking the topmost-first list: the result is bottom first.
    let unowned = session
        .run(toplevel.get_children_with_user_data(None))
        .unwrap();
    assert_eq!(
        unowned
            .iter()
            .map(|w| w.native_window().id())
            .collect::<Vec<_>>(),
        ids(&[&first, &third])
    );
    let owned = session
        .run(toplevel.get_children_with_user_data(Some(&owner)))
        .unwrap();
    assert_eq!(
        owned
            .iter()
            .map(|w| w.native_window().id())
            .collect::<Vec<_>>(),
        ids(&[&second])
    );
    let stranger: Rc<dyn Any> = Rc::new(7_u32);
    assert!(
        session
            .run(toplevel.get_children_with_user_data(Some(&stranger)))
            .unwrap()
            .is_empty()
    );
    // Replacing and clearing release the previous data; the window holds one reference.
    assert_eq!(Rc::strong_count(&owner), 2);
    second.set_user_data(Some(stranger.clone()));
    assert_eq!(Rc::strong_count(&owner), 1);
    second.set_user_data(None);
    assert_eq!(Rc::strong_count(&stranger), 1);
    assert_eq!(
        session
            .run(toplevel.get_children_with_user_data(None))
            .unwrap()
            .len(),
        3
    );
    // The data is passed to event filters and still readable after destroy.
    let seen = Rc::new(RefCell::new(None));
    let record = seen.clone();
    first.set_user_data(Some(owner.clone()));
    first.add_filter(move |frame| {
        *record.borrow_mut() = frame.user_data.clone();
        hex_toolkit::gdk_window::GdkWindowFilterResult::Continue
    });
    let expose = X11Event {
        sequence: Some(1),
        synthetic: true,
        kind: X11EventKind::Expose {
            window: first.native_window().id(),
            x: 0,
            y: 0,
            width: 1,
            height: 1,
            remaining: 0,
        },
    };
    first.dispatch_event(expose).unwrap();
    assert!(
        seen.borrow()
            .as_ref()
            .is_some_and(|data| Rc::ptr_eq(data, &owner))
    );
    session.run(toplevel.destroy()).unwrap();
    assert!(first.get_user_data().is_some());
    assert!(
        session
            .run(toplevel.get_children_with_user_data(None))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn parents_toplevels_and_effective_ancestry_follow_the_logical_tree() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let toplevel = session.toplevel(0, 0, 60, 50);
    let inner = child(&session, &toplevel, (5, 5, 30, 30));
    let leaf = child(&session, &inner, (1, 1, 5, 5));
    let root = session.display.get_default_screen().get_root_window().id();
    let parent_of = |window: &GdkWindow| session.run(window.get_parent()).unwrap();
    assert!(matches!(
        parent_of(&toplevel),
        Some(GdkWindowParent::Root(_))
    ));
    assert_eq!(parent_of(&toplevel).unwrap().native_id(), root);
    assert!(
        parent_of(&leaf)
            .and_then(|parent| parent.as_window())
            .is_some_and(|parent| parent.native_window() == inner.native_window())
    );
    let top = |window: &GdkWindow| session.run(window.get_toplevel()).unwrap().native_window();
    assert_eq!(top(&leaf), toplevel.native_window());
    assert_eq!(top(&inner), toplevel.native_window());
    assert_eq!(top(&toplevel), toplevel.native_window());
    // Without offscreen embedding the effective ancestry is the logical one.
    let effective = session.run(leaf.get_effective_parent()).unwrap();
    assert_eq!(effective.unwrap().native_id(), inner.native_window().id());
    assert_eq!(
        session
            .run(leaf.get_effective_toplevel())
            .unwrap()
            .native_window(),
        toplevel.native_window()
    );
    assert_eq!(
        session
            .run(toplevel.get_effective_parent())
            .unwrap()
            .unwrap()
            .native_id(),
        root
    );
    // Destroying the middle window retires the leaf: no parent, itself as toplevel.
    session.run(inner.destroy()).unwrap();
    assert!(leaf.is_destroyed());
    assert!(session.run(leaf.get_parent()).unwrap().is_none());
    assert!(session.run(inner.get_effective_parent()).unwrap().is_none());
    assert_eq!(top(&leaf), leaf.native_window());
    assert_eq!(
        session
            .run(leaf.get_effective_toplevel())
            .unwrap()
            .native_window(),
        leaf.native_window()
    );
    assert!(session.run(toplevel.peek_children()).unwrap().is_empty());
}

#[test]
fn reparenting_moves_windows_and_switches_between_toplevel_and_child() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let toplevel = shown_toplevel(&session, 10, 10, 60, 50);
    let floating = session.toplevel(0, 0, 5, 5);
    session.run(floating.reparent(&toplevel, 3.0, 4.0)).unwrap();
    session.run(session.display.sync()).unwrap();
    assert_eq!(
        session.run(floating.get_window_type()).unwrap(),
        GdkNativeWindowType::Child
    );
    assert_eq!(
        session
            .run(floating.get_toplevel())
            .unwrap()
            .native_window(),
        toplevel.native_window()
    );
    assert_eq!(
        session.run(floating.tree()).unwrap().parent.unwrap().id(),
        toplevel.native_window().id()
    );
    assert_eq!(session.run(floating.get_position()).unwrap(), (3.0, 4.0));
    assert_eq!(
        logical_children(&session, &toplevel),
        ids(&[&floating]),
        "the new child is on top"
    );
    // Back to the root it is a toplevel again, at root coordinates.
    let screen = session.display.get_default_screen();
    session
        .run(floating.reparent_to_root(&screen, 7.0, 8.0))
        .unwrap();
    session.run(session.display.sync()).unwrap();
    assert_eq!(
        session.run(floating.get_window_type()).unwrap(),
        GdkNativeWindowType::Toplevel
    );
    assert!(matches!(
        session.run(floating.get_parent()).unwrap(),
        Some(GdkWindowParent::Root(_))
    ));
    assert!(logical_children(&session, &toplevel).is_empty());
    assert!(xprop(&fake, &floating, "WM_PROTOCOLS").contains("WM_DELETE_WINDOW"));
    // A window created as a child becomes a toplevel at the root (GTK: type 1).
    let inner = child(&session, &toplevel, (1, 1, 5, 5));
    session
        .run(inner.reparent_to_root(&screen, 1.0, 1.0))
        .unwrap();
    assert_eq!(
        session.run(inner.get_window_type()).unwrap(),
        GdkNativeWindowType::Toplevel
    );
    // Refusals: into itself, into a descendant, an input-output window into an input-only one,
    // destroyed windows on either side.
    let grandchild = child(&session, &floating, (0, 0, 2, 2));
    assert!(matches!(
        session.run(floating.reparent(&floating, 0.0, 0.0)),
        Err(GdkWindowError::WrongWindowType)
    ));
    assert!(matches!(
        session.run(floating.reparent(&grandchild, 0.0, 0.0)),
        Err(GdkWindowError::WrongWindowType)
    ));
    let catcher = window_in(
        &session,
        Some(&toplevel),
        GdkWindowWindowClass::InputOnly,
        GdkNativeWindowType::Child,
        (0, 0, 9, 9),
    );
    assert!(matches!(
        session.run(floating.reparent(&catcher, 0.0, 0.0)),
        Err(GdkWindowError::WrongWindowType)
    ));
    session.run(grandchild.destroy()).unwrap();
    assert!(matches!(
        session.run(grandchild.reparent(&toplevel, 0.0, 0.0)),
        Err(GdkWindowError::Destroyed)
    ));
    assert!(matches!(
        session.run(floating.reparent(&grandchild, 0.0, 0.0)),
        Err(GdkWindowError::Destroyed)
    ));
    assert!(session.run(grandchild.get_parent()).unwrap().is_none());
}

#[test]
fn show_hide_show_unraised_and_withdraw_drive_the_map_state() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let toplevel = session.toplevel(0, 0, 60, 50);
    assert!(!session.run(toplevel.is_visible()).unwrap());
    assert_eq!(server_map_state(&fake, &toplevel), "IsUnMapped");
    session.run(toplevel.show()).unwrap();
    session.run(session.display.sync()).unwrap();
    assert!(session.run(toplevel.is_visible()).unwrap());
    assert!(session.run(toplevel.is_viewable()).unwrap());
    assert_eq!(server_map_state(&fake, &toplevel), "IsViewable");
    // Two overlapping children: show_unraised keeps the stacking, show raises (GTK: A B / B A).
    let lower = shown_child(&session, &toplevel, (10, 5, 20, 20));
    let upper = shown_child(&session, &toplevel, (15, 5, 20, 20));
    session.run(lower.hide()).unwrap();
    assert!(!session.run(lower.is_visible()).unwrap());
    session.run(lower.show_unraised()).unwrap();
    assert_eq!(server_stack(&session, &toplevel), ids(&[&lower, &upper]));
    assert_eq!(
        logical_children(&session, &toplevel),
        ids(&[&upper, &lower])
    );
    assert!(session.run(lower.is_visible()).unwrap());
    session.run(lower.hide()).unwrap();
    session.run(lower.show()).unwrap();
    assert_eq!(server_stack(&session, &toplevel), ids(&[&upper, &lower]));
    assert_eq!(
        logical_children(&session, &toplevel),
        ids(&[&lower, &upper])
    );
    // A visible child of a hidden parent is visible but not viewable.
    session.run(toplevel.hide()).unwrap();
    session.run(session.display.sync()).unwrap();
    assert!(session.run(upper.is_visible()).unwrap());
    assert!(!session.run(upper.is_viewable()).unwrap());
    assert_eq!(server_map_state(&fake, &upper), "IsUnviewable");
    // Withdraw unmaps like hide; repeated hides and withdraws are harmless.
    session.run(toplevel.show()).unwrap();
    session.run(upper.withdraw()).unwrap();
    session.run(upper.withdraw()).unwrap();
    session.run(session.display.sync()).unwrap();
    assert!(!session.run(upper.is_visible()).unwrap());
    assert!(!session.run(upper.is_viewable()).unwrap());
    assert_eq!(server_map_state(&fake, &upper), "IsUnMapped");
    session.run(toplevel.withdraw()).unwrap();
    session.run(session.display.sync()).unwrap();
    assert_eq!(server_map_state(&fake, &toplevel), "IsUnMapped");
    assert!(!session.run(toplevel.is_visible()).unwrap());
    // Destroyed windows are invisible and refuse to map.
    session.run(lower.destroy()).unwrap();
    assert!(lower.is_destroyed());
    assert!(!session.run(lower.is_visible()).unwrap());
    assert!(matches!(
        session.run(lower.show()),
        Err(GdkWindowError::Destroyed)
    ));
    assert!(session.run(lower.show_unraised()).is_err());
    assert!(session.run(lower.hide()).is_err());
    assert!(session.run(lower.withdraw()).is_err());
}

#[test]
fn live_windows_are_native_and_input_only_is_a_server_attribute() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let toplevel = session.toplevel(0, 0, 60, 50);
    let inner = child(&session, &toplevel, (0, 0, 9, 9));
    let catcher = window_in(
        &session,
        Some(&toplevel),
        GdkWindowWindowClass::InputOnly,
        GdkNativeWindowType::Child,
        (0, 0, 9, 9),
    );
    for window in [&toplevel, &inner, &catcher] {
        assert!(window.has_native());
        assert!(window.ensure_native().unwrap());
        assert!(window.ensure_native().unwrap(), "idempotent");
    }
    assert!(!session.run(inner.is_input_only()).unwrap());
    assert!(session.run(catcher.is_input_only()).unwrap());
    let id = format!("{:#x}", catcher.native_window().id());
    assert!(
        fake.tool_ok("xwininfo", &["-id", &id])
            .contains("Class: InputOnly")
    );
    // GTK: a destroyed native window still has its native identity, ensure_native refuses.
    session.run(inner.destroy()).unwrap();
    assert!(inner.has_native());
    assert!(matches!(
        inner.ensure_native(),
        Err(GdkWindowError::Destroyed)
    ));
    assert!(session.run(inner.is_input_only()).is_err());
}

#[test]
fn destroy_notify_retires_a_window_destroyed_by_another_client() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let toplevel = session.toplevel(0, 0, 60, 50);
    session
        .run(toplevel.set_events(GdkEventMask::STRUCTURE))
        .unwrap();
    let inner = child(&session, &toplevel, (0, 0, 9, 9));
    let seen = Rc::new(RefCell::new(Vec::new()));
    let record = seen.clone();
    toplevel.connect_event(move |event| record.borrow_mut().push(event.kind.clone()));
    session.run(session.display.sync()).unwrap();
    let id = toplevel.native_window().id();
    fake.tool_ok("xdotool", &["windowclose", &id.to_string()]);
    let destroy = next_raw(
        &session,
        |event| matches!(event.kind, X11EventKind::Destroy { window, .. } if window == id),
    )
    .expect("the server reports the destruction");
    // Synthetic copies and events of other windows are refused and change nothing.
    let mut synthetic = destroy.clone();
    synthetic.synthetic = true;
    assert!(matches!(
        toplevel.destroy_notify(&synthetic),
        Err(GdkWindowError::WrongReply)
    ));
    assert!(matches!(
        inner.destroy_notify(&destroy),
        Err(GdkWindowError::WrongReply)
    ));
    assert!(!toplevel.is_destroyed());
    toplevel.destroy_notify(&destroy).unwrap();
    assert!(toplevel.is_destroyed());
    assert!(inner.is_destroyed(), "the subtree retires with it");
    assert!(
        seen.borrow()
            .iter()
            .any(|kind| matches!(kind, X11EventKind::Destroy { .. }))
    );
    // A second notification and a later destroy are harmless; the window is gone.
    toplevel.destroy_notify(&destroy).unwrap();
    assert!(session.run(toplevel.destroy()).unwrap().is_none());
    assert!(session.run(toplevel.get_geometry()).is_err());
    pump_for(&session, SETTLE);
}

#[test]
fn override_redirect_beep_flush_and_the_inert_configure_calls() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = session.toplevel(0, 0, 20, 20);
    session.run(window.set_override_redirect(true)).unwrap();
    session.run(window.set_override_redirect(true)).unwrap();
    session.run(session.display.sync()).unwrap();
    assert!(override_redirect(&fake, &window), "idempotent");
    // An unmapped child rings the bell and takes the attribute too.
    let inner = child(&session, &window, (0, 0, 5, 5));
    session.run(inner.beep()).unwrap();
    session.run(inner.set_override_redirect(true)).unwrap();
    session.run(session.display.sync()).unwrap();
    assert!(override_redirect(&fake, &inner));
    session.run(window.show()).unwrap();
    session.run(window.set_override_redirect(false)).unwrap();
    session.run(session.display.sync()).unwrap();
    assert!(!override_redirect(&fake, &window));
    // The bell is a real request on the connection.
    let first = session.run(window.beep()).unwrap();
    let second = session.run(window.beep()).unwrap();
    assert_ne!(first, second, "each beep is its own request");
    session.run(session.display.sync()).unwrap();
    // Deprecated no-ops: flush, synchronized configure and static gravities (always FALSE).
    window.flush();
    window.configure_finished();
    window.enable_synchronized_configure();
    window.configure_finished();
    assert!(!window.set_static_gravities(true));
    assert!(!window.set_static_gravities(false));
    assert!(session.run(window.is_visible()).unwrap());
    session.run(window.destroy()).unwrap();
    window.flush();
    window.configure_finished();
    window.enable_synchronized_configure();
    assert!(!window.set_static_gravities(true));
    assert!(matches!(
        session.run(window.beep()),
        Err(GdkWindowError::Destroyed)
    ));
    assert!(session.run(window.set_override_redirect(true)).is_err());
}

#[test]
fn type_hints_are_read_back_from_the_window_type_property() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = session.toplevel(0, 0, 20, 20);
    assert_eq!(
        session.run(window.get_type_hint()).unwrap(),
        GdkWindowTypeHint::Normal,
        "no property"
    );
    session
        .run(window.set_type_hint(GdkWindowTypeHint::Dialog))
        .unwrap();
    assert_eq!(
        session.run(window.get_type_hint()).unwrap(),
        GdkWindowTypeHint::Dialog
    );
    assert!(xprop(&fake, &window, "_NET_WM_WINDOW_TYPE").contains("_NET_WM_WINDOW_TYPE_DIALOG"));
    // GTK reads the server property each time: another client's change is seen.
    let id = window.native_window().id().to_string();
    let set = |value: &str| {
        fake.tool_ok(
            "xprop",
            &[
                "-id",
                &id,
                "-f",
                "_NET_WM_WINDOW_TYPE",
                "32a",
                "-set",
                "_NET_WM_WINDOW_TYPE",
                value,
            ],
        );
    };
    set("_NET_WM_WINDOW_TYPE_DOCK");
    assert_eq!(
        session.run(window.get_type_hint()).unwrap(),
        GdkWindowTypeHint::Dock
    );
    // An unknown type reads as normal.
    set("_HEXTK_UNKNOWN_TYPE");
    assert_eq!(
        session.run(window.get_type_hint()).unwrap(),
        GdkWindowTypeHint::Normal
    );
    for hint in [
        GdkWindowTypeHint::Menu,
        GdkWindowTypeHint::Tooltip,
        GdkWindowTypeHint::Dnd,
        GdkWindowTypeHint::Normal,
    ] {
        session.run(window.set_type_hint(hint)).unwrap();
        assert_eq!(session.run(window.get_type_hint()).unwrap(), hint);
    }
    session.run(window.destroy()).unwrap();
    assert!(matches!(
        session.run(window.get_type_hint()),
        Err(GdkWindowError::Destroyed)
    ));
}

#[test]
fn closing_the_display_ends_every_window_and_its_queries() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let toplevel = shown_toplevel(&session, 0, 0, 40, 40);
    let inner = shown_child(&session, &toplevel, (1, 1, 5, 5));
    assert!(session.run(toplevel.is_visible()).unwrap());
    windows(&session).close();
    // Closed: nothing is visible and every server request refuses.
    assert!(!session.run(toplevel.is_visible()).unwrap());
    assert!(!session.run(inner.is_viewable()).unwrap());
    assert!(session.run(toplevel.get_geometry()).is_err());
    assert!(session.run(toplevel.get_origin()).is_err());
    assert!(session.run(inner.get_parent()).is_err());
    assert!(session.run(toplevel.peek_children()).is_err());
    assert!(session.run(toplevel.show()).is_err());
    assert!(session.run(toplevel.raise()).is_err());
    assert!(session.run(inner.move_window(2.0, 2.0)).is_err());
    assert!(toplevel.ensure_native().is_err());
    assert!(session.run(toplevel.set_events(GdkEventMask::ALL)).is_err());
    assert!(session.run(toplevel.invalidate_rect(None, false)).is_err());
    assert!(
        session
            .run(toplevel.begin_paint_rect(crate::gdk_g06_support::rect((0, 0, 2, 2))))
            .is_err()
    );
    // Destroying after the close is quiet.
    let _ = session.run(inner.destroy());
    let _ = session.run(toplevel.destroy());
}

#[test]
fn withdraw_tells_the_root_with_a_synthetic_unmap() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = shown_toplevel(&session, 0, 0, 30, 30);
    let mut watch = fake.watch_root(&["substructure"]);
    std::thread::sleep(SETTLE);
    session.run(window.withdraw()).unwrap();
    session.run(session.display.sync()).unwrap();
    assert!(
        watch.wait_for("synthetic YES", Duration::from_secs(3)),
        "ICCCM: a synthetic UnmapNotify on the root: {}",
        watch.text()
    );
    let text = watch.text();
    assert!(text.contains("UnmapNotify"), "{text}");
    assert_eq!(server_map_state(&fake, &window), "IsUnMapped");
    assert!(!session.run(window.is_visible()).unwrap());
    // A hide sends only the real unmap.
    session.run(window.show()).unwrap();
    session.run(session.display.sync()).unwrap();
    let mut quiet = fake.watch_root(&["substructure"]);
    std::thread::sleep(SETTLE);
    session.run(window.hide()).unwrap();
    session.run(session.display.sync()).unwrap();
    assert!(quiet.wait_for("UnmapNotify", Duration::from_secs(3)));
    assert!(!quiet.wait_for("synthetic YES", Duration::from_millis(300)));
}

#[test]
fn reparenting_keeps_masks_filters_user_data_and_descendants() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let first = shown_toplevel(&session, 0, 0, 60, 60);
    let second = shown_toplevel(&session, 100, 0, 60, 60);
    let moving = shown_child(&session, &first, (5, 5, 20, 20));
    let grandchild = shown_child(&session, &moving, (2, 2, 4, 4));
    let mask = GdkEventMask::STRUCTURE.union(GdkEventMask::BUTTON_PRESS);
    session.run(moving.set_events(mask)).unwrap();
    let data: Rc<dyn Any> = Rc::new(1_u8);
    moving.set_user_data(Some(data.clone()));
    let filtered = Rc::new(RefCell::new(0));
    let count = filtered.clone();
    moving.add_filter(move |_| {
        *count.borrow_mut() += 1;
        hex_toolkit::gdk_window::GdkWindowFilterResult::Continue
    });
    session.run(moving.reparent(&second, 7.0, 8.0)).unwrap();
    session.run(session.display.sync()).unwrap();
    assert_eq!(moving.get_events(), mask);
    assert!(
        moving
            .get_user_data()
            .is_some_and(|got| Rc::ptr_eq(&got, &data))
    );
    assert_eq!(logical_children(&session, &second), ids(&[&moving]));
    assert!(logical_children(&session, &first).is_empty());
    assert_eq!(
        session
            .run(grandchild.get_toplevel())
            .unwrap()
            .native_window(),
        second.native_window()
    );
    let origin = session.run(grandchild.get_origin()).unwrap();
    assert_eq!((origin.x, origin.y), (109.0, 10.0));
    // The window keeps receiving its events through its filters.
    session.run(moving.resize(21.0, 21.0)).unwrap();
    pump_for(&session, SETTLE);
    assert!(*filtered.borrow() > 0);
    assert_eq!(
        session.run(moving.get_window_type()).unwrap(),
        GdkNativeWindowType::Child
    );
}

#[test]
fn structure_masks_choose_which_windows_report_map_and_configure() {
    use crate::gdk_g03_support::drain_events;
    use hex_toolkit::gdk_event::GdkEventType;
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let toplevel = session.toplevel(100, 100, 200, 100);
    session
        .run(toplevel.set_events(GdkEventMask::STRUCTURE))
        .unwrap();
    let silent = child(&session, &toplevel, (1, 1, 10, 10));
    let watched = child(&session, &toplevel, (1, 1, 10, 10));
    session
        .run(watched.set_events(GdkEventMask::STRUCTURE))
        .unwrap();
    let count =
        |events: &[hex_toolkit::gdk_event::GdkEvent], kind: GdkEventType, window: &GdkWindow| {
            events
                .iter()
                .filter(|event| {
                    event.get_event_type() == kind
                        && event.get_window().is_some_and(|got| {
                            got.native_id() == u64::from(window.native_window().id())
                        })
                })
                .count()
        };
    // V/probes/g06/misc_cs_probe.c (GTK children): only toplevels and children selecting
    // structure report map, unmap and configure; a parent's substructure adds its children.
    session.run(toplevel.show()).unwrap();
    session.run(silent.show()).unwrap();
    session.run(watched.show()).unwrap();
    let events = drain_events(&session, SETTLE);
    assert_eq!(count(&events, GdkEventType::Map, &toplevel), 1);
    assert_eq!(count(&events, GdkEventType::Map, &watched), 1);
    assert_eq!(count(&events, GdkEventType::Map, &silent), 0);
    session.run(silent.hide()).unwrap();
    session.run(watched.hide()).unwrap();
    session
        .run(toplevel.move_resize(110.0, 120.0, 150.0, 90.0))
        .unwrap();
    let events = drain_events(&session, SETTLE);
    assert_eq!(count(&events, GdkEventType::Unmap, &watched), 1);
    assert_eq!(count(&events, GdkEventType::Unmap, &silent), 0);
    let configure = events
        .iter()
        .find(|event| event.get_event_type() == GdkEventType::Configure)
        .expect("the toplevel configure");
    assert_eq!(
        configure.get_window().map(|window| window.native_id()),
        Some(u64::from(toplevel.native_window().id()))
    );
    session
        .run(toplevel.set_events(GdkEventMask::STRUCTURE.union(GdkEventMask::SUBSTRUCTURE)))
        .unwrap();
    session.run(silent.show()).unwrap();
    let events = drain_events(&session, SETTLE);
    assert!(
        count(&events, GdkEventType::Map, &silent) >= 1,
        "through the parent"
    );
    session.run(toplevel.withdraw()).unwrap();
    let events = drain_events(&session, SETTLE);
    assert!(count(&events, GdkEventType::Unmap, &toplevel) >= 1);
}

fn state_changes(session: &FakeSession, window: &GdkWindow) -> Vec<(u32, u32)> {
    use crate::gdk_g03_support::drain_events;
    use hex_toolkit::gdk_event::GdkEventPayload;
    drain_events(session, SETTLE)
        .into_iter()
        .filter(|event| {
            event
                .get_window()
                .is_some_and(|got| got.native_id() == u64::from(window.native_window().id()))
        })
        .filter_map(|event| match event.payload() {
            GdkEventPayload::WindowState {
                changed_mask,
                new_window_state,
            } => Some((*new_window_state, *changed_mask)),
            _ => None,
        })
        .collect()
}

#[test]
fn toplevels_report_withdrawn_and_focused_states_on_show_hide_and_withdraw() {
    use hex_toolkit::gdk_window::{GDK_WINDOW_STATE_FOCUSED, GDK_WINDOW_STATE_WITHDRAWN};
    const SHOWN: (u32, u32) = (
        GDK_WINDOW_STATE_FOCUSED,
        GDK_WINDOW_STATE_FOCUSED | GDK_WINDOW_STATE_WITHDRAWN,
    );
    const HIDDEN: (u32, u32) = (
        GDK_WINDOW_STATE_FOCUSED | GDK_WINDOW_STATE_WITHDRAWN,
        GDK_WINDOW_STATE_WITHDRAWN,
    );
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let toplevel = session.toplevel(0, 0, 50, 50);
    let popup = window_in(
        &session,
        None,
        GdkWindowWindowClass::InputOutput,
        GdkNativeWindowType::Temporary,
        (0, 0, 50, 50),
    );
    let inner = child(&session, &toplevel, (0, 0, 5, 5));
    pump_for(&session, SETTLE);
    for window in [&toplevel, &popup, &inner] {
        assert_eq!(window.get_cached_state_flags(), GDK_WINDOW_STATE_WITHDRAWN);
    }
    // V/probes/g06/state_probe.c without a WM: show sets FOCUSED (no _NET_WM_STATE_FOCUSED
    // support) and clears WITHDRAWN at once with one event; hides set WITHDRAWN again.
    session.run(toplevel.show()).unwrap();
    assert_eq!(toplevel.get_cached_state_flags(), GDK_WINDOW_STATE_FOCUSED);
    assert_eq!(state_changes(&session, &toplevel), [SHOWN]);
    session.run(toplevel.show()).unwrap();
    assert!(
        state_changes(&session, &toplevel).is_empty(),
        "already shown"
    );
    session.run(toplevel.hide()).unwrap();
    assert_eq!(
        toplevel.get_cached_state_flags(),
        GDK_WINDOW_STATE_FOCUSED | GDK_WINDOW_STATE_WITHDRAWN
    );
    assert_eq!(state_changes(&session, &toplevel), [HIDDEN]);
    session.run(toplevel.hide()).unwrap();
    assert!(
        state_changes(&session, &toplevel).is_empty(),
        "already hidden"
    );
    session.run(toplevel.show_unraised()).unwrap();
    assert_eq!(
        state_changes(&session, &toplevel),
        [(GDK_WINDOW_STATE_FOCUSED, GDK_WINDOW_STATE_WITHDRAWN)]
    );
    session.run(toplevel.withdraw()).unwrap();
    assert_eq!(state_changes(&session, &toplevel), [HIDDEN]);
    // Temporary windows behave as toplevels; children change silently.
    session.run(popup.show()).unwrap();
    assert_eq!(state_changes(&session, &popup), [SHOWN]);
    session.run(popup.hide()).unwrap();
    assert_eq!(state_changes(&session, &popup), [HIDDEN]);
    session.run(inner.show()).unwrap();
    assert_eq!(inner.get_cached_state_flags(), 0);
    session.run(inner.hide()).unwrap();
    assert_eq!(inner.get_cached_state_flags(), GDK_WINDOW_STATE_WITHDRAWN);
    assert!(state_changes(&session, &inner).is_empty());
    // A window manager supporting _NET_WM_STATE_FOCUSED owns the focus flag.
    let other = session.toplevel(0, 0, 10, 10);
    session.pose_as_window_manager(&["_NET_WM_STATE_FOCUSED"]);
    session.run(other.show()).unwrap();
    assert_eq!(other.get_cached_state_flags(), 0);
    assert_eq!(
        state_changes(&session, &other),
        [(0, GDK_WINDOW_STATE_WITHDRAWN)]
    );
    // Destroyed windows refuse without an event.
    session.run(other.destroy()).unwrap();
    assert!(session.run(other.hide()).is_err());
    assert!(state_changes(&session, &other).is_empty());
}
