//! Module: hex_toolkit.tests.verify_gdk.g06.events
//! Purpose: Prove window event selection and routing: event masks, native event filters, motion
//! compression, per-device and per-source masks, multidevice and pass-through flags, pointer
//! queries, cursors and their notification, the window menu request and geometry re-picks.
//! Created: 2026-11-21
//! Architecture: Each test opens its own FakeX and FakeSession; input comes from XTEST (xdotool)
//! and translated events from the session manager. GTK facts from V/probes/g06/win_probe.c and
//! place_probe.c (GTK 3.24.52): new windows have the attribute mask, no device or source masks,
//! compression on, pass-through and multidevice off; pointer queries name the child under it.

use crate::fakes::{FakeSession, FakeX};
use crate::gdk_g02_support::{device_named, pump_for, pump_until, shown_toplevel};
use crate::gdk_g03_support::{click_at, drain_events, move_to, next_event};
use crate::gdk_g06_support::{assert_server_shape, shown_child};
use hex_toolkit::GdkWindow;
use hex_toolkit::gdk_desktop::{GdkCursor, GdkCursorTheme, GdkCursorType};
use hex_toolkit::gdk_device::{GdkDeviceType, GdkInputSource};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventMask, GdkEventType};
use hex_toolkit::gdk_window::{GdkWindowError, GdkWindowFilterResult};
use hex_toolkit::x11::{X11Event, X11EventKind, X11InputEvent, X11InputKind, X11ShapeKind};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const SETTLE: Duration = Duration::from_millis(150);
const BUTTON_PRESS_BIT: u32 = 1 << 2;
const EXPOSURE_BIT: u32 = 1 << 15;
const STRUCTURE_BIT: u32 = 1 << 17;
const BUTTON1_MODIFIER: u32 = 1 << 8;

