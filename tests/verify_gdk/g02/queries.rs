//! Module: hex_toolkit.tests.verify_gdk.g02.queries
//! Purpose: Prove pointer queries of the default seat on private Xvfb servers: warps and
//! positions, the window under the pointer, button/modifier state, motion history, the last
//! event window and the preconditions GTK asserts (keyboards, ungrabbed slaves, closed displays).
//! Created: 2026-11-21
//! Architecture: The XTEST devices of each test's own Xvfb move the pointer and hold buttons
//! (xdotool, plain key/button commands); native events are pumped through the manager. GTK
//! 3.24.52 results come from V/probes/g02/grab_probe.c on the same kind of server.

use crate::fakes::{FakeSession, FakeX};
use crate::gdk_g02_support::{device_named, device_window, pump_for, pump_until, shown_toplevel};
use hex_toolkit::gdk_device::{GdkDevice, GdkDeviceError, GdkDeviceTimeCoord};
use hex_toolkit::gdk_event::{GDK_BUTTON1_MASK, GdkEventMask};
use std::time::Duration;

const SHIFT_MASK: u32 = 1;
const SCREEN_WIDTH: f64 = 640.0;
const SCREEN_HEIGHT: f64 = 480.0;
const SETTLE: Duration = Duration::from_millis(100);
const XTEST_POINTER: &str = "Virtual core XTEST pointer";

fn core_pointer(session: &FakeSession) -> GdkDevice {
    session
        .display
        .get_default_seat()
        .unwrap()
        .get_pointer()
        .unwrap()
}

#[test]
fn positions_follow_warps_and_the_server_clamps_them_to_the_screen() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let pointer = core_pointer(&session);
    let screen = session.display.get_default_screen().identity();
    pointer.warp(&screen, 33, 44).unwrap();
    let position = pointer.get_position_double().unwrap();
    assert!(position.screen == screen);
    assert_eq!((position.x, position.y), (33.0, 44.0));
    let (at, x, y) = pointer.get_position().unwrap();
    assert!(at == screen);
    assert_eq!((x, y), (33, 44));

    pointer.warp(&screen, -50, -60).unwrap();
    let position = pointer.get_position_double().unwrap();
    assert_eq!((position.x, position.y), (0.0, 0.0), "negative warps clamp");
    pointer.warp(&screen, 5000, 5000).unwrap();
    let position = pointer.get_position_double().unwrap();
    assert_eq!(
        (position.x, position.y),
        (SCREEN_WIDTH - 1.0, SCREEN_HEIGHT - 1.0),
        "warps beyond the screen stop at its last pixel"
    );
    assert_eq!(
        fake.tool_ok("xdotool", &["getmouselocation", "--shell"])
            .lines()
            .take(2)
            .collect::<Vec<_>>(),
        vec!["X=639", "Y=479"],
        "the server agrees"
    );
}

#[test]
fn keyboards_and_ungrabbed_slaves_refuse_pointer_queries() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let seat = session.display.get_default_seat().unwrap();
    let keyboard = seat.get_keyboard().unwrap();
    let window = shown_toplevel(&session, 0, 0, 30, 30);
    let target = device_window(&session, &window);
    let screen = session.display.get_default_screen().identity();
    assert_eq!(
        keyboard.get_position_double().unwrap_err(),
        GdkDeviceError::KeyboardDevice
    );
    assert_eq!(
        keyboard.get_position().unwrap_err(),
        GdkDeviceError::KeyboardDevice
    );
    assert_eq!(
        keyboard.warp(&screen, 1, 1).unwrap_err(),
        GdkDeviceError::KeyboardDevice
    );
    assert!(matches!(
        keyboard.get_window_at_position_double(),
        Err(GdkDeviceError::KeyboardDevice)
    ));
    assert!(matches!(
        keyboard.get_window_at_position(),
        Err(GdkDeviceError::KeyboardDevice)
    ));
    assert_eq!(
        keyboard.get_history(&target, 0, u32::MAX).unwrap_err(),
        GdkDeviceError::KeyboardDevice
    );
    assert_eq!(
        keyboard.get_last_event_window().unwrap_err(),
        GdkDeviceError::KeyboardDevice
    );

    let slave = device_named(&session, XTEST_POINTER).expect("the XTEST slave pointer");
    assert!(matches!(
        slave.get_window_at_position_double(),
        Err(GdkDeviceError::SlaveNotGrabbed)
    ));
    assert_eq!(
        slave.get_state(&target).unwrap_err(),
        GdkDeviceError::SlaveNotGrabbed
    );
}

