//! Module: hex_toolkit.tests.verify_smoke.s03.devices
//! Purpose: Smoke the GDK input objects: Seat, DeviceManager, DevicePad, DeviceTool and Keymap.
//! Created: 2026-11-16
//! Architecture: The seat, client pointer and keymap come from the Xvfb display of the shared
//! NativeFixture (a US core keymap with the XTEST slave devices); pads and tools are described
//! explicitly in a private device manager, since Xvfb has no tablet. Native requests wait on
//! the fixture context with the fixture timeout.

use crate::fixture::{NATIVE_TIMEOUT, NativeFixture, on_scenario_stack};
use hex_toolkit::gdk_device::{
    GdkAxisFlags, GdkDeviceDescriptor, GdkDeviceManager, GdkDeviceTool, GdkDeviceToolProperties,
    GdkDeviceToolProperty, GdkDeviceToolPropertyValue, GdkDeviceToolType, GdkDeviceType,
    GdkGrabStatus, GdkInputMode, GdkInputSource, GdkPadFeature, GdkPadLayout, GdkSeatCapabilities,
};
use hex_toolkit::gdk_keymap::{GdkKeymap, GdkKeymapDirection, GdkKeymapKey, GdkModifierIntent};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::rc::Rc;

const KEYCODE_A: u32 = 38;
const KEYVAL_A: u32 = 0x61;
const KEYVAL_CAPITAL_A: u32 = 0x41;
const SHIFT_MASK: u32 = 1;
const CONTROL_MASK: u32 = 1 << 2;
const MOD4_MASK: u32 = 1 << 6;
const SUPER_MASK: u32 = 1 << 26;
const TOOL_SERIAL: u64 = 77;
const TOOL_HARDWARE_ID: u64 = 0x0800;
const PAD_GROUP_MODES: [u32; 2] = [3, 1];

fn run<T>(fixture: &NativeFixture, future: impl Future<Output = T>) -> T {
    fixture
        .context
        .wait_future(future, NATIVE_TIMEOUT)
        .expect("native request finishes in time")
}

fn descriptor(
    name: &str,
    source: GdkInputSource,
    pad: Option<GdkPadLayout>,
) -> GdkDeviceDescriptor {
    GdkDeviceDescriptor {
        name: name.to_owned(),
        device_type: GdkDeviceType::Floating,
        source,
        mode: GdkInputMode::Disabled,
        has_cursor: false,
        vendor_id: None,
        product_id: None,
        num_touches: 0,
        axes: Vec::new(),
        keys: Vec::new(),
        pad,
    }
}

fn tool() -> GdkDeviceTool {
    GdkDeviceTool::new(GdkDeviceToolProperties {
        serial: TOOL_SERIAL,
        hardware_id: TOOL_HARDWARE_ID,
        tool_type: GdkDeviceToolType::Pen,
        axes: GdkAxisFlags::default(),
    })
}

#[test]
fn seat_devices_capabilities_and_grab() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let display = fixture.display().clone();
        let seat = display.get_default_seat().expect("Xvfb has a seat");
        assert_eq!(seat.get_display(), display.identity());
        let pointer = seat.get_pointer().expect("master pointer");
        let keyboard = seat.get_keyboard().expect("master keyboard");
        assert_eq!(pointer.get_device_type(), GdkDeviceType::Master);
        assert_eq!(keyboard.get_source(), GdkInputSource::Keyboard);
        let capabilities = seat.get_capabilities();
        assert!(capabilities.contains(GdkSeatCapabilities::POINTER));
        assert!(capabilities.contains(GdkSeatCapabilities::KEYBOARD));
        let keyboards = seat.get_slaves(GdkSeatCapabilities::KEYBOARD);
        assert!(!keyboards.is_empty());
        assert!(
            keyboards
                .iter()
                .all(|device| device.get_source() == GdkInputSource::Keyboard)
        );
        assert!(!seat.get_slaves(GdkSeatCapabilities::ALL).is_empty());
        assert!(seat.get_slaves(GdkSeatCapabilities::NONE).is_empty());

        let window = fixture.window();
        let widget = window.widget();
        widget.show().unwrap();
        assert!(fixture.pump_until(|| widget.get_mapped()), "toplevel maps");
        let native = widget.get_window().expect("mapped toplevel has a window");
        assert!(
            fixture.pump_until(|| native.is_logically_viewable().unwrap_or(false)),
            "the native window becomes viewable"
        );
        let status = run(
            &fixture,
            seat.grab(&native, GdkSeatCapabilities::ALL, false, None, None, None),
        )
        .unwrap();
        assert_eq!(status, GdkGrabStatus::Success);
        assert!(display.device_is_grabbed(&pointer).unwrap());
        run(&fixture, seat.ungrab()).unwrap();
        assert!(!display.device_is_grabbed(&pointer).unwrap());
        assert!(
            run(
                &fixture,
                seat.grab(&native, GdkSeatCapabilities::NONE, false, None, None, None)
            )
            .is_err(),
            "a grab needs a capability"
        );
        widget.destroy();
    });
}

