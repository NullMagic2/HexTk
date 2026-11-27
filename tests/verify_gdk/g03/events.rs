//! Module: hex_toolkit.tests.verify_gdk.g03.events
//! Purpose: Prove GdkEvent objects made from real XTEST input on fake servers: accessors after
//! the window, devices and display are gone, the device/screen/tool setters with their display
//! checks, the display event queue (put, peek, get, handler) and gdk_event_get/events_pending,
//! motion hints with request_motions, and distance/angle/center between two real presses.
//! Created: 2026-11-21
//! Architecture: Each test opens its own FakeX and FakeSession; xdotool moves and clicks the
//! XTEST pointer and types keys; translated events come from the manager (g03 support). GTK
//! facts are those of gdkevents.c in 3.24.52 (copy keeps devices, seat and tool, appends on put).

use crate::fakes::{FakeSession, FakeX};
use crate::gdk_g02_support::{PUMP_WAIT, pump_for};
use crate::gdk_g03_support::{
    click_at, drain_events, input_window, move_to, next_event, next_of_type, press_key,
};
use hex_toolkit::accelerator::ACCEL_LOCK;
use hex_toolkit::gdk_device::{
    GdkAxisFlags, GdkAxisUse, GdkDeviceTool, GdkDeviceToolProperties, GdkDeviceToolType,
    GdkDeviceType,
};
use hex_toolkit::gdk_event::{
    GdkEvent, GdkEventError, GdkEventHandler, GdkEventMask, GdkEventPayload, GdkEventPoint,
    GdkEventType, GdkScrollDirection,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

const WINDOW_SIZE: i32 = 200;
const PRIMARY: u32 = 1;
const SECONDARY: u32 = 3;
const SCROLL_UP: u32 = 4;
const SCROLL_DOWN: u32 = 5;
const KEYVAL_A: u32 = 0x61;
const KEYVAL_SHIFTED_A: u32 = 0x41;
const KEYCODE_A: u16 = 38;
const SETTLE: Duration = Duration::from_millis(150);

fn pointer_mask() -> GdkEventMask {
    GdkEventMask::BUTTON_PRESS
        .union(GdkEventMask::BUTTON_RELEASE)
        .union(GdkEventMask::SCROLL)
        .union(GdkEventMask::KEY_PRESS)
        .union(GdkEventMask::KEY_RELEASE)
}

fn press_with(session: &FakeSession, button: u32) -> Option<GdkEvent> {
    next_event(session, |event| {
        event.get_event_type() == GdkEventType::ButtonPress && event.get_button() == Some(button)
    })
}

fn tool(serial: u64) -> GdkDeviceTool {
    GdkDeviceTool::new(GdkDeviceToolProperties {
        serial,
        hardware_id: 0,
        tool_type: GdkDeviceToolType::Pen,
        axes: GdkAxisFlags::from_bits(0).unwrap(),
    })
}

#[test]
fn a_real_button_press_outlives_its_window_devices_and_display() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = input_window(&session, WINDOW_SIZE, pointer_mask());
    click_at(&fake, 30, 40, SECONDARY);
    let press = press_with(&session, SECONDARY).expect("the press arrives");
    let pointer = session
        .display
        .get_default_seat()
        .unwrap()
        .get_pointer()
        .unwrap();
    let screen = session.display.get_default_screen().identity();
    let check = |event: &GdkEvent, label: &str| {
        assert_eq!(event.get_event_type(), GdkEventType::ButtonPress, "{label}");
        assert_eq!(event.get_button(), Some(SECONDARY));
        assert_eq!(event.get_click_count(), Some(1));
        assert_eq!(event.get_coords(), Some(GdkEventPoint { x: 30.0, y: 40.0 }));
        assert_eq!(
            event.get_root_coords(),
            Some(GdkEventPoint { x: 30.0, y: 40.0 })
        );
        assert_eq!(event.get_axis(GdkAxisUse::X).unwrap(), Some(30.0));
        assert_eq!(event.get_axis(GdkAxisUse::Y).unwrap(), Some(40.0));
        assert_eq!(event.get_state(), Some(0));
        assert!(event.get_time() > 0);
        assert!(event.get_device().as_ref() == Some(&pointer), "{label}");
        let source = event.get_source_device().expect("a source device");
        assert_eq!(source.get_device_type(), GdkDeviceType::Slave);
        assert_eq!(event.get_screen(), Some(screen.clone()));
        assert!(event.get_device_tool().is_none());
        assert!(!event.get_pointer_emulated());
        assert_eq!(
            event.get_window().map(|window| window.native_id()),
            Some(u64::from(window.native_window().id()))
        );
        assert!(event.triggers_context_menu(), "a plain secondary press");
        assert_eq!(event.get_keyval(), None);
        assert_eq!(event.get_scroll_direction(), None);
    };
    check(&press, "translated");
    assert!(
        press
            .get_seat()
            .is_some_and(|seat| seat.get_pointer().as_ref() == Some(&pointer))
    );
    let copy = press.copy();
    check(&copy, "copy");
    // The window goes away first: the event keeps its identity and payload.
    session.run(window.destroy()).unwrap();
    assert!(window.is_destroyed());
    check(&press, "window destroyed");
    check(&copy.copy(), "copy of a copy");
    // Then the whole display: the event still answers, and copies and frees safely.
    session.display.close();
    check(&press, "display closed");
    let late = press.copy();
    check(&late, "copy after close");
    late.free();
    copy.free();
    check(&press, "original after freeing copies");
}

