//! Module: hex_toolkit.tests.verify_gdk.g01.displays
//! Purpose: Prove GdkDisplay and GdkDisplayManager opening, defaults, closing, requests, event
//! queues, pointer queries and capability answers on private fake servers.
//! Created: 2026-11-21
//! Architecture: Tests start one to three Xvfb servers through the fake kit and drive the native
//! futures on their session context. Signal orders and closing behaviour follow GTK 3.24.52 as
//! probed on the same servers (V/probes/g01/display_probe.c, second.sh).

use crate::fakes::{FakeSession, FakeX, FakeXOptions, NATIVE_TIMEOUT};
use hex_toolkit::gdk_desktop::{
    GDK_CURRENT_TIME, GdkDesktopError, GdkDisplayOpening, GdkNativeDesktopError,
    GdkNativeDisplayManager,
};
use hex_toolkit::x11::{X11Event, X11EventKind};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const WARP_X: i16 = 100;
const WARP_Y: i16 = 50;
const FAR_AWAY: i16 = 5000;
const STARTUP_ID: &str = "gdk-g01-startup-notification";
const ROOT_WATCH_TIMEOUT: Duration = Duration::from_secs(3);
const DOUBLE_CLICK_TIME: u32 = 400;
const DOUBLE_CLICK_DISTANCE: u32 = 9;
/// Xvfb lets cursors grow to 128 pixels square.
const XVFB_MAX_CURSOR: (u16, u16) = (128, 128);

type Log = Rc<RefCell<Vec<String>>>;

fn log() -> Log {
    Rc::new(RefCell::new(Vec::new()))
}

fn expose(window: u32, x: u16) -> X11Event {
    X11Event {
        sequence: Some(0),
        synthetic: true,
        kind: X11EventKind::Expose {
            window,
            x,
            y: 0,
            width: 1,
            height: 1,
            remaining: 0,
        },
    }
}

#[test]
fn the_first_display_becomes_default_between_opened_handlers_and_display_opened() {
    let fake = FakeX::plain();
    let name = fake.name();
    let manager = GdkNativeDisplayManager::new();
    let context = hex_toolkit::MainContext::new();
    let seen = log();
    let sink = seen.clone();
    let observed = manager.clone();
    manager.connect_default_changed(move |display| {
        let name = display
            .as_ref()
            .map(|display| display.get_name().to_owned());
        sink.borrow_mut().push(format!("default {name:?}"));
    });
    let sink = seen.clone();
    manager.connect_display_opened(move |display| {
        let default = observed.get_display();
        sink.borrow_mut().push(format!(
            "display-opened {} default {default:?}",
            display.get_name()
        ));
    });
    let opening = GdkDisplayOpening::new();
    let sink = seen.clone();
    let observed = manager.clone();
    opening.connect_opened(move |display| {
        let listed = observed.list_displays().len();
        sink.borrow_mut()
            .push(format!("opened {} listed {listed}", display.get_name()));
    });
    let sink = seen.clone();
    let observed = manager.clone();
    opening.connect_opened_after(move |_| {
        sink.borrow_mut()
            .push(format!("opened-after default {:?}", observed.get_display()));
    });
    assert!(manager.get_default_display().is_none());
    assert!(manager.list_displays().is_empty());
    assert!(manager.get_display().is_none());
    let display = context
        .wait_future(
            manager.open_display_with_opening(&name, None, NATIVE_TIMEOUT, &opening),
            NATIVE_TIMEOUT,
        )
        .unwrap()
        .expect("fake display opens");
    assert_eq!(
        *seen.borrow(),
        vec![
            format!("opened {name} listed 0"),
            format!("default Some({name:?})"),
            format!("display-opened {name} default Some({name:?})"),
            format!("opened-after default Some({name:?})"),
        ],
        "opened runs before the manager registers the display, as GDK's run-last class handler"
    );
    assert_eq!(display.get_name(), name);
    assert!(!display.is_closed());
    assert!(
        manager
            .get_default_display()
            .is_some_and(|d| d.identity() == display.identity())
    );
    assert_eq!(manager.get_display(), Some(name.clone()));
    assert_eq!(manager.list_displays().len(), 1);
    assert_eq!(
        manager
            .get_default_screen()
            .map(|screen| screen.get_number()),
        Some(0)
    );
    assert_eq!(
        manager.get().list_displays().len(),
        1,
        "get returns the same manager"
    );

    let reused = context
        .wait_future(
            manager.open_display_with_opening(&name, None, NATIVE_TIMEOUT, &opening),
            NATIVE_TIMEOUT,
        )
        .unwrap();
    assert!(
        matches!(reused, Err(GdkNativeDesktopError::OpeningAlreadyUsed)),
        "an opening observer registry serves one opening"
    );
    assert_eq!(seen.borrow().len(), 4, "a refused opening emits nothing");
}

