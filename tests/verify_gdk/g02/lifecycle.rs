//! Module: hex_toolkit.tests.verify_gdk.g02.lifecycle
//! Purpose: Prove device lifetimes on the sandboxed dummy Xorg: disabled devices retire with
//! GTK's seat-then-manager signal order and come back as new objects, retired and closed
//! devices refuse operations, and seat handlers that reenter through tools stay consistent.
//! Created: 2026-11-21
//! Architecture: xinput disable/enable/float drive XI2 hierarchy events on the test's own
//! FakeXorg. Signal orders were recorded from GTK 3.24.52 on the same server
//! (V/probes/g02/device_probe.c): a disabled slave leaves its seat, then device-removed.

use crate::fakes::{FakeSession, FakeXorg, FakeXorgDevice};
use crate::gdk_g02_support::{SignalLog, device_named, device_window, pump_until, shown_toplevel};
use hex_toolkit::gdk_desktop::GDK_CURRENT_TIME;
use hex_toolkit::gdk_device::{
    GdkAxisFlags, GdkAxisUse, GdkDeviceError, GdkDeviceGrabRequest, GdkDeviceKey, GdkDeviceTool,
    GdkDeviceToolProperties, GdkDeviceToolType, GdkGrabOwnership, GdkInputMode, GdkInputSource,
    GdkSeatCapabilities,
};
use std::cell::RefCell;
use std::rc::Rc;

const ERASER: &str = "Fake Pen eraser";
const MOUSE: &str = "Fake mouse";

#[test]
fn a_disabled_slave_leaves_its_seat_and_returns_as_a_new_device() {
    let xorg = FakeXorg::start();
    let session = FakeSession::open_name(&xorg.name());
    let seat = session.display.get_default_seat().unwrap();
    let eraser = device_named(&session, ERASER).unwrap();
    let log = SignalLog::default();
    log.watch_manager(&session.display.get_device_manager());
    log.watch_seat(&seat, "seat");
    log.watch_device(&eraser);
    xorg.tool_ok("xinput", &["disable", ERASER]);
    assert!(pump_until(&session, || eraser.is_retired()));
    assert_eq!(
        log.take(),
        [
            "notify Fake Pen eraser Seat",
            "seat-removed Fake Pen eraser",
            "dm-removed Fake Pen eraser"
        ]
    );
    assert!(device_named(&session, ERASER).is_none());
    assert!(!seat.get_slaves(GdkSeatCapabilities::ALL).contains(&eraser));

    xorg.tool_ok("xinput", &["enable", ERASER]);
    assert!(pump_until(&session, || device_named(&session, ERASER).is_some()));
    assert_eq!(
        log.take(),
        ["seat-added Fake Pen eraser", "dm-added Fake Pen eraser"]
    );
    let again = device_named(&session, ERASER).unwrap();
    assert!(again != eraser, "GDK creates a new device object");
    assert!(eraser.is_retired() && !again.is_retired());
    assert_eq!(again.get_source(), GdkInputSource::Eraser);
    assert!(again.get_seat() == Some(seat.clone()));

    let mouse = device_named(&session, MOUSE).unwrap();
    xorg.tool_ok("xinput", &["float", MOUSE]);
    assert!(pump_until(&session, || mouse.get_seat().is_none()));
    log.take();
    xorg.tool_ok("xinput", &["disable", MOUSE]);
    assert!(pump_until(&session, || mouse.is_retired()));
    assert_eq!(
        log.take(),
        ["dm-removed Fake mouse"],
        "a floating device has no seat to leave"
    );
    xorg.tool_ok("xinput", &["enable", MOUSE]);
    assert!(pump_until(&session, || device_named(&session, MOUSE).is_some()));
    assert_eq!(
        log.take(),
        ["seat-added Fake mouse", "dm-added Fake mouse"],
        "it comes back attached"
    );
}

