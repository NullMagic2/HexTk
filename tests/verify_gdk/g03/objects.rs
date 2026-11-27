//! Module: hex_toolkit.tests.verify_gdk.g03.objects
//! Purpose: Prove more of GdkEvent's life: every event type constructs with GDK's empty values,
//! copies and frees; queues without displays; seats set on events; handlers that put events
//! during dispatch; and real touch, pen and smooth-scroll events from the sandboxed dummy Xorg's
//! inputtest devices (sequences, pressure axes, deltas and stop events).
//! Created: 2026-11-21
//! Architecture: Hand-built events need no display; the queue and seat scenarios use a FakeX
//! session; the device scenarios start one FakeXorg (dummy video, inputtest input, bubblewrap
//! sandbox) and feed its device sockets, reading translated events from the session manager.

use crate::fakes::{FakeSession, FakeX, FakeXorg, FakeXorgDevice, TOUCH_BEGIN, TOUCH_END};
use crate::gdk_g02_support::{PUMP_WAIT, pump_for};
use crate::gdk_g03_support::{click_at, input_window, next_event};
use hex_toolkit::gdk_device::GdkAxisUse;
use hex_toolkit::gdk_event::{
    GdkEvent, GdkEventError, GdkEventMask, GdkEventPayload, GdkEventQueues, GdkEventType,
    GdkScrollDirection,
};
use hex_toolkit::x11::X11FocusTime;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

const SETTLE: Duration = Duration::from_millis(150);
const WINDOW_SIZE: i32 = 300;
/// Absolute inputtest device units span 0..=65535 over the screen.
const DEVICE_RANGE: f64 = 65535.0;
const TOUCH_UPDATE: u32 = 19;
/// inputtest pointer valuators: 0/1 position, 2/3 the horizontal and vertical scroll axes, 4 the
/// pressure of a PointerHasPressure device.
const VERTICAL_SCROLL_AXIS: usize = 3;
const PRESSURE_AXIS: usize = 4;
/// The pen pressure written and the normalized value GTK 3.24.52 reports for it
/// (V/probes/g03/scroll_probe.c on the same dummy Xorg).
const PEN_PRESSURE: f64 = 32768.0;
const GTK_PEN_PRESSURE: f64 = 1.0;
/// GTK's vertical delta for one 15-unit scroll valuator step after the first (0.125).
const GTK_SCROLL_STEP: f64 = 0.125;

const ALL_TYPES: [GdkEventType; 48] = [
    GdkEventType::Nothing,
    GdkEventType::Delete,
    GdkEventType::Destroy,
    GdkEventType::Expose,
    GdkEventType::MotionNotify,
    GdkEventType::ButtonPress,
    GdkEventType::DoubleButtonPress,
    GdkEventType::TripleButtonPress,
    GdkEventType::ButtonRelease,
    GdkEventType::KeyPress,
    GdkEventType::KeyRelease,
    GdkEventType::EnterNotify,
    GdkEventType::LeaveNotify,
    GdkEventType::FocusChange,
    GdkEventType::Configure,
    GdkEventType::Map,
    GdkEventType::Unmap,
    GdkEventType::PropertyNotify,
    GdkEventType::SelectionClear,
    GdkEventType::SelectionRequest,
    GdkEventType::SelectionNotify,
    GdkEventType::ProximityIn,
    GdkEventType::ProximityOut,
    GdkEventType::DragEnter,
    GdkEventType::DragLeave,
    GdkEventType::DragMotion,
    GdkEventType::DragStatus,
    GdkEventType::DropStart,
    GdkEventType::DropFinished,
    GdkEventType::ClientEvent,
    GdkEventType::VisibilityNotify,
    GdkEventType::Scroll,
    GdkEventType::WindowState,
    GdkEventType::Setting,
    GdkEventType::OwnerChange,
    GdkEventType::GrabBroken,
    GdkEventType::Damage,
    GdkEventType::TouchBegin,
    GdkEventType::TouchUpdate,
    GdkEventType::TouchEnd,
    GdkEventType::TouchCancel,
    GdkEventType::TouchpadSwipe,
    GdkEventType::TouchpadPinch,
    GdkEventType::PadButtonPress,
    GdkEventType::PadButtonRelease,
    GdkEventType::PadRing,
    GdkEventType::PadStrip,
    GdkEventType::PadGroupMode,
];