#[test]
fn a_second_display_is_listed_first_and_the_default_moves_only_when_set() {
    let first = FakeX::plain();
    let second = FakeX::start(FakeXOptions::screen(400, 300, 16));
    let session = FakeSession::open(&first);
    let defaults = log();
    let sink = defaults.clone();
    session.manager.connect_default_changed(move |display| {
        let name = display
            .as_ref()
            .map(|display| display.get_name().to_owned());
        sink.borrow_mut().push(format!("{name:?}"));
    });
    let opened = Rc::new(Cell::new(0));
    let counter = opened.clone();
    session
        .manager
        .connect_display_opened(move |_| counter.set(counter.get() + 1));
    let other = session.open_more(&second.name());
    assert_eq!(
        opened.get(),
        1,
        "display-opened fires once for the new display"
    );
    assert!(
        defaults.borrow().is_empty(),
        "the default stays on the first display"
    );
    let names: Vec<_> = session
        .manager
        .list_displays()
        .iter()
        .map(|display| display.get_name().to_owned())
        .collect();
    assert_eq!(
        names,
        vec![second.name(), first.name()],
        "newest first, as GDK prepends"
    );
    assert_eq!(session.manager.get_display(), Some(first.name()));

    session.manager.set_default_display(Some(&other)).unwrap();
    assert_eq!(
        *defaults.borrow(),
        vec![format!("{:?}", Some(second.name()))]
    );
    assert_eq!(session.manager.get_display(), Some(second.name()));
    assert_eq!(session.manager.screen_width().unwrap(), 400.0);
    assert_eq!(
        session.manager.query_depths().unwrap(),
        vec![32, 16],
        "free functions follow the new default display"
    );

    session.manager.set_default_display(None).unwrap();
    assert_eq!(defaults.borrow().last().map(String::as_str), Some("None"));
    assert!(session.manager.get_default_display().is_none());
    assert!(session.manager.get_display().is_none());
    assert!(session.manager.screen_width().is_err());
    assert!(matches!(
        session.run(session.manager.flush()),
        Err(GdkNativeDesktopError::Stale)
    ));
    assert!(session.run(session.manager.beep()).is_err());
    assert_eq!(
        session.manager.list_displays().len(),
        2,
        "unsetting closes nothing"
    );

    let stranger = FakeSession::open(&first);
    assert!(
        matches!(
            session.manager.set_default_display(Some(&stranger.display)),
            Err(GdkNativeDesktopError::Stale)
        ),
        "a display of another manager cannot become this manager's default"
    );
    other.close();
    assert!(
        session.manager.set_default_display(Some(&other)).is_err(),
        "a closed display cannot become the default"
    );
}

#[test]
fn closing_the_default_display_hands_the_default_to_the_newest_remaining_display() {
    let first = FakeX::plain();
    let second = FakeX::plain();
    let session = FakeSession::open(&first);
    let other = session.open_more(&second.name());
    let seen = log();
    let sink = seen.clone();
    session.manager.connect_default_changed(move |display| {
        let name = display
            .as_ref()
            .map(|display| display.get_name().to_owned());
        sink.borrow_mut().push(format!("default {name:?}"));
    });
    let sink = seen.clone();
    session
        .display
        .connect_closed(move |error| sink.borrow_mut().push(format!("closed {error}")));
    session.display.close();
    assert_eq!(
        *seen.borrow(),
        vec![
            "closed false".to_owned(),
            format!("default {:?}", Some(second.name())),
        ],
        "closed runs before GDK's dispose hands the default over"
    );
    assert!(session.display.is_closed());
    assert_eq!(session.manager.get_display(), Some(second.name()));
    assert_eq!(session.manager.list_displays().len(), 1);

    session.display.close();
    assert_eq!(seen.borrow().len(), 2, "a second close emits nothing");
    other.close();
    assert_eq!(
        seen.borrow().last().map(String::as_str),
        Some("default None")
    );
    assert!(session.manager.get_default_display().is_none());
    assert!(session.manager.list_displays().is_empty());
    assert!(session.run(session.manager.beep()).is_err());
    assert!(session.run(session.manager.flush()).is_err());
    assert!(session.manager.get_display().is_none());
    assert!(
        session
            .run(session.manager.notify_startup_complete_with_id(STARTUP_ID))
            .is_err()
    );
    assert!(
        session.manager.get().list_displays().is_empty(),
        "the manager outlives displays"
    );
}

