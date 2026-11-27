//! Module: hex_toolkit.tests.verify_gdk.g02.devices
//! Purpose: Prove device descriptions, properties, axes, keys, modes and seat capabilities of
//! the device classes Xvfb cannot have: touchscreen, pen, eraser, cursor and pad tools, a
//! smooth-scroll mouse and two physical keyboards, all served by the sandboxed dummy Xorg.
//! Created: 2026-11-21
//! Architecture: Each test starts one FakeXorg (dummy video + inputtest devices) and opens a
//! HexTk session on it; xinput changes the hierarchy and inputtest sockets send events. The
//! expected classification, axes and keys were dumped from GTK 3.24.52 on the same server
//! (V/probes/g02/device_probe.c, axis_probe.c).

use crate::fakes::{FAKE_TOUCHES, FakeSession, FakeXorg, FakeXorgDevice};
use crate::gdk_g02_support::{SignalLog, device_named, pump_until};
use hex_toolkit::gdk_device::{
    GdkAxisUse, GdkDevice, GdkDeviceError, GdkDeviceKey, GdkDeviceProperty, GdkDeviceType,
    GdkDeviceValue, GdkInputMode, GdkInputSource, GdkSeatCapabilities,
};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;

const XTEST_POINTER: &str = "Virtual core XTEST pointer";
const XTEST_KEYBOARD: &str = "Virtual core XTEST keyboard";
const KEYBOARD_KEYS: usize = 248;
const FIRST_KEYCODE: u32 = 8;
const KEYVAL_A: u32 = 0x61;
const CONTROL_MASK: u32 = 1 << 2;
const SHIFT_MASK: u32 = 1;
const PEN_AXES: [(&str, GdkAxisUse); 5] = [
    ("Abs X", GdkAxisUse::X),
    ("Abs Y", GdkAxisUse::Y),
    ("Rel Horiz Scroll", GdkAxisUse::Ignore),
    ("Rel Vert Scroll", GdkAxisUse::Ignore),
    ("Abs Pressure", GdkAxisUse::Pressure),
];

/// GTK's view of one fake device: source, axis count, axis flag bits and touches.
struct Expected {
    device: FakeXorgDevice,
    source: GdkInputSource,
    n_axes: usize,
    axes: u32,
    touches: u32,
}

const EXPECTED: [Expected; 8] = [
    Expected {
        device: FakeXorgDevice::Keyboard,
        source: GdkInputSource::Keyboard,
        n_axes: 0,
        axes: 0,
        touches: 0,
    },
    Expected {
        device: FakeXorgDevice::Mouse,
        source: GdkInputSource::Mouse,
        n_axes: 4,
        axes: 0x1,
        touches: 0,
    },
    Expected {
        device: FakeXorgDevice::Touchscreen,
        source: GdkInputSource::Touchscreen,
        n_axes: 5,
        axes: 0x1,
        touches: FAKE_TOUCHES,
    },
    Expected {
        device: FakeXorgDevice::PenStylus,
        source: GdkInputSource::Pen,
        n_axes: 5,
        axes: 0xf,
        touches: 0,
    },
    Expected {
        device: FakeXorgDevice::PenEraser,
        source: GdkInputSource::Eraser,
        n_axes: 5,
        axes: 0xf,
        touches: 0,
    },
    Expected {
        device: FakeXorgDevice::PenCursor,
        source: GdkInputSource::Cursor,
        n_axes: 4,
        axes: 0x7,
        touches: 0,
    },
    Expected {
        device: FakeXorgDevice::TabletPad,
        source: GdkInputSource::TabletPad,
        n_axes: 4,
        axes: 0x7,
        touches: 0,
    },
    Expected {
        device: FakeXorgDevice::SecondKeyboard,
        source: GdkInputSource::Keyboard,
        n_axes: 0,
        axes: 0,
        touches: 0,
    },
];

fn fake_device(session: &FakeSession, device: FakeXorgDevice) -> GdkDevice {
    device_named(session, device.name()).unwrap_or_else(|| panic!("{} is admitted", device.name()))
}

fn names(devices: &[GdkDevice]) -> BTreeSet<String> {
    devices.iter().map(GdkDevice::get_name).collect()
}

fn label_names(device: &GdkDevice) -> Vec<String> {
    device
        .list_axes()
        .unwrap()
        .iter()
        .map(|label| label.as_ref().map_or_else(String::new, |atom| atom.name()))
        .collect()
}

