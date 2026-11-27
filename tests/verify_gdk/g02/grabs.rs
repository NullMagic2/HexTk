//! Module: hex_toolkit.tests.verify_gdk.g02.grabs
//! Purpose: Prove device, seat and global grabs on private Xvfb servers: grant and refusal
//! statuses, the grab ledger, grab info, ungrab paths and drag sources started from a device.
//! Created: 2026-11-21
//! Architecture: Each test starts its own Xvfb; a second connection to the same server holds
//! competing grabs. Expected statuses follow GTK 3.24.52 as probed (V/probes/g02/grab_probe.c):
//! unmapped windows give NotViewable, a held grab gives AlreadyGrabbed and only pointer grabs
//! count for pointer_is_grabbed.

use crate::fakes::{FakeSession, FakeX};
use crate::gdk_g02_support::{device_window, pump_for, pump_until, shown_toplevel};
use hex_toolkit::gdk_desktop::{GDK_CURRENT_TIME, GdkNativeDesktopError};
use hex_toolkit::gdk_device::{
    GdkDeviceError, GdkDeviceGrabRequest, GdkGrabOwnership, GdkGrabStatus, GdkSeatCapabilities,
    GdkSeatGrabError, GdkSeatGrabPrepare, pointer_grab,
};
use hex_toolkit::gdk_drag::{GdkDragContext, GdkDragError};
use hex_toolkit::gdk_event::GdkEventMask;
use hex_toolkit::gdk_values::GdkAtomTable;
use hex_toolkit::x11::{X11CoreGrabStatus, X11FocusTime};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const SETTLE: Duration = Duration::from_millis(100);

fn request(
    session: &FakeSession,
    window: &hex_toolkit::GdkWindow,
    owner_events: bool,
) -> GdkDeviceGrabRequest {
    GdkDeviceGrabRequest {
        window: device_window(session, window),
        ownership: GdkGrabOwnership::None,
        owner_events,
        event_mask: GdkEventMask::POINTER_MOTION.bits(),
        cursor: None,
        time: GDK_CURRENT_TIME,
    }
}

#[test]
fn device_grab_needs_a_viewable_window_and_ungrab_clears_the_ledger() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = &session.display;
    let seat = display.get_default_seat().unwrap();
    let pointer = seat.get_pointer().unwrap();
    let hidden = session.toplevel(10, 20, 100, 80);
    assert_eq!(
        pointer.grab(&request(&session, &hidden, true)).unwrap(),
        GdkGrabStatus::NotViewable,
        "an unmapped window cannot be grabbed"
    );
    assert!(!display.device_is_grabbed(&pointer).unwrap());
    assert_eq!(pointer.grab_info_libgtk_only().unwrap(), None);

    let window = shown_toplevel(&session, 10, 20, 100, 80);
    assert_eq!(
        pointer.grab(&request(&session, &window, true)).unwrap(),
        GdkGrabStatus::Success
    );
    assert!(display.device_is_grabbed(&pointer).unwrap());
    assert!(display.pointer_is_grabbed().unwrap());
    let info = pointer.grab_info_libgtk_only().unwrap().expect("grab info");
    assert_eq!(info.window, device_window(&session, &window));
    assert!(info.owner_events, "grab info keeps owner_events");

    pointer.ungrab(GDK_CURRENT_TIME).unwrap();
    pump_for(&session, SETTLE);
    assert!(!display.device_is_grabbed(&pointer).unwrap());
    assert!(!display.pointer_is_grabbed().unwrap());
    assert_eq!(pointer.grab_info_libgtk_only().unwrap(), None);
    pointer
        .ungrab(GDK_CURRENT_TIME)
        .expect("ungrabbing an ungrabbed device is harmless");

    let other = FakeSession::open(&fake);
    let foreign = other.toplevel(0, 0, 10, 10);
    let foreign_request = GdkDeviceGrabRequest {
        window: device_window(&other, &foreign),
        ..request(&session, &window, false)
    };
    assert!(
        matches!(
            pointer.grab(&foreign_request),
            Err(GdkDeviceError::Desktop(_))
        ),
        "a window of another display is refused"
    );
    assert!(!display.device_is_grabbed(&pointer).unwrap());
}