#[test]
fn seat_tools_and_signals() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let seat = fixture.display().get_default_seat().unwrap();
        let added = Rc::new(Cell::new(0));
        let removed = Rc::new(Cell::new(0));
        let counter = added.clone();
        seat.connect_tool_added(move |_| counter.set(counter.get() + 1));
        let counter = removed.clone();
        seat.connect_tool_removed(move |_| counter.set(counter.get() + 1));
        let pen = tool();
        assert!(seat.add_tool(pen.clone()));
        assert!(!seat.add_tool(pen.clone()), "a tool is added once");
        assert_eq!(added.get(), 1);
        assert!(seat.remove_tool(&pen).unwrap());
        assert_eq!(removed.get(), 1);
        assert!(!seat.remove_tool(&pen).unwrap(), "removed once");
    });
}

#[test]
fn device_manager_client_pointer_and_devices() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let display = fixture.display().clone();
        let manager = display.get_device_manager();
        assert_eq!(manager.get_display(), display.identity());
        let masters = manager.list_devices(GdkDeviceType::Master);
        assert!(masters.len() >= 2, "a master pointer and keyboard");
        let client = manager.get_client_pointer().expect("client pointer");
        assert_eq!(client.get_device_type(), GdkDeviceType::Master);
        assert_ne!(client.get_source(), GdkInputSource::Keyboard);
        assert!(!manager.list_devices(GdkDeviceType::Slave).is_empty());

        let private = GdkDeviceManager::new(&display.identity()).unwrap();
        let events = Rc::new(RefCell::new(Vec::new()));
        let sink = events.clone();
        private.on_device_added(move |device| sink.borrow_mut().push(("added", device.get_name())));
        let sink = events.clone();
        private.on_device_removed(move |device| {
            sink.borrow_mut().push(("removed", device.get_name()))
        });
        let device = private
            .add_device(descriptor("smoke mouse", GdkInputSource::Mouse, None), None)
            .unwrap();
        assert_eq!(private.list_devices(GdkDeviceType::Floating).len(), 1);
        private.remove_device(&device).unwrap();
        assert!(private.list_devices(GdkDeviceType::Floating).is_empty());
        assert_eq!(
            *events.borrow(),
            [
                ("added", "smoke mouse".to_owned()),
                ("removed", "smoke mouse".to_owned())
            ]
        );
        assert!(private.get_client_pointer().is_none());
    });
}

#[test]
fn device_pad_groups_and_features() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let manager = GdkDeviceManager::new(&fixture.display().identity()).unwrap();
        assert!(
            GdkPadLayout::new(Vec::new(), Vec::new(), Vec::new(), Vec::new()).is_err(),
            "a pad has at least one group"
        );
        let layout = GdkPadLayout::new(
            PAD_GROUP_MODES.to_vec(),
            vec![Some(0), Some(1), None],
            vec![Some(1)],
            Vec::new(),
        )
        .unwrap();
        let device = manager
            .add_device(
                descriptor("smoke pad", GdkInputSource::TabletPad, Some(layout)),
                None,
            )
            .unwrap();
        let pad = device.pad().expect("a pad layout gives a pad");
        assert_eq!(pad.get_n_groups(), PAD_GROUP_MODES.len());
        assert_eq!(pad.get_group_n_modes(0), Some(PAD_GROUP_MODES[0]));
        assert_eq!(pad.get_group_n_modes(PAD_GROUP_MODES.len()), None);
        assert_eq!(pad.get_n_features(GdkPadFeature::Button), 3);
        assert_eq!(pad.get_n_features(GdkPadFeature::Ring), 1);
        assert_eq!(pad.get_n_features(GdkPadFeature::Strip), 0);
        assert_eq!(pad.get_feature_group(GdkPadFeature::Button, 1), Some(1));
        assert_eq!(pad.get_feature_group(GdkPadFeature::Button, 2), None);
        assert_eq!(pad.get_feature_group(GdkPadFeature::Strip, 0), None);
        let mouse = manager
            .add_device(descriptor("plain", GdkInputSource::Mouse, None), None)
            .unwrap();
        assert!(mouse.pad().is_none());
    });
}