#[test]
fn every_fake_device_class_is_described_as_gtk_describes_it() {
    let xorg = FakeXorg::start();
    let session = FakeSession::open_name(&xorg.name());
    let seat = session.display.get_default_seat().unwrap();
    let (pointer, keyboard) = (seat.get_pointer().unwrap(), seat.get_keyboard().unwrap());
    for expected in &EXPECTED {
        let device = fake_device(&session, expected.device);
        let name = expected.device.name();
        assert_eq!(device.get_name(), name);
        assert_eq!(device.get_source(), expected.source, "{name}");
        assert_eq!(device.get_device_type(), GdkDeviceType::Slave, "{name}");
        assert_eq!(
            device.get_mode(),
            GdkInputMode::Disabled,
            "{name}: slaves are disabled"
        );
        assert!(
            !device.get_has_cursor(),
            "{name}: only masters have a cursor"
        );
        assert_eq!(device.get_n_axes(), expected.n_axes, "{name}");
        assert_eq!(device.get_axes().bits(), expected.axes, "{name}");
        assert_eq!(device.get_num_touches(), expected.touches, "{name}");
        assert_eq!(
            device.get_vendor_id(),
            None,
            "{name}: inputtest has no product property"
        );
        assert_eq!(device.get_product_id(), None, "{name}");
        assert!(device.get_seat() == Some(seat.clone()), "{name}");
        let keyboard_class = expected.source == GdkInputSource::Keyboard;
        let master = if keyboard_class { &keyboard } else { &pointer };
        assert!(
            device.get_associated_device().as_ref() == Some(master),
            "{name}"
        );
        assert_eq!(
            device.get_n_keys(),
            if keyboard_class { KEYBOARD_KEYS } else { 0 },
            "{name}"
        );
    }
    let pen = fake_device(&session, FakeXorgDevice::PenStylus);
    assert_eq!(
        label_names(&pen),
        PEN_AXES
            .iter()
            .map(|(label, _)| (*label).to_owned())
            .collect::<Vec<_>>()
    );
    for (index, (_, use_)) in PEN_AXES.iter().enumerate() {
        assert_eq!(pen.get_axis_use(index).unwrap(), *use_);
    }
    assert_eq!(
        pen.get_axis_use(PEN_AXES.len()).unwrap_err(),
        GdkDeviceError::InvalidIndex
    );
    let touch = fake_device(&session, FakeXorgDevice::Touchscreen);
    assert_eq!(
        label_names(&touch),
        [
            "Abs MT Position X",
            "Abs MT Position Y",
            "Rel Horiz Scroll",
            "Rel Vert Scroll",
            "Abs MT Pressure"
        ]
    );
    assert!(
        (0..touch.get_n_axes())
            .all(|index| touch.get_axis_use(index).unwrap() == GdkAxisUse::Ignore)
    );
    let keys = fake_device(&session, FakeXorgDevice::SecondKeyboard);
    assert_eq!(
        keys.get_key(0).unwrap(),
        Some(GdkDeviceKey {
            keyval: FIRST_KEYCODE,
            modifiers: 0
        })
    );
    assert_eq!(
        keys.list_axes().unwrap_err(),
        GdkDeviceError::KeyboardDevice
    );
    assert_eq!(
        keys.get_axis_use(0).unwrap_err(),
        GdkDeviceError::KeyboardDevice
    );
}

