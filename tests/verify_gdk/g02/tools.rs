//! Module: hex_toolkit.tests.verify_gdk.g02.tools
//! Purpose: Prove tablet tools and pads: construct-only tool properties, tool-changed and
//! notify::tool on admitted fake Xorg pens, seat tool-added/tool-removed with reentrant
//! handlers, pad groups and features of described pads, and GTK's native tool discovery.
//! Created: 2026-11-21
//! Architecture: Pens come from the sandboxed dummy Xorg; tools are attached through the
//! public update_tool/add_tool API, and discovered from the Wacom properties as GTK does
//! (V/probes/g02/device_probe.c). Pads are described in a private manager, since GTK 3 X11
//! pads expose no GdkDevicePad.

use crate::fakes::{FakeSession, FakeX, FakeXorg, FakeXorgDevice};
use crate::gdk_g02_support::{SignalLog, descriptor, device_named, pump_until};
use hex_toolkit::gdk_device::{
    GdkAxisFlags, GdkDevice, GdkDeviceError, GdkDeviceManager, GdkDeviceProperty, GdkDeviceTool,
    GdkDeviceToolProperties, GdkDeviceToolProperty, GdkDeviceToolPropertyValue, GdkDeviceToolType,
    GdkDeviceValue, GdkInputSource, GdkPadFeature, GdkPadLayout,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const SERIAL: u64 = 4567;
const HARDWARE_ID: u64 = 89;
const PEN_AXES: u32 = 0b1111;

fn tool(serial: u64, hardware_id: u64, tool_type: GdkDeviceToolType) -> GdkDeviceTool {
    GdkDeviceTool::new(GdkDeviceToolProperties {
        serial,
        hardware_id,
        tool_type,
        axes: GdkAxisFlags::from_bits(PEN_AXES).unwrap(),
    })
}

fn pen(session: &FakeSession) -> GdkDevice {
    device_named(session, FakeXorgDevice::PenStylus.name()).expect("the fake pen")
}

#[test]
fn tool_properties_are_construct_only_and_survive_their_device() {
    let zero = tool(0, 0, GdkDeviceToolType::Unknown);
    assert_eq!(
        (zero.get_serial(), zero.get_hardware_id()),
        (0, 0),
        "zero means unknown"
    );
    assert_eq!(zero.get_tool_type(), GdkDeviceToolType::Unknown);
    let widest = tool(u64::MAX, u64::MAX, GdkDeviceToolType::Lens);
    assert_eq!(widest.get_serial(), u64::MAX);
    assert_eq!(widest.get_hardware_id(), u64::MAX);
    assert_eq!(
        widest.property(GdkDeviceToolProperty::Serial),
        GdkDeviceToolPropertyValue::Id(u64::MAX)
    );
    assert_eq!(
        widest.property(GdkDeviceToolProperty::HardwareId),
        GdkDeviceToolPropertyValue::Id(u64::MAX)
    );
    assert_eq!(
        widest.property(GdkDeviceToolProperty::ToolType),
        GdkDeviceToolPropertyValue::ToolType(GdkDeviceToolType::Lens)
    );
    assert_eq!(
        widest.property(GdkDeviceToolProperty::Axes),
        GdkDeviceToolPropertyValue::Axes(GdkAxisFlags::from_bits(PEN_AXES).unwrap())
    );
    assert!(
        GdkAxisFlags::from_bits(1 << 10).is_err(),
        "only the ten GDK axis uses exist"
    );
    for property in [
        GdkDeviceToolProperty::Serial,
        GdkDeviceToolProperty::HardwareId,
        GdkDeviceToolProperty::ToolType,
        GdkDeviceToolProperty::Axes,
    ] {
        assert_eq!(
            widest.set_property(property, GdkDeviceToolPropertyValue::Id(1)),
            Err(GdkDeviceError::ConstructOnly),
            "{}",
            property.name()
        );
    }
    assert_eq!(
        widest.get_serial(),
        u64::MAX,
        "refused writes change nothing"
    );
    let copy = widest.clone();
    assert!(copy.same_object(&widest));
    assert!(!tool(u64::MAX, u64::MAX, GdkDeviceToolType::Lens).same_object(&widest));
    assert_eq!(
        copy.properties(),
        widest.properties(),
        "equal descriptions, distinct objects"
    );

    let xorg = FakeXorg::start();
    let session = FakeSession::open_name(&xorg.name());
    let device = pen(&session);
    device.update_tool(Some(widest.clone())).unwrap();
    xorg.tool_ok("xinput", &["float", FakeXorgDevice::PenStylus.name()]);
    xorg.tool_ok("xinput", &["disable", FakeXorgDevice::PenStylus.name()]);
    assert!(
        pump_until(&session, || device.is_retired()),
        "a disabled device is removed"
    );
    assert!(
        device
            .get_tool()
            .is_some_and(|kept| kept.same_object(&widest))
    );
    assert_eq!(
        widest.get_tool_type(),
        GdkDeviceToolType::Lens,
        "tools outlive their devices"
    );
    assert_eq!(device.update_tool(None), Err(GdkDeviceError::Retired));
}

#[test]
fn updating_a_pen_tool_notifies_and_emits_tool_changed_once_per_change() {
    let xorg = FakeXorg::start();
    let session = FakeSession::open_name(&xorg.name());
    let device = pen(&session);
    let seat = device.get_seat().unwrap();
    let log = SignalLog::default();
    log.watch_device(&device);
    let sink = log.clone();
    device.on_tool_changed(move |change| {
        let serial = change.tool.as_ref().map(GdkDeviceTool::get_serial);
        assert!(
            change.device.get_tool().map(|tool| tool.get_serial()) == serial,
            "set before emission"
        );
        sink.push(format!(
            "tool-changed {} {serial:?}",
            change.device.get_name()
        ));
    });
    let sink = log.clone();
    seat.connect_tool_added(move |tool| sink.push(format!("tool-added {}", tool.get_serial())));
    let stylus = tool(SERIAL, HARDWARE_ID, GdkDeviceToolType::Pen);
    device.update_tool(Some(stylus.clone())).unwrap();
    assert_eq!(
        log.take(),
        [
            "notify Fake Pen stylus Tool",
            "tool-added 4567",
            "tool-changed Fake Pen stylus Some(4567)",
        ]
    );
    assert!(
        matches!(device.property(GdkDeviceProperty::Tool), GdkDeviceValue::Tool(Some(found)) if found.same_object(&stylus))
    );
    device.update_tool(Some(stylus.clone())).unwrap();
    assert!(log.take().is_empty(), "the same tool again changes nothing");
    let eraser = tool(SERIAL, HARDWARE_ID, GdkDeviceToolType::Eraser);
    device.update_tool(Some(eraser)).unwrap();
    assert_eq!(
        log.take().len(),
        3,
        "an equal description is still another tool"
    );
    device.update_tool(None).unwrap();
    assert_eq!(
        log.take(),
        [
            "notify Fake Pen stylus Tool",
            "tool-changed Fake Pen stylus None"
        ]
    );
    assert!(device.get_tool().is_none());
    let master = seat.get_pointer().unwrap();
    assert_eq!(
        master.update_tool(Some(stylus)),
        Err(GdkDeviceError::InvalidHierarchy),
        "masters carry no tool"
    );
}

#[test]
fn tool_changed_handlers_may_change_the_tool_again() {
    let xorg = FakeXorg::start();
    let session = FakeSession::open_name(&xorg.name());
    let device = pen(&session);
    let seen: Rc<RefCell<Vec<Option<u64>>>> = Rc::default();
    let sink = seen.clone();
    device.on_tool_changed(move |change| {
        sink.borrow_mut()
            .push(change.tool.as_ref().map(GdkDeviceTool::get_serial));
        if change
            .tool
            .as_ref()
            .is_some_and(|tool| tool.get_serial() == SERIAL)
        {
            change.device.update_tool(None).expect("a nested update");
        }
    });
    let later = Rc::new(Cell::new(0));
    let counter = later.clone();
    device.on_tool_changed(move |_| counter.set(counter.get() + 1));
    device
        .update_tool(Some(tool(SERIAL, HARDWARE_ID, GdkDeviceToolType::Pen)))
        .unwrap();
    assert_eq!(
        *seen.borrow(),
        [Some(SERIAL), None],
        "the nested change is emitted inside"
    );
    assert_eq!(later.get(), 2, "every handler sees both emissions");
    assert!(device.get_tool().is_none(), "the nested value wins");
}

#[test]
fn seat_tool_signals_fire_once_and_tolerate_reentrant_handlers() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let seat = session.display.get_default_seat().unwrap();
    let log = SignalLog::default();
    let (sink, again) = (log.clone(), seat.clone());
    seat.connect_tool_added(move |tool| {
        sink.push(format!("added {}", tool.get_serial()));
        assert!(
            !again.add_tool(tool.clone()),
            "re-adding during emission is refused"
        );
    });
    let (sink, again) = (log.clone(), seat.clone());
    seat.connect_tool_removed(move |tool| {
        sink.push(format!("removed {}", tool.get_serial()));
        assert_eq!(
            again.remove_tool(tool),
            Ok(false),
            "removing twice during emission is a no-op"
        );
    });
    let stylus = tool(SERIAL, HARDWARE_ID, GdkDeviceToolType::Pen);
    assert!(seat.add_tool(stylus.clone()));
    assert!(!seat.add_tool(stylus.clone()));
    let mouse = tool(1, 2, GdkDeviceToolType::Mouse);
    assert!(seat.add_tool(mouse.clone()));
    assert_eq!(seat.remove_tool(&stylus), Ok(true));
    assert_eq!(seat.remove_tool(&stylus), Ok(false));
    assert_eq!(log.take(), ["added 4567", "added 1", "removed 4567"]);

    let handler = seat.connect_tool_added(|_| panic!("disconnected handlers never run"));
    assert!(seat.disconnect(handler));
    assert!(!seat.disconnect(handler), "a handler disconnects once");
    let removing = seat.clone();
    let inner = seat.connect_tool_added(move |tool| {
        removing.remove_tool(tool).expect("removal from tool-added");
    });
    let brush = tool(7, 8, GdkDeviceToolType::Brush);
    assert!(seat.add_tool(brush.clone()));
    assert_eq!(
        log.take(),
        ["added 7", "removed 7"],
        "removal inside tool-added emits after it"
    );
    assert!(seat.disconnect(inner));
    assert!(seat.add_tool(brush), "a removed tool can be added again");
    assert_eq!(log.take(), ["added 7"]);
    drop(mouse);
}