#[test]
fn every_event_type_constructs_empty_and_copies_and_frees() {
    for kind in ALL_TYPES {
        let event = GdkEvent::new(kind);
        assert_eq!(event.get_event_type(), kind);
        assert!(event.get_window().is_none() && event.get_device().is_none());
        assert!(event.get_screen().is_none() && event.get_seat().is_none());
        assert!(event.get_source_device().is_none() && event.get_device_tool().is_none());
        assert_eq!(event.get_time(), 0, "{kind:?} starts at time zero");
        assert_eq!(event.get_scancode(), 0);
        assert!(!event.get_pointer_emulated() && !event.send_event());
        assert!(event.get_event_sequence().is_none());
        assert!(!event.is_scroll_stop_event());
        assert!(!event.triggers_context_menu());
        let pointer = matches!(
            kind,
            GdkEventType::MotionNotify
                | GdkEventType::ButtonPress
                | GdkEventType::DoubleButtonPress
                | GdkEventType::TripleButtonPress
                | GdkEventType::ButtonRelease
                | GdkEventType::EnterNotify
                | GdkEventType::LeaveNotify
                | GdkEventType::Scroll
                | GdkEventType::TouchBegin
                | GdkEventType::TouchUpdate
                | GdkEventType::TouchEnd
                | GdkEventType::TouchCancel
                | GdkEventType::TouchpadSwipe
                | GdkEventType::TouchpadPinch
        );
        let keyed = matches!(kind, GdkEventType::KeyPress | GdkEventType::KeyRelease);
        assert_eq!(
            event.get_state().is_some(),
            pointer || keyed,
            "{kind:?} state"
        );
        assert_eq!(event.get_keyval(), keyed.then_some(0));
        let copy = event.copy();
        assert_eq!(copy.get_event_type(), kind);
        assert_eq!(copy.get_coords(), event.get_coords());
        copy.free();
        event.free();
    }
    // Payloads must match the type the event was made with.
    let mut motion = GdkEvent::new(GdkEventType::MotionNotify);
    assert_eq!(
        motion.set_payload(GdkEventPayload::Any),
        Err(GdkEventError::PayloadMismatch)
    );
    assert_eq!(motion.get_event_type(), GdkEventType::MotionNotify);
    // The private flags do not travel with a copy.
    motion.set_pointer_emulated(true);
    motion.set_scancode(9);
    let copy = motion.copy();
    assert!(!copy.get_pointer_emulated() && copy.get_scancode() == 0);
    assert!(motion.get_pointer_emulated());
}

#[test]
fn queues_without_live_displays_return_nothing_and_refuse_puts() {
    let queues = GdkEventQueues::new();
    assert!(queues.peek().is_none());
    assert!(queues.get().unwrap().is_none());
    assert!(!queues.dispatch_next().unwrap());
    assert_eq!(
        queues.put(&GdkEvent::new(GdkEventType::Delete)),
        Err(GdkEventError::MissingWindow),
        "no window and no default display"
    );
    // A display added and then closed: its queue takes nothing more.
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let identity = session.display.identity();
    queues.add_display(identity.clone(), None).unwrap();
    queues.put(&GdkEvent::new(GdkEventType::Delete)).unwrap();
    assert_eq!(
        queues.peek().map(|event| event.get_event_type()),
        Some(GdkEventType::Delete)
    );
    session.display.close();
    assert!(
        queues.peek().is_none(),
        "a closed display's events are hidden"
    );
    assert!(queues.get().unwrap().is_none());
    assert_eq!(
        queues.put(&GdkEvent::new(GdkEventType::Delete)),
        Err(GdkEventError::DisplayClosed)
    );
    assert_eq!(
        queues.add_display(identity.clone(), None),
        Err(GdkEventError::DisplayClosed)
    );
    assert!(queues.remove_display(&identity));
    assert!(!queues.remove_display(&identity), "removed once");
    assert_eq!(
        queues.put(&GdkEvent::new(GdkEventType::Delete)),
        Err(GdkEventError::MissingWindow)
    );
}

#[test]
fn a_handler_may_put_events_that_dispatch_after_the_current_one() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let queues = session.manager.event_queues();
    pump_for(&session, SETTLE);
    while queues.get().unwrap().is_some() {}
    let seen: Rc<RefCell<Vec<GdkEventType>>> = Rc::default();
    let (sink, weak) = (seen.clone(), queues.downgrade());
    queues.handler_set(Some(Rc::new(move |event: &GdkEvent| {
        sink.borrow_mut().push(event.get_event_type());
        if event.get_event_type() == GdkEventType::Delete {
            // Re-entering the queue from the handler: put and peek are safe here.
            let queues = weak.upgrade().unwrap();
            queues.put(&GdkEvent::new(GdkEventType::Map)).unwrap();
            assert!(queues.peek().is_some());
        }
    })));
    queues.put(&GdkEvent::new(GdkEventType::Delete)).unwrap();
    queues.put(&GdkEvent::new(GdkEventType::Destroy)).unwrap();
    while queues.dispatch_next().unwrap() {}
    assert_eq!(
        *seen.borrow(),
        [
            GdkEventType::Delete,
            GdkEventType::Destroy,
            GdkEventType::Map
        ],
        "the put event joins the end of the queue"
    );
    queues.handler_set(None);
}