#[test]
fn device_properties_read_the_described_values_and_refuse_construct_only_writes() {
    let xorg = FakeXorg::start();
    let session = FakeSession::open_name(&xorg.name());
    let display = session.display.identity();
    let manager = session.display.get_device_manager();
    let seat = session.display.get_default_seat().unwrap();
    let touch = fake_device(&session, FakeXorgDevice::Touchscreen);
    let pointer = seat.get_pointer().unwrap();
    let text = |device: &GdkDevice, property| match device.property(property) {
        GdkDeviceValue::Text(text) => text,
        _ => panic!("{property:?} is text"),
    };
    assert_eq!(
        text(&touch, GdkDeviceProperty::Name),
        Some("Fake touchscreen".to_owned())
    );
    assert_eq!(text(&touch, GdkDeviceProperty::VendorId), None);
    assert_eq!(text(&touch, GdkDeviceProperty::ProductId), None);
    assert!(matches!(
        touch.property(GdkDeviceProperty::Type),
        GdkDeviceValue::DeviceType(GdkDeviceType::Slave)
    ));
    assert!(matches!(
        touch.property(GdkDeviceProperty::InputSource),
        GdkDeviceValue::InputSource(GdkInputSource::Touchscreen)
    ));
    assert!(matches!(
        touch.property(GdkDeviceProperty::InputMode),
        GdkDeviceValue::InputMode(GdkInputMode::Disabled)
    ));
    assert!(matches!(
        touch.property(GdkDeviceProperty::HasCursor),
        GdkDeviceValue::Boolean(false)
    ));
    assert!(matches!(
        pointer.property(GdkDeviceProperty::HasCursor),
        GdkDeviceValue::Boolean(true)
    ));
    assert!(matches!(
        touch.property(GdkDeviceProperty::NAxes),
        GdkDeviceValue::Count(5)
    ));
    assert!(
        matches!(touch.property(GdkDeviceProperty::Axes), GdkDeviceValue::Axes(flags) if flags.bits() == 0x1)
    );
    assert!(matches!(
        touch.property(GdkDeviceProperty::NumTouches),
        GdkDeviceValue::Count(5)
    ));
    assert!(matches!(
        touch.property(GdkDeviceProperty::Tool),
        GdkDeviceValue::Tool(None)
    ));
    assert!(
        matches!(touch.property(GdkDeviceProperty::Seat), GdkDeviceValue::Seat(Some(found)) if found == seat)
    );
    assert!(matches!(
        touch.property(GdkDeviceProperty::AssociatedDevice),
        GdkDeviceValue::Device(Some(found)) if found == pointer
    ));
    assert!(
        matches!(touch.property(GdkDeviceProperty::Display), GdkDeviceValue::Display(found) if found == display)
    );
    assert!(matches!(
        touch.property(GdkDeviceProperty::DeviceManager),
        GdkDeviceValue::Manager(Some(_))
    ));
    assert!(
        touch
            .get_device_manager()
            .is_some_and(|found| found.get_display() == manager.get_display())
    );
    assert!(
        matches!(
            pointer.property(GdkDeviceProperty::VendorId),
            GdkDeviceValue::Text(None)
        ),
        "masters have no vendor id"
    );

    let log = SignalLog::default();
    log.watch_device(&touch);
    for (property, value) in [
        (
            GdkDeviceProperty::Name,
            GdkDeviceValue::Text(Some("renamed".to_owned())),
        ),
        (
            GdkDeviceProperty::Type,
            GdkDeviceValue::DeviceType(GdkDeviceType::Floating),
        ),
        (
            GdkDeviceProperty::InputSource,
            GdkDeviceValue::InputSource(GdkInputSource::Pen),
        ),
        (GdkDeviceProperty::HasCursor, GdkDeviceValue::Boolean(true)),
        (GdkDeviceProperty::NumTouches, GdkDeviceValue::Count(1)),
        (
            GdkDeviceProperty::VendorId,
            GdkDeviceValue::Text(Some("dead".to_owned())),
        ),
        (
            GdkDeviceProperty::ProductId,
            GdkDeviceValue::Text(Some("beef".to_owned())),
        ),
        (
            GdkDeviceProperty::Display,
            GdkDeviceValue::Display(display.clone()),
        ),
        (
            GdkDeviceProperty::DeviceManager,
            GdkDeviceValue::Manager(Some(manager.clone())),
        ),
        (GdkDeviceProperty::NAxes, GdkDeviceValue::Count(1)),
        (
            GdkDeviceProperty::Axes,
            GdkDeviceValue::Axes(touch.get_axes()),
        ),
        (GdkDeviceProperty::Tool, GdkDeviceValue::Tool(None)),
        (
            GdkDeviceProperty::AssociatedDevice,
            GdkDeviceValue::Device(None),
        ),
    ] {
        assert_eq!(
            touch.set_property(property, value),
            Err(GdkDeviceError::ConstructOnly),
            "{property:?}"
        );
    }
    assert_eq!(
        touch.set_property(GdkDeviceProperty::InputMode, GdkDeviceValue::Boolean(true)),
        Err(GdkDeviceError::WrongPropertyValue)
    );
    assert!(log.take().is_empty(), "refused writes notify nothing");
    assert_eq!(touch.get_name(), "Fake touchscreen");
    assert_eq!(touch.get_num_touches(), FAKE_TOUCHES);

    assert_eq!(
        touch.set_property(
            GdkDeviceProperty::Seat,
            GdkDeviceValue::Seat(Some(seat.clone()))
        ),
        Ok(false)
    );
    assert_eq!(
        log.take(),
        ["notify Fake touchscreen Seat"],
        "a seat write notifies even unchanged, as g_object_set"
    );
}

