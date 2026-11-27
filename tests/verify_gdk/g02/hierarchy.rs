//! Module: hex_toolkit.tests.verify_gdk.g02.hierarchy
//! Purpose: Prove XI2 hierarchy changes made with xinput on private Xvfb servers: floating and
//! reattaching slaves, new master pairs and their seats, slaves moving between seats and master
//! removal, with GTK's device-manager, seat, display and notify signal order.
//! Created: 2026-11-21
//! Architecture: Each test drives xinput against its own Xvfb and pumps native events through
//! the manager. Expected sequences were recorded from GTK 3.24.52 on the same server setup
//! (V/probes/g02/device_probe.c): GDK notifies only "type" and "seat", never
//! "associated-device", and emits no device "changed" for hierarchy moves.

use crate::fakes::{FakeSession, FakeX};
use crate::gdk_g02_support::{SignalLog, device_named, pump_until};
use hex_toolkit::gdk_device::{
    GdkDeviceError, GdkDeviceType, GdkInputMode, GdkSeatCapabilities, WeakGdkSeat,
};
use std::cell::RefCell;
use std::rc::Rc;

const XVFB_MOUSE: &str = "Xvfb mouse";
const XVFB_KEYBOARD: &str = "Xvfb keyboard";
const MASTER: &str = "G02";
const MASTER_POINTER: &str = "G02 pointer";
const MASTER_KEYBOARD: &str = "G02 keyboard";
const MASTER_XTEST_POINTER: &str = "G02 XTEST pointer";
const MASTER_XTEST_KEYBOARD: &str = "G02 XTEST keyboard";

fn names(entries: &[&str]) -> Vec<String> {
    entries.iter().map(|entry| (*entry).to_owned()).collect()
}

/// Creates the G02 master pair and waits until its four devices are admitted.
fn create_master(fake: &FakeX, session: &FakeSession) {
    fake.tool_ok("xinput", &["create-master", MASTER]);
    assert!(
        pump_until(session, || device_named(session, MASTER_XTEST_KEYBOARD)
            .is_some()),
        "the new master pair and its XTEST slaves are admitted"
    );
}

#[test]
fn floating_and_reattaching_a_slave_follow_gtk_signal_order() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = &session.display;
    let seat = display.get_default_seat().unwrap();
    let master = seat.get_pointer().unwrap();
    let mouse = device_named(&session, XVFB_MOUSE).expect("Xvfb's mouse slave");
    assert_eq!(mouse.get_device_type(), GdkDeviceType::Slave);
    assert!(mouse.get_associated_device() == Some(master.clone()));
    let log = SignalLog::default();
    log.watch_manager(&display.get_device_manager());
    log.watch_seat(&seat, "seat");
    log.watch_device(&mouse);
    log.watch_device(&master);
    let master_name = master.get_name();

    fake.tool_ok("xinput", &["float", XVFB_MOUSE]);
    assert!(pump_until(&session, || log.len() >= 5));
    assert_eq!(
        log.take(),
        names(&[
            "notify Xvfb mouse Type",
            &format!("dm-changed {master_name}"),
            "notify Xvfb mouse Seat",
            "seat-removed Xvfb mouse",
            "dm-changed Xvfb mouse",
        ])
    );
    assert_eq!(mouse.get_device_type(), GdkDeviceType::Floating);
    assert!(mouse.get_associated_device().is_none());
    assert!(mouse.get_seat().is_none());
    assert!(!master.list_slave_devices().contains(&mouse));
    assert!(!seat.get_slaves(GdkSeatCapabilities::ALL).contains(&mouse));
    let manager = display.get_device_manager();
    assert!(
        manager
            .list_devices(GdkDeviceType::Floating)
            .contains(&mouse)
    );
    assert!(!manager.list_devices(GdkDeviceType::Slave).contains(&mouse));

    fake.tool_ok("xinput", &["reattach", XVFB_MOUSE, "Virtual core pointer"]);
    assert!(pump_until(&session, || log.len() >= 5));
    assert_eq!(
        log.take(),
        names(&[
            "notify Xvfb mouse Type",
            "notify Xvfb mouse Seat",
            "seat-added Xvfb mouse",
            &format!("dm-changed {master_name}"),
            "dm-changed Xvfb mouse",
        ])
    );
    assert_eq!(mouse.get_device_type(), GdkDeviceType::Slave);
    assert!(mouse.get_seat() == Some(seat.clone()));
    assert!(master.list_slave_devices().contains(&mouse));
    assert!(
        seat.get_slaves(GdkSeatCapabilities::POINTER)
            .contains(&mouse)
    );
}

