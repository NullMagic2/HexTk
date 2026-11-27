//! Module: hex_toolkit.tests.verify_gdk.fix.displays
//! Purpose: Prove the GdkDisplay edge cases earlier batches left open: ungrabs older than the
//! grab, core-only device lists, pointer queries off GDK windows, display names with a screen
//! suffix, startup identifiers that need escaping, put events and cursor sizes around close.
//! Created: 2026-11-21
//! Architecture: Each test starts its own FakeX; a second session on the same server observes
//! or competes. GTK facts from V/probes/gdk-fix-rest (grab_probe.c, noxi_probe.c core,
//! screen_probe.c, startup_probe.c) against GTK 3.24.52.

use crate::fakes::{FakeSession, FakeX};
use crate::gdk_g02_support::{pump_for, shown_toplevel};
use crate::gdk_g03_support::{drain_events, input_window, next_of_type};
use hex_toolkit::gdk_desktop::{GDK_CURRENT_TIME, GdkNativeDisplayManager};
use hex_toolkit::gdk_device::{GdkDeviceType, GdkGrabStatus, GdkSeatCapabilities, pointer_grab};
use hex_toolkit::gdk_event::{GdkEventMask, GdkEventType};
use hex_toolkit::gdk_window::GdkWindowParent;
use hex_toolkit::x11::{
    X11CoreGrabStatus, X11Event, X11EventKind, X11EventMask, X11FocusTime,
    X11NativeDesktopOperation, X11PeerCoreOperation,
};
use std::time::Duration;

const SIZE: i32 = 60;
const SETTLE: Duration = Duration::from_millis(150);
/// The twenty data bytes of one _NET_STARTUP_INFO client message.
const MESSAGE_BYTES: usize = 20;

/// A server timestamp: the time of the PropertyNotify a title change causes.
fn server_time(session: &FakeSession, window: &hex_toolkit::GdkWindow) -> u32 {
    drain_events(session, SETTLE);
    session.run(window.set_title("time")).unwrap();
    next_of_type(session, GdkEventType::PropertyNotify)
        .expect("the title change is reported")
        .get_time()
}

#[test]
fn ungrabs_older_than_the_grab_keep_it_and_a_destroyed_grab_window_ends_it() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = &session.display;
    let window = input_window(&session, SIZE, GdkEventMask::PROPERTY_CHANGE);
    let time = server_time(&session, &window);
    assert!(time > 1);
    let seat = display.get_default_seat().unwrap();
    let (pointer, keyboard) = (seat.get_pointer().unwrap(), seat.get_keyboard().unwrap());
    let grab = |time| session.run(pointer_grab(&window, false, 0, None, None, time));
    assert_eq!(grab(time).unwrap(), GdkGrabStatus::Success);
    // GTK (grab_probe.c): an ungrab older than the grab changes nothing, on either side.
    session.run(display.pointer_ungrab(time - 1)).unwrap();
    pump_for(&session, SETTLE);
    assert!(display.pointer_is_grabbed().unwrap());
    let other = FakeSession::open(&fake);
    let rival = shown_toplevel(&other, 100, 100, 20, 20);
    let attempt = other.run(pointer_grab(&rival, false, 0, None, None, GDK_CURRENT_TIME));
    assert_eq!(attempt.unwrap(), GdkGrabStatus::AlreadyGrabbed);
    session.run(display.pointer_ungrab(time)).unwrap();
    pump_for(&session, SETTLE);
    assert!(!display.pointer_is_grabbed().unwrap());
    // A keyboard grab is no pointer grab; its older ungrab is ignored too.
    let keyboard_time = X11FocusTime::timestamp(time).unwrap();
    let observed = session
        .run(window.keyboard_grab(false, keyboard_time))
        .unwrap();
    assert_eq!(observed.status, X11CoreGrabStatus::Success);
    assert!(display.device_is_grabbed(&keyboard).unwrap());
    assert!(!display.pointer_is_grabbed().unwrap());
    session.run(display.keyboard_ungrab(time - 1)).unwrap();
    pump_for(&session, SETTLE);
    assert!(display.device_is_grabbed(&keyboard).unwrap());
    session
        .run(display.keyboard_ungrab(GDK_CURRENT_TIME))
        .unwrap();
    pump_for(&session, SETTLE);
    assert!(!display.device_is_grabbed(&keyboard).unwrap());
    // Destroying the grab window ends the grab; a closed display answers no more.
    assert_eq!(grab(GDK_CURRENT_TIME).unwrap(), GdkGrabStatus::Success);
    assert!(display.device_is_grabbed(&pointer).unwrap());
    session.run(window.destroy()).unwrap();
    pump_for(&session, SETTLE);
    assert!(!display.device_is_grabbed(&pointer).unwrap());
    assert!(!display.pointer_is_grabbed().unwrap());
    display.close();
    assert!(display.device_is_grabbed(&pointer).is_err());
    assert!(display.device_is_grabbed(&keyboard).is_err());
}