#[test]
fn input_mode_changes_notify_once_and_masters_refuse_disabled() {
    let xorg = FakeXorg::start();
    let session = FakeSession::open_name(&xorg.name());
    let pen = fake_device(&session, FakeXorgDevice::PenStylus);
    let pointer = session
        .display
        .get_default_seat()
        .unwrap()
        .get_pointer()
        .unwrap();
    let log = SignalLog::default();
    log.watch_device(&pen);
    log.watch_device(&pointer);
    assert_eq!(pen.set_mode(GdkInputMode::Disabled), Ok(true));
    assert!(log.take().is_empty(), "an unchanged mode notifies nothing");
    assert_eq!(pen.set_mode(GdkInputMode::Screen), Ok(true));
    assert_eq!(pen.get_mode(), GdkInputMode::Screen);
    assert_eq!(log.take(), ["notify Fake Pen stylus InputMode"]);
    assert_eq!(
        pen.set_property(
            GdkDeviceProperty::InputMode,
            GdkDeviceValue::InputMode(GdkInputMode::Window)
        ),
        Ok(true)
    );
    assert!(matches!(
        pen.property(GdkDeviceProperty::InputMode),
        GdkDeviceValue::InputMode(GdkInputMode::Window)
    ));
    assert_eq!(log.take(), ["notify Fake Pen stylus InputMode"]);
    assert_eq!(
        pen.set_property(
            GdkDeviceProperty::InputMode,
            GdkDeviceValue::InputMode(GdkInputMode::Window)
        ),
        Ok(true)
    );
    assert!(
        log.take().is_empty(),
        "input-mode notifies explicitly, so an equal write is silent"
    );
    assert_eq!(
        pointer.set_mode(GdkInputMode::Disabled),
        Ok(false),
        "a master cannot be disabled"
    );
    assert_eq!(pointer.get_mode(), GdkInputMode::Screen);
    assert!(log.take().is_empty());
    assert_eq!(pointer.set_mode(GdkInputMode::Window), Ok(true));
    assert_eq!(
        log.take(),
        [format!("notify {} InputMode", pointer.get_name())]
    );
}

#[test]
fn axis_lookups_by_use_and_label_follow_the_device_axes() {
    let xorg = FakeXorg::start();
    let session = FakeSession::open_name(&xorg.name());
    let pen = fake_device(&session, FakeXorgDevice::PenStylus);
    let values = [10.0, 20.0, 30.0, 40.0, 50.0];
    assert_eq!(pen.get_axis(&values, GdkAxisUse::X).unwrap(), Some(10.0));
    assert_eq!(pen.get_axis(&values, GdkAxisUse::Y).unwrap(), Some(20.0));
    assert_eq!(
        pen.get_axis(&values, GdkAxisUse::Pressure).unwrap(),
        Some(50.0)
    );
    assert_eq!(
        pen.get_axis(&values, GdkAxisUse::Ignore).unwrap(),
        Some(30.0),
        "the first ignored axis"
    );
    assert_eq!(pen.get_axis(&values, GdkAxisUse::XTilt).unwrap(), None);
    let labels = pen.list_axes().unwrap();
    assert_eq!(
        pen.get_axis_value(&values, labels[4].as_ref()).unwrap(),
        Some(50.0)
    );
    assert_eq!(
        pen.get_axis_value(&values, labels[3].as_ref()).unwrap(),
        Some(40.0)
    );
    let unknown = hex_toolkit::gdk_values::GdkAtomTable::new()
        .intern("Nope", false)
        .unwrap();
    assert_eq!(pen.get_axis_value(&values, Some(&unknown)).unwrap(), None);
    assert_eq!(
        pen.get_axis_value(&values, None).unwrap(),
        None,
        "every axis has a label"
    );
    assert_eq!(
        pen.get_axis(&values[..4], GdkAxisUse::X).unwrap_err(),
        GdkDeviceError::InvalidAxes
    );
    assert_eq!(
        pen.get_axis_value(&[], labels[0].as_ref()).unwrap_err(),
        GdkDeviceError::InvalidAxes
    );

    let flags = pen.get_axes();
    pen.set_axis_use(3, GdkAxisUse::Wheel).unwrap();
    assert_eq!(pen.get_axis_use(3).unwrap(), GdkAxisUse::Wheel);
    assert_eq!(
        pen.get_axis(&values, GdkAxisUse::Wheel).unwrap(),
        Some(40.0)
    );
    assert_eq!(
        pen.get_axes(),
        flags,
        "as in GDK, set_axis_use leaves the axes flags"
    );
    pen.set_axis_use(0, GdkAxisUse::Ignore).unwrap();
    assert_eq!(pen.get_axis(&values, GdkAxisUse::X).unwrap(), None);
    assert_eq!(
        pen.set_axis_use(5, GdkAxisUse::X).unwrap_err(),
        GdkDeviceError::InvalidIndex
    );
    let keyboard = fake_device(&session, FakeXorgDevice::Keyboard);
    assert_eq!(
        keyboard.get_axis(&values, GdkAxisUse::X).unwrap_err(),
        GdkDeviceError::KeyboardDevice
    );
    assert_eq!(
        keyboard.set_axis_use(0, GdkAxisUse::X).unwrap_err(),
        GdkDeviceError::KeyboardDevice
    );
    assert_eq!(
        keyboard.get_axis_value(&values, None).unwrap_err(),
        GdkDeviceError::KeyboardDevice
    );
}