#[test]
fn a_new_master_pair_is_announced_around_its_new_seat_as_gtk_does() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = session.display.clone();
    let manager = display.get_device_manager();
    let log = SignalLog::default();
    log.watch_manager(&manager);
    let watcher = log.clone();
    manager.on_device_added(move |device| watcher.watch_device(device));
    let new_seats: Rc<RefCell<Vec<WeakGdkSeat>>> = Rc::default();
    let (watcher, probe, seats) = (log.clone(), display.clone(), new_seats.clone());
    display.connect_seat_added(move |seat| {
        let pointer = seat.get_pointer().expect("a new seat has its pointer");
        assert!(
            pointer.get_seat() == Some(seat.clone()),
            "the pointer already belongs to it"
        );
        assert!(
            probe.list_seats().contains(seat),
            "the seat is listed during seat-added"
        );
        watcher.push("seat-added".to_owned());
        watcher.watch_seat(seat, "new");
        seats.borrow_mut().push(seat.downgrade());
    });
    create_master(&fake, &session);
    assert_eq!(
        log.take(),
        names(&[
            "dm-added G02 pointer",
            "notify G02 pointer Seat",
            "seat-added",
            "dm-added G02 keyboard",
            "new-added G02 XTEST pointer",
            "dm-added G02 XTEST pointer",
            "new-added G02 XTEST keyboard",
            "dm-added G02 XTEST keyboard",
        ])
    );
    assert_eq!(display.list_seats().len(), 2);
    let seat = new_seats.borrow()[0]
        .upgrade()
        .expect("the display keeps the new seat");
    let pointer = device_named(&session, MASTER_POINTER).unwrap();
    let keyboard = device_named(&session, MASTER_KEYBOARD).unwrap();
    assert!(seat.get_pointer() == Some(pointer.clone()));
    assert!(seat.get_keyboard() == Some(keyboard.clone()));
    assert!(pointer.get_associated_device() == Some(keyboard.clone()));
    assert!(keyboard.get_associated_device() == Some(pointer.clone()));
    assert_eq!(pointer.get_mode(), GdkInputMode::Screen);
    assert!(pointer.get_has_cursor() && !keyboard.get_has_cursor());
    assert_eq!(
        seat.get_capabilities(),
        GdkSeatCapabilities::POINTER.union(GdkSeatCapabilities::KEYBOARD)
    );
    let xtest = device_named(&session, MASTER_XTEST_POINTER).unwrap();
    assert!(seat.get_slaves(GdkSeatCapabilities::POINTER) == vec![xtest.clone()]);
    assert!(pointer.list_slave_devices() == vec![xtest]);
    assert!(
        display.get_default_seat() != Some(seat),
        "the core seat stays the default"
    );
}

#[test]
fn a_slave_moving_between_seats_leaves_one_and_joins_the_other_in_order() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = session.display.clone();
    let core = display.get_default_seat().unwrap();
    create_master(&fake, &session);
    let seat = display
        .list_seats()
        .into_iter()
        .find(|seat| *seat != core)
        .unwrap();
    let keyboard = device_named(&session, XVFB_KEYBOARD).unwrap();
    let core_keyboard = core.get_keyboard().unwrap();
    let log = SignalLog::default();
    log.watch_manager(&display.get_device_manager());
    log.watch_seat(&core, "core");
    log.watch_seat(&seat, "new");
    log.watch_device(&keyboard);
    fake.tool_ok("xinput", &["reattach", XVFB_KEYBOARD, MASTER_KEYBOARD]);
    assert!(pump_until(&session, || log.len() >= 9));
    assert_eq!(
        log.take(),
        names(&[
            "notify Xvfb keyboard Type",
            &format!("dm-changed {}", core_keyboard.get_name()),
            "notify Xvfb keyboard Seat",
            "core-removed Xvfb keyboard",
            "notify Xvfb keyboard Type",
            "notify Xvfb keyboard Seat",
            "new-added Xvfb keyboard",
            "dm-changed G02 keyboard",
            "dm-changed Xvfb keyboard",
        ])
    );
    assert!(keyboard.get_seat() == Some(seat.clone()));
    assert!(
        seat.get_slaves(GdkSeatCapabilities::KEYBOARD)
            .contains(&keyboard)
    );
    assert!(
        !core
            .get_slaves(GdkSeatCapabilities::KEYBOARD)
            .contains(&keyboard)
    );
}