fn presses_on(session: &FakeSession, window: &GdkWindow) -> usize {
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

fn press_window(session: &FakeSession) -> Option<u64> {
    next_event(session, |event| {
        event.get_event_type() == GdkEventType::ButtonPress
    })
    .and_then(|event| event.get_window())
    .map(|window| window.native_id())
}

fn your_mask(session: &FakeSession, window: &GdkWindow) -> u32 {
    session.run(window.attributes()).unwrap().your_event_mask
}

#[test]
fn set_events_selects_what_arrives_and_get_events_reads_the_mask_back() {
    let fake = FakeX::plain();
    let session = FakeSession::open_core(&fake);
    let toplevel = shown_toplevel(&session, 0, 0, 60, 60);
    let inner = shown_child(&session, &toplevel, (30, 30, 20, 20));
    assert_eq!(toplevel.get_events(), GdkEventMask::default());
    assert_eq!(inner.get_events(), GdkEventMask::default());
    // A child without a mask selects no button events on the server (GDK routes only
    // toplevels), while every window keeps structure events for GDK's own bookkeeping.
    assert_eq!(your_mask(&session, &inner) & BUTTON_PRESS_BIT, 0);
    assert_ne!(your_mask(&session, &inner) & STRUCTURE_BIT, 0);
    let mask = GdkEventMask::BUTTON_PRESS
        .union(GdkEventMask::EXPOSURE)
        .union(GdkEventMask::STRUCTURE);
    session.run(toplevel.set_events(mask)).unwrap();
    session.run(inner.set_events(mask)).unwrap();
    assert_eq!(toplevel.get_events(), mask);
    assert_eq!(inner.get_events(), mask);
    let native = your_mask(&session, &inner);
    for bit in [BUTTON_PRESS_BIT, EXPOSURE_BIT, STRUCTURE_BIT] {
        assert_ne!(native & bit, 0, "core selection {native:#x}");
    }
    pump_for(&session, SETTLE);
    click_at(&fake, 10, 10, 1);
    assert_eq!(presses_on(&session, &toplevel), 1);
    click_at(&fake, 40, 40, 1);
    assert_eq!(
        presses_on(&session, &inner),
        1,
        "the child selects its press"
    );
    // Dropping the press from the child hands its clicks to the selecting parent, as GTK's
    // "T press mask, click on child" (T=1, C=0).
    session
        .run(inner.set_events(GdkEventMask::EXPOSURE))
        .unwrap();
    assert_eq!(inner.get_events(), GdkEventMask::EXPOSURE);
    assert_eq!(your_mask(&session, &inner) & BUTTON_PRESS_BIT, 0);
    click_at(&fake, 40, 40, 1);
    let events = drain_events(&session, SETTLE);
    let on = |window: &GdkWindow| {
        events
            .iter()
            .filter(|event| {
                event.get_event_type() == GdkEventType::ButtonPress
                    && event.get_window().is_some_and(|got| {
                        got.native_id() == u64::from(window.native_window().id())
                    })
            })
            .count()
    };
    assert_eq!((on(&toplevel), on(&inner)), (1, 0));
    session.run(inner.set_events(GdkEventMask::ALL)).unwrap();
    assert_eq!(inner.get_events(), GdkEventMask::ALL);
    // Destroyed: the mask reads empty and setting refuses.
    session.run(inner.destroy()).unwrap();
    assert_eq!(inner.get_events(), GdkEventMask::default());
    assert!(matches!(
        session.run(inner.set_events(mask)),
        Err(GdkWindowError::Destroyed)
    ));
}

#[test]
fn unselected_button_presses_are_dropped_like_gtk() {
    // V/probes/g06/mask_probe.c: a toplevel without GDK_BUTTON_PRESS_MASK (and only a device
    // mask) receives no press, though GDK selects presses natively on toplevels.
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = shown_toplevel(&session, 0, 0, 60, 60);
    pump_for(&session, SETTLE);
    click_at(&fake, 10, 10, 1);
    assert_eq!(presses_on(&session, &window), 0, "nothing selected");
    let pointer = session
        .display
        .get_default_seat()
        .unwrap()
        .get_pointer()
        .unwrap();
    session
        .run(window.set_device_events(&pointer, GdkEventMask::BUTTON_PRESS))
        .unwrap();
    click_at(&fake, 10, 10, 1);
    assert_eq!(presses_on(&session, &window), 0, "a device mask alone");
    session
        .run(window.set_events(GdkEventMask::BUTTON_PRESS))
        .unwrap();
    click_at(&fake, 10, 10, 1);
    assert_eq!(presses_on(&session, &window), 1);
}

#[test]
fn filters_run_in_order_before_translation_and_can_remove_events() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = shown_toplevel(&session, 0, 0, 40, 40);
    session
        .run(window.set_events(GdkEventMask::STRUCTURE))
        .unwrap();
    pump_for(&session, SETTLE);
    let configures = |session: &FakeSession| {
        drain_events(session, SETTLE)
            .iter()
            .filter(|e| e.get_event_type() == GdkEventType::Configure)
            .count()
    };
    let log = Rc::new(RefCell::new(Vec::new()));
    let (first_log, second_log) = (log.clone(), log.clone());
    let first = window.add_filter(move |frame| {
        if matches!(frame.event.kind, X11EventKind::Configure { .. }) {
            first_log.borrow_mut().push("first");
        }
        GdkWindowFilterResult::Continue
    });
    let remover = window.add_filter(move |frame| {
        if matches!(frame.event.kind, X11EventKind::Configure { .. }) {
            second_log.borrow_mut().push("second");
            return GdkWindowFilterResult::Remove;
        }
        GdkWindowFilterResult::Continue
    });
    session.run(window.resize(50.0, 50.0)).unwrap();
    assert_eq!(configures(&session), 0, "the removing filter swallowed it");
    assert_eq!(*log.borrow(), ["first", "second"], "added order");
    // Removing the filter lets the next configure through; a second removal reports false.
    assert!(window.remove_filter(remover));
    assert!(!window.remove_filter(remover));
    log.borrow_mut().clear();
    session.run(window.resize(55.0, 50.0)).unwrap();
    assert_eq!(configures(&session), 1);
    assert_eq!(*log.borrow(), ["first"]);
    // A filter may remove itself and add another while it runs.
    let added = Rc::new(Cell::new(0));
    let me = Rc::new(Cell::new(None));
    let (target, count, handle) = (window.clone(), added.clone(), me.clone());
    let reentrant = window.add_filter(move |_| {
        if let Some(id) = handle.take() {
            assert!(target.remove_filter(id));
            let count = count.clone();
            target.add_filter(move |_| {
                count.set(count.get() + 1);
                GdkWindowFilterResult::Continue
            });
        }
        GdkWindowFilterResult::Continue
    });
    me.set(Some(reentrant));
    session.run(window.resize(60.0, 50.0)).unwrap();
    assert_eq!(configures(&session), 1);
    session.run(window.resize(65.0, 50.0)).unwrap();
    assert_eq!(configures(&session), 1);
    assert!(
        added.get() >= 1,
        "the filter added during dispatch runs later"
    );
    assert!(!window.remove_filter(reentrant));
    // Destroying the window drops every filter.
    session.run(window.destroy()).unwrap();
    assert!(!window.remove_filter(first));
}