#[test]
fn device_tool_properties_are_construct_only() {
    let pen = tool();
    assert_eq!(pen.get_serial(), TOOL_SERIAL);
    assert_eq!(pen.get_hardware_id(), TOOL_HARDWARE_ID);
    assert_eq!(pen.get_tool_type(), GdkDeviceToolType::Pen);
    assert_eq!(
        pen.property(GdkDeviceToolProperty::Serial),
        GdkDeviceToolPropertyValue::Id(TOOL_SERIAL)
    );
    assert_eq!(
        pen.property(GdkDeviceToolProperty::HardwareId),
        GdkDeviceToolPropertyValue::Id(TOOL_HARDWARE_ID)
    );
    assert_eq!(
        pen.property(GdkDeviceToolProperty::ToolType),
        GdkDeviceToolPropertyValue::ToolType(GdkDeviceToolType::Pen)
    );
    assert_eq!(
        pen.property(GdkDeviceToolProperty::Axes),
        GdkDeviceToolPropertyValue::Axes(GdkAxisFlags::default())
    );
    assert!(
        pen.set_property(
            GdkDeviceToolProperty::Serial,
            GdkDeviceToolPropertyValue::Id(1)
        )
        .is_err()
    );
    assert_eq!(
        GdkDeviceTool::new(GdkDeviceToolProperties::default()).get_tool_type(),
        GdkDeviceToolType::Unknown
    );
}

#[test]
fn keymap_lookup_translation_and_modifiers() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let display = fixture.display().clone();
        let keymap = run(&fixture, GdkKeymap::get_for_display(&display)).unwrap();
        assert_eq!(keymap.get_display(), display.identity());
        let default = run(&fixture, GdkKeymap::get_default(fixture.manager())).unwrap();
        assert!(default.same_keymap(&keymap), "one keymap per display");

        let entries = keymap.get_entries_for_keyval(KEYVAL_A);
        assert!(entries.contains(&GdkKeymapKey {
            keycode: KEYCODE_A,
            group: 0,
            level: 0
        }));
        assert!(keymap.get_entries_for_keyval(0).is_empty());
        let by_code = keymap.get_entries_for_keycode(KEYCODE_A);
        assert!(by_code.iter().any(|(_, keyval)| *keyval == KEYVAL_A));
        assert!(
            by_code
                .iter()
                .any(|(_, keyval)| *keyval == KEYVAL_CAPITAL_A)
        );
        assert!(keymap.get_entries_for_keycode(0).is_empty());
        assert_eq!(
            keymap.lookup_key(GdkKeymapKey {
                keycode: KEYCODE_A,
                group: 0,
                level: 1
            }),
            KEYVAL_CAPITAL_A
        );
        let shifted = keymap
            .translate_keyboard_state(KEYCODE_A, SHIFT_MASK, 0)
            .expect("a translates");
        assert_eq!(shifted.keyval, KEYVAL_CAPITAL_A);
        assert_eq!(shifted.level, 1);
        assert!(shifted.consumed_modifiers & SHIFT_MASK != 0);
        assert!(keymap.translate_keyboard_state(0, 0, 0).is_none());

        assert_eq!(
            keymap.get_modifier_mask(GdkModifierIntent::PrimaryAccelerator),
            CONTROL_MASK
        );
        assert_eq!(
            keymap.get_modifier_mask(GdkModifierIntent::ExtendSelection),
            SHIFT_MASK
        );
        assert_eq!(keymap.get_modifier_mask(GdkModifierIntent::ContextMenu), 0);
        let mut state = MOD4_MASK;
        keymap.add_virtual_modifiers(&mut state);
        assert_eq!(
            state,
            MOD4_MASK | SUPER_MASK,
            "Super_L binds the Super role to Mod4"
        );
        let mut mapped = SUPER_MASK;
        assert!(keymap.map_virtual_modifiers(&mut mapped));
        assert_eq!(mapped, SUPER_MASK | MOD4_MASK, "the role maps back to Mod4");

        assert!(!run(&fixture, keymap.get_caps_lock_state()).unwrap());
        let _ = run(&fixture, keymap.get_num_lock_state()).unwrap();
        assert!(!run(&fixture, keymap.get_scroll_lock_state()).unwrap());
        assert_eq!(
            run(&fixture, keymap.get_modifier_state()).unwrap() & SHIFT_MASK,
            0
        );
        assert_eq!(
            run(&fixture, keymap.get_direction()).unwrap(),
            GdkKeymapDirection::LeftToRight
        );
        assert!(!keymap.have_bidi_layouts().unwrap());

        display.close();
        assert!(keymap.translate_keyboard_state(KEYCODE_A, 0, 0).is_none());
        assert!(
            keymap.have_bidi_layouts().is_err(),
            "a closed display refuses"
        );
    });
}