#[test]
fn a_grab_held_by_another_client_reports_already_grabbed_until_released() {
    let fake = FakeX::plain();
    let holder = FakeSession::open(&fake);
    let session = FakeSession::open(&fake);
    let held = shown_toplevel(&holder, 0, 0, 50, 50);
    let window = shown_toplevel(&session, 100, 100, 50, 50);
    let holder_pointer = holder
        .display
        .get_default_seat()
        .unwrap()
        .get_pointer()
        .unwrap();
    let pointer = session
        .display
        .get_default_seat()
        .unwrap()
        .get_pointer()
        .unwrap();
    assert_eq!(
        holder_pointer
            .grab(&request(&holder, &held, false))
            .unwrap(),
        GdkGrabStatus::Success
    );
    assert_eq!(
        pointer.grab(&request(&session, &window, false)).unwrap(),
        GdkGrabStatus::AlreadyGrabbed
    );
    assert!(
        !session.display.device_is_grabbed(&pointer).unwrap(),
        "a refused grab leaves the ledger ungrabbed"
    );
    assert_eq!(pointer.grab_info_libgtk_only().unwrap(), None);
    holder_pointer.ungrab(GDK_CURRENT_TIME).unwrap();
    holder.run(holder.display.sync()).unwrap();
    assert_eq!(
        pointer.grab(&request(&session, &window, false)).unwrap(),
        GdkGrabStatus::Success
    );
    let info = pointer.grab_info_libgtk_only().unwrap().unwrap();
    assert!(!info.owner_events);
    pointer.ungrab(GDK_CURRENT_TIME).unwrap();
}

#[test]
fn grabs_and_grab_info_refuse_a_closed_display() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = shown_toplevel(&session, 0, 0, 40, 40);
    let pointer = session
        .display
        .get_default_seat()
        .unwrap()
        .get_pointer()
        .unwrap();
    let keyboard = session
        .display
        .get_default_seat()
        .unwrap()
        .get_keyboard()
        .unwrap();
    let grab = request(&session, &window, false);
    assert_eq!(pointer.grab(&grab).unwrap(), GdkGrabStatus::Success);
    session.display.close();
    assert!(
        pointer.grab(&grab).is_err(),
        "a closed display grabs nothing"
    );
    assert!(pointer.ungrab(GDK_CURRENT_TIME).is_err());
    assert!(keyboard.grab_info_libgtk_only().is_err());
    assert!(pointer.grab_info_libgtk_only().is_err());
    assert!(matches!(
        session.display.device_is_grabbed(&pointer),
        Err(GdkNativeDesktopError::Desktop(_))
    ));
    assert!(session.display.pointer_is_grabbed().is_err());
}

#[test]
fn hiding_the_grab_window_ends_the_grab() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = shown_toplevel(&session, 0, 0, 40, 40);
    let pointer = session
        .display
        .get_default_seat()
        .unwrap()
        .get_pointer()
        .unwrap();
    assert_eq!(
        pointer.grab(&request(&session, &window, false)).unwrap(),
        GdkGrabStatus::Success
    );
    session.run(window.hide()).unwrap();
    assert!(
        pump_until(&session, || !session
            .display
            .device_is_grabbed(&pointer)
            .unwrap()),
        "X ends a grab whose window becomes unviewable"
    );
    assert_eq!(pointer.grab_info_libgtk_only().unwrap(), None);
    session.run(window.destroy()).unwrap();
    assert_eq!(
        pointer.grab(&request(&session, &window, false)).unwrap(),
        GdkGrabStatus::NotViewable,
        "a destroyed window is not viewable"
    );
}

#[test]
fn seat_grab_takes_pointer_and_keyboard_and_seat_ungrab_releases_both() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = &session.display;
    let seat = display.get_default_seat().unwrap();
    let (pointer, keyboard) = (seat.get_pointer().unwrap(), seat.get_keyboard().unwrap());
    let window = shown_toplevel(&session, 0, 0, 60, 60);
    let status = session
        .run(seat.grab(&window, GdkSeatCapabilities::ALL, true, None, None, None))
        .unwrap();
    assert_eq!(status, GdkGrabStatus::Success);
    assert!(display.device_is_grabbed(&pointer).unwrap());
    assert!(display.device_is_grabbed(&keyboard).unwrap());
    assert!(
        keyboard
            .grab_info_libgtk_only()
            .unwrap()
            .unwrap()
            .owner_events
    );
    session.run(seat.ungrab()).unwrap();
    pump_for(&session, SETTLE);
    assert!(!display.device_is_grabbed(&pointer).unwrap());
    assert!(!display.device_is_grabbed(&keyboard).unwrap());
    session
        .run(seat.ungrab())
        .expect("a second seat ungrab is harmless");

    let status = session
        .run(seat.grab(
            &window,
            GdkSeatCapabilities::KEYBOARD,
            false,
            None,
            None,
            None,
        ))
        .unwrap();
    assert_eq!(status, GdkGrabStatus::Success);
    assert!(
        !display.device_is_grabbed(&pointer).unwrap(),
        "keyboard capability only"
    );
    assert!(display.device_is_grabbed(&keyboard).unwrap());
    session.run(seat.ungrab()).unwrap();
    assert!(matches!(
        session.run(seat.grab(&window, GdkSeatCapabilities::NONE, false, None, None, None)),
        Err(GdkSeatGrabError::InvalidCapabilities)
    ));
}