fn motion(window: &GdkWindow, root: u32, x: i16) -> X11Event {
    X11Event {
        sequence: Some(1),
        synthetic: false,
        kind: X11EventKind::Input(X11InputEvent {
            kind: X11InputKind::Motion,
            detail: 0,
            time_ms: 10,
            root,
            window: window.native_window().id(),
            child: 0,
            root_x: x,
            root_y: 5,
            x,
            y: 5,
            state: 0,
            same_screen: true,
        }),
    }
}

#[test]
fn event_compression_merges_queued_motions_until_it_is_turned_off() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = session.toplevel(0, 0, 40, 40);
    let root = session.display.get_default_screen().get_root_window().id();
    assert!(window.get_event_compression(), "GTK default TRUE");
    let seen = Rc::new(RefCell::new(Vec::new()));
    let record = seen.clone();
    window.connect_event(move |event| {
        if let X11EventKind::Input(input) = &event.kind {
            record.borrow_mut().push(input.x);
        }
    });
    for x in [1, 2, 3] {
        window.queue_event(motion(&window, root, x)).unwrap();
    }
    window.process_queued_events().unwrap();
    assert_eq!(
        *seen.borrow(),
        [3],
        "the newest motion replaces queued ones"
    );
    seen.borrow_mut().clear();
    window.set_event_compression(false).unwrap();
    assert!(!window.get_event_compression());
    for x in [4, 5] {
        window.queue_event(motion(&window, root, x)).unwrap();
    }
    window.process_queued_events().unwrap();
    assert_eq!(*seen.borrow(), [4, 5]);
    // Motions of another window are refused and handed back.
    let other = session.toplevel(0, 0, 5, 5);
    assert!(window.queue_event(motion(&other, root, 9)).is_err());
    window.set_event_compression(true).unwrap();
    assert!(window.get_event_compression());
    session.run(window.destroy()).unwrap();
    assert!(matches!(
        window.set_event_compression(false),
        Err(GdkWindowError::Destroyed)
    ));
    assert!(window.queue_event(motion(&window, root, 1)).is_err());
}

#[test]
fn device_masks_select_per_device_and_source_masks_follow_floating_devices() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = shown_toplevel(&session, 0, 0, 60, 60);
    let seat = session.display.get_default_seat().unwrap();
    let pointer = seat.get_pointer().unwrap();
    let keyboard = seat.get_keyboard().unwrap();
    assert_eq!(
        window.get_device_events(&pointer).unwrap(),
        GdkEventMask::default()
    );
    assert_eq!(
        window.get_source_events(GdkInputSource::Mouse),
        GdkEventMask::default()
    );
    session
        .run(window.set_device_events(&pointer, GdkEventMask::BUTTON_PRESS))
        .unwrap();
    assert_eq!(
        window.get_device_events(&pointer).unwrap(),
        GdkEventMask::BUTTON_PRESS
    );
    assert_eq!(
        window.get_device_events(&keyboard).unwrap(),
        GdkEventMask::default()
    );
    assert_eq!(
        window.get_events(),
        GdkEventMask::default(),
        "separate mask"
    );
    session
        .run(window.set_device_events(&pointer, GdkEventMask::default()))
        .unwrap();
    assert_eq!(
        window.get_device_events(&pointer).unwrap(),
        GdkEventMask::default()
    );
    // A source mask reaches the floating devices of that source.
    fake.tool_ok("xinput", &["float", "Xvfb mouse"]);
    let floating = |session: &FakeSession| {
        device_named(session, "Xvfb mouse")
            .filter(|device| device.get_device_type() == GdkDeviceType::Floating)
    };
    assert!(pump_until(&session, || floating(&session).is_some()));
    let mouse = floating(&session).unwrap();
    let source = mouse.get_source();
    let mask = GdkEventMask::BUTTON_PRESS.union(GdkEventMask::POINTER_MOTION);
    session.run(window.set_source_events(source, mask)).unwrap();
    assert_eq!(window.get_source_events(source), mask);
    assert_eq!(window.get_device_events(&mouse).unwrap(), mask);
    assert_eq!(
        window.get_device_events(&pointer).unwrap(),
        GdkEventMask::default(),
        "masters are not touched"
    );
    session
        .run(window.set_source_events(source, GdkEventMask::default()))
        .unwrap();
    assert_eq!(window.get_source_events(source), GdkEventMask::default());
    assert_eq!(
        window.get_device_events(&mouse).unwrap(),
        GdkEventMask::default()
    );
    // Devices of another display refuse; destroyed windows read empty and refuse writes.
    let other = FakeX::plain();
    let stranger = FakeSession::open(&other);
    let foreign = stranger
        .display
        .get_default_seat()
        .unwrap()
        .get_pointer()
        .unwrap();
    assert!(matches!(
        window.get_device_events(&foreign),
        Err(GdkWindowError::WrongDisplay)
    ));
    assert!(
        session
            .run(window.set_device_events(&foreign, GdkEventMask::BUTTON_PRESS))
            .is_err()
    );
    session
        .run(window.set_device_events(&pointer, GdkEventMask::BUTTON_PRESS))
        .unwrap();
    session.run(window.destroy()).unwrap();
    assert_eq!(
        window.get_device_events(&pointer).unwrap(),
        GdkEventMask::default()
    );
    assert!(
        session
            .run(window.set_device_events(&pointer, GdkEventMask::BUTTON_PRESS))
            .is_err()
    );
    assert!(session.run(window.set_source_events(source, mask)).is_err());
}