#[test]
fn a_real_key_press_keeps_keyval_keycode_and_state() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = input_window(&session, WINDOW_SIZE, pointer_mask());
    move_to(&fake, 50, 50);
    press_key(&fake, "a");
    let key = next_of_type(&session, GdkEventType::KeyPress).expect("the key press arrives");
    assert_eq!(key.get_keyval(), Some(KEYVAL_A));
    assert_eq!(key.get_keycode(), Some(KEYCODE_A));
    assert_eq!(key.get_state(), Some(0));
    assert!(key.get_time() > 0);
    assert_eq!(key.get_button(), None);
    assert_eq!(key.get_coords(), None);
    assert_eq!(key.get_click_count(), None);
    assert!(!key.triggers_context_menu());
    let keyboard = session
        .display
        .get_default_seat()
        .unwrap()
        .get_keyboard()
        .unwrap();
    assert!(key.get_device().as_ref() == Some(&keyboard));
    // Caps_Lock locks the state for the next key.
    press_key(&fake, "Caps_Lock");
    press_key(&fake, "a");
    let locked = next_event(&session, |event| {
        event.get_event_type() == GdkEventType::KeyPress && event.get_keycode() == Some(KEYCODE_A)
    })
    .expect("the locked key press arrives");
    assert_eq!(locked.get_keyval(), Some(KEYVAL_SHIFTED_A));
    assert_eq!(
        locked.get_state().map(|state| state & ACCEL_LOCK),
        Some(ACCEL_LOCK)
    );
    press_key(&fake, "Caps_Lock");
    // The scancode is private: set on the original, a copy starts again from zero, as GDK.
    let mut original = key.copy();
    original.set_scancode(KEYCODE_A);
    assert_eq!(original.get_scancode(), KEYCODE_A);
    assert_eq!(original.copy().get_scancode(), 0);
    original.set_scancode(u16::MAX);
    assert_eq!(original.get_scancode(), u16::MAX);
    session.run(window.destroy()).unwrap();
    session.display.close();
    assert_eq!(key.get_keyval(), Some(KEYVAL_A));
    assert_eq!(key.get_keycode(), Some(KEYCODE_A));
    assert_eq!(original.get_scancode(), u16::MAX);
    assert!(key.get_device().as_ref() == Some(&keyboard));
}

#[test]
fn wheel_buttons_become_scroll_steps_without_deltas() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = input_window(&session, WINDOW_SIZE, pointer_mask());
    click_at(&fake, 20, 25, SCROLL_UP);
    let up = next_of_type(&session, GdkEventType::Scroll).expect("a scroll step");
    click_at(&fake, 20, 25, SCROLL_DOWN);
    let down = next_of_type(&session, GdkEventType::Scroll).expect("a second scroll step");
    for (event, direction) in [
        (&up, GdkScrollDirection::Up),
        (&down, GdkScrollDirection::Down),
    ] {
        assert_eq!(event.get_scroll_direction(), Some(direction));
        assert_eq!(
            event.get_scroll_deltas(),
            None,
            "a discrete step has no deltas"
        );
        assert!(!event.is_scroll_stop_event());
        assert_eq!(event.get_coords(), Some(GdkEventPoint { x: 20.0, y: 25.0 }));
        assert_eq!(event.get_button(), None);
        assert_eq!(event.get_axis(GdkAxisUse::X).unwrap(), Some(20.0));
        assert_eq!(event.get_axis(GdkAxisUse::Pressure).unwrap(), None);
    }
    // No button press or release reaches the window for the wheel.
    let rest = drain_events(&session, SETTLE);
    assert!(rest.iter().all(|event| !matches!(
        event.get_event_type(),
        GdkEventType::ButtonPress | GdkEventType::ButtonRelease
    )));
    session.run(window.destroy()).unwrap();
    session.display.close();
    assert_eq!(up.get_scroll_direction(), Some(GdkScrollDirection::Up));
    assert_eq!(
        down.copy().get_scroll_direction(),
        Some(GdkScrollDirection::Down)
    );
    assert!(!up.is_scroll_stop_event());
    assert_eq!(up.get_scroll_deltas(), None);
}