#[test]
fn seat_grab_prepare_maps_the_window_and_a_refusal_hides_it_again() {
    let fake = FakeX::plain();
    let holder = FakeSession::open(&fake);
    let session = FakeSession::open(&fake);
    let seat = session.display.get_default_seat().unwrap();
    let hidden = session.toplevel(5, 5, 30, 30);
    let calls = Rc::new(Cell::new(0));
    let prepared = calls.clone();
    let prepare: Rc<GdkSeatGrabPrepare> = Rc::new(move |_, window| {
        prepared.set(prepared.get() + 1);
        let window = window.clone();
        Box::pin(async move {
            window.show().await?;
            Ok(())
        })
    });
    let status = session
        .run(seat.grab(
            &hidden,
            GdkSeatCapabilities::POINTER,
            false,
            None,
            None,
            Some(prepare.clone()),
        ))
        .unwrap();
    assert_eq!(
        status,
        GdkGrabStatus::Success,
        "prepare maps the window first"
    );
    assert_eq!(calls.get(), 1);
    assert!(session.run(hidden.is_visible()).unwrap());
    session.run(seat.ungrab()).unwrap();
    session.run(hidden.hide()).unwrap();

    let held = shown_toplevel(&holder, 0, 0, 20, 20);
    let holder_seat = holder.display.get_default_seat().unwrap();
    assert_eq!(
        holder
            .run(holder_seat.grab(&held, GdkSeatCapabilities::ALL, false, None, None, None))
            .unwrap(),
        GdkGrabStatus::Success
    );
    let status = session
        .run(seat.grab(
            &hidden,
            GdkSeatCapabilities::ALL,
            false,
            None,
            None,
            Some(prepare),
        ))
        .unwrap();
    assert_eq!(status, GdkGrabStatus::AlreadyGrabbed);
    assert_eq!(calls.get(), 2);
    assert!(
        !session.run(hidden.is_visible()).unwrap(),
        "a window that was hidden before the grab is hidden again"
    );
    let pointer = seat.get_pointer().unwrap();
    assert!(!session.display.device_is_grabbed(&pointer).unwrap());
    holder.run(holder_seat.ungrab()).unwrap();
}

#[test]
fn seat_grab_and_ungrab_refuse_a_closed_display() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let seat = session.display.get_default_seat().unwrap();
    let window = shown_toplevel(&session, 0, 0, 20, 20);
    session.display.close();
    let result = session.run(seat.grab(&window, GdkSeatCapabilities::ALL, false, None, None, None));
    assert!(
        !matches!(result, Ok(GdkGrabStatus::Success)),
        "a closed display grants no grab: {result:?}"
    );
    assert!(session.run(seat.ungrab()).is_err());
}