#[test]
fn a_core_session_lists_only_the_core_pair_and_one_seat() {
    let fake = FakeX::plain();
    let session = FakeSession::open_core(&fake);
    let display = &session.display;
    // GTK with gdk_disable_multidevice (noxi_probe.c core): one seat without slaves,
    // list_devices only the core pointer, the manager the core pair as masters.
    let seats = display.list_seats();
    assert_eq!(seats.len(), 1);
    assert!(seats[0].get_slaves(GdkSeatCapabilities::ALL).is_empty());
    let devices = display.list_devices();
    let names: Vec<String> = devices.iter().map(|device| device.get_name()).collect();
    assert_eq!(names, ["Core Pointer"]);
    let manager = display.get_device_manager();
    let masters: Vec<String> = manager
        .list_devices(GdkDeviceType::Master)
        .iter()
        .map(|device| device.get_name())
        .collect();
    assert_eq!(masters.len(), 2);
    assert!(masters.contains(&"Core Pointer".to_owned()));
    assert!(masters.contains(&"Core Keyboard".to_owned()));
    assert!(manager.list_devices(GdkDeviceType::Slave).is_empty());
    assert!(manager.list_devices(GdkDeviceType::Floating).is_empty());
    // After close the manager is still handed out but owns no live device.
    display.close();
    assert!(display.list_seats().is_empty() && display.list_devices().is_empty());
    let after = display.get_device_manager();
    assert!(
        after
            .list_devices(GdkDeviceType::Master)
            .iter()
            .all(|device| device.get_display() == display.identity())
    );
}

#[test]
fn the_window_at_the_pointer_is_none_over_the_root_or_another_clients_window() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = &session.display;
    let window = shown_toplevel(&session, 0, 0, SIZE, SIZE);
    let other = FakeSession::open(&fake);
    let foreign = shown_toplevel(&other, 200, 200, SIZE, SIZE);
    let at = |x: i16, y: i16| {
        session.run(display.warp_pointer(0, x, y)).unwrap();
        session.run(display.sync()).unwrap();
        session.run(display.get_window_at_pointer()).unwrap()
    };
    let inside = at(10, 12).expect("the pointer is over our window");
    match inside.window {
        GdkWindowParent::Window(found) => {
            assert_eq!(found.native_window().id(), window.native_window().id());
        }
        _ => panic!("a GDK window"),
    }
    assert_eq!((inside.x, inside.y), (10, 12));
    // GTK: NULL over the root window (grab_probe.c) and over windows GDK does not own.
    assert!(at(400, 100).is_none());
    assert!(at(210, 210).is_none());
    drop(foreign);
}

#[test]
fn display_names_keep_a_screen_suffix_and_beeps_fail_once_the_server_is_gone() {
    let mut fake = FakeX::plain();
    let suffixed = format!("{}.0", fake.name());
    let session = FakeSession::open_name(&suffixed);
    let display = &session.display;
    // GTK reports the name it was opened with (screen_probe.c on DISPLAY=:N.0).
    assert_eq!(display.get_name(), suffixed);
    assert_eq!(
        display.get_default_screen().make_display_name(),
        fake.screen_name(0)
    );
    let first = session.run(display.beep()).unwrap();
    let second = session.run(display.beep()).unwrap();
    assert!(
        second.sequence > first.sequence,
        "each beep is its own request"
    );
    assert_eq!(first.opcode, second.opcode);
    session.run(display.sync()).unwrap();
    // The server dies: requests fail instead of hanging or panicking; the name stays.
    drop(std::mem::replace(&mut fake, FakeX::plain()));
    assert!(session.run(display.beep()).is_err() || session.run(display.sync()).is_err());
    assert!(session.run(display.sync()).is_err());
    assert_eq!(display.get_name(), suffixed);
}