#[test]
fn support_multidevice_is_a_plain_flag_of_live_windows() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = session.toplevel(0, 0, 10, 10);
    assert!(!window.get_support_multidevice(), "GTK default FALSE");
    window.set_support_multidevice(true);
    assert!(window.get_support_multidevice());
    window.set_support_multidevice(true);
    assert!(window.get_support_multidevice(), "idempotent");
    window.set_support_multidevice(false);
    assert!(!window.get_support_multidevice());
    window.set_support_multidevice(true);
    session.run(window.destroy()).unwrap();
    assert!(!window.get_support_multidevice());
    window.set_support_multidevice(true);
    assert!(
        !window.get_support_multidevice(),
        "destroyed windows ignore it"
    );
}

#[test]
fn pass_through_lets_clicks_reach_the_window_below_except_on_children() {
    let fake = FakeX::plain();
    let session = FakeSession::open_core(&fake);
    let press = GdkEventMask::BUTTON_PRESS;
    let toplevel = shown_toplevel(&session, 0, 0, 100, 100);
    let middle = shown_child(&session, &toplevel, (10, 10, 40, 40));
    let leaf = shown_child(&session, &middle, (5, 5, 10, 10));
    for window in [&toplevel, &middle, &leaf] {
        session.run(window.set_events(press)).unwrap();
    }
    pump_for(&session, SETTLE);
    let id = |window: &GdkWindow| u64::from(window.native_window().id());
    assert!(!middle.get_pass_through());
    click_at(&fake, 40, 40, 1);
    assert_eq!(press_window(&session), Some(id(&middle)));
    session.run(middle.set_pass_through(true)).unwrap();
    assert!(middle.get_pass_through());
    assert_server_shape(&session, &middle, X11ShapeKind::Input, &[(5, 5, 10, 10)]);
    click_at(&fake, 40, 40, 1);
    assert_eq!(
        press_window(&session),
        Some(id(&toplevel)),
        "passed through"
    );
    click_at(&fake, 17, 17, 1);
    assert_eq!(
        press_window(&session),
        Some(id(&leaf)),
        "children still catch"
    );
    // The admitted area follows the children; setting the same value again is harmless.
    session.run(leaf.move_window(20.0, 20.0)).unwrap();
    session.run(middle.set_pass_through(true)).unwrap();
    assert_server_shape(&session, &middle, X11ShapeKind::Input, &[(20, 20, 10, 10)]);
    // An input shape set meanwhile is kept and restored when pass-through ends.
    session
        .run(middle.input_shape_combine_region(
            Some(&[crate::gdk_g06_support::rect((0, 0, 30, 30))]),
            0.0,
            0.0,
        ))
        .unwrap();
    assert_server_shape(&session, &middle, X11ShapeKind::Input, &[(20, 20, 10, 10)]);
    session.run(middle.set_pass_through(false)).unwrap();
    assert!(!middle.get_pass_through());
    assert_server_shape(&session, &middle, X11ShapeKind::Input, &[(0, 0, 30, 30)]);
    click_at(&fake, 20, 20, 1);
    assert_eq!(press_window(&session), Some(id(&middle)));
    session.run(middle.destroy()).unwrap();
    assert!(matches!(
        session.run(middle.set_pass_through(true)),
        Err(GdkWindowError::Destroyed)
    ));
}