#[test]
fn pointer_grab_grabs_every_seat_pointer_and_pointer_ungrab_releases_it() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = &session.display;
    let hidden = session.toplevel(0, 0, 30, 30);
    let status = session
        .run(pointer_grab(
            &hidden,
            false,
            0,
            None,
            None,
            GDK_CURRENT_TIME,
        ))
        .unwrap();
    assert_eq!(status, GdkGrabStatus::NotViewable);
    assert!(!session.manager.pointer_is_grabbed().unwrap());

    let window = shown_toplevel(&session, 0, 0, 30, 30);
    let gone = session.toplevel(50, 50, 10, 10);
    session.run(gone.destroy()).unwrap();
    let status = session
        .run(pointer_grab(
            &window,
            true,
            GdkEventMask::BUTTON_PRESS.bits(),
            Some(&gone),
            None,
            GDK_CURRENT_TIME,
        ))
        .unwrap();
    assert_eq!(
        status,
        GdkGrabStatus::Success,
        "a destroyed confine window is dropped"
    );
    assert!(display.pointer_is_grabbed().unwrap());
    assert!(session.manager.pointer_is_grabbed().unwrap());
    let pointer = display.get_default_seat().unwrap().get_pointer().unwrap();
    assert!(
        pointer
            .grab_info_libgtk_only()
            .unwrap()
            .unwrap()
            .owner_events
    );

    session
        .run(display.pointer_ungrab(GDK_CURRENT_TIME))
        .unwrap();
    pump_for(&session, SETTLE);
    assert!(!display.pointer_is_grabbed().unwrap());
    assert!(!session.manager.pointer_is_grabbed().unwrap());

    let status = session
        .run(pointer_grab(
            &window,
            false,
            0,
            None,
            None,
            GDK_CURRENT_TIME,
        ))
        .unwrap();
    assert_eq!(status, GdkGrabStatus::Success);
    session
        .run(session.manager.pointer_ungrab(GDK_CURRENT_TIME))
        .unwrap();
    pump_for(&session, SETTLE);
    assert!(!session.manager.pointer_is_grabbed().unwrap());

    let other = FakeSession::open(&fake);
    let foreign = other.toplevel(0, 0, 10, 10);
    assert!(
        session
            .run(pointer_grab(
                &window,
                false,
                0,
                Some(&foreign),
                None,
                GDK_CURRENT_TIME
            ))
            .is_err(),
        "a confine window of another display is refused"
    );
}

#[test]
fn keyboard_grab_counts_for_the_keyboard_only_and_keyboard_ungrab_releases_it() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = &session.display;
    let seat = display.get_default_seat().unwrap();
    let keyboard = seat.get_keyboard().unwrap();
    let hidden = session.toplevel(0, 0, 30, 30);
    let observed = session
        .run(hidden.keyboard_grab(false, X11FocusTime::current_time()))
        .unwrap();
    assert_eq!(observed.status, X11CoreGrabStatus::NotViewable);
    assert!(!observed.pointer);
    assert!(!display.device_is_grabbed(&keyboard).unwrap());

    let window = shown_toplevel(&session, 0, 0, 30, 30);
    let observed = session
        .run(window.keyboard_grab(true, X11FocusTime::current_time()))
        .unwrap();
    assert_eq!(observed.status, X11CoreGrabStatus::Success);
    assert_eq!(observed.window, window.native_window());
    assert!(display.device_is_grabbed(&keyboard).unwrap());
    assert!(
        !display.pointer_is_grabbed().unwrap(),
        "a keyboard grab is not a pointer grab"
    );
    assert!(!session.manager.pointer_is_grabbed().unwrap());
    let info = keyboard.grab_info_libgtk_only().unwrap().unwrap();
    assert!(info.owner_events);

    session
        .run(display.keyboard_ungrab(GDK_CURRENT_TIME))
        .unwrap();
    pump_for(&session, SETTLE);
    assert!(!display.device_is_grabbed(&keyboard).unwrap());
    let observed = session
        .run(window.keyboard_grab(false, X11FocusTime::current_time()))
        .unwrap();
    assert_eq!(observed.status, X11CoreGrabStatus::Success);
    session
        .run(session.manager.keyboard_ungrab(GDK_CURRENT_TIME))
        .unwrap();
    pump_for(&session, SETTLE);
    assert!(!display.device_is_grabbed(&keyboard).unwrap());

    session.run(window.destroy()).unwrap();
    assert!(
        session
            .run(window.keyboard_grab(false, X11FocusTime::current_time()))
            .is_err(),
        "a destroyed window refuses the grab"
    );
    display.close();
    assert!(
        session
            .run(display.keyboard_ungrab(GDK_CURRENT_TIME))
            .is_err()
    );
    assert!(
        session
            .run(display.pointer_ungrab(GDK_CURRENT_TIME))
            .is_err()
    );
}

