//! Module: hex_toolkit.tests.verify_gdk.g01.signals
//! Purpose: Prove the dispatch rules of the display, screen and monitor signals: connection
//! order, disconnection, compositing manager changes, primary monitor moves and queries from
//! the opened handlers.
//! Created: 2026-11-21
//! Architecture: Changes are made on the fake server (xrandr, a second client owning the
//! compositing selection) and read back through FakeSession::refresh as GDK does on the
//! corresponding RandR and XFixes notifications.

use crate::fakes::{FakeMonitor, FakeSession, FakeX, NATIVE_TIMEOUT};
use hex_toolkit::gdk_desktop::{
    GDK_CURRENT_TIME, GdkDisplayOpening, GdkMonitorProperty, GdkMonitorValue,
    GdkNativeDisplayManager,
};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::x11::outputs::X11OutputOptions;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const LEFT: FakeMonitor = FakeMonitor::new(0, 0, 320, 480, 85, 127);
const RIGHT: FakeMonitor = FakeMonitor::new(320, 0, 320, 480, 85, 127);

#[test]
fn a_compositing_manager_selection_owner_makes_the_screen_composited() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let screen = session.display.get_default_screen();
    assert!(!screen.is_composited());
    let changes = Rc::new(RefCell::new(Vec::new()));
    let sink = changes.clone();
    screen.connect_composited_changed(move |screen| sink.borrow_mut().push(screen.is_composited()));
    let compositor = FakeSession::open(&fake);
    let window = compositor.toplevel(0, 0, 1, 1);
    compositor
        .run(compositor.display.selection_owner_set(
            compositor.atom("_NET_WM_CM_S0"),
            Some(window.native_window()),
            GDK_CURRENT_TIME,
        ))
        .unwrap();
    session.refresh();
    assert!(screen.is_composited());
    assert_eq!(
        *changes.borrow(),
        vec![true],
        "composited-changed fires once with the new state"
    );
    session.refresh();
    assert_eq!(
        changes.borrow().len(),
        1,
        "an unchanged owner does not notify"
    );
    compositor.display.close();
    drop(compositor);
    session.refresh();
    assert!(
        !screen.is_composited(),
        "the selection dies with its owner's connection"
    );
    assert_eq!(*changes.borrow(), vec![true, false]);
}

#[test]
fn marking_another_monitor_primary_moves_the_primary_and_the_workarea() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    session.pose_as_window_manager(&["_NET_WORKAREA"]);
    session.set_root_words("_NET_WORKAREA", "CARDINAL", &[0, 30, 640, 450]);
    fake.set_monitor("*LEFT", LEFT);
    fake.set_monitor("RIGHT", RIGHT);
    session.refresh();
    let display = &session.display;
    let find = |name: &str| {
        (0..display.get_n_monitors())
            .filter_map(|index| display.get_monitor(index))
            .find(|monitor| monitor.get_model().as_deref() == Some(name))
            .unwrap()
    };
    let (left, right) = (find("LEFT"), find("RIGHT"));
    assert!(left.is_primary() && !right.is_primary());
    assert_eq!(left.get_workarea().y, 30.0);
    assert_eq!(right.get_workarea().y, 0.0);
    let changed = Rc::new(RefCell::new(Vec::new()));
    for monitor in [&left, &right] {
        let (sink, name) = (changed.clone(), monitor.get_model().unwrap());
        monitor.connect_changed(move |snapshot| {
            sink.borrow_mut()
                .push(format!("{name} primary={}", snapshot.primary));
        });
    }
    fake.delete_monitor("RIGHT");
    fake.set_monitor("*RIGHT", RIGHT);
    session.refresh();
    assert!(
        !left.is_primary() && right.is_primary(),
        "RandR keeps one primary monitor"
    );
    assert!(
        display
            .get_primary_monitor()
            .is_some_and(|primary| primary.get_model().as_deref() == Some("RIGHT"))
    );
    assert_eq!(
        left.get_workarea().y,
        0.0,
        "the workarea follows the primary monitor"
    );
    assert_eq!(right.get_workarea().y, 30.0);
    let mut lines = changed.borrow().clone();
    lines.sort();
    assert_eq!(
        lines,
        vec![
            "LEFT primary=false".to_owned(),
            "RIGHT primary=true".to_owned()
        ]
    );
}