#[test]
fn the_window_under_the_pointer_is_found_with_window_coordinates() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let pointer = core_pointer(&session);
    let screen = session.display.get_default_screen().identity();
    let window = shown_toplevel(&session, 10, 20, 100, 80);
    pointer.warp(&screen, 50, 60).unwrap();
    let found = pointer
        .get_window_at_position_double()
        .unwrap()
        .expect("the toplevel is under the pointer");
    assert_eq!(found.window, device_window(&session, &window));
    assert_eq!((found.x, found.y), (40.0, 40.0));
    let found = pointer.get_window_at_position().unwrap().unwrap();
    assert_eq!((found.x, found.y), (40, 40));

    pointer.warp(&screen, 600, 400).unwrap();
    assert!(
        pointer.get_window_at_position_double().unwrap().is_none(),
        "the root window is not a toolkit window"
    );
    assert!(pointer.get_window_at_position().unwrap().is_none());
    session.run(window.destroy()).unwrap();
    pointer.warp(&screen, 50, 60).unwrap();
    assert!(
        pointer.get_window_at_position_double().unwrap().is_none(),
        "a destroyed window is no longer found"
    );
}

#[test]
fn state_reports_held_buttons_and_modifiers_in_window_coordinates() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let pointer = core_pointer(&session);
    let screen = session.display.get_default_screen().identity();
    let window = shown_toplevel(&session, 10, 20, 100, 80);
    let target = device_window(&session, &window);
    pointer.warp(&screen, 30, 50).unwrap();
    let idle = pointer.get_state(&target).unwrap();
    assert_eq!(idle.modifiers, 0);
    assert_eq!(idle.axes.len(), pointer.get_n_axes());
    fake.tool_ok("xdotool", &["keydown", "shift"]);
    fake.tool_ok("xdotool", &["mousedown", "1"]);
    let held = pointer.get_state(&target).unwrap();
    assert_eq!(held.modifiers & SHIFT_MASK, SHIFT_MASK);
    assert_eq!(held.modifiers & GDK_BUTTON1_MASK, GDK_BUTTON1_MASK);
    fake.tool_ok("xdotool", &["mouseup", "1"]);
    fake.tool_ok("xdotool", &["keyup", "shift"]);
    let released = pointer.get_state(&target).unwrap();
    assert_eq!(
        released.modifiers, 0,
        "released buttons and keys leave no state"
    );

    let other = FakeSession::open(&fake);
    let foreign = other.toplevel(0, 0, 10, 10);
    assert!(pointer.get_state(&device_window(&other, &foreign)).is_err());
    session.display.close();
    assert!(
        pointer.get_state(&target).is_err(),
        "a closed display answers nothing"
    );
}

#[test]
fn history_of_the_core_pointer_is_bounded_by_its_time_range_and_freed() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let pointer = core_pointer(&session);
    let window = shown_toplevel(&session, 0, 0, 200, 200);
    let target = device_window(&session, &window);
    for (x, y) in [(10, 10), (20, 30), (40, 50)] {
        fake.tool_ok("xdotool", &["mousemove", &x.to_string(), &y.to_string()]);
    }
    let history = pointer.get_history(&target, 0, u32::MAX).unwrap();
    assert!(
        history.is_empty(),
        "GTK's XI2 client pointer keeps no motion history"
    );
    let reversed = pointer.get_history(&target, u32::MAX, 0).unwrap();
    assert!(reversed.is_empty(), "an empty time range has no events");
    GdkDevice::free_history(history);
    GdkDevice::free_history(Vec::<GdkDeviceTimeCoord>::new());
    session.run(window.destroy()).unwrap();
    assert!(
        pointer
            .get_history(&target, 0, u32::MAX)
            .unwrap()
            .is_empty(),
        "a destroyed window has no history"
    );
}