#[test]
fn device_screen_and_tool_setters_check_the_event_display() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let other = FakeSession::open(&fake);
    let _window = input_window(&session, WINDOW_SIZE, pointer_mask());
    click_at(&fake, 10, 10, PRIMARY);
    let mut press = press_with(&session, PRIMARY).expect("a press");
    let seat = session.display.get_default_seat().unwrap();
    let (pointer, keyboard) = (seat.get_pointer().unwrap(), seat.get_keyboard().unwrap());
    let foreign = other
        .display
        .get_default_seat()
        .unwrap()
        .get_pointer()
        .unwrap();
    let screen = session.display.get_default_screen().identity();
    let foreign_screen = other.display.get_default_screen().identity();
    let source = press.get_source_device().unwrap();

    // set_device: same display accepted, another display refused without change, None clears.
    press.set_device(Some(keyboard.clone())).unwrap();
    assert!(press.get_device().as_ref() == Some(&keyboard));
    assert_eq!(
        press.set_device(Some(foreign.clone())),
        Err(GdkEventError::ForeignDisplay)
    );
    assert!(press.get_device().as_ref() == Some(&keyboard));
    press.set_device(None).unwrap();
    assert!(press.get_device().is_none());
    press.set_device(Some(pointer.clone())).unwrap();
    // set_source_device: the same rule; the source falls back to the device when unset.
    press.set_source_device(&keyboard).unwrap();
    assert!(press.get_source_device().as_ref() == Some(&keyboard));
    assert_eq!(
        press.set_source_device(&foreign),
        Err(GdkEventError::ForeignDisplay)
    );
    assert!(press.get_source_device().as_ref() == Some(&keyboard));
    press.set_source_device(&source).unwrap();
    let mut fresh = GdkEvent::new(GdkEventType::ButtonPress);
    assert!(fresh.get_source_device().is_none());
    fresh.set_device(Some(foreign.clone())).unwrap();
    assert!(
        fresh.get_source_device().as_ref() == Some(&foreign),
        "a windowless event takes any display's device and falls back to it"
    );
    // set_screen: the screen of the window's display; another display's is refused.
    press.set_screen(Some(screen.clone())).unwrap();
    assert_eq!(press.get_screen(), Some(screen.clone()));
    assert_eq!(
        press.set_screen(Some(foreign_screen.clone())),
        Err(GdkEventError::ForeignDisplay)
    );
    assert_eq!(press.get_screen(), Some(screen.clone()));
    press.set_screen(None).unwrap();
    assert_eq!(
        press.get_screen(),
        Some(screen.clone()),
        "without its own screen the event reports its window's"
    );
    assert_eq!(fresh.set_screen(Some(foreign_screen.clone())), Ok(()));
    assert_eq!(fresh.get_screen(), Some(foreign_screen.clone()));
    assert_eq!(GdkEvent::new(GdkEventType::KeyPress).get_screen(), None);
    // set_device_tool: any tool, kept by copies, cleared by None.
    let pen = tool(7);
    press.set_device_tool(Some(pen.clone()));
    assert!(
        press
            .get_device_tool()
            .is_some_and(|got| got.same_object(&pen))
    );
    assert!(
        press
            .copy()
            .get_device_tool()
            .is_some_and(|got| got.same_object(&pen))
    );
    press.set_device_tool(Some(tool(8)));
    assert_eq!(press.get_device_tool().unwrap().get_serial(), 8);
    press.set_device_tool(None);
    assert!(press.get_device_tool().is_none());
    press.set_device_tool(Some(pen.clone()));

    // After the display closes its retired devices can still be set and read back.
    session.display.close();
    press.set_device(Some(keyboard.clone())).unwrap();
    assert!(press.get_device().as_ref() == Some(&keyboard));
    press.set_source_device(&pointer).unwrap();
    assert!(press.get_source_device().as_ref() == Some(&pointer));
    press.set_screen(Some(screen.clone())).unwrap();
    assert_eq!(press.get_screen(), Some(screen));
    assert_eq!(
        press.set_device(Some(foreign)),
        Err(GdkEventError::ForeignDisplay)
    );
    drop(pen);
    assert_eq!(
        press.get_device_tool().unwrap().get_serial(),
        7,
        "the event owns its tool"
    );
}