#[test]
fn device_keys_are_replaced_in_place_and_zero_keys_read_as_unset() {
    let xorg = FakeXorg::start();
    let session = FakeSession::open_name(&xorg.name());
    let keyboard = fake_device(&session, FakeXorgDevice::Keyboard);
    let log = SignalLog::default();
    log.watch_device(&keyboard);
    keyboard
        .set_key(
            0,
            GdkDeviceKey {
                keyval: KEYVAL_A,
                modifiers: CONTROL_MASK,
            },
        )
        .unwrap();
    assert_eq!(
        keyboard.get_key(0).unwrap(),
        Some(GdkDeviceKey {
            keyval: KEYVAL_A,
            modifiers: CONTROL_MASK
        })
    );
    keyboard.set_key(1, GdkDeviceKey::default()).unwrap();
    assert_eq!(
        keyboard.get_key(1).unwrap(),
        None,
        "keyval 0 without modifiers is unset"
    );
    keyboard
        .set_key(
            2,
            GdkDeviceKey {
                keyval: 0,
                modifiers: SHIFT_MASK,
            },
        )
        .unwrap();
    assert!(
        keyboard.get_key(2).unwrap().is_some(),
        "a modifier alone is a key"
    );
    assert!(keyboard.get_key(KEYBOARD_KEYS - 1).unwrap().is_some());
    assert_eq!(
        keyboard.get_key(KEYBOARD_KEYS).unwrap_err(),
        GdkDeviceError::InvalidIndex
    );
    assert_eq!(
        keyboard
            .set_key(KEYBOARD_KEYS, GdkDeviceKey::default())
            .unwrap_err(),
        GdkDeviceError::InvalidIndex
    );
    assert_eq!(
        keyboard.get_n_keys(),
        KEYBOARD_KEYS,
        "keys are replaced, never added"
    );
    assert!(log.take().is_empty(), "GDK notifies nothing for keys");
    let pen = fake_device(&session, FakeXorgDevice::PenStylus);
    assert_eq!(
        pen.get_key(0).unwrap_err(),
        GdkDeviceError::InvalidIndex,
        "pointers have no keys"
    );
}