#[test]
fn closing_emits_closed_once_without_removing_monitors_or_seats() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = session.display.clone();
    let seen = log();
    for (signal, sink) in [
        ("monitor-removed", seen.clone()),
        ("seat-removed", seen.clone()),
    ] {
        if signal == "monitor-removed" {
            display.connect_monitor_removed(move |_| sink.borrow_mut().push(signal.to_owned()));
        } else {
            display.connect_seat_removed(move |_| sink.borrow_mut().push(signal.to_owned()));
        }
    }
    let monitor = display.get_monitor(0).expect("the fake has a monitor");
    let sink = seen.clone();
    monitor.connect_invalidate(move |_| sink.borrow_mut().push("invalidate".to_owned()));
    let sink = seen.clone();
    let reentrant = display.clone();
    display.connect_closed(move |error| {
        // Reentrant close and queries from the handler see the closed state.
        reentrant.close();
        sink.borrow_mut().push(format!(
            "closed {error} closed={} monitors={}",
            reentrant.is_closed(),
            reentrant.get_n_monitors()
        ));
    });
    display.close();
    assert_eq!(
        *seen.borrow(),
        vec!["closed false closed=true monitors=1".to_owned()],
        "GDK emits only closed; monitors and seats are not removed one by one"
    );
    assert!(
        !monitor.is_valid(),
        "monitors of a closed display are no longer valid"
    );
}

#[test]
fn requests_on_a_closed_display_are_refused_while_its_identity_stays_readable() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = session.display.clone();
    let name = display.get_name().to_owned();
    display.close();
    assert!(display.is_closed() && display.identity().is_closed());
    assert_eq!(display.get_name(), name, "the name survives closing");
    assert_eq!(display.get_default_screen().get_number(), 0);
    assert!(session.run(display.flush()).is_err());
    assert!(session.run(display.sync()).is_err());
    assert!(session.run(display.beep()).is_err());
    assert!(session.run(display.has_pending()).is_err());
    assert!(session.run(display.get_event()).is_err());
    assert!(session.run(display.peek_event()).is_err());
    assert!(
        session
            .run(display.warp_pointer(0, WARP_X, WARP_Y))
            .is_err()
    );
    assert!(session.run(display.get_pointer()).is_err());
    assert!(session.run(display.get_window_at_pointer()).is_err());
    assert!(
        session
            .run(display.pointer_ungrab(GDK_CURRENT_TIME))
            .is_err()
    );
    assert!(
        session
            .run(display.keyboard_ungrab(GDK_CURRENT_TIME))
            .is_err()
    );
    assert!(session.run(display.supports_shapes()).is_err());
    assert!(session.run(display.supports_input_shapes()).is_err());
    assert!(session.run(display.supports_composite()).is_err());
    assert!(session.run(display.supports_cursor_alpha()).is_err());
    assert!(session.run(display.supports_cursor_color()).is_err());
    assert!(
        session
            .run(display.supports_selection_notification())
            .is_err()
    );
    assert!(
        session
            .run(display.supports_clipboard_persistence())
            .is_err()
    );
    assert!(session.run(display.get_maximal_cursor_size()).is_err());
    assert!(
        session
            .run(display.notify_startup_complete(STARTUP_ID))
            .is_err()
    );
    assert!(display.pointer_is_grabbed().is_err());
    assert!(display.get_app_launch_context().is_err());
    assert_eq!(
        display.identity().set_double_click_time(DOUBLE_CLICK_TIME),
        Err(GdkDesktopError::DisplayClosed)
    );
    assert_eq!(
        display
            .identity()
            .set_double_click_distance(DOUBLE_CLICK_DISTANCE),
        Err(GdkDesktopError::DisplayClosed)
    );
    assert!(
        session
            .run(display.refresh_outputs(Default::default()))
            .is_err()
    );
}