#[test]
fn put_appends_copies_that_peek_shows_and_get_pops_in_order() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let queues = session.manager.event_queues();
    pump_for(&session, SETTLE);
    while queues.get().unwrap().is_some() {}
    assert!(queues.peek().is_none(), "nothing is queued");
    let window = input_window(&session, WINDOW_SIZE, pointer_mask());
    click_at(&fake, 60, 70, PRIMARY);
    let press = press_with(&session, PRIMARY).expect("a press");
    pump_for(&session, SETTLE);
    while queues.get().unwrap().is_some() {}

    let mut first = press.copy();
    first.set_send_event(true);
    first.put(&queues).unwrap();
    let mut second = GdkEvent::new(GdkEventType::Delete);
    second.set_send_event(true);
    queues.put(&second).unwrap();
    // put stores a copy: changing the original afterwards changes nothing queued.
    first.set_device(None).unwrap();
    let peeked = queues.peek().expect("the first put event");
    assert_eq!(peeked.get_event_type(), GdkEventType::ButtonPress);
    assert!(
        peeked.get_device().is_some(),
        "the queued copy kept its device"
    );
    assert_eq!(
        queues.peek().unwrap().get_event_type(),
        GdkEventType::ButtonPress,
        "peek leaves the event queued"
    );
    let got = queues.get().unwrap().expect("first out");
    assert_eq!(got.get_event_type(), GdkEventType::ButtonPress);
    assert!(got.send_event());
    assert_eq!(got.get_coords(), press.get_coords());
    let got = queues.get().unwrap().expect("second out");
    assert_eq!(got.get_event_type(), GdkEventType::Delete);
    assert!(queues.peek().is_none());
    // An event of another display cannot be put on this manager's queues.
    let other = FakeSession::open(&fake);
    let other_window = input_window(&other, WINDOW_SIZE, pointer_mask());
    click_at(&fake, 5, 5, PRIMARY);
    let foreign = press_with(&other, PRIMARY).expect("a press on the other display");
    assert_eq!(queues.put(&foreign), Err(GdkEventError::ForeignDisplay));
    assert!(queues.peek().is_none());
    // A closed display's queue takes nothing and shows nothing.
    press.put(&queues).unwrap();
    session.run(window.destroy()).unwrap();
    session.display.close();
    assert!(
        queues.peek().is_none(),
        "the closed display's events are gone"
    );
    assert!(queues.get().unwrap().is_none());
    assert!(press.put(&queues).is_err());
    assert!(queues.put(&GdkEvent::new(GdkEventType::Delete)).is_err());
    drop(other_window);
}