#[test]
fn global_grab_queries_without_a_default_display_report_nothing() {
    let manager = hex_toolkit::gdk_desktop::GdkNativeDisplayManager::new();
    assert!(
        !manager.pointer_is_grabbed().unwrap(),
        "no display, no grab"
    );
    let context = hex_toolkit::MainContext::new();
    let timeout = crate::fakes::NATIVE_TIMEOUT;
    let pointer = context.wait_future(manager.pointer_ungrab(GDK_CURRENT_TIME), timeout);
    assert!(pointer.expect("finishes in time").is_err());
    let keyboard = context.wait_future(manager.keyboard_ungrab(GDK_CURRENT_TIME), timeout);
    assert!(keyboard.expect("finishes in time").is_err());

    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = shown_toplevel(&session, 0, 0, 20, 20);
    assert_eq!(
        session
            .run(pointer_grab(
                &window,
                false,
                0,
                None,
                None,
                GDK_CURRENT_TIME
            ))
            .unwrap(),
        GdkGrabStatus::Success
    );
    assert!(session.manager.pointer_is_grabbed().unwrap());
    session.display.close();
    assert!(
        !session.manager.pointer_is_grabbed().unwrap(),
        "a closed display is no longer the default"
    );
}

#[test]
fn a_drag_begun_for_a_device_starts_at_that_device_with_the_given_targets() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = &session.display;
    let pointer = display.get_default_seat().unwrap().get_pointer().unwrap();
    let window = shown_toplevel(&session, 0, 0, 80, 80);
    let screen = display.get_default_screen().identity();
    pointer.warp(&screen, 25, 35).unwrap();
    let mut atoms = GdkAtomTable::new();
    let targets = vec![
        atoms.intern("text/plain", false).unwrap(),
        atoms.intern("STRING", false).unwrap(),
    ];
    let context = session
        .run(GdkDragContext::begin_native_for_device(
            &window,
            &pointer,
            targets.clone(),
            None,
        ))
        .unwrap();
    assert!(context.get_device() == pointer);
    assert_eq!(
        context.get_source_window().native_window(),
        window.native_window()
    );
    assert_eq!(context.list_targets(), targets);
    assert_eq!(context.get_selected_action(), None);
    assert!(
        context.get_drag_window().is_some(),
        "the source gets its own icon window"
    );
    let empty = session
        .run(GdkDragContext::begin_native_for_device(
            &window,
            &pointer,
            Vec::new(),
            None,
        ))
        .unwrap();
    assert!(
        empty.list_targets().is_empty(),
        "an empty target list is accepted"
    );
    drop(context);
    drop(empty);

    let other = FakeSession::open(&fake);
    let foreign = other
        .display
        .get_default_seat()
        .unwrap()
        .get_pointer()
        .unwrap();
    assert!(matches!(
        session.run(GdkDragContext::begin_native_for_device(
            &window,
            &foreign,
            Vec::new(),
            None
        )),
        Err(GdkDragError::DisplayMismatch)
    ));
    let keyboard = display.get_default_seat().unwrap().get_keyboard().unwrap();
    assert!(
        session
            .run(GdkDragContext::begin_native_for_device(
                &window,
                &keyboard,
                Vec::new(),
                None
            ))
            .is_err(),
        "a keyboard has no position to start from"
    );
    session.run(window.destroy()).unwrap();
    assert!(
        session
            .run(GdkDragContext::begin_native_for_device(
                &window,
                &pointer,
                Vec::new(),
                None
            ))
            .is_err(),
        "a destroyed source window starts no drag"
    );
}

#[test]
fn device_grabs_take_a_cursor_of_the_same_display_and_keyboards_grab_alone() {
    use hex_toolkit::gdk_desktop::{GdkCursor, GdkCursorTheme, GdkCursorType};
    const WATCH: i32 = 150;
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = &session.display;
    let seat = display.get_default_seat().unwrap();
    let (pointer, keyboard) = (seat.get_pointer().unwrap(), seat.get_keyboard().unwrap());
    let window = shown_toplevel(&session, 0, 0, 50, 50);
    let theme = GdkCursorTheme::default();
    let watch = GdkCursor::new_for_display(
        &display.identity(),
        GdkCursorType::from_raw(WATCH).unwrap(),
        &theme,
    )
    .unwrap();
    let with_cursor = GdkDeviceGrabRequest {
        cursor: Some(watch),
        ..request(&session, &window, false)
    };
    assert_eq!(pointer.grab(&with_cursor).unwrap(), GdkGrabStatus::Success);
    assert!(display.device_is_grabbed(&pointer).unwrap());
    pointer.ungrab(GDK_CURRENT_TIME).unwrap();
    let other = FakeSession::open(&fake);
    let foreign =
        GdkCursor::new_for_display(&other.display.identity(), GdkCursorType::BLANK, &theme)
            .unwrap();
    let foreign_cursor = GdkDeviceGrabRequest {
        cursor: Some(foreign.clone()),
        ..request(&session, &window, false)
    };
    assert!(
        pointer.grab(&foreign_cursor).is_err(),
        "a cursor of another display is refused"
    );
    assert!(!display.device_is_grabbed(&pointer).unwrap());
    assert!(
        session
            .run(pointer_grab(
                &window,
                false,
                0,
                None,
                Some(&foreign),
                GDK_CURRENT_TIME
            ))
            .is_err()
    );

    assert_eq!(
        keyboard.grab(&request(&session, &window, true)).unwrap(),
        GdkGrabStatus::Success
    );
    assert!(display.device_is_grabbed(&keyboard).unwrap());
    assert!(
        !display.device_is_grabbed(&pointer).unwrap(),
        "only the keyboard is grabbed"
    );
    assert!(!display.pointer_is_grabbed().unwrap());
    keyboard.ungrab(GDK_CURRENT_TIME).unwrap();
    pump_for(&session, SETTLE);
    assert!(!display.device_is_grabbed(&keyboard).unwrap());
}