#[test]
fn pointer_queries_report_window_coordinates_modifiers_and_the_child_below() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let toplevel = shown_toplevel(&session, 100, 100, 200, 100);
    let inner = shown_child(&session, &toplevel, (20, 30, 40, 20));
    let pointer = session
        .display
        .get_default_seat()
        .unwrap()
        .get_pointer()
        .unwrap();
    move_to(&fake, 125, 135);
    let position = session.run(toplevel.get_device_position(&pointer)).unwrap();
    assert_eq!((position.x, position.y), (25, 35));
    assert!(
        position
            .observation
            .window
            .as_ref()
            .is_some_and(|child| child.native_window() == inner.native_window())
    );
    assert_eq!(position.observation.pointer.modifiers & BUTTON1_MODIFIER, 0);
    let precise = session
        .run(inner.get_device_position_double(&pointer))
        .unwrap();
    assert_eq!((precise.pointer.x, precise.pointer.y), (5.0, 5.0));
    assert!(precise.window.is_none(), "no child below in the leaf");
    let legacy = session.run(toplevel.get_pointer()).unwrap();
    assert_eq!((legacy.x, legacy.y), (25.0, 35.0));
    assert_eq!((legacy.root_x, legacy.root_y), (125.0, 135.0));
    // gdk_window_at_pointer: the deepest window and the position inside it.
    let at = session
        .run(hex_toolkit::gdk_desktop::window_at_pointer(
            &session.manager,
        ))
        .unwrap()
        .expect("a window under the pointer");
    assert_eq!(at.window.native_id(), inner.native_window().id());
    assert_eq!((at.x, at.y), (5, 5));
    move_to(&fake, 105, 105);
    let at = session
        .run(hex_toolkit::gdk_desktop::window_at_pointer(
            &session.manager,
        ))
        .unwrap()
        .unwrap();
    assert_eq!(at.window.native_id(), toplevel.native_window().id());
    assert_eq!((at.x, at.y), (5, 5));
    // A held button shows in the modifiers.
    fake.tool_ok("xdotool", &["mousedown", "1"]);
    let held = session.run(toplevel.get_pointer()).unwrap();
    assert_ne!(held.device.modifiers & BUTTON1_MODIFIER, 0);
    fake.tool_ok("xdotool", &["mouseup", "1"]);
    // Outside every toolkit window: no window, coordinates relative to the asked window.
    move_to(&fake, 600, 400);
    assert!(
        session
            .run(hex_toolkit::gdk_desktop::window_at_pointer(
                &session.manager
            ))
            .unwrap()
            .is_none()
    );
    let outside = session.run(toplevel.get_device_position(&pointer)).unwrap();
    assert_eq!((outside.x, outside.y), (500, 300));
    assert!(outside.observation.window.is_none());
    // Keyboards and foreign devices refuse; destroyed windows refuse.
    let other = FakeX::plain();
    let stranger = FakeSession::open(&other);
    let foreign = stranger
        .display
        .get_default_seat()
        .unwrap()
        .get_pointer()
        .unwrap();
    assert!(session.run(toplevel.get_device_position(&foreign)).is_err());
    session.run(inner.destroy()).unwrap();
    assert!(session.run(inner.get_pointer()).is_err());
    assert!(
        session
            .run(inner.get_device_position_double(&pointer))
            .is_err()
    );
}

fn cursor(session: &FakeSession, raw: i32) -> GdkCursor {
    GdkCursor::new_for_display(
        &session.display.identity(),
        GdkCursorType::from_raw(raw).unwrap(),
        &GdkCursorTheme::default(),
    )
    .unwrap()
}