#[test]
fn seat_capabilities_and_slaves_group_the_fake_devices_by_class() {
    let xorg = FakeXorg::start();
    let session = FakeSession::open_name(&xorg.name());
    let seat = session.display.get_default_seat().unwrap();
    let slaves = |bits| names(&seat.get_slaves(GdkSeatCapabilities::from_bits(bits).unwrap()));
    let set = |entries: &[&str]| {
        entries
            .iter()
            .map(|name| (*name).to_owned())
            .collect::<BTreeSet<_>>()
    };
    let pointers = set(&[
        XTEST_POINTER,
        "Fake mouse",
        "Fake Pen stylus",
        "Fake Pen eraser",
        "Fake Pen cursor",
        "Fake Tablet pad",
    ]);
    let keyboards = set(&[XTEST_KEYBOARD, "Fake keyboard", "Fake second keyboard"]);
    assert_eq!(
        seat.get_capabilities(),
        GdkSeatCapabilities::POINTER
            .union(GdkSeatCapabilities::TOUCH)
            .union(GdkSeatCapabilities::KEYBOARD)
    );
    assert_eq!(slaves(GdkSeatCapabilities::POINTER.bits()), pointers);
    assert_eq!(
        slaves(GdkSeatCapabilities::TOUCH.bits()),
        set(&["Fake touchscreen"])
    );
    assert!(
        slaves(GdkSeatCapabilities::TABLET_STYLUS.bits()).is_empty(),
        "GTK's X11 seat files pens under POINTER"
    );
    assert_eq!(slaves(GdkSeatCapabilities::KEYBOARD.bits()), keyboards);
    let mut pointing = pointers.clone();
    pointing.insert("Fake touchscreen".to_owned());
    assert_eq!(slaves(GdkSeatCapabilities::ALL_POINTING.bits()), pointing);
    let all: BTreeSet<String> = pointing.union(&keyboards).cloned().collect();
    assert_eq!(slaves(GdkSeatCapabilities::ALL.bits()), all);
    assert!(slaves(0).is_empty());
    let ordered = seat.get_slaves(GdkSeatCapabilities::ALL);
    let first_pointer = ordered
        .iter()
        .position(|device| device.get_source() != GdkInputSource::Keyboard)
        .unwrap();
    assert!(
        ordered[first_pointer..]
            .iter()
            .all(|device| device.get_source() != GdkInputSource::Keyboard),
        "keyboards come before pointing devices, as in GdkSeatDefault"
    );
    assert_eq!(names(&seat.get_tablet_pads()), set(&["Fake Tablet pad"]));
    assert_eq!(
        names(&seat.get_pointer().unwrap().list_slave_devices()),
        pointing
    );
    assert_eq!(
        names(&seat.get_keyboard().unwrap().list_slave_devices()),
        keyboards
    );
    let pad = fake_device(&session, FakeXorgDevice::TabletPad);
    assert!(
        pad.pad().is_none(),
        "GTK 3 X11 pads have no GdkDevicePad interface"
    );
    assert!(
        pad.list_slave_devices().is_empty(),
        "a slave lists no slaves"
    );

    let touch = fake_device(&session, FakeXorgDevice::Touchscreen);
    xorg.tool_ok("xinput", &["float", "Fake touchscreen"]);
    assert!(pump_until(&session, || touch.get_device_type()
        == GdkDeviceType::Floating));
    assert_eq!(
        seat.get_capabilities(),
        GdkSeatCapabilities::POINTER.union(GdkSeatCapabilities::KEYBOARD),
        "a floating touchscreen takes TOUCH away"
    );
    assert!(slaves(GdkSeatCapabilities::TOUCH.bits()).is_empty());
    for keyboard in ["Fake keyboard", "Fake second keyboard"] {
        xorg.tool_ok("xinput", &["float", keyboard]);
    }
    assert!(pump_until(&session, || seat
        .get_slaves(GdkSeatCapabilities::KEYBOARD)
        .len()
        == 1));
    assert_eq!(
        slaves(GdkSeatCapabilities::KEYBOARD.bits()),
        set(&[XTEST_KEYBOARD])
    );
    assert_eq!(
        names(&seat.get_keyboard().unwrap().list_slave_devices()),
        set(&[XTEST_KEYBOARD])
    );
    assert!(seat.get_keyboard().is_some(), "the master keyboard stays");
}