#[test]
fn removing_a_seat_tool_takes_it_off_every_device_first() {
    let xorg = FakeXorg::start();
    let session = FakeSession::open_name(&xorg.name());
    let stylus_device = pen(&session);
    let eraser_device = device_named(&session, FakeXorgDevice::PenEraser.name()).unwrap();
    let seat = stylus_device.get_seat().unwrap();
    let shared = tool(SERIAL, HARDWARE_ID, GdkDeviceToolType::Pen);
    stylus_device.update_tool(Some(shared.clone())).unwrap();
    eraser_device.update_tool(Some(shared.clone())).unwrap();
    let log = SignalLog::default();
    for device in [&stylus_device, &eraser_device] {
        let sink = log.clone();
        device.on_tool_changed(move |change| {
            sink.push(format!(
                "tool-changed {} {}",
                change.device.get_name(),
                change.tool.is_some()
            ));
        });
    }
    let sink = log.clone();
    seat.connect_tool_removed(move |tool| sink.push(format!("removed {}", tool.get_serial())));
    assert_eq!(seat.remove_tool(&shared), Ok(true));
    assert_eq!(
        log.take(),
        [
            "tool-changed Fake Pen stylus false",
            "tool-changed Fake Pen eraser false",
            "removed 4567",
        ]
    );
    assert!(stylus_device.get_tool().is_none() && eraser_device.get_tool().is_none());
}