#[test]
fn cursors_notify_on_every_set_and_device_cursors_are_per_master_pointer() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = shown_toplevel(&session, 0, 0, 40, 40);
    let watch = cursor(&session, 150);
    let xterm = cursor(&session, 152);
    assert!(
        window.get_cursor().unwrap().is_none(),
        "no cursor by default"
    );
    let notified = Rc::new(Cell::new(0));
    let count = notified.clone();
    let observer = window.connect_cursor_notify(move |window| {
        count.set(count.get() + 1);
        assert!(!window.is_destroyed());
    });
    session.run(window.set_cursor(Some(&watch))).unwrap();
    assert_eq!(notified.get(), 1);
    let kind = |cursor: Option<GdkCursor>| cursor.map(|cursor| cursor.get_cursor_type());
    assert_eq!(
        kind(window.get_cursor().unwrap()),
        Some(watch.get_cursor_type())
    );
    // GTK notifies on every call, also for the same cursor and for unsetting.
    session.run(window.set_cursor(Some(&watch))).unwrap();
    assert_eq!(notified.get(), 2);
    session.run(window.set_cursor(None)).unwrap();
    assert_eq!(notified.get(), 3);
    assert!(window.get_cursor().unwrap().is_none());
    // Device cursors: masters only, never keyboards, and independent of the window cursor.
    let seat = session.display.get_default_seat().unwrap();
    let pointer = seat.get_pointer().unwrap();
    let keyboard = seat.get_keyboard().unwrap();
    assert!(window.get_device_cursor(&pointer).unwrap().is_none());
    session.run(window.set_cursor(Some(&watch))).unwrap();
    session
        .run(window.set_device_cursor(&pointer, Some(&xterm)))
        .unwrap();
    assert_eq!(
        kind(window.get_device_cursor(&pointer).unwrap()),
        Some(xterm.get_cursor_type())
    );
    assert_eq!(
        kind(window.get_cursor().unwrap()),
        Some(watch.get_cursor_type())
    );
    assert!(matches!(
        window.get_device_cursor(&keyboard),
        Err(GdkWindowError::UnsupportedDevice)
    ));
    assert!(
        session
            .run(window.set_device_cursor(&keyboard, Some(&xterm)))
            .is_err()
    );
    let slave = pointer
        .list_slave_devices()
        .into_iter()
        .next()
        .expect("a slave");
    assert!(matches!(
        window.get_device_cursor(&slave),
        Err(GdkWindowError::UnsupportedDevice)
    ));
    session
        .run(window.set_device_cursor(&pointer, None))
        .unwrap();
    assert!(window.get_device_cursor(&pointer).unwrap().is_none());
    // Cursors of another display refuse.
    let other = FakeX::plain();
    let stranger = FakeSession::open(&other);
    let foreign = cursor(&stranger, 150);
    let before = notified.get();
    assert!(matches!(
        session.run(window.set_cursor(Some(&foreign))),
        Err(GdkWindowError::WrongDisplay)
    ));
    assert_eq!(notified.get(), before, "refusals do not notify");
    // Disconnected observers stay silent; destroyed windows refuse without notifying.
    assert!(window.disconnect_cursor_notify(observer));
    session.run(window.set_cursor(None)).unwrap();
    assert_eq!(notified.get(), before);
    let again = notified.clone();
    window.connect_cursor_notify(move |_| again.set(again.get() + 1));
    session.run(window.destroy()).unwrap();
    assert!(
        window.get_cursor().unwrap().is_none(),
        "destroy drops the cursor"
    );
    assert!(session.run(window.set_cursor(Some(&watch))).is_err());
    assert_eq!(notified.get(), before);
    assert!(
        session
            .run(window.set_device_cursor(&pointer, Some(&xterm)))
            .is_err()
    );
}

fn button_event(session: &FakeSession, fake: &FakeX, window: &GdkWindow) -> GdkEvent {
    session
        .run(window.set_events(GdkEventMask::BUTTON_PRESS.union(GdkEventMask::KEY_PRESS)))
        .unwrap();
    pump_for(session, SETTLE);
    click_at(fake, 10, 12, 3);
    next_event(session, |event| {
        event.get_event_type() == GdkEventType::ButtonPress
    })
    .expect("a press")
}

#[test]
fn window_menus_are_asked_from_a_supporting_wm_for_button_events_only() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = shown_toplevel(&session, 0, 0, 60, 60);
    let press = button_event(&session, &fake, &window);
    // Without a window manager advertising _GTK_SHOW_WINDOW_MENU nothing is sent.
    assert!(!session.run(window.show_window_menu(&press)).unwrap());
    session.pose_as_window_manager(&["_GTK_SHOW_WINDOW_MENU"]);
    let mut watch = fake.watch_root(&["substructure"]);
    std::thread::sleep(SETTLE);
    assert!(session.run(window.show_window_menu(&press)).unwrap());
    assert!(
        watch.wait_for("_GTK_SHOW_WINDOW_MENU", Duration::from_secs(3)),
        "the request reaches the root: {}",
        watch.text()
    );
    let text = watch.text();
    assert!(text.contains("ClientMessage"), "{text}");
    // Other events are declined (GTK returns FALSE).
    fake.tool_ok("xdotool", &["mousemove", "20", "20"]);
    let map = session
        .run(window.set_events(GdkEventMask::STRUCTURE))
        .map(|_| ());
    assert!(map.is_ok());
    session.run(window.hide()).unwrap();
    session.run(window.show()).unwrap();
    let mapped = next_event(&session, |event| {
        event.get_event_type() == GdkEventType::Map
    })
    .expect("a map event");
    assert!(!session.run(window.show_window_menu(&mapped)).unwrap());
    session.run(window.destroy()).unwrap();
    assert!(matches!(
        session.run(window.show_window_menu(&press)),
        Err(GdkWindowError::Destroyed)
    ));
}

