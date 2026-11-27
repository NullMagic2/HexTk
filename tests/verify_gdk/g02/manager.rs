//! Module: hex_toolkit.tests.verify_gdk.g02.manager
//! Purpose: Prove the device-manager and seat signal contracts on a private manager: added,
//! changed and removed in GDK's hierarchy order, handlers that change the hierarchy while they
//! run, axis replacement with device changed, seat construction limits and seat disposal.
//! Created: 2026-11-21
//! Architecture: Devices are described explicitly in a manager of a display identity without
//! a native server; the orders mirror the XI2 sequences recorded from GTK 3.24.52
//! (V/probes/g02/device_probe.c) for attach, detach and seat disposal.

use crate::gdk_g02_support::{SignalLog, descriptor};
use hex_toolkit::gdk_desktop::GdkDisplay;
use hex_toolkit::gdk_device::{
    GdkAxisUse, GdkDevice, GdkDeviceAxis, GdkDeviceError, GdkDeviceManager, GdkDeviceType,
    GdkInputMode, GdkInputSource, GdkSeat, GdkSeatCapabilities,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const SEAT_ID: u64 = 7;

struct Pair {
    manager: GdkDeviceManager,
    pointer: GdkDevice,
    keyboard: GdkDevice,
}

fn master(manager: &GdkDeviceManager, name: &str, source: GdkInputSource) -> GdkDevice {
    let mut description = descriptor(name, source);
    description.device_type = GdkDeviceType::Master;
    description.mode = GdkInputMode::Screen;
    description.has_cursor = source != GdkInputSource::Keyboard;
    manager.add_device(description, None).unwrap()
}

fn pair(name: &str) -> Pair {
    let display = GdkDisplay::new(name).unwrap();
    let manager = GdkDeviceManager::new(&display).unwrap();
    let pointer = master(&manager, "Private pointer", GdkInputSource::Mouse);
    let keyboard = master(&manager, "Private keyboard", GdkInputSource::Keyboard);
    manager.pair_masters(&pointer, &keyboard).unwrap();
    Pair {
        manager,
        pointer,
        keyboard,
    }
}

fn axis(use_: GdkAxisUse, minimum: f64, maximum: f64) -> GdkDeviceAxis {
    GdkDeviceAxis {
        label: None,
        use_,
        minimum,
        maximum,
        resolution: 0.0,
    }
}

#[test]
fn private_hierarchy_changes_emit_in_gdk_order() {
    let display = GdkDisplay::new(":g02-private-order").unwrap();
    let manager = GdkDeviceManager::new(&display).unwrap();
    let log = SignalLog::default();
    log.watch_manager(&manager);
    let pointer = master(&manager, "P", GdkInputSource::Mouse);
    let keyboard = master(&manager, "K", GdkInputSource::Keyboard);
    log.watch_device(&pointer);
    log.watch_device(&keyboard);
    manager.pair_masters(&pointer, &keyboard).unwrap();
    assert_eq!(
        log.take(),
        ["dm-added P", "dm-added K", "dm-changed P", "dm-changed K"],
        "no associated-device notify"
    );
    let seat = GdkSeat::new(&manager, SEAT_ID, &pointer, &keyboard).unwrap();
    log.watch_seat(&seat, "seat");
    assert_eq!(log.take(), ["notify P Seat", "notify K Seat"]);
    let slave = manager
        .add_device(descriptor("S", GdkInputSource::Touchscreen), None)
        .unwrap();
    log.watch_device(&slave);
    manager.attach_slave(&slave, Some(&pointer)).unwrap();
    assert_eq!(
        log.take(),
        [
            "dm-added S",
            "notify S Type",
            "notify S Seat",
            "seat-added S",
            "dm-changed P",
            "dm-changed S"
        ]
    );
    assert_eq!(seat.get_capabilities(), GdkSeatCapabilities::TOUCH);
    manager.attach_slave(&slave, None).unwrap();
    assert_eq!(
        log.take(),
        [
            "notify S Type",
            "dm-changed P",
            "notify S Seat",
            "seat-removed S",
            "dm-changed S"
        ]
    );
    assert_eq!(slave.get_device_type(), GdkDeviceType::Floating);
    manager.attach_slave(&slave, Some(&pointer)).unwrap();
    log.take();
    manager.remove_device(&slave).unwrap();
    assert_eq!(
        log.take(),
        ["notify S Seat", "seat-removed S", "dm-removed S"],
        "a removed slave leaves its seat first"
    );
    manager.remove_device(&keyboard).unwrap();
    assert_eq!(
        log.take(),
        [
            "notify K Seat",
            "seat-removed K",
            "dm-changed P",
            "dm-removed K"
        ]
    );
    assert!(pointer.get_associated_device().is_none());
    assert!(seat.get_keyboard().is_none() && seat.get_pointer() == Some(pointer));
}

#[test]
fn manager_handlers_may_change_the_hierarchy_during_emission() {
    let rig = pair(":g02-private-reentry");
    let manager = rig.manager.clone();
    let log = SignalLog::default();
    let (sink, again) = (log.clone(), manager.clone());
    manager.on_device_added(move |device| {
        sink.push(format!("added {}", device.get_name()));
        if device.get_name() == "doomed" {
            again
                .remove_device(device)
                .expect("removal inside device-added");
        }
    });
    let later = Rc::new(Cell::new(0));
    let counter = later.clone();
    manager.on_device_added(move |device| {
        assert!(
            device.get_name() != "doomed" || device.is_retired(),
            "later handlers see the removal"
        );
        counter.set(counter.get() + 1);
    });
    let (sink, again) = (log.clone(), manager.clone());
    let replaced = Rc::new(RefCell::new(None));
    let slot = replaced.clone();
    manager.on_device_removed(move |device| {
        sink.push(format!("removed {}", device.get_name()));
        if device.get_name() == "doomed" {
            slot.replace(Some(
                again
                    .add_device(descriptor("replacement", GdkInputSource::Mouse), None)
                    .unwrap(),
            ));
        }
    });
    let doomed = manager
        .add_device(descriptor("doomed", GdkInputSource::Mouse), None)
        .unwrap();
    assert_eq!(
        log.take(),
        ["added doomed", "removed doomed", "added replacement"]
    );
    assert_eq!(later.get(), 2, "both added emissions reached every handler");
    assert!(doomed.is_retired());
    let floating = manager.list_devices(GdkDeviceType::Floating);
    assert!(!floating.contains(&doomed));
    assert!(floating.contains(replaced.borrow().as_ref().unwrap()));

    let (pointer, attach) = (rig.pointer.clone(), manager.clone());
    let attached = Rc::new(Cell::new(false));
    let flag = attached.clone();
    manager.on_device_changed(move |device| {
        if device.get_name() == "replacement" && !flag.replace(true) {
            assert_eq!(
                attach.attach_slave(device, None),
                Ok(()),
                "a nested detach while changing"
            );
        }
    });
    let replacement = replaced.borrow().clone().unwrap();
    manager.attach_slave(&replacement, Some(&pointer)).unwrap();
    assert_eq!(
        replacement.get_device_type(),
        GdkDeviceType::Floating,
        "the nested detach wins"
    );
    assert!(!pointer.list_slave_devices().contains(&replacement));
}

#[test]
fn replacing_axes_notifies_and_emits_device_changed_only() {
    let rig = pair(":g02-private-axes");
    let device = rig
        .manager
        .add_device(descriptor("Tablet", GdkInputSource::Pen), None)
        .unwrap();
    let log = SignalLog::default();
    log.watch_manager(&rig.manager);
    log.watch_device(&device);
    let axes = vec![
        axis(GdkAxisUse::X, 0.0, 100.0),
        axis(GdkAxisUse::Pressure, 0.0, 1.0),
    ];
    rig.manager.replace_axes(&device, axes.clone()).unwrap();
    assert_eq!(
        log.take(),
        [
            "notify Tablet NAxes",
            "notify Tablet Axes",
            "changed Tablet"
        ]
    );
    assert_eq!(device.get_n_axes(), 2);
    assert_eq!(
        device.get_axes().bits(),
        (1 << GdkAxisUse::X as u32) | (1 << GdkAxisUse::Pressure as u32)
    );
    for invalid in [
        vec![axis(GdkAxisUse::X, 1.0, 0.0)],
        vec![axis(GdkAxisUse::X, f64::NAN, 1.0)],
        vec![GdkDeviceAxis {
            resolution: -1.0,
            ..axis(GdkAxisUse::X, 0.0, 1.0)
        }],
    ] {
        assert_eq!(
            rig.manager.replace_axes(&device, invalid),
            Err(GdkDeviceError::InvalidAxes)
        );
    }
    assert_eq!(
        rig.manager.replace_axes(&rig.keyboard, axes.clone()),
        Err(GdkDeviceError::InvalidAxes)
    );
    assert!(log.take().is_empty(), "refused replacements emit nothing");

    let (manager, nested) = (rig.manager.clone(), Rc::new(Cell::new(0)));
    let counter = nested.clone();
    let handler = device.on_changed(move |changed| {
        counter.set(counter.get() + 1);
        if changed.get_n_axes() == 2 {
            manager
                .replace_axes(changed, Vec::new())
                .expect("a nested replacement");
        }
    });
    rig.manager.replace_axes(&device, axes).unwrap();
    assert_eq!(
        nested.get(),
        2,
        "the nested replacement emits inside the first"
    );
    assert_eq!(device.get_n_axes(), 0);
    assert!(device.disconnect(handler));
    log.take();
    rig.manager.remove_device(&device).unwrap();
    assert_eq!(
        rig.manager.replace_axes(&device, Vec::new()),
        Err(GdkDeviceError::Retired)
    );
    assert_eq!(
        log.take(),
        ["dm-removed Tablet"],
        "a retired device changes no more"
    );
}

#[test]
fn descriptions_and_hierarchy_requests_are_validated() {
    let rig = pair(":g02-private-validation");
    let manager = &rig.manager;
    let mut slave = descriptor("slave", GdkInputSource::Mouse);
    slave.device_type = GdkDeviceType::Slave;
    assert!(matches!(
        manager.add_device(slave, None),
        Err(GdkDeviceError::InvalidHierarchy)
    ));
    assert!(matches!(
        manager.add_device(descriptor("", GdkInputSource::Mouse), None),
        Err(GdkDeviceError::InvalidName)
    ));
    assert!(matches!(
        manager.add_device(descriptor("a\0b", GdkInputSource::Mouse), None),
        Err(GdkDeviceError::InvalidName)
    ));
    let mut keyboard = descriptor("keys with axes", GdkInputSource::Keyboard);
    keyboard.axes.push(axis(GdkAxisUse::X, 0.0, 1.0));
    assert!(matches!(
        manager.add_device(keyboard, None),
        Err(GdkDeviceError::InvalidAxes)
    ));
    let mouse = manager
        .add_device(descriptor("mouse", GdkInputSource::Mouse), None)
        .unwrap();
    assert_eq!(
        manager.attach_slave(&mouse, Some(&rig.keyboard)),
        Err(GdkDeviceError::InvalidHierarchy)
    );
    assert_eq!(
        manager.attach_slave(&rig.pointer, None),
        Err(GdkDeviceError::InvalidHierarchy)
    );
    assert_eq!(
        manager.attach_slave(&mouse, Some(&mouse)),
        Err(GdkDeviceError::InvalidHierarchy)
    );
    assert_eq!(
        manager.pair_masters(&rig.pointer, &rig.keyboard),
        Err(GdkDeviceError::InvalidHierarchy),
        "already paired"
    );
    let other = pair(":g02-private-validation-other");
    assert_eq!(
        manager.attach_slave(&mouse, Some(&other.pointer)),
        Err(GdkDeviceError::ForeignDevice)
    );
    assert_eq!(
        manager.remove_device(&other.pointer),
        Err(GdkDeviceError::ForeignDevice)
    );
    assert!(matches!(
        GdkSeat::new(manager, 0, &rig.pointer, &rig.keyboard),
        Err(GdkDeviceError::InvalidHierarchy)
    ));
    assert!(matches!(
        GdkSeat::new(manager, SEAT_ID, &rig.keyboard, &rig.pointer),
        Err(GdkDeviceError::InvalidHierarchy)
    ));
    assert!(matches!(
        GdkSeat::new(manager, SEAT_ID, &mouse, &rig.keyboard),
        Err(GdkDeviceError::InvalidHierarchy)
    ));
    let seat = GdkSeat::new(manager, SEAT_ID, &rig.pointer, &rig.keyboard).unwrap();
    assert!(
        matches!(
            GdkSeat::new(manager, SEAT_ID + 1, &rig.pointer, &rig.keyboard),
            Err(GdkDeviceError::InvalidHierarchy)
        ),
        "one seat per pair"
    );
    assert_eq!(seat.id(), SEAT_ID);
    assert_eq!(
        GdkSeatCapabilities::from_bits(1 << 4),
        Err(GdkDeviceError::InvalidBackendObservation)
    );
    assert_eq!(
        GdkSeatCapabilities::from_bits(0b1111),
        Ok(GdkSeatCapabilities::ALL)
    );
}

#[test]
fn a_dropped_seat_releases_its_members_and_a_dropped_manager_retires_its_devices() {
    let rig = pair(":g02-private-drop");
    let slave = rig
        .manager
        .add_device(descriptor("S", GdkInputSource::Mouse), None)
        .unwrap();
    rig.manager
        .attach_slave(&slave, Some(&rig.pointer))
        .unwrap();
    let seat = GdkSeat::new(&rig.manager, SEAT_ID, &rig.pointer, &rig.keyboard).unwrap();
    let log = SignalLog::default();
    log.watch_seat(&seat, "seat");
    for device in [&rig.pointer, &rig.keyboard, &slave] {
        log.watch_device(device);
    }
    let weak = seat.downgrade();
    drop(seat);
    assert!(weak.upgrade().is_none());
    assert_eq!(
        log.take(),
        [
            "notify Private pointer Seat",
            "seat-removed Private pointer",
            "notify Private keyboard Seat",
            "seat-removed Private keyboard",
            "notify S Seat",
            "seat-removed S",
        ],
        "GdkSeatDefault dispose announces every member"
    );
    assert!(slave.get_seat().is_none() && rig.pointer.get_seat().is_none());
    let Pair {
        manager,
        pointer,
        keyboard,
    } = rig;
    let calls = Rc::new(Cell::new(0));
    let counter = calls.clone();
    manager.on_device_removed(move |_| counter.set(counter.get() + 1));
    drop(manager);
    assert!(pointer.is_retired() && keyboard.is_retired() && slave.is_retired());
    assert!(
        pointer.get_device_manager().is_none(),
        "the manager is gone"
    );
    assert!(pointer.get_associated_device().is_none());
    assert_eq!(calls.get(), 0, "dropping the manager emits nothing");
    assert_eq!(
        slave.set_mode(GdkInputMode::Screen),
        Err(GdkDeviceError::Retired)
    );
}