#[test]
fn the_event_handler_receives_dispatched_events_and_can_be_replaced_while_running() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let queues = session.manager.event_queues();
    let window = input_window(&session, WINDOW_SIZE, pointer_mask());
    pump_for(&session, SETTLE);
    while queues.get().unwrap().is_some() {}
    assert!(!queues.has_handler());
    let seen: Rc<RefCell<Vec<(String, u32)>>> = Rc::default();
    let replaced: Rc<RefCell<Vec<u32>>> = Rc::default();
    let (late_sink, weak_queues) = (replaced.clone(), queues.downgrade());
    let late: GdkEventHandler = Rc::new(move |event: &GdkEvent| {
        late_sink
            .borrow_mut()
            .push(event.get_button().unwrap_or_default());
    });
    // The first handler replaces itself during its first call, as gdk_event_handler_set allows.
    let sink = seen.clone();
    let first: GdkEventHandler = Rc::new(move |event: &GdkEvent| {
        if let Some(button) = event.get_button() {
            sink.borrow_mut().push(("first".to_owned(), button));
            if let Some(queues) = weak_queues.upgrade() {
                queues.handler_set(Some(late.clone()));
            }
        }
    });
    queues.handler_set(Some(first));
    assert!(queues.has_handler());
    assert!(session.manager.attach_event_context(&session.context));
    click_at(&fake, 15, 15, PRIMARY);
    let deadline = Instant::now() + PUMP_WAIT;
    while seen.borrow().is_empty() && Instant::now() < deadline {
        session.context.iteration().unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(*seen.borrow(), [("first".to_owned(), PRIMARY)]);
    click_at(&fake, 15, 15, SECONDARY);
    while !replaced.borrow().contains(&SECONDARY) && Instant::now() < deadline {
        session.context.iteration().unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        replaced.borrow().contains(&SECONDARY),
        "the new handler took over"
    );
    assert_eq!(seen.borrow().len(), 1, "the old handler never runs again");
    // Without a handler dispatched events are consumed silently.
    queues.handler_set(None);
    assert!(!queues.has_handler());
    let before = replaced.borrow().len();
    click_at(&fake, 15, 15, PRIMARY);
    let quiet = Instant::now() + SETTLE * 2;
    while Instant::now() < quiet {
        session.context.iteration().unwrap();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(replaced.borrow().len(), before);
    assert!(queues.peek().is_none(), "dispatch consumed the events");
    // A handler that outlives the display is simply never called again.
    let after_close = Rc::new(RefCell::new(0));
    let counter = after_close.clone();
    queues.handler_set(Some(Rc::new(move |_: &GdkEvent| {
        *counter.borrow_mut() += 1
    })));
    session.run(window.destroy()).unwrap();
    session.display.close();
    for _ in 0..10 {
        session.context.iteration().unwrap();
    }
    assert_eq!(*after_close.borrow(), 0);
    queues.handler_set(None);
}

#[test]
fn event_get_and_events_pending_see_native_input_until_the_display_closes() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = input_window(&session, WINDOW_SIZE, pointer_mask());
    pump_for(&session, SETTLE);
    assert!(!session.run(session.manager.events_pending()).unwrap());
    assert!(session.run(session.manager.event_get()).unwrap().is_none());
    click_at(&fake, 12, 34, PRIMARY);
    session.run(session.display.sync()).unwrap();
    let deadline = Instant::now() + PUMP_WAIT;
    while !session.run(session.manager.events_pending()).unwrap() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(session.run(session.manager.events_pending()).unwrap());
    assert!(
        session.run(session.manager.events_pending()).unwrap(),
        "checking leaves the events pending"
    );
    let press = press_with(&session, PRIMARY).expect("event_get translates the press");
    assert_eq!(press.get_coords(), Some(GdkEventPoint { x: 12.0, y: 34.0 }));
    let release = next_of_type(&session, GdkEventType::ButtonRelease).expect("then the release");
    assert_eq!(release.get_button(), Some(PRIMARY));
    assert!(release.get_time() >= press.get_time());
    pump_for(&session, SETTLE);
    assert!(!session.run(session.manager.events_pending()).unwrap());
    // A newer display is asked first; each display's events stay its own.
    let newer = session.open_more(&fake.name());
    let windows = hex_toolkit::GdkWindowDisplay::from_native(&newer).unwrap();
    let attributes = hex_toolkit::gdk_window::GdkWindowAttr {
        x: Some(0),
        y: Some(0),
        width: WINDOW_SIZE,
        height: WINDOW_SIZE,
        window_type: hex_toolkit::gdk_window::GdkNativeWindowType::Toplevel,
        ..hex_toolkit::gdk_window::GdkWindowAttr::default()
    };
    let top = session
        .run(hex_toolkit::GdkWindow::new(&windows, None, &attributes))
        .unwrap();
    session.run(top.set_events(pointer_mask())).unwrap();
    session.run(top.show()).unwrap();
    session.run(newer.sync()).unwrap();
    pump_for(&session, SETTLE);
    click_at(&fake, 50, 60, SECONDARY);
    let on_top = press_with(&session, SECONDARY).expect("the newer display's window gets it");
    assert_eq!(
        on_top.get_window().map(|window| window.native_id()),
        Some(u64::from(top.native_window().id()))
    );
    // Once every display is closed nothing is pending and nothing is returned.
    session.run(window.destroy()).unwrap();
    session.display.close();
    newer.close();
    click_at(&fake, 50, 60, PRIMARY);
    assert!(!session.run(session.manager.events_pending()).unwrap());
    assert!(session.run(session.manager.event_get()).unwrap().is_none());
}