#[test]
fn register_dnd_advertises_xdnd_and_the_drag_protocol_reads_it_back() {
    use hex_toolkit::gdk_drag::GdkDragProtocol;
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = shown_toplevel(&session, 0, 0, 30, 30);
    let unregistered = session.run(window.get_drag_protocol()).unwrap();
    assert_eq!(unregistered.protocol, GdkDragProtocol::None);
    session.run(window.register_dnd()).unwrap();
    let aware = crate::gdk_g06_support::xprop(&fake, &window, "XdndAware");
    // Version 5 is written as an ATOM word; xprop names atom 5 (BITMAP).
    assert!(aware.contains("XdndAware(ATOM) = BITMAP"), "{aware}");
    // Registering again writes nothing new.
    session.run(window.register_dnd()).unwrap();
    let info = session.run(window.get_drag_protocol()).unwrap();
    assert_eq!(info.protocol, GdkDragProtocol::Xdnd);
    assert_eq!(info.version, Some(5));
    assert_eq!(
        info.target.map(|target| target.id()),
        Some(window.native_window().id())
    );
    session.run(window.destroy()).unwrap();
    assert!(matches!(
        session.run(window.register_dnd()),
        Err(GdkWindowError::Destroyed)
    ));
    assert!(session.run(window.get_drag_protocol()).is_err());
}

#[test]
fn source_masks_reach_devices_that_float_after_they_were_set() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = shown_toplevel(&session, 0, 0, 30, 30);
    let mouse = device_named(&session, "Xvfb mouse").expect("the Xvfb mouse");
    let source = mouse.get_source();
    let mask = GdkEventMask::BUTTON_PRESS.union(GdkEventMask::BUTTON_RELEASE);
    // Set while the mouse is a slave: only remembered for the source.
    session.run(window.set_source_events(source, mask)).unwrap();
    assert_eq!(window.get_source_events(source), mask);
    assert_eq!(
        window.get_device_events(&mouse).unwrap(),
        GdkEventMask::default()
    );
    // Once floated, the device of that source takes the remembered mask; reconciling again
    // changes nothing.
    fake.tool_ok("xinput", &["float", "Xvfb mouse"]);
    let floating = |session: &FakeSession| {
        device_named(session, "Xvfb mouse")
            .filter(|device| device.get_device_type() == GdkDeviceType::Floating)
    };
    assert!(pump_until(&session, || floating(&session).is_some()));
    let mouse = floating(&session).unwrap();
    session.run(window.reconcile_source_events()).unwrap();
    assert!(pump_until(&session, || window
        .get_device_events(&mouse)
        .ok()
        == Some(mask)));
    session.run(window.reconcile_source_events()).unwrap();
    assert_eq!(window.get_device_events(&mouse).unwrap(), mask);
    // With a bound context, reattaching makes it a slave that loses the mask, and floating it
    // again restores the mask from the context's task.
    window.bind_device_policy_context(Some(&session.context));
    fake.tool_ok(
        "xinput",
        &["reattach", "Xvfb mouse", "Virtual core pointer"],
    );
    let slave = |session: &FakeSession| {
        device_named(session, "Xvfb mouse")
            .filter(|device| device.get_device_type() == GdkDeviceType::Slave)
    };
    assert!(pump_until(&session, || slave(&session).is_some_and(
        |device| { window.get_device_events(&device).ok() == Some(GdkEventMask::default()) }
    )));
    fake.tool_ok("xinput", &["float", "Xvfb mouse"]);
    assert!(pump_until(&session, || floating(&session).is_some_and(
        |device| window.get_device_events(&device).ok() == Some(mask)
    )));
    // Clearing the source mask clears the floating device too.
    let mouse = floating(&session).unwrap();
    session
        .run(window.set_source_events(source, GdkEventMask::default()))
        .unwrap();
    assert_eq!(
        window.get_device_events(&mouse).unwrap(),
        GdkEventMask::default()
    );
    window.bind_device_policy_context(None);
    session.run(window.destroy()).unwrap();
    assert!(session.run(window.reconcile_source_events()).is_err());
}

#[test]
fn input_only_windows_catch_clicks_but_never_paint() {
    use crate::gdk_g06_support::{rect, window_in};
    use hex_toolkit::gdk_window::{GdkNativeWindowType, GdkWindowWindowClass};
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let toplevel = shown_toplevel(&session, 0, 0, 60, 60);
    let catcher = window_in(
        &session,
        Some(&toplevel),
        GdkWindowWindowClass::InputOnly,
        GdkNativeWindowType::Child,
        (10, 10, 20, 20),
    );
    session.run(catcher.show()).unwrap();
    session
        .run(catcher.set_events(GdkEventMask::BUTTON_PRESS))
        .unwrap();
    session
        .run(toplevel.set_events(GdkEventMask::BUTTON_PRESS))
        .unwrap();
    pump_for(&session, SETTLE);
    assert!(session.run(catcher.is_input_only()).unwrap());
    click_at(&fake, 15, 15, 1);
    assert_eq!(
        press_window(&session),
        Some(u64::from(catcher.native_window().id()))
    );
    click_at(&fake, 40, 40, 1);
    assert_eq!(
        press_window(&session),
        Some(u64::from(toplevel.native_window().id()))
    );
    // No painting: no paint frames, no damage, no background, no composite redirection.
    assert!(matches!(
        session.run(catcher.begin_paint_rect(rect((0, 0, 5, 5)))),
        Err(GdkWindowError::WrongWindowType)
    ));
    session.run(catcher.invalidate_rect(None, false)).unwrap();
    assert!(session.run(catcher.get_update_area()).unwrap().is_empty());
    assert!(catcher.get_background_pattern().is_none());
    assert!(session.run(catcher.set_composited(true)).is_err());
    // Its server class is fixed: shapes still apply to its input.
    session
        .run(catcher.input_shape_combine_region(Some(&[rect((0, 0, 5, 5))]), 0.0, 0.0))
        .unwrap();
    assert_server_shape(&session, &catcher, X11ShapeKind::Input, &[(0, 0, 5, 5)]);
    click_at(&fake, 25, 25, 1);
    assert_eq!(
        press_window(&session),
        Some(u64::from(toplevel.native_window().id())),
        "outside its input shape the click falls to the parent"
    );
    session.run(catcher.destroy()).unwrap();
    assert!(session.run(catcher.is_input_only()).is_err());
}