#[test]
fn seats_set_on_events_must_match_and_vanish_with_their_display() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let other = FakeSession::open(&fake);
    let _window = input_window(&session, WINDOW_SIZE, GdkEventMask::BUTTON_PRESS);
    click_at(&fake, 10, 10, 1);
    let mut press = next_event(&session, |event| {
        event.get_event_type() == GdkEventType::ButtonPress
    })
    .expect("a press");
    let seat = session.display.get_default_seat().unwrap();
    let foreign = other.display.get_default_seat().unwrap();
    assert!(
        press.get_seat().as_ref() == Some(&seat),
        "the device's seat by default"
    );
    assert_eq!(
        press.set_seat(Some(&foreign)),
        Err(GdkEventError::ForeignDisplay)
    );
    press.set_seat(Some(&seat)).unwrap();
    assert_eq!(press.get_seat_id(), Some(seat.id()));
    // A windowless event takes any seat; its device must then belong to that seat's display.
    let mut bare = GdkEvent::new(GdkEventType::KeyPress);
    bare.set_seat(Some(&foreign)).unwrap();
    assert!(bare.get_seat().as_ref() == Some(&foreign));
    let keyboard = seat.get_keyboard().unwrap();
    assert_eq!(
        bare.set_device(Some(keyboard)),
        Err(GdkEventError::ForeignDisplay)
    );
    bare.set_seat(None).unwrap();
    assert!(bare.get_seat().is_none());
    // The event holds its seat weakly: when the other display goes, so does the seat.
    drop(foreign);
    other.display.close();
    drop(other);
    let mut orphan = GdkEvent::new(GdkEventType::KeyPress);
    {
        let late = FakeSession::open(&fake);
        let seat = late.display.get_default_seat().unwrap();
        orphan.set_seat(Some(&seat)).unwrap();
        late.display.close();
    }
    assert!(
        orphan.get_seat().is_none(),
        "a dropped seat is not kept alive by an event"
    );
}

/// A FakeXorg session with one shown, focused full-screen window selecting the mask.
fn xorg_window(xorg: &FakeXorg, mask: GdkEventMask) -> (FakeSession, hex_toolkit::GdkWindow) {
    let session = FakeSession::open_name(&xorg.name());
    let window = crate::gdk_g02_support::shown_toplevel(&session, 0, 0, 640, 480);
    session.run(window.set_events(mask)).unwrap();
    session
        .run(window.focus(X11FocusTime::current_time()))
        .unwrap();
    session.run(session.display.sync()).unwrap();
    pump_for(&session, SETTLE);
    (session, window)
}