#[test]
fn sync_flush_and_beep_reach_the_server_in_order() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = &session.display;
    let bell = session.run(display.beep()).unwrap();
    session.run(display.flush()).unwrap();
    let report = session.run(display.sync()).unwrap();
    assert!(
        report.request.sequence > bell.sequence,
        "the sync barrier follows the bell on the same connection"
    );
    assert!(
        report.errors.is_empty(),
        "the bell raises no protocol error"
    );
    let next = session.run(display.request_serial_snapshot()).unwrap();
    assert_eq!(next.next_sequence(), report.request.sequence + 1);
    session.run(session.manager.beep()).unwrap();
    session.run(session.manager.flush()).unwrap();
}

#[test]
fn put_events_queue_in_order_and_peek_does_not_consume_them() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = &session.display;
    let root = display.get_default_screen().get_root_window().id();
    // Drain anything the server already sent.
    for _ in 0..64 {
        if session.run(display.get_event()).unwrap().is_none() {
            break;
        }
    }
    assert!(
        !session.run(display.has_pending()).unwrap(),
        "an idle display has nothing pending"
    );
    assert_eq!(session.run(display.peek_event()).unwrap(), None);
    assert_eq!(session.run(display.get_event()).unwrap(), None);
    let (first, second) = (expose(root, 1), expose(root, 2));
    display.put_event(first.clone()).unwrap();
    display.put_event(second.clone()).unwrap();
    assert!(session.run(display.has_pending()).unwrap());
    assert_eq!(
        session.run(display.peek_event()).unwrap(),
        Some(first.clone())
    );
    assert_eq!(
        session.run(display.peek_event()).unwrap(),
        Some(first.clone())
    );
    assert_eq!(session.run(display.get_event()).unwrap(), Some(first));
    assert_eq!(session.run(display.get_event()).unwrap(), Some(second));
    assert_eq!(session.run(display.get_event()).unwrap(), None);
    assert!(!session.run(display.has_pending()).unwrap());
}

#[test]
fn warping_moves_the_core_pointer_and_the_server_clamps_it_to_the_screen() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = &session.display;
    let screen = display.get_default_screen();
    session
        .run(display.warp_pointer(0, WARP_X, WARP_Y))
        .unwrap();
    session.run(display.sync()).unwrap();
    let position = session.run(display.get_pointer()).unwrap();
    assert_eq!(
        (position.x, position.y),
        (i32::from(WARP_X), i32::from(WARP_Y))
    );
    assert_eq!(position.screen, screen.identity());
    assert_eq!(position.modifiers, 0);
    assert!(
        session
            .run(display.get_window_at_pointer())
            .unwrap()
            .is_none(),
        "no application window lies under the pointer"
    );

    session
        .run(display.warp_pointer(0, FAR_AWAY, FAR_AWAY))
        .unwrap();
    session.run(display.sync()).unwrap();
    let position = session.run(display.get_pointer()).unwrap();
    assert_eq!(
        (position.x, position.y),
        (639, 479),
        "the server keeps the pointer on the 640x480 screen"
    );
    session
        .run(display.warp_pointer(0, -FAR_AWAY, -FAR_AWAY))
        .unwrap();
    session.run(display.sync()).unwrap();
    let position = session.run(display.get_pointer()).unwrap();
    assert_eq!((position.x, position.y), (0, 0));
    assert!(
        session
            .run(display.warp_pointer(1, WARP_X, WARP_Y))
            .is_err(),
        "a screen the display lacks is refused"
    );
}