#[test]
fn wacom_properties_attach_a_discovered_tool_as_gtk_does() {
    let xorg = FakeXorg::start();
    let session = FakeSession::open_name(&xorg.name());
    let device = pen(&session);
    let seat = device.get_seat().unwrap();
    let log = SignalLog::default();
    let sink = log.clone();
    seat.connect_tool_added(move |tool| {
        sink.push(format!(
            "tool-added {} {} {:?}",
            tool.get_serial(),
            tool.get_hardware_id(),
            tool.get_tool_type()
        ));
    });
    log.watch_device(&device);
    let sink = log.clone();
    device.on_tool_changed(move |change| {
        sink.push(format!("tool-changed {}", change.tool.is_some()))
    });
    let name = FakeXorgDevice::PenStylus.name();
    xorg.tool_ok(
        "xinput",
        &["set-prop", name, "--type=atom", "Wacom Tool Type", "STYLUS"],
    );
    xorg.tool_ok(
        "xinput",
        &[
            "set-prop",
            name,
            "--type=int",
            "--format=32",
            "Wacom Serial IDs",
            "1",
            "2",
            "3",
            "4567",
            "89",
        ],
    );
    assert!(pump_until(&session, || log.len() >= 3));
    assert_eq!(
        log.take(),
        [
            "tool-added 4567 89 Pen",
            "notify Fake Pen stylus Tool",
            "tool-changed true"
        ]
    );
    xorg.tool_ok(
        "xinput",
        &[
            "set-prop",
            name,
            "--type=int",
            "--format=32",
            "Wacom Serial IDs",
            "1",
            "2",
            "3",
            "0",
            "0",
        ],
    );
    assert!(pump_until(&session, || log.len() >= 2));
    assert_eq!(
        log.take(),
        ["notify Fake Pen stylus Tool", "tool-changed false"]
    );
}