#[test]
fn a_master_switching_slaves_emits_changed_with_the_new_axes() {
    let xorg = FakeXorg::start();
    let session = FakeSession::open_name(&xorg.name());
    xorg.tool_ok("xinput", &["create-master", "G02"]);
    assert!(pump_until(&session, || device_named(
        &session,
        "G02 pointer"
    )
    .is_some()));
    for slave in ["Fake mouse", "Fake Pen stylus"] {
        xorg.tool_ok("xinput", &["reattach", slave, "G02 pointer"]);
    }
    let master = device_named(&session, "G02 pointer").unwrap();
    assert!(pump_until(&session, || master.list_slave_devices().len() == 3));
    let log = SignalLog::default();
    log.watch_manager(&session.display.get_device_manager());
    log.watch_device(&master);
    let seen: Rc<RefCell<Vec<(usize, u32)>>> = Rc::default();
    let sink = seen.clone();
    let first = master.on_changed(move |device| {
        sink.borrow_mut()
            .push((device.get_n_axes(), device.get_axes().bits()));
    });

    xorg.with_device(FakeXorgDevice::Mouse, |mouse| {
        mouse.motion(false, &[(0, 3.0), (1, 4.0)])
    });
    assert!(
        pump_until(&session, || !seen.borrow().is_empty()),
        "a slave switch changes the master"
    );
    assert_eq!(
        *seen.borrow(),
        [(4, 0x1)],
        "the master takes the mouse's four axes"
    );
    assert_eq!(
        label_names(&master),
        ["Rel X", "Rel Y", "Rel Horiz Scroll", "Rel Vert Scroll"]
    );
    let entries = log.take();
    assert_eq!(
        entries.last().map(String::as_str),
        Some("changed G02 pointer")
    );
    assert!(entries.contains(&"notify G02 pointer NAxes".to_owned()));
    assert!(entries.contains(&"notify G02 pointer Axes".to_owned()));
    assert!(
        !entries.iter().any(|entry| entry.starts_with("dm-")),
        "no device-changed for axes"
    );

    let nested = Rc::new(Cell::new(0));
    let (counter, disconnect) = (nested.clone(), Rc::new(Cell::new(Some(first))));
    let handle = master.clone();
    master.on_changed(move |device| {
        counter.set(counter.get() + 1);
        assert_eq!(
            device.list_axes().unwrap().len(),
            device.get_n_axes(),
            "consistent during emission"
        );
        if let Some(first) = disconnect.take() {
            assert!(
                handle.disconnect(first),
                "a handler disconnects another during emission"
            );
        }
    });
    xorg.with_device(FakeXorgDevice::PenStylus, |pen| {
        pen.motion(true, &[(0, 30000.0), (1, 30000.0), (4, 100.0)]);
    });
    assert!(pump_until(&session, || nested.get() == 1));
    assert_eq!(master.get_n_axes(), PEN_AXES.len());
    assert_eq!(master.get_axes().bits(), 0xf);
    assert_eq!(
        seen.borrow().last(),
        Some(&(5, 0xf)),
        "the first handler still ran for this emission"
    );
    xorg.with_device(FakeXorgDevice::Mouse, |mouse| {
        mouse.motion(false, &[(0, 1.0)])
    });
    assert!(pump_until(&session, || nested.get() == 2));
    assert_eq!(
        seen.borrow().len(),
        2,
        "the disconnected handler is not called again"
    );

    xorg.tool_ok("xinput", &["remove-master", "G02 pointer"]);
    assert!(pump_until(&session, || master.is_retired()));
    let calls = nested.get();
    xorg.with_device(FakeXorgDevice::PenStylus, |pen| {
        pen.motion(true, &[(0, 100.0), (1, 100.0)])
    });
    crate::gdk_g02_support::pump_for(&session, std::time::Duration::from_millis(100));
    assert_eq!(
        nested.get(),
        calls,
        "a retired master emits no more changed"
    );
}

#[test]
fn pointer_events_name_the_master_and_the_slave_that_produced_them() {
    use hex_toolkit::gdk_event::{GdkEventMask, GdkEventType};
    let xorg = FakeXorg::start();
    let session = FakeSession::open_name(&xorg.name());
    let seat = session.display.get_default_seat().unwrap();
    let master = seat.get_pointer().unwrap();
    let window = crate::gdk_g02_support::shown_toplevel(&session, 0, 0, 640, 480);
    session
        .run(window.set_events(GdkEventMask::BUTTON_PRESS.union(GdkEventMask::BUTTON_RELEASE)))
        .unwrap();
    session.run(session.display.sync()).unwrap();
    let presses: Rc<RefCell<Vec<(String, bool)>>> = Rc::default();
    let collect =
        |session: &FakeSession, presses: &Rc<RefCell<Vec<(String, bool)>>>, wanted: usize| {
            pump_until_events(session, |event| {
                if event.get_event_type() == GdkEventType::ButtonPress {
                    let source = event
                        .get_source_device()
                        .map(|device| device.get_name())
                        .unwrap_or_default();
                    presses
                        .borrow_mut()
                        .push((source, event.get_device().as_ref() == Some(&master)));
                }
                presses.borrow().len() >= wanted
            })
        };
    xorg.with_device(FakeXorgDevice::Mouse, |mouse| {
        mouse.motion(false, &[(0, 50.0), (1, 50.0)]);
        mouse.button(1, true);
        mouse.button(1, false);
    });
    assert!(collect(&session, &presses, 1), "the mouse press arrives");
    xorg.with_device(FakeXorgDevice::PenStylus, |pen| {
        pen.motion(true, &[(0, 20000.0), (1, 20000.0), (4, 500.0)]);
        pen.button(1, true);
        pen.button(1, false);
    });
    assert!(collect(&session, &presses, 2), "the pen press arrives");
    assert_eq!(
        *presses.borrow(),
        [
            ("Fake mouse".to_owned(), true),
            ("Fake Pen stylus".to_owned(), true)
        ],
        "the master is the event device, the slave its source"
    );
}