/// The startup messages the observer saw: type name and the twenty data bytes.
fn startup_messages(observer: &FakeSession) -> Vec<(String, Vec<u8>)> {
    let begin = observer.atom("_NET_STARTUP_INFO_BEGIN").id();
    let more = observer.atom("_NET_STARTUP_INFO").id();
    let mut seen = Vec::new();
    let deadline = std::time::Instant::now() + SETTLE;
    while std::time::Instant::now() < deadline {
        match observer.run(observer.display.get_event()) {
            Ok(Some(X11Event {
                kind:
                    X11EventKind::ClientMessage {
                        message_type, data, ..
                    },
                ..
            })) if message_type == begin || message_type == more => {
                let name = if message_type == begin {
                    "BEGIN"
                } else {
                    "INFO"
                };
                seen.push((name.to_owned(), data.to_vec()));
            }
            Ok(Some(_)) => {}
            _ => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    seen
}

fn chunk(text: &[u8]) -> Vec<u8> {
    let mut bytes = text.to_vec();
    bytes.resize(MESSAGE_BYTES, 0);
    bytes
}

#[test]
fn startup_identifiers_are_escaped_like_gtk_and_empty_ones_are_still_sent() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let observer = FakeSession::open(&fake);
    let root = observer.display.get_default_screen().get_root_window();
    let events = X11EventMask::from_bits(X11EventMask::PROPERTY_CHANGED.bits()).unwrap();
    observer
        .run(
            observer
                .display
                .native_operation(X11NativeDesktopOperation::PeerCore {
                    window: root,
                    operation: X11PeerCoreOperation::SelectEvents(events),
                }),
        )
        .unwrap();
    observer.run(observer.display.sync()).unwrap();
    let send = |identifier: &str| {
        session
            .run(session.manager.notify_startup_complete_with_id(identifier))
            .unwrap();
        session.run(session.display.sync()).unwrap();
        startup_messages(&observer)
    };
    // startup_probe.c: spaces, quotes and backslashes are escaped; the terminating NUL of a
    // twenty-byte message needs a second, empty message.
    let begin = |text: &[u8]| ("BEGIN".to_owned(), chunk(text));
    let info = |text: &[u8]| ("INFO".to_owned(), chunk(text));
    assert_eq!(
        send("ab cde"),
        [begin(b"remove: ID=\"ab\\ cde\""), info(b"")]
    );
    assert_eq!(send("q\"b\\"), [begin(b"remove: ID=\"q\\\"b\\\\\"")]);
    assert_eq!(send(""), [begin(b"remove: ID=\"\"")]);
    assert_eq!(
        send("café-日"),
        [
            begin(
                "remove: ID=\"café-\u{65e5}"
                    .as_bytes()
                    .split_at(MESSAGE_BYTES)
                    .0
            ),
            info(&[0xa5, b'"'])
        ]
    );
    // Interior NUL cannot be a C string; without a default display nothing can be sent.
    assert!(
        session
            .run(session.manager.notify_startup_complete_with_id("a\0b"))
            .is_err()
    );
    let lonely = GdkNativeDisplayManager::new();
    assert!(
        session
            .run(lonely.notify_startup_complete_with_id("x"))
            .is_err()
    );
}

#[test]
fn display_managers_share_their_displays_and_events_put_before_close_are_not_delivered() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    // gdk_display_manager_get is one manager: every handle sees the same displays.
    let handle = session.manager.get();
    assert_eq!(handle.list_displays().len(), 1);
    assert!(
        handle
            .get_default_display()
            .is_some_and(|default| default.identity() == session.display.identity())
    );
    let fresh = GdkNativeDisplayManager::new().get();
    assert!(fresh.list_displays().is_empty() && fresh.get_default_display().is_none());
    let more = session.open_more(&fake.name());
    assert_eq!(handle.list_displays().len(), 2);
    // After close the cursor size and the event queue are refused; put events are never
    // delivered.
    let display = &session.display;
    assert!(display.get_default_cursor_size().is_ok());
    let root = display.get_default_screen().get_root_window().id();
    let expose = X11Event {
        sequence: Some(0),
        synthetic: true,
        kind: X11EventKind::Expose {
            window: root,
            x: 0,
            y: 0,
            width: 1,
            height: 1,
            remaining: 0,
        },
    };
    display.put_event(expose.clone()).unwrap();
    display.close();
    assert!(display.get_default_cursor_size().is_err());
    assert!(session.run(display.get_event()).is_err());
    assert!(display.put_event(expose).is_err());
    assert!(session.run(display.peek_event()).is_err());
    assert_eq!(handle.list_displays().len(), 1);
    assert!(
        handle
            .get_default_display()
            .is_some_and(|default| default.identity() == more.identity())
    );
}