#[test]
fn grabs_and_ungrabs_without_grabs_leave_every_device_ungrabbed() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = &session.display;
    let seat = display.get_default_seat().expect("the core seat exists");
    assert_eq!(display.list_seats().len(), 1);
    assert!(display.list_seats()[0] == seat);
    let pointer = seat.get_pointer().expect("the seat has a pointer");
    let keyboard = seat.get_keyboard().expect("the seat has a keyboard");
    assert!(!display.pointer_is_grabbed().unwrap());
    assert!(!display.device_is_grabbed(&pointer).unwrap());
    assert!(!display.device_is_grabbed(&keyboard).unwrap());
    session
        .run(display.pointer_ungrab(GDK_CURRENT_TIME))
        .unwrap();
    session
        .run(display.keyboard_ungrab(GDK_CURRENT_TIME))
        .unwrap();
    session
        .run(session.manager.pointer_ungrab(GDK_CURRENT_TIME))
        .unwrap();
    session
        .run(session.manager.keyboard_ungrab(GDK_CURRENT_TIME))
        .unwrap();
    assert!(!session.manager.pointer_is_grabbed().unwrap());
    assert!(
        !display.pointer_is_grabbed().unwrap(),
        "ungrabbing nothing grabs nothing"
    );
    let other = FakeSession::open(&fake);
    let foreign = other
        .display
        .get_default_seat()
        .unwrap()
        .get_pointer()
        .unwrap();
    assert!(
        display.device_is_grabbed(&foreign).is_err(),
        "a device of another display is refused"
    );
    let devices = display.list_devices();
    assert!(devices.iter().any(|device| *device == pointer));
    let manager = display.get_device_manager();
    let masters = manager.list_devices(hex_toolkit::gdk_device::GdkDeviceType::Master);
    assert!(masters.contains(&pointer) && masters.contains(&keyboard));
}

#[test]
fn capability_answers_follow_the_extensions_the_server_offers() {
    let check = |options: FakeXOptions, expected: [bool; 6]| {
        let fake = FakeX::start(options);
        let session = FakeSession::open(&fake);
        let display = &session.display;
        let answers = [
            session.run(display.supports_shapes()).unwrap(),
            session.run(display.supports_input_shapes()).unwrap(),
            session.run(display.supports_composite()).unwrap(),
            session.run(display.supports_cursor_alpha()).unwrap(),
            session.run(display.supports_cursor_color()).unwrap(),
            session
                .run(display.supports_selection_notification())
                .unwrap(),
        ];
        assert_eq!(
            answers,
            expected,
            "{:?}",
            fake.options().disabled_extensions
        );
        assert!(
            !session
                .run(display.supports_clipboard_persistence())
                .unwrap()
        );
        assert_eq!(
            session.run(display.get_maximal_cursor_size()).unwrap(),
            XVFB_MAX_CURSOR
        );
    };
    let small = || FakeXOptions::screen(320, 240, 24);
    check(small(), [true; 6]);
    check(
        small().without_extension("Composite"),
        [true, true, false, true, true, true],
    );
    check(
        small().without_extension("RENDER"),
        [true, true, true, false, false, true],
    );
    check(
        small().without_extension("XFIXES"),
        [true, true, false, true, true, false],
    );
    check(
        small().without_extension("DAMAGE"),
        [true, true, false, true, true, true],
    );
}

#[test]
fn the_default_cursor_size_follows_screen_height_resources_and_dpi() {
    let sizes = |options: FakeXOptions, resources: Option<&str>| {
        let fake = FakeX::start(options);
        if let Some(resources) = resources {
            fake.load_resources(resources);
        }
        let session = FakeSession::open(&fake);
        session.display.get_default_cursor_size().unwrap()
    };
    assert_eq!(
        sizes(FakeXOptions::screen(640, 480, 24), None),
        (10, 10),
        "the smaller screen side over 48, as XcursorGetDefaultSize"
    );
    assert_eq!(sizes(FakeXOptions::screen(320, 240, 24), None), (5, 5));
    assert_eq!(
        sizes(
            FakeXOptions::screen(320, 240, 24),
            Some("Xcursor.size: 32\n")
        ),
        (32, 32)
    );
    assert_eq!(
        sizes(FakeXOptions::screen(320, 240, 24), Some("Xft.dpi: 144\n")),
        (32, 32),
        "a 144 dpi resource gives 144 * 16 / 72"
    );
}