#[test]
fn the_last_event_window_follows_crossings_of_the_pointer() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let pointer = core_pointer(&session);
    let window = shown_toplevel(&session, 10, 10, 60, 60);
    session
        .run(window.set_events(GdkEventMask::ENTER_NOTIFY.union(GdkEventMask::LEAVE_NOTIFY)))
        .unwrap();
    fake.tool_ok("xdotool", &["mousemove", "300", "300"]);
    pump_for(&session, SETTLE);
    assert_eq!(pointer.get_last_event_window().unwrap(), None);
    fake.tool_ok("xdotool", &["mousemove", "30", "30"]);
    let target = device_window(&session, &window);
    assert!(
        pump_until(&session, || pointer.get_last_event_window().unwrap()
            == Some(target.clone())),
        "entering the window records it"
    );
    fake.tool_ok("xdotool", &["mousemove", "300", "300"]);
    assert!(
        pump_until(&session, || pointer
            .get_last_event_window()
            .unwrap()
            .is_none()),
        "leaving to the root clears it"
    );
    session.display.close();
    assert!(pointer.get_last_event_window().is_err());
}

#[test]
fn a_child_window_under_the_pointer_is_found_in_its_own_coordinates() {
    use hex_toolkit::gdk_window::{GdkNativeWindowType, GdkWindowAttr, GdkWindowParent};
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let pointer = core_pointer(&session);
    let screen = session.display.get_default_screen().identity();
    let toplevel = shown_toplevel(&session, 10, 20, 100, 80);
    let windows = hex_toolkit::GdkWindowDisplay::from_native(&session.display).unwrap();
    let attributes = GdkWindowAttr {
        x: Some(20),
        y: Some(10),
        width: 30,
        height: 30,
        window_type: GdkNativeWindowType::Child,
        ..GdkWindowAttr::default()
    };
    let parent = GdkWindowParent::Window(toplevel.clone());
    let child = session
        .run(hex_toolkit::GdkWindow::new(
            &windows,
            Some(&parent),
            &attributes,
        ))
        .unwrap();
    session.run(child.show()).unwrap();
    session.run(session.display.sync()).unwrap();
    pointer.warp(&screen, 35, 35).unwrap();
    let found = pointer.get_window_at_position_double().unwrap().unwrap();
    assert_eq!(
        found.window,
        device_window(&session, &child),
        "the deepest window wins"
    );
    assert_eq!((found.x, found.y), (5.0, 5.0));
    pointer.warp(&screen, 15, 25).unwrap();
    let found = pointer.get_window_at_position().unwrap().unwrap();
    assert_eq!(
        found.window,
        device_window(&session, &toplevel),
        "outside the child"
    );
    assert_eq!((found.x, found.y), (5, 5));
    session.run(child.hide()).unwrap();
    pointer.warp(&screen, 35, 35).unwrap();
    let found = pointer.get_window_at_position().unwrap().unwrap();
    assert_eq!(
        found.window,
        device_window(&session, &toplevel),
        "a hidden child is skipped"
    );
}