#[test]
fn retired_devices_keep_their_description_and_refuse_operations() {
    let xorg = FakeXorg::start();
    let session = FakeSession::open_name(&xorg.name());
    let window = shown_toplevel(&session, 0, 0, 40, 40);
    let target = device_window(&session, &window);
    let pen = device_named(&session, FakeXorgDevice::PenStylus.name()).unwrap();
    let keyboard = device_named(&session, FakeXorgDevice::SecondKeyboard.name()).unwrap();
    for name in [
        FakeXorgDevice::PenStylus.name(),
        FakeXorgDevice::SecondKeyboard.name(),
    ] {
        xorg.tool_ok("xinput", &["disable", name]);
    }
    assert!(pump_until(&session, || pen.is_retired() && keyboard.is_retired()));
    assert_eq!(pen.get_name(), FakeXorgDevice::PenStylus.name());
    assert_eq!(pen.get_source(), GdkInputSource::Pen);
    assert_eq!(
        pen.get_device_type(),
        hex_toolkit::gdk_device::GdkDeviceType::Slave
    );
    assert_eq!(pen.get_n_axes(), 5);
    assert_eq!(pen.get_axes().bits(), 0xf);
    assert_eq!(pen.get_mode(), GdkInputMode::Disabled);
    assert!(!pen.get_has_cursor());
    assert_eq!((pen.get_vendor_id(), pen.get_product_id()), (None, None));
    assert!(pen.get_seat().is_none() && pen.get_associated_device().is_none());
    assert!(pen.get_display() == session.display.identity());
    assert!(pen.list_slave_devices().is_empty());
    let retired = Err(GdkDeviceError::Retired);
    assert_eq!(pen.list_axes(), retired.clone().map(|_: ()| Vec::new()));
    assert_eq!(
        pen.get_axis_use(0),
        retired.clone().map(|_: ()| GdkAxisUse::X)
    );
    assert_eq!(
        pen.get_axis(&[0.0; 5], GdkAxisUse::X),
        retired.clone().map(|_: ()| None)
    );
    assert_eq!(
        pen.get_axis_value(&[0.0; 5], None),
        retired.clone().map(|_: ()| None)
    );
    assert_eq!(pen.set_axis_use(0, GdkAxisUse::Y), retired);
    assert_eq!(
        pen.set_mode(GdkInputMode::Screen),
        Err(GdkDeviceError::Retired)
    );
    assert_eq!(
        pen.get_last_event_window().unwrap_err(),
        GdkDeviceError::Retired
    );
    assert_eq!(
        pen.get_position_double().unwrap_err(),
        GdkDeviceError::Retired
    );
    assert_eq!(pen.get_position().unwrap_err(), GdkDeviceError::Retired);
    assert!(matches!(
        pen.get_window_at_position(),
        Err(GdkDeviceError::Retired)
    ));
    assert!(matches!(
        pen.get_window_at_position_double(),
        Err(GdkDeviceError::Retired)
    ));
    assert_eq!(pen.get_state(&target).unwrap_err(), GdkDeviceError::Retired);
    assert_eq!(
        pen.get_history(&target, 0, u32::MAX).unwrap_err(),
        GdkDeviceError::Retired
    );
    let request = GdkDeviceGrabRequest {
        window: target.clone(),
        ownership: GdkGrabOwnership::None,
        owner_events: false,
        event_mask: 0,
        cursor: None,
        time: GDK_CURRENT_TIME,
    };
    assert_eq!(pen.grab(&request).unwrap_err(), GdkDeviceError::Retired);
    assert_eq!(
        pen.ungrab(GDK_CURRENT_TIME).unwrap_err(),
        GdkDeviceError::Retired
    );
    assert_eq!(
        pen.grab_info_libgtk_only().unwrap_err(),
        GdkDeviceError::Retired
    );
    let screen = session.display.get_default_screen().identity();
    assert_eq!(
        pen.warp(&screen, 1, 1).unwrap_err(),
        GdkDeviceError::Retired
    );
    assert_eq!(keyboard.get_n_keys(), 248);
    assert!(keyboard.get_key(0).unwrap().is_some(), "keys stay readable");
    assert_eq!(
        keyboard.set_key(0, GdkDeviceKey::default()),
        Err(GdkDeviceError::Retired)
    );
}