#[test]
fn double_click_settings_round_trip_on_the_display_identity() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let identity = session.display.identity();
    identity.set_double_click_time(DOUBLE_CLICK_TIME).unwrap();
    identity
        .set_double_click_distance(DOUBLE_CLICK_DISTANCE)
        .unwrap();
    let policy = identity.double_click_policy();
    assert_eq!(
        (policy.time_ms, policy.distance),
        (DOUBLE_CLICK_TIME, DOUBLE_CLICK_DISTANCE)
    );
    identity.set_double_click_time(0).unwrap();
    identity.set_double_click_distance(0).unwrap();
    let policy = identity.double_click_policy();
    assert_eq!(
        (policy.time_ms, policy.distance),
        (0, 0),
        "zero is accepted as GDK does"
    );
    session.manager.set_double_click_time(u32::MAX).unwrap();
    assert_eq!(identity.double_click_policy().time_ms, u32::MAX);
}

#[test]
fn startup_notification_broadcasts_a_remove_message_on_the_root_window() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let mut watch = fake.watch_root(&["property"]);
    std::thread::sleep(Duration::from_millis(200));
    session
        .run(session.display.notify_startup_complete(STARTUP_ID))
        .unwrap();
    session.run(session.display.sync()).unwrap();
    assert!(
        watch.wait_for("_NET_STARTUP_INFO_BEGIN", ROOT_WATCH_TIMEOUT),
        "the first fragment carries _NET_STARTUP_INFO_BEGIN: {}",
        watch.text()
    );
    assert!(
        watch.wait_for("(_NET_STARTUP_INFO)", ROOT_WATCH_TIMEOUT),
        "a long identifier continues in _NET_STARTUP_INFO fragments: {}",
        watch.text()
    );
}

#[test]
fn the_initial_startup_identifier_is_sent_once_and_then_forgotten() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let mut watch = fake.watch_root(&["property"]);
    std::thread::sleep(Duration::from_millis(200));
    session
        .run(session.manager.notify_startup_complete())
        .unwrap();
    session.run(session.display.sync()).unwrap();
    assert!(
        !watch.wait_for("_NET_STARTUP_INFO", Duration::from_millis(300)),
        "without an identifier nothing is broadcast"
    );
    session
        .display
        .set_initial_startup_id(Some("short"))
        .unwrap();
    assert!(
        session.display.set_initial_startup_id(Some("")).is_err(),
        "an empty identifier is refused"
    );
    session
        .run(session.manager.notify_startup_complete())
        .unwrap();
    session.run(session.display.sync()).unwrap();
    assert!(watch.wait_for("_NET_STARTUP_INFO_BEGIN", ROOT_WATCH_TIMEOUT));
    let count = |watch: &mut crate::fakes::RootWatch| {
        watch.text().matches("_NET_STARTUP_INFO_BEGIN").count()
    };
    assert_eq!(count(&mut watch), 1);
    session
        .run(session.manager.notify_startup_complete())
        .unwrap();
    session.run(session.display.sync()).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        count(&mut watch),
        1,
        "the identifier was cleared after the first message"
    );
    session
        .run(session.manager.notify_startup_complete_with_id("explicit"))
        .unwrap();
    session.run(session.display.sync()).unwrap();
    assert!(watch.wait_for("_NET_STARTUP_INFO_BEGIN", ROOT_WATCH_TIMEOUT));
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(count(&mut watch), 2);
}

#[test]
fn opening_a_missing_or_malformed_display_fails_without_registering_it() {
    let manager = GdkNativeDisplayManager::new();
    let context = hex_toolkit::MainContext::new();
    let opened = Rc::new(Cell::new(0));
    let counter = opened.clone();
    manager.connect_display_opened(move |_| counter.set(counter.get() + 1));
    let gone = {
        let fake = FakeX::plain();
        fake.name()
    };
    for name in [gone.as_str(), "not a display", ":x", "\u{0}"] {
        let result = context
            .wait_future(
                manager.open_display(name, None, NATIVE_TIMEOUT),
                NATIVE_TIMEOUT,
            )
            .unwrap();
        assert!(result.is_err(), "{name:?} does not open");
    }
    assert_eq!(opened.get(), 0);
    assert!(manager.list_displays().is_empty());
    assert!(manager.get_default_display().is_none());
}