#[test]
fn pad_layouts_report_groups_modes_and_feature_groups() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let manager = GdkDeviceManager::new(&session.display.identity()).unwrap();
    let layout = GdkPadLayout::new(
        vec![3, 1],
        vec![Some(0), Some(0), Some(1), None],
        vec![Some(0)],
        vec![Some(1), Some(1)],
    )
    .unwrap();
    let mut pad_descriptor = descriptor("Described pad", GdkInputSource::TabletPad);
    pad_descriptor.pad = Some(layout);
    let device = manager.add_device(pad_descriptor, None).unwrap();
    let pad = device.pad().expect("a described pad has the pad interface");
    assert!(pad.device() == device);
    assert_eq!(pad.get_n_groups(), 2);
    assert_eq!(pad.get_group_n_modes(0), Some(3));
    assert_eq!(pad.get_group_n_modes(1), Some(1));
    assert_eq!(pad.get_group_n_modes(2), None, "no third group");
    assert_eq!(pad.get_n_features(GdkPadFeature::Button), 4);
    assert_eq!(pad.get_n_features(GdkPadFeature::Ring), 1);
    assert_eq!(pad.get_n_features(GdkPadFeature::Strip), 2);
    assert_eq!(pad.get_feature_group(GdkPadFeature::Button, 2), Some(1));
    assert_eq!(
        pad.get_feature_group(GdkPadFeature::Button, 3),
        None,
        "an ungrouped button"
    );
    assert_eq!(
        pad.get_feature_group(GdkPadFeature::Ring, 1),
        None,
        "past the last ring"
    );
    assert_eq!(pad.get_feature_group(GdkPadFeature::Strip, 0), Some(1));

    let empty = GdkPadLayout::new(vec![1], Vec::new(), Vec::new(), Vec::new()).unwrap();
    let mut bare = descriptor("Bare pad", GdkInputSource::TabletPad);
    bare.pad = Some(empty);
    let bare = manager.add_device(bare, None).unwrap().pad().unwrap();
    assert_eq!(bare.get_n_groups(), 1, "the smallest pad has one group");
    assert_eq!(bare.get_n_features(GdkPadFeature::Button), 0);
    assert_eq!(bare.get_feature_group(GdkPadFeature::Button, 0), None);
    assert_eq!(
        GdkPadLayout::new(Vec::new(), Vec::new(), Vec::new(), Vec::new()),
        Err(GdkDeviceError::InvalidPad)
    );
    assert_eq!(
        GdkPadLayout::new(vec![0], Vec::new(), Vec::new(), Vec::new()),
        Err(GdkDeviceError::InvalidPad)
    );
    assert_eq!(
        GdkPadLayout::new(vec![2], vec![Some(1)], Vec::new(), Vec::new()),
        Err(GdkDeviceError::InvalidPad),
        "a feature in a missing group"
    );
    let mut wrong = descriptor("Mouse with pad", GdkInputSource::Mouse);
    wrong.pad = Some(GdkPadLayout::new(vec![1], Vec::new(), Vec::new(), Vec::new()).unwrap());
    assert!(matches!(
        manager.add_device(wrong, None),
        Err(GdkDeviceError::InvalidPad)
    ));
    assert!(
        manager
            .add_device(
                descriptor("Pad without layout", GdkInputSource::TabletPad),
                None
            )
            .unwrap()
            .pad()
            .is_none()
    );

    manager.remove_device(&device).unwrap();
    assert!(device.is_retired());
    assert_eq!(
        pad.get_n_groups(),
        2,
        "a pad handle keeps its layout after removal"
    );
    assert_eq!(pad.get_feature_group(GdkPadFeature::Strip, 1), Some(1));
}