/// The motion hint scenario of gdkwindow.c's proxy: one hint motion, nothing further until
/// request_motions re-enables the device, then the next motion arrives as a hint again.
fn motion_hints_scenario(fake: &FakeX, session: FakeSession) {
    let mask = GdkEventMask::POINTER_MOTION.union(GdkEventMask::POINTER_MOTION_HINT);
    let window = input_window(&session, WINDOW_SIZE, mask);
    let is_hint = |event: &GdkEvent| {
        matches!(
            event.payload(),
            GdkEventPayload::Motion { is_hint: true, .. }
        )
    };
    move_to(fake, 40, 40);
    move_to(fake, 50, 50);
    let hint = next_of_type(&session, GdkEventType::MotionNotify).expect("a hint motion");
    assert!(is_hint(&hint), "motion selected with a hint is a hint");
    // Further moves are held back while the hint is outstanding.
    pump_for(&session, SETTLE);
    move_to(fake, 60, 60);
    move_to(fake, 70, 80);
    let held = drain_events(&session, SETTLE * 2);
    assert!(
        held.iter()
            .all(|event| event.get_event_type() != GdkEventType::MotionNotify),
        "no motion before the request"
    );
    assert!(session.run(hint.request_motions()).unwrap());
    move_to(fake, 90, 95);
    let next = next_of_type(&session, GdkEventType::MotionNotify).expect("motion resumes");
    assert!(is_hint(&next));
    assert_eq!(next.get_coords(), Some(GdkEventPoint { x: 90.0, y: 95.0 }));
    // Other events and events without a native window answer false or an error.
    assert!(
        !session
            .run(GdkEvent::new(GdkEventType::ButtonPress).request_motions())
            .unwrap()
    );
    let mut plain = GdkEvent::new(GdkEventType::MotionNotify);
    plain
        .set_payload(GdkEventPayload::Motion {
            pointer: Default::default(),
            is_hint: true,
        })
        .unwrap();
    assert!(session.run(plain.request_motions()).is_err());
    let mut not_hint = next.copy();
    if let GdkEventPayload::Motion { pointer, .. } = next.payload() {
        not_hint
            .set_payload(GdkEventPayload::Motion {
                pointer: pointer.clone(),
                is_hint: false,
            })
            .unwrap();
    }
    assert!(!session.run(not_hint.request_motions()).unwrap());
    // After the window is gone a request fails instead of re-enabling anything.
    session.run(window.destroy()).unwrap();
    assert!(session.run(next.request_motions()).is_err());
    session.display.close();
    assert!(session.run(next.request_motions()).is_err());
}

#[test]
fn core_motion_hints_hold_further_motion_until_request_motions() {
    let fake = FakeX::plain();
    motion_hints_scenario(&fake, FakeSession::open_core(&fake));
}

#[test]
fn xi2_motion_hints_hold_further_motion_until_request_motions() {
    let fake = FakeX::plain();
    motion_hints_scenario(&fake, FakeSession::open(&fake));
}

#[test]
fn distance_angle_and_center_between_two_real_presses() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = input_window(&session, WINDOW_SIZE, pointer_mask());
    click_at(&fake, 10, 20, PRIMARY);
    let first = press_with(&session, PRIMARY).expect("first press");
    click_at(&fake, 40, 60, SECONDARY);
    let second = press_with(&session, SECONDARY).expect("second press");
    assert_eq!(first.get_distance(&second), Some(50.0));
    assert_eq!(second.get_distance(&first), Some(50.0));
    let angle = first.get_angle(&second).unwrap();
    assert!((angle - 40f64.atan2(30.0)).abs() < 1e-12, "angle {angle}");
    let back = second.get_angle(&first).unwrap();
    assert!((back - (angle + std::f64::consts::PI)).abs() < 1e-12);
    assert_eq!(
        first.get_center(&second),
        Some(GdkEventPoint { x: 25.0, y: 40.0 })
    );
    // An event and itself: zero distance, GDK's angle for a zero vector, its own point.
    assert_eq!(first.get_distance(&first), Some(0.0));
    assert_eq!(first.get_angle(&first), Some(std::f64::consts::FRAC_PI_2));
    assert_eq!(first.get_center(&first), first.get_coords());
    // Events without coordinates give nothing.
    let none = GdkEvent::new(GdkEventType::KeyPress);
    assert_eq!(first.get_distance(&none), None);
    assert_eq!(none.get_angle(&first), None);
    assert_eq!(none.get_center(&none), None);
    // The geometry stays with the events after their window and display are gone.
    session.run(window.destroy()).unwrap();
    session.display.close();
    assert_eq!(first.get_distance(&second.copy()), Some(50.0));
    assert_eq!(
        first.copy().get_center(&second),
        Some(GdkEventPoint { x: 25.0, y: 40.0 })
    );
    assert_eq!(first.get_angle(&second), Some(angle));
}
