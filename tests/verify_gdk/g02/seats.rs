//! Module: hex_toolkit.tests.verify_gdk.g02.seats
//! Purpose: Prove seat and device-manager identity and lifetime on private Xvfb servers: the
//! display they report through hierarchy changes and close, a seat whose masters are gone,
//! device-manager signal handlers that reenter the hierarchy, and GDK's core-only mode after
//! gdk_disable_multidevice.
//! Created: 2026-11-21
//! Architecture: Each test drives xinput against its own Xvfb. Core-only expectations were
//! dumped from GTK 3.24.52 with gdk_disable_multidevice (V/probes/g02/device_probe.c run with
//! PROBE_NOMULTI): "Core Pointer"/"Core Keyboard", unlabelled X/Y axes, no slaves, caps 0.

use crate::fakes::{FakeSession, FakeX, NATIVE_TIMEOUT};
use crate::gdk_g02_support::{SignalLog, device_named, pump_for, pump_until, shown_toplevel};
use hex_toolkit::MainContext;
use hex_toolkit::gdk_desktop::GdkNativeDisplayManager;
use hex_toolkit::gdk_device::{
    GdkAxisUse, GdkDeviceError, GdkDeviceManager, GdkDeviceType, GdkGrabStatus, GdkInputSource,
    GdkSeat, GdkSeatCapabilities, GdkSeatGrabError,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const SETTLE: Duration = Duration::from_millis(150);

fn create_master(fake: &FakeX, session: &FakeSession) -> GdkSeat {
    let core = session.display.get_default_seat().unwrap();
    fake.tool_ok("xinput", &["create-master", "G02"]);
    assert!(pump_until(session, || device_named(
        session,
        "G02 XTEST keyboard"
    )
    .is_some()));
    session
        .display
        .list_seats()
        .into_iter()
        .find(|seat| *seat != core)
        .expect("the G02 seat")
}

#[test]
fn seats_and_the_device_manager_keep_their_display_for_life() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = session.display.identity();
    let manager = session.display.get_device_manager();
    let core = session.display.get_default_seat().unwrap();
    assert!(manager.get_display() == display);
    assert!(core.get_display() == display);
    let seat = create_master(&fake, &session);
    assert!(seat.get_display() == display);
    let other = FakeSession::open(&fake);
    assert!(
        other.display.get_device_manager().get_display() != display,
        "one manager per display"
    );
    let theirs = other.display.get_default_seat().unwrap();
    assert!(theirs.get_display() == other.display.identity() && theirs.get_display() != display);
    let foreign = theirs.get_pointer().unwrap();
    assert!(
        foreign.get_display() == other.display.identity(),
        "devices name their own display"
    );
    assert!(core.get_pointer().unwrap().get_display() == display);
    assert!(GdkDeviceManager::new(&display).unwrap().get_display() == display);

    session.display.close();
    assert!(
        manager.get_display() == display,
        "the display identity outlives close"
    );
    assert!(core.get_display() == display);
    assert!(manager.get_display().is_closed());
    assert!(
        GdkDeviceManager::new(&display).is_err(),
        "a closed display takes no manager"
    );
    let pointer = core
        .get_pointer()
        .expect("the seat still names its pointer");
    assert!(matches!(
        pointer.set_mode(hex_toolkit::gdk_device::GdkInputMode::Window),
        Err(GdkDeviceError::Desktop(_))
    ));
    assert!(pointer.get_position_double().is_err());
}

#[test]
fn a_seat_whose_masters_were_removed_is_empty_and_refuses_grabs() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let seat = create_master(&fake, &session);
    let window = shown_toplevel(&session, 0, 0, 20, 20);
    assert!(seat.get_pointer().is_some() && seat.get_keyboard().is_some());
    fake.tool_ok("xinput", &["remove-master", "G02 pointer"]);
    assert!(pump_until(&session, || seat.get_pointer().is_none()));
    assert!(seat.get_keyboard().is_none());
    assert_eq!(seat.get_capabilities(), GdkSeatCapabilities::NONE);
    assert!(seat.get_slaves(GdkSeatCapabilities::ALL).is_empty());
    assert!(seat.get_tablet_pads().is_empty());
    assert!(!session.display.list_seats().contains(&seat));
    assert!(matches!(
        session.run(seat.ungrab()),
        Err(GdkSeatGrabError::Stale)
    ));
    assert!(matches!(
        session.run(seat.grab(&window, GdkSeatCapabilities::ALL, false, None, None, None)),
        Err(GdkSeatGrabError::Stale)
    ));
    assert!(
        session
            .display
            .remove_seat(&seat)
            .is_ok_and(|removed| !removed)
    );
}