#[test]
fn removing_a_master_removes_its_seat_and_retires_its_devices() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = session.display.clone();
    let log = SignalLog::default();
    let new_seat: Rc<RefCell<Option<WeakGdkSeat>>> = Rc::default();
    let (watcher, slot) = (log.clone(), new_seat.clone());
    display.connect_seat_added(move |seat| {
        watcher.watch_seat(seat, "new");
        slot.replace(Some(seat.downgrade()));
    });
    let watcher = log.clone();
    display.connect_seat_removed(move |_| watcher.push("seat-removed".to_owned()));
    create_master(&fake, &session);
    let devices: Vec<_> = [
        MASTER_POINTER,
        MASTER_KEYBOARD,
        MASTER_XTEST_POINTER,
        MASTER_XTEST_KEYBOARD,
    ]
    .iter()
    .map(|name| device_named(&session, name).unwrap())
    .collect();
    log.take();
    log.watch_manager(&display.get_device_manager());
    for device in &devices {
        log.watch_device(device);
    }
    fake.tool_ok("xinput", &["remove-master", MASTER_POINTER]);
    assert!(pump_until(&session, || devices
        .iter()
        .all(|device| device.is_retired())));
    let hierarchy: Vec<String> = log
        .take()
        .into_iter()
        .filter(|entry| !entry.starts_with("changed") && !entry.ends_with("Axes"))
        .collect();
    assert_eq!(
        hierarchy,
        names(&[
            "seat-removed",
            "notify G02 pointer Seat",
            "new-removed G02 pointer",
            "notify G02 keyboard Seat",
            "new-removed G02 keyboard",
            "notify G02 XTEST pointer Seat",
            "new-removed G02 XTEST pointer",
            "notify G02 XTEST keyboard Seat",
            "new-removed G02 XTEST keyboard",
            "dm-removed G02 pointer",
            "dm-removed G02 keyboard",
            "dm-removed G02 XTEST pointer",
            "dm-removed G02 XTEST keyboard",
        ]),
        "as GTK: the seat goes first and announces every member, then the devices"
    );
    assert!(
        new_seat.borrow().as_ref().unwrap().upgrade().is_none(),
        "the seat is released"
    );
    assert_eq!(display.list_seats().len(), 1);
    let manager = display.get_device_manager();
    for device in &devices {
        assert!(device.get_seat().is_none());
        assert_eq!(
            device.set_mode(GdkInputMode::Window),
            Err(GdkDeviceError::Retired)
        );
        assert!(
            !manager
                .list_devices(device.get_device_type())
                .contains(device)
        );
        assert!(
            device.get_device_manager().is_some(),
            "the manager outlives its devices"
        );
    }
    assert_eq!(
        devices[0].get_name(),
        MASTER_POINTER,
        "retired devices keep their description"
    );
    assert_eq!(
        devices[0].get_position_double().unwrap_err(),
        GdkDeviceError::Retired
    );
}

#[test]
fn utf8_master_names_reach_devices_and_seats_unchanged() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = &session.display;
    let name = "Gr\u{e4}t \u{2603}";
    fake.tool_ok("xinput", &["create-master", name]);
    let pointer_name = format!("{name} pointer");
    assert!(pump_until(&session, || device_named(
        &session,
        &pointer_name
    )
    .is_some()));
    let pointer = device_named(&session, &pointer_name).unwrap();
    assert_eq!(pointer.get_name(), pointer_name);
    let keyboard = device_named(&session, &format!("{name} keyboard")).unwrap();
    assert!(
        pointer
            .get_seat()
            .is_some_and(|seat| seat.get_keyboard() == Some(keyboard.clone()))
    );
    assert_eq!(display.list_seats().len(), 2);
    assert!(device_named(&session, &format!("{name} XTEST pointer")).is_some());
    fake.tool_ok("xinput", &["remove-master", &pointer_name]);
    assert!(pump_until(&session, || pointer.is_retired()));
    assert_eq!(
        pointer.get_name(),
        pointer_name,
        "the name survives retirement"
    );
}