#[test]
fn each_master_pointer_keeps_its_own_position() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let screen = session.display.get_default_screen().identity();
    let core = core_pointer(&session);
    fake.tool_ok("xinput", &["create-master", "G02"]);
    assert!(pump_until(&session, || device_named(
        &session,
        "G02 pointer"
    )
    .is_some()));
    let second = device_named(&session, "G02 pointer").unwrap();
    core.warp(&screen, 10, 20).unwrap();
    second.warp(&screen, 300, 200).unwrap();
    let position = second.get_position_double().unwrap();
    assert_eq!((position.x, position.y), (300.0, 200.0));
    assert!(position.screen == screen);
    assert_eq!(
        core.get_position().unwrap().1,
        10,
        "the core pointer did not move"
    );
    let other = FakeSession::open(&fake);
    let foreign = other.display.get_default_screen().identity();
    assert!(
        second.warp(&foreign, 1, 1).is_err(),
        "a screen of another display is refused"
    );
    fake.tool_ok("xinput", &["remove-master", "G02 pointer"]);
    assert!(pump_until(&session, || second.is_retired()));
    assert_eq!(
        second.warp(&screen, 1, 1).unwrap_err(),
        GdkDeviceError::Retired
    );
}

#[test]
fn a_grabbed_slave_answers_pointer_queries_until_it_is_released() {
    use hex_toolkit::gdk_device::{GdkDeviceGrabRequest, GdkGrabOwnership, GdkGrabStatus};
    let fake = FakeX::plain();
    let session = &FakeSession::open(&fake);
    let window = shown_toplevel(session, 0, 0, 200, 200);
    let slave = device_named(session, "Xvfb mouse").expect("Xvfb's mouse slave");
    assert_eq!(
        slave.get_position_double().unwrap_err(),
        GdkDeviceError::SlaveNotGrabbed
    );
    let request = GdkDeviceGrabRequest {
        window: device_window(session, &window),
        ownership: GdkGrabOwnership::None,
        owner_events: false,
        event_mask: 0,
        cursor: None,
        time: hex_toolkit::gdk_desktop::GDK_CURRENT_TIME,
    };
    assert_eq!(slave.grab(&request).unwrap(), GdkGrabStatus::Success);
    assert!(session.display.device_is_grabbed(&slave).unwrap());
    let position = slave
        .get_position_double()
        .expect("a grabbed slave answers");
    assert!(position.x.is_finite() && position.y.is_finite());
    assert!(slave.get_window_at_position_double().is_ok());
    slave
        .ungrab(hex_toolkit::gdk_desktop::GDK_CURRENT_TIME)
        .unwrap();
    pump_for(session, SETTLE);
    assert_eq!(
        slave.get_position_double().unwrap_err(),
        GdkDeviceError::SlaveNotGrabbed
    );
}

#[test]
fn core_crossings_record_the_last_event_window_without_xi2() {
    let fake = FakeX::plain();
    let manager = hex_toolkit::gdk_desktop::GdkNativeDisplayManager::new();
    assert!(manager.program().disable_multidevice());
    let context = hex_toolkit::MainContext::new();
    let timeout = crate::fakes::NATIVE_TIMEOUT;
    let display = context
        .wait_future(manager.open_display(&fake.name(), None, timeout), timeout)
        .expect("opening finishes")
        .expect("the display opens");
    let session = FakeSession {
        manager,
        context,
        display,
    };
    let pointer = core_pointer(&session);
    let window = shown_toplevel(&session, 10, 10, 60, 60);
    session
        .run(window.set_events(GdkEventMask::ENTER_NOTIFY.union(GdkEventMask::LEAVE_NOTIFY)))
        .unwrap();
    fake.tool_ok("xdotool", &["mousemove", "300", "300"]);
    pump_for(&session, SETTLE);
    assert_eq!(pointer.get_last_event_window().unwrap(), None);
    fake.tool_ok("xdotool", &["mousemove", "30", "30"]);
    let target = device_window(&session, &window);
    assert!(
        pump_until(&session, || pointer.get_last_event_window().unwrap()
            == Some(target.clone())),
        "entering the window records it"
    );
    fake.tool_ok("xdotool", &["mousemove", "300", "300"]);
    assert!(
        pump_until(&session, || pointer
            .get_last_event_window()
            .unwrap()
            .is_none()),
        "leaving to the root clears it"
    );
    session.display.close();
    assert!(pointer.get_last_event_window().is_err());
}