#[test]
fn device_manager_lists_devices_by_type_and_keeps_the_client_pointer() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let manager = session.display.get_device_manager();
    let core = session.display.get_default_seat().unwrap();
    let pointer = core.get_pointer().unwrap();
    let masters = manager.list_devices(GdkDeviceType::Master);
    assert_eq!(masters.len(), 2);
    assert!(masters.contains(&pointer) && masters.contains(&core.get_keyboard().unwrap()));
    let slaves = manager.list_devices(GdkDeviceType::Slave);
    assert_eq!(
        slaves.len(),
        4,
        "the XTEST pair and Xvfb's mouse and keyboard"
    );
    assert!(
        slaves
            .iter()
            .all(|device| device.get_device_type() == GdkDeviceType::Slave)
    );
    assert!(manager.list_devices(GdkDeviceType::Floating).is_empty());
    assert!(manager.get_client_pointer() == Some(pointer.clone()));
    let seat = create_master(&fake, &session);
    assert_eq!(manager.list_devices(GdkDeviceType::Master).len(), 4);
    assert!(
        manager.get_client_pointer() == Some(pointer.clone()),
        "a new master does not take over"
    );
    let keyboard = seat.get_keyboard().unwrap();
    assert_eq!(
        manager.set_client_pointer(Some(&keyboard)),
        Err(GdkDeviceError::InvalidHierarchy)
    );
    let xtest = device_named(&session, "G02 XTEST pointer").unwrap();
    assert_eq!(
        manager.set_client_pointer(Some(&xtest)),
        Err(GdkDeviceError::InvalidHierarchy)
    );
    let other = FakeSession::open(&fake);
    let foreign = other
        .display
        .get_default_seat()
        .unwrap()
        .get_pointer()
        .unwrap();
    assert_eq!(
        manager.set_client_pointer(Some(&foreign)),
        Err(GdkDeviceError::ForeignDevice)
    );
    assert!(manager.get_client_pointer() == Some(pointer.clone()));
    fake.tool_ok("xinput", &["remove-master", "G02 pointer"]);
    assert!(pump_until(&session, || manager
        .list_devices(GdkDeviceType::Master)
        .len()
        == 2));
    assert!(
        manager.get_client_pointer() == Some(pointer),
        "the client pointer survives"
    );
    assert!(
        manager
            .list_devices(GdkDeviceType::Slave)
            .iter()
            .all(|device| !device.is_retired())
    );
}

#[test]
fn device_manager_handlers_may_query_and_disconnect_during_emission() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = session.display.clone();
    let manager = display.get_device_manager();
    let log = SignalLog::default();
    let (sink, probe) = (log.clone(), manager.clone());
    manager.on_device_added(move |device| {
        let listed = probe
            .list_devices(device.get_device_type())
            .contains(device);
        sink.push(format!("added {} listed={listed}", device.get_name()));
    });
    let (sink, probe) = (log.clone(), manager.clone());
    manager.on_device_removed(move |device| {
        let listed = probe
            .list_devices(device.get_device_type())
            .contains(device);
        sink.push(format!(
            "removed {} listed={listed} retired={}",
            device.get_name(),
            device.is_retired()
        ));
    });
    let once: Rc<RefCell<Option<hex_toolkit::signal::HandlerId>>> = Rc::default();
    let (sink, probe, slot) = (log.clone(), manager.clone(), once.clone());
    let handler = manager.on_device_changed(move |device| {
        sink.push(format!("changed-once {}", device.get_name()));
        if let Some(handler) = slot.borrow_mut().take() {
            assert!(probe.disconnect(handler));
        }
    });
    once.replace(Some(handler));
    create_master(&fake, &session);
    assert_eq!(
        log.take(),
        [
            "added G02 pointer listed=true",
            "added G02 keyboard listed=true",
            "added G02 XTEST pointer listed=true",
            "added G02 XTEST keyboard listed=true",
        ],
        "handlers see the device listed"
    );
    fake.tool_ok("xinput", &["float", "Xvfb mouse"]);
    assert!(pump_until(&session, || device_named(
        &session,
        "Xvfb mouse"
    )
    .unwrap()
    .get_device_type()
        == GdkDeviceType::Floating));
    pump_for(&session, SETTLE);
    let changed: Vec<String> = log.take();
    assert_eq!(
        changed.len(),
        1,
        "a self-disconnecting handler runs once: {changed:?}"
    );
    fake.tool_ok("xinput", &["remove-master", "G02 pointer"]);
    assert!(pump_until(&session, || log.len() >= 4));
    for entry in log.take() {
        assert!(
            entry.ends_with("listed=false retired=true"),
            "removed devices are gone: {entry}"
        );
    }
    assert!(!manager.disconnect(handler), "already disconnected");
}