#[test]
fn handlers_run_in_connection_order_and_disconnected_ones_never_run() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = &session.display;
    let screen = display.get_default_screen();
    let order = Rc::new(RefCell::new(Vec::new()));
    let mut handlers = Vec::new();
    for tag in ["first", "second", "third"] {
        let sink = order.clone();
        handlers.push(display.connect_monitor_added(move |_| sink.borrow_mut().push(tag)));
    }
    let sink = order.clone();
    let changed = screen.connect_monitors_changed(move |_| sink.borrow_mut().push("screen"));
    assert!(display.disconnect(handlers[1]));
    assert!(
        !display.disconnect(handlers[1]),
        "a handler disconnects once"
    );
    fake.set_monitor("*LEFT", LEFT);
    session.refresh();
    assert_eq!(*order.borrow(), vec!["first", "third", "screen"]);
    assert!(screen.disconnect(changed));
    order.borrow_mut().clear();
    fake.set_monitor("RIGHT", RIGHT);
    session.refresh();
    assert_eq!(
        *order.borrow(),
        vec!["first", "third"],
        "monitors-changed was disconnected"
    );

    let invalidated = Rc::new(Cell::new(0));
    let monitor = display.get_monitor(0).unwrap();
    let counter = invalidated.clone();
    let handler = monitor.connect_invalidate(move |_| counter.set(counter.get() + 1));
    assert!(monitor.disconnect(handler));
    fake.delete_monitor("LEFT");
    fake.delete_monitor("RIGHT");
    session.refresh();
    assert_eq!(invalidated.get(), 0);
    assert!(!monitor.is_valid());
}

#[test]
fn opened_handlers_see_a_fully_loaded_display_and_late_handlers_never_run() {
    let fake = FakeX::plain();
    let manager = GdkNativeDisplayManager::new();
    let context = hex_toolkit::MainContext::new();
    let opening = GdkDisplayOpening::new();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    opening.connect_opened(move |display| {
        let screen = display.get_default_screen();
        sink.borrow_mut().push(format!(
            "monitors={} width={} seats={} closed={}",
            display.get_n_monitors(),
            screen.get_width(),
            display.list_seats().len(),
            display.is_closed()
        ));
    });
    let dropped = opening.connect_opened(|_| panic!("a disconnected handler never runs"));
    assert!(opening.disconnect(dropped));
    let display = context
        .wait_future(
            manager.open_display_with_opening(&fake.name(), None, NATIVE_TIMEOUT, &opening),
            NATIVE_TIMEOUT,
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        *seen.borrow(),
        vec!["monitors=1 width=640 seats=1 closed=false".to_owned()]
    );
    let late = Rc::new(Cell::new(false));
    let flag = late.clone();
    display.connect_opened(move |_| flag.set(true));
    let _ = context.wait_future(display.sync(), NATIVE_TIMEOUT);
    assert!(!late.get(), "opened is emitted once, at opening");
}

#[test]
fn manager_handlers_can_be_disconnected() {
    let first = FakeX::plain();
    let second = FakeX::plain();
    let session = FakeSession::open(&first);
    let calls = Rc::new(Cell::new(0));
    let counter = calls.clone();
    let opened = session
        .manager
        .connect_display_opened(move |_| counter.set(counter.get() + 1));
    let counter = calls.clone();
    let changed = session
        .manager
        .connect_default_changed(move |_| counter.set(counter.get() + 10));
    assert!(session.manager.disconnect(opened));
    assert!(session.manager.disconnect(changed));
    let other = session.open_more(&second.name());
    session.manager.set_default_display(Some(&other)).unwrap();
    assert_eq!(calls.get(), 0);
    assert!(!session.manager.disconnect(opened));
}

#[test]
fn a_new_window_scale_notifies_the_monitor_scale_factor_once() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let monitor = session.display.get_monitor(0).unwrap();
    assert_eq!(monitor.get_scale_factor(), ScaleFactor::default());
    let scales = Rc::new(RefCell::new(Vec::new()));
    let sink = scales.clone();
    monitor.connect_changed(move |snapshot| sink.borrow_mut().push(snapshot.scale));
    let doubled = ScaleFactor::new(2, 1).unwrap();
    let options = X11OutputOptions {
        default_scale: doubled,
        ..X11OutputOptions::default()
    };
    session
        .run(session.display.refresh_outputs(options.clone()))
        .unwrap();
    assert_eq!(
        *scales.borrow(),
        vec![doubled],
        "scale-factor notifies with the new value"
    );
    assert_eq!(monitor.get_scale_factor(), doubled);
    assert!(matches!(
        monitor.property(GdkMonitorProperty::ScaleFactor),
        GdkMonitorValue::Scale(scale) if scale == doubled
    ));
    let screen = session.display.get_default_screen();
    assert_eq!(screen.get_monitor_scale_factor(0), Some(doubled));
    session
        .run(session.display.refresh_outputs(options))
        .unwrap();
    assert_eq!(
        scales.borrow().len(),
        1,
        "the same scale does not notify again"
    );
}