#[test]
fn devices_of_a_closed_display_refuse_queries_and_changes() {
    let xorg = FakeXorg::start();
    let session = FakeSession::open_name(&xorg.name());
    let window = shown_toplevel(&session, 0, 0, 40, 40);
    let target = device_window(&session, &window);
    let seat = session.display.get_default_seat().unwrap();
    let pointer = seat.get_pointer().unwrap();
    let touch = device_named(&session, FakeXorgDevice::Touchscreen.name()).unwrap();
    session.display.close();
    let closed =
        |result: Result<(), GdkDeviceError>| matches!(result, Err(GdkDeviceError::Desktop(_)));
    assert!(closed(pointer.get_position_double().map(drop)));
    assert!(closed(pointer.get_window_at_position_double().map(drop)));
    assert!(closed(pointer.get_state(&target).map(drop)));
    assert!(closed(pointer.get_history(&target, 0, 1).map(drop)));
    assert!(closed(touch.list_axes().map(drop)));
    assert!(closed(touch.set_mode(GdkInputMode::Screen).map(drop)));
    assert!(closed(touch.set_axis_use(0, GdkAxisUse::X)));
    assert!(closed(touch.update_tool(None)));
    assert_eq!(touch.get_num_touches(), 5, "plain getters still answer");
    assert_eq!(touch.get_source(), GdkInputSource::Touchscreen);
    assert!(
        touch.get_seat() == Some(seat),
        "a closed display does not dismantle seats"
    );
}

#[test]
fn seat_handlers_reentering_through_tools_see_a_consistent_seat() {
    let xorg = FakeXorg::start();
    let session = FakeSession::open_name(&xorg.name());
    let seat = session.display.get_default_seat().unwrap();
    let log = SignalLog::default();
    let (sink, probe) = (log.clone(), seat.clone());
    seat.connect_device_added(move |device| {
        assert!(
            probe.get_slaves(GdkSeatCapabilities::ALL).contains(device),
            "listed when announced"
        );
        sink.push(format!("added {}", device.get_name()));
        if device.get_source() == GdkInputSource::Eraser && device.get_tool().is_none() {
            let tool = GdkDeviceTool::new(GdkDeviceToolProperties {
                serial: 9,
                hardware_id: 1,
                tool_type: GdkDeviceToolType::Eraser,
                axes: GdkAxisFlags::default(),
            });
            device
                .update_tool(Some(tool))
                .expect("a tool update from device-added");
            sink.push("updated".to_owned());
        }
    });
    let (sink, probe) = (log.clone(), seat.clone());
    seat.connect_device_removed(move |device| {
        assert!(
            !probe.get_slaves(GdkSeatCapabilities::ALL).contains(device),
            "gone when announced"
        );
        assert!(device.get_seat().is_none());
        sink.push(format!("removed {}", device.get_name()));
    });
    let sink = log.clone();
    seat.connect_tool_added(move |tool| sink.push(format!("tool-added {}", tool.get_serial())));
    xorg.tool_ok("xinput", &["float", ERASER]);
    assert!(pump_until(&session, || log.len() >= 1));
    xorg.tool_ok("xinput", &["reattach", ERASER, "Virtual core pointer"]);
    assert!(pump_until(&session, || log.len() >= 4));
    assert_eq!(
        log.take(),
        [
            "removed Fake Pen eraser",
            "added Fake Pen eraser",
            "updated",
            "tool-added 9"
        ],
        "the tool reconciliation queued inside device-added runs after it"
    );
    let eraser = device_named(&session, ERASER).unwrap();
    assert!(eraser.get_tool().is_some_and(|tool| tool.get_serial() == 9));
    let seen = Rc::new(RefCell::new(0));
    let counter = seen.clone();
    seat.connect_tool_added(move |_| *counter.borrow_mut() += 1);
    xorg.tool_ok("xinput", &["float", ERASER]);
    xorg.tool_ok("xinput", &["reattach", ERASER, "Virtual core pointer"]);
    assert!(pump_until(&session, || log.len() >= 2));
    assert_eq!(
        log.take(),
        ["removed Fake Pen eraser", "added Fake Pen eraser"]
    );
    assert_eq!(
        *seen.borrow(),
        0,
        "a tool the seat knows is not added twice"
    );
}