#[test]
fn disable_multidevice_keeps_gdks_core_pointer_and_keyboard_only() {
    let fake = FakeX::plain();
    let manager = GdkNativeDisplayManager::new();
    assert!(
        manager.program().disable_multidevice(),
        "accepted before initialization"
    );
    assert!(
        manager.program().disable_multidevice(),
        "repeatable before initialization"
    );
    let context = MainContext::new();
    let display = context
        .wait_future(
            manager.open_display(&fake.name(), None, NATIVE_TIMEOUT),
            NATIVE_TIMEOUT,
        )
        .expect("opening finishes")
        .expect("the display opens");
    assert!(
        !manager.program().disable_multidevice(),
        "too late once the program is initialized"
    );
    let seat = display.get_default_seat().unwrap();
    let (pointer, keyboard) = (seat.get_pointer().unwrap(), seat.get_keyboard().unwrap());
    assert_eq!(pointer.get_name(), "Core Pointer");
    assert_eq!(keyboard.get_name(), "Core Keyboard");
    assert_eq!(pointer.get_source(), GdkInputSource::Mouse);
    assert!(pointer.get_has_cursor() && !keyboard.get_has_cursor());
    assert_eq!(
        pointer.list_axes().unwrap(),
        [None, None],
        "GDK's core axes are unlabelled"
    );
    assert_eq!(pointer.get_axis_use(0).unwrap(), GdkAxisUse::X);
    assert_eq!(pointer.get_axis_use(1).unwrap(), GdkAxisUse::Y);
    assert_eq!(
        seat.get_capabilities(),
        GdkSeatCapabilities::NONE,
        "no slaves, no capabilities"
    );
    assert!(seat.get_slaves(GdkSeatCapabilities::ALL).is_empty());
    let devices = display.get_device_manager();
    assert!(devices.list_devices(GdkDeviceType::Slave).is_empty());
    assert!(devices.list_devices(GdkDeviceType::Floating).is_empty());
    assert_eq!(devices.list_devices(GdkDeviceType::Master).len(), 2);
    let added = Rc::new(RefCell::new(0));
    let counter = added.clone();
    display.connect_seat_added(move |_| *counter.borrow_mut() += 1);
    fake.tool_ok("xinput", &["create-master", "G02"]);
    let deadline = std::time::Instant::now() + SETTLE * 4;
    while std::time::Instant::now() < deadline {
        let _ = context.wait_future(manager.event_get(), NATIVE_TIMEOUT);
    }
    assert_eq!(
        *added.borrow(),
        0,
        "the core device manager ignores XI2 hierarchy changes"
    );
    assert_eq!(display.list_seats().len(), 1);
    let screen = display.get_default_screen().identity();
    pointer.warp(&screen, 12, 34).unwrap();
    let position = pointer.get_position_double().unwrap();
    assert_eq!(
        (position.x, position.y),
        (12.0, 34.0),
        "core queries still work"
    );
    let window = {
        let session = FakeSession {
            manager: manager.clone(),
            context: context.clone(),
            display: display.clone(),
        };
        shown_toplevel(&session, 0, 0, 20, 20)
    };
    let status = context
        .wait_future(
            seat.grab(&window, GdkSeatCapabilities::ALL, false, None, None, None),
            NATIVE_TIMEOUT,
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        status,
        GdkGrabStatus::Success,
        "core grabs work without XI2"
    );
}