/// Pumps translated events into the inspector until it reports done or time runs out.
fn pump_until_events(
    session: &FakeSession,
    mut inspect: impl FnMut(&hex_toolkit::gdk_event::GdkEvent) -> bool,
) -> bool {
    let deadline = std::time::Instant::now() + crate::gdk_g02_support::PUMP_WAIT;
    while std::time::Instant::now() < deadline {
        match session.run(session.manager.event_get()) {
            Ok(Some(event)) => {
                if inspect(&event) {
                    return true;
                }
            }
            _ => std::thread::sleep(std::time::Duration::from_millis(5)),
        }
    }
    false
}

#[test]
fn the_default_seat_masters_carry_their_xi2_identity_as_in_gtk() {
    let xorg = FakeXorg::start();
    let session = FakeSession::open_name(&xorg.name());
    let seat = session.display.get_default_seat().unwrap();
    let (pointer, keyboard) = (seat.get_pointer().unwrap(), seat.get_keyboard().unwrap());
    assert_eq!(pointer.get_name(), "Virtual core pointer");
    assert_eq!(keyboard.get_name(), "Virtual core keyboard");
    assert_eq!(keyboard.get_n_keys(), KEYBOARD_KEYS);
    assert_eq!(label_names(&pointer), ["Rel X", "Rel Y"]);
    assert_eq!(pointer.get_axes().bits(), 0x1);
    let changed = Rc::new(Cell::new(0));
    let counter = changed.clone();
    pointer.on_changed(move |_| counter.set(counter.get() + 1));
    xorg.with_device(FakeXorgDevice::PenStylus, |pen| {
        pen.motion(true, &[(0, 100.0), (1, 100.0)])
    });
    assert!(
        pump_until(&session, || changed.get() == 1),
        "a slave switch changes the client pointer"
    );
    assert_eq!(pointer.get_n_axes(), PEN_AXES.len());
}

#[test]
fn touch_and_key_events_name_their_slave_devices() {
    use crate::fakes::{TOUCH_BEGIN, TOUCH_END};
    use hex_toolkit::gdk_event::{GdkEventMask, GdkEventType};
    use hex_toolkit::x11::X11FocusTime;
    const KEYCODE_A: i32 = 38;
    const MIDDLE: f64 = 32768.0;
    let xorg = FakeXorg::start();
    let session = FakeSession::open_name(&xorg.name());
    let window = crate::gdk_g02_support::shown_toplevel(&session, 0, 0, 640, 480);
    let mask = GdkEventMask::TOUCH.union(GdkEventMask::KEY_PRESS);
    session.run(window.set_events(mask)).unwrap();
    session
        .run(window.focus(X11FocusTime::current_time()))
        .unwrap();
    session.run(session.display.sync()).unwrap();
    let seen: Rc<RefCell<Vec<(GdkEventType, String)>>> = Rc::default();
    let record = |wanted: GdkEventType| {
        let sink = seen.clone();
        pump_until_events(&session, move |event| {
            let kind = event.get_event_type();
            if matches!(kind, GdkEventType::TouchBegin | GdkEventType::KeyPress) {
                let source = event
                    .get_source_device()
                    .map(|device| device.get_name())
                    .unwrap_or_default();
                sink.borrow_mut().push((kind, source));
            }
            kind == wanted
        })
    };
    xorg.with_device(FakeXorgDevice::Touchscreen, |touch| {
        touch.touch(1, TOUCH_BEGIN, &[(0, MIDDLE), (1, MIDDLE)]);
        touch.touch(1, TOUCH_END, &[(0, MIDDLE), (1, MIDDLE)]);
    });
    assert!(
        record(GdkEventType::TouchBegin),
        "the touch begins on the window"
    );
    xorg.with_device(FakeXorgDevice::SecondKeyboard, |keys| {
        keys.key(KEYCODE_A, true);
        keys.key(KEYCODE_A, false);
    });
    assert!(
        record(GdkEventType::KeyPress),
        "the key press reaches the focused window"
    );
    assert_eq!(
        *seen.borrow(),
        [
            (GdkEventType::TouchBegin, "Fake touchscreen".to_owned()),
            (GdkEventType::KeyPress, "Fake second keyboard".to_owned()),
        ]
    );
    assert!(
        xorg.log().contains("inputtest"),
        "the server log names the inputtest driver"
    );
}