#[test]
fn a_keyboard_grab_held_by_another_client_refuses_the_next_one() {
    let fake = FakeX::plain();
    let holder = FakeSession::open(&fake);
    let session = FakeSession::open(&fake);
    let held = shown_toplevel(&holder, 0, 0, 20, 20);
    let window = shown_toplevel(&session, 40, 40, 20, 20);
    let observed = holder
        .run(held.keyboard_grab(false, X11FocusTime::current_time()))
        .unwrap();
    assert_eq!(observed.status, X11CoreGrabStatus::Success);
    let observed = session
        .run(window.keyboard_grab(false, X11FocusTime::current_time()))
        .unwrap();
    assert_eq!(observed.status, X11CoreGrabStatus::AlreadyGrabbed);
    let keyboard = session
        .display
        .get_default_seat()
        .unwrap()
        .get_keyboard()
        .unwrap();
    assert!(
        !session.display.device_is_grabbed(&keyboard).unwrap(),
        "a refusal records nothing"
    );
    holder
        .run(holder.display.keyboard_ungrab(GDK_CURRENT_TIME))
        .unwrap();
    holder.run(holder.display.sync()).unwrap();
    let observed = session
        .run(window.keyboard_grab(false, X11FocusTime::current_time()))
        .unwrap();
    assert_eq!(observed.status, X11CoreGrabStatus::Success);
    session
        .run(session.display.keyboard_ungrab(GDK_CURRENT_TIME))
        .unwrap();
}

#[test]
fn pointer_grab_and_the_global_ungrabs_cover_every_seat() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = &session.display;
    fake.tool_ok("xinput", &["create-master", "G02"]);
    assert!(pump_until(&session, || display.list_seats().len() == 2));
    let pointers: Vec<_> = display
        .list_seats()
        .iter()
        .map(|seat| seat.get_pointer().unwrap())
        .collect();
    let keyboards: Vec<_> = display
        .list_seats()
        .iter()
        .map(|seat| seat.get_keyboard().unwrap())
        .collect();
    let window = shown_toplevel(&session, 0, 0, 60, 60);
    let status = session
        .run(pointer_grab(
            &window,
            false,
            GdkEventMask::BUTTON_PRESS.bits(),
            None,
            None,
            GDK_CURRENT_TIME,
        ))
        .unwrap();
    assert_eq!(status, GdkGrabStatus::Success);
    for pointer in &pointers {
        assert!(
            display.device_is_grabbed(pointer).unwrap(),
            "{} is grabbed",
            pointer.get_name()
        );
    }
    session
        .run(display.pointer_ungrab(GDK_CURRENT_TIME))
        .unwrap();
    pump_for(&session, SETTLE);
    assert!(
        pointers
            .iter()
            .all(|pointer| !display.device_is_grabbed(pointer).unwrap())
    );
    for seat in display.list_seats() {
        let status = session
            .run(seat.grab(
                &window,
                GdkSeatCapabilities::KEYBOARD,
                false,
                None,
                None,
                None,
            ))
            .unwrap();
        assert_eq!(status, GdkGrabStatus::Success);
    }
    assert!(
        keyboards
            .iter()
            .all(|keyboard| display.device_is_grabbed(keyboard).unwrap())
    );
    session
        .run(display.keyboard_ungrab(GDK_CURRENT_TIME))
        .unwrap();
    pump_for(&session, SETTLE);
    assert!(
        keyboards
            .iter()
            .all(|keyboard| !display.device_is_grabbed(keyboard).unwrap())
    );
}