/// Every translated event of the given types that arrives within PUMP_WAIT, until enough.
fn collect(session: &FakeSession, kinds: &[GdkEventType], enough: usize) -> Vec<GdkEvent> {
    let deadline = Instant::now() + PUMP_WAIT;
    let mut events = Vec::new();
    while events.len() < enough && Instant::now() < deadline {
        match session.run(session.manager.event_get()) {
            Ok(Some(event)) if kinds.contains(&event.get_event_type()) => events.push(event),
            Ok(Some(_)) => {}
            _ => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    events
}

#[test]
fn touches_and_smooth_scrolls_from_real_devices_keep_their_values() {
    let xorg = FakeXorg::start_with(&[
        FakeXorgDevice::Keyboard,
        FakeXorgDevice::Mouse,
        FakeXorgDevice::Touchscreen,
    ]);
    let mask = GdkEventMask::TOUCH.union(GdkEventMask::SMOOTH_SCROLL);
    let (session, window) = xorg_window(&xorg, mask);
    let at = |x: f64, y: f64| [(0, x * DEVICE_RANGE / 640.0), (1, y * DEVICE_RANGE / 480.0)];
    xorg.with_device(FakeXorgDevice::Touchscreen, |touch| {
        touch.touch(1, TOUCH_BEGIN, &at(100.0, 100.0));
        touch.touch(2, TOUCH_BEGIN, &at(300.0, 200.0));
        touch.touch(1, TOUCH_UPDATE, &at(110.0, 120.0));
        touch.touch(1, TOUCH_END, &at(110.0, 120.0));
        touch.touch(2, TOUCH_END, &at(300.0, 200.0));
    });
    let touch_kinds = [
        GdkEventType::TouchBegin,
        GdkEventType::TouchUpdate,
        GdkEventType::TouchEnd,
    ];
    let touches = collect(&session, &touch_kinds, 5);
    assert_eq!(touches.len(), 5, "two begins, an update and two ends");
    let sequences: Vec<_> = touches
        .iter()
        .map(|event| event.get_event_sequence())
        .collect();
    assert!(
        sequences.iter().all(Option::is_some),
        "touch events carry a sequence"
    );
    assert_eq!(
        sequences[0], sequences[2],
        "the update continues the first touch"
    );
    assert_eq!(sequences[0], sequences[3], "and so does its end");
    assert_ne!(sequences[0], sequences[1], "two fingers, two sequences");
    assert_eq!(sequences[1], sequences[4]);
    let first = &touches[0];
    let coords = first.get_coords().unwrap();
    assert!((coords.x - 100.0).abs() <= 1.0 && (coords.y - 100.0).abs() <= 1.0);
    assert!(
        first
            .get_source_device()
            .is_some_and(|device| device.get_name() == FakeXorgDevice::Touchscreen.name())
    );

    // Smooth scrolling from the mouse's scroll valuators, as GTK reports it: the first event
    // only establishes the valuator (zero deltas, a stop event), the next one scrolls.
    xorg.with_device(FakeXorgDevice::Mouse, |mouse| {
        mouse.motion(false, &[(VERTICAL_SCROLL_AXIS, 15.0)]);
        mouse.motion(false, &[(VERTICAL_SCROLL_AXIS, 15.0)]);
    });
    let scrolls = collect(&session, &[GdkEventType::Scroll], 2);
    assert_eq!(scrolls.len(), 2, "two smooth scroll events");
    for scroll in &scrolls {
        assert_eq!(scroll.get_scroll_direction(), None);
        assert!(matches!(
            scroll.payload(),
            GdkEventPayload::Scroll {
                direction: GdkScrollDirection::Smooth,
                ..
            }
        ));
    }
    let first_deltas = scrolls[0].get_scroll_deltas().expect("smooth deltas");
    assert_eq!((first_deltas.x, first_deltas.y), (0.0, 0.0));
    assert!(scrolls[0].is_scroll_stop_event());
    let deltas = scrolls[1].get_scroll_deltas().expect("smooth deltas");
    assert_eq!((deltas.x, deltas.y), (0.0, GTK_SCROLL_STEP));
    assert!(!scrolls[1].is_scroll_stop_event());
    // The values stay with the events after the display is gone.
    session.run(window.destroy()).unwrap();
    session.display.close();
    let copy = touches[3].copy();
    assert_eq!(copy.get_event_sequence(), sequences[0]);
    assert_eq!(touches[0].get_event_sequence(), sequences[0]);
    assert_eq!(touches[0].get_coords(), Some(coords));
    assert!(scrolls[0].copy().is_scroll_stop_event());
    assert_eq!(
        scrolls[1].get_scroll_deltas().map(|delta| delta.y),
        Some(GTK_SCROLL_STEP)
    );
    assert!(!scrolls[1].copy().is_scroll_stop_event());
}

#[test]
fn pen_pressure_is_an_event_axis_and_no_tool_is_invented() {
    let xorg = FakeXorg::start_with(&[
        FakeXorgDevice::Keyboard,
        FakeXorgDevice::Mouse,
        FakeXorgDevice::PenStylus,
    ]);
    let mask = GdkEventMask::BUTTON_PRESS.union(GdkEventMask::POINTER_MOTION);
    let (session, window) = xorg_window(&xorg, mask);
    let source = FakeXorgDevice::PenStylus.name();
    xorg.with_device(FakeXorgDevice::PenStylus, |pen| {
        pen.motion(
            true,
            &[(0, 16384.0), (1, 16384.0), (PRESSURE_AXIS, PEN_PRESSURE)],
        );
        pen.button(1, true);
        pen.button(1, false);
    });
    let press = next_event(&session, |event| {
        event.get_event_type() == GdkEventType::ButtonPress
            && event
                .get_source_device()
                .is_some_and(|device| device.get_name() == source)
    })
    .expect("the pen press arrives");
    let pressure = press.get_axis(GdkAxisUse::Pressure).unwrap();
    assert_eq!(pressure, Some(GTK_PEN_PRESSURE), "normalized as GTK does");
    let x = press.get_axis(GdkAxisUse::X).unwrap().unwrap();
    assert!((x - 160.0).abs() <= 1.0, "x axis {x}");
    // GDK reports no tool without the Wacom tool properties of the device.
    assert!(press.get_device_tool().is_none());
    assert!(press.get_axis(GdkAxisUse::Wheel).unwrap().is_none());
    // After the display closes the position axes still answer; the device-scaled pressure is
    // either the same value or a refusal from the retired device, never a panic.
    session.run(window.destroy()).unwrap();
    session.display.close();
    assert_eq!(press.copy().get_axis(GdkAxisUse::X).unwrap(), Some(x));
    assert!(
        press
            .get_axis(GdkAxisUse::Pressure)
            .map_or(true, |late| late == pressure)
    );
}