#[test]
fn pass_through_input_follows_children_that_appear_move_and_vanish() {
    use crate::gdk_g06_support::child;
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let toplevel = shown_toplevel(&session, 0, 0, 100, 100);
    let middle = shown_child(&session, &toplevel, (10, 10, 60, 60));
    session.run(middle.set_pass_through(true)).unwrap();
    assert_server_shape(&session, &middle, X11ShapeKind::Input, &[]);
    // Mapping, moving and destroying children update the admitted area without a refresh.
    let first = child(&session, &middle, (0, 0, 10, 10));
    session.run(first.show()).unwrap();
    session.run(session.display.sync()).unwrap();
    assert_server_shape(&session, &middle, X11ShapeKind::Input, &[(0, 0, 10, 10)]);
    let second = shown_child(&session, &middle, (30, 30, 5, 5));
    assert_server_shape(
        &session,
        &middle,
        X11ShapeKind::Input,
        &[(0, 0, 10, 10), (30, 30, 5, 5)],
    );
    session.run(first.move_window(20.0, 0.0)).unwrap();
    session.run(session.display.sync()).unwrap();
    assert_server_shape(
        &session,
        &middle,
        X11ShapeKind::Input,
        &[(20, 0, 10, 10), (30, 30, 5, 5)],
    );
    session.run(second.hide()).unwrap();
    session.run(session.display.sync()).unwrap();
    assert_server_shape(&session, &middle, X11ShapeKind::Input, &[(20, 0, 10, 10)]);
    session.run(first.destroy()).unwrap();
    session.run(session.display.sync()).unwrap();
    assert_server_shape(&session, &middle, X11ShapeKind::Input, &[]);
    // Turning it off restores the full default input area.
    session.run(middle.set_pass_through(false)).unwrap();
    assert_server_shape(&session, &middle, X11ShapeKind::Input, &[(0, 0, 60, 60)]);
    session.run(second.show()).unwrap();
    session.run(session.display.sync()).unwrap();
    assert_server_shape(&session, &middle, X11ShapeKind::Input, &[(0, 0, 60, 60)]);
}

#[test]
fn presses_on_a_scroll_only_child_go_to_the_selecting_parent_in_its_coordinates() {
    use hex_toolkit::gdk_event::GdkEventPoint;
    // GTK's get_event_window: a child selecting only scrolling (so XI2 presses reach it
    // natively) passes button presses up to the nearest window selecting them.
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let toplevel = shown_toplevel(&session, 0, 0, 80, 80);
    let inner = shown_child(&session, &toplevel, (30, 30, 20, 20));
    session.run(inner.set_events(GdkEventMask::SCROLL)).unwrap();
    session
        .run(toplevel.set_events(GdkEventMask::BUTTON_PRESS))
        .unwrap();
    pump_for(&session, SETTLE);
    click_at(&fake, 40, 41, 1);
    let press = next_event(&session, |event| {
        event.get_event_type() == GdkEventType::ButtonPress
    })
    .expect("the press is delivered");
    assert_eq!(
        press.get_window().map(|window| window.native_id()),
        Some(u64::from(toplevel.native_window().id()))
    );
    assert_eq!(press.get_coords(), Some(GdkEventPoint { x: 40.0, y: 41.0 }));
    // Without any selecting ancestor the press is dropped.
    session
        .run(toplevel.set_events(GdkEventMask::default()))
        .unwrap();
    click_at(&fake, 40, 41, 1);
    assert_eq!(presses_on(&session, &toplevel), 0);
    assert_eq!(presses_on(&session, &inner), 0);
}
