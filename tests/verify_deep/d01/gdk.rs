//! Module: hex_toolkit.tests.verify_deep.d01.gdk
//! Purpose: Verify GDK 3.24 event accessors, copies and wrong-type getters, real XTEST event
//! attribution, and seat and device queries under Xvfb.
//! Created: 2026-11-17
//! Architecture: Hand-built events check accessor tables without a display. Real presses from
//! the d01 scene check device, source device, seat, screen and context-menu attribution. The
//! smoke NativeFixture opens the display directly for seat, device and position queries.

use crate::deep_d01_harness::{
    PRIMARY_BUTTON, QUIET_PERIOD, SECONDARY_BUTTON, Scene, named_event_box,
};
use crate::fixture::{NativeFixture, OffscreenHost, on_scenario_stack, same_widget};
use hex_toolkit::event_box::EventBox;
use hex_toolkit::gdk_device::{GdkAxisUse, GdkDeviceType, GdkInputSource, GdkSeatCapabilities};
use hex_toolkit::gdk_event::{
    GdkEvent, GdkEventError, GdkEventPayload, GdkEventPoint, GdkEventType, GdkPointerEvent,
    GdkScrollDirection,
};
use hex_toolkit::widget::{WidgetEventKind as K, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const POSITION: GdkEventPoint = GdkEventPoint { x: 3.5, y: 4.25 };
const ROOT: GdkEventPoint = GdkEventPoint {
    x: 103.5,
    y: 204.25,
};
const EVENT_TIME: u32 = 4242;
const KEY_Q: u32 = 0x71;
const KEYCODE_Q: u16 = 24;
const SHIFT_MASK: u32 = 1;
const BUTTON1_MASK: u32 = 1 << 8;
const SMOOTH_DELTA: GdkEventPoint = GdkEventPoint { x: 0.5, y: -1.5 };
const BOX_SIZE: i32 = 80;
/// Pointer warp target inside the fixture window, in window coordinates.
const WARP_X: i32 = 13;
const WARP_Y: i32 = 17;

fn pointer_at(position: GdkEventPoint, state: u32) -> GdkPointerEvent {
    GdkPointerEvent {
        time: EVENT_TIME,
        position,
        root: ROOT,
        state,
        ..GdkPointerEvent::default()
    }
}

fn button_event(kind: GdkEventType, button: u32, state: u32) -> GdkEvent {
    let mut event = GdkEvent::new(kind);
    event
        .set_payload(GdkEventPayload::Button {
            pointer: pointer_at(POSITION, state),
            button,
        })
        .unwrap();
    event
}

fn scroll_event(direction: GdkScrollDirection, is_stop: bool) -> GdkEvent {
    let mut event = GdkEvent::new(GdkEventType::Scroll);
    event
        .set_payload(GdkEventPayload::Scroll {
            pointer: pointer_at(POSITION, 0),
            direction,
            delta: SMOOTH_DELTA,
            is_stop,
        })
        .unwrap();
    event
}

#[test]
fn button_event_accessors_copies_and_wrong_type_getters() {
    let press = button_event(GdkEventType::ButtonPress, SECONDARY_BUTTON, BUTTON1_MASK);
    assert_eq!(press.get_event_type(), GdkEventType::ButtonPress);
    assert_eq!(press.get_button(), Some(SECONDARY_BUTTON));
    assert_eq!(press.get_click_count(), Some(1));
    assert_eq!(press.get_coords(), Some(POSITION));
    assert_eq!(press.get_root_coords(), Some(ROOT));
    assert_eq!(press.get_state(), Some(BUTTON1_MASK));
    assert_eq!(press.get_time(), EVENT_TIME);
    assert_eq!(press.get_axis(GdkAxisUse::X).unwrap(), Some(POSITION.x));
    assert_eq!(press.get_axis(GdkAxisUse::Y).unwrap(), Some(POSITION.y));
    assert_eq!(press.get_axis(GdkAxisUse::Pressure).unwrap(), None);
    // Getters of other event types answer nothing.
    assert_eq!(press.get_keyval(), None);
    assert_eq!(press.get_keycode(), None);
    assert_eq!(press.get_scroll_direction(), None);
    assert_eq!(press.get_scroll_deltas(), None);
    assert!(press.get_event_sequence().is_none());
    assert!(!press.is_scroll_stop_event());
    assert!(press.get_device().is_none() && press.get_window().is_none());
    assert!(!press.get_pointer_emulated());
    assert!(
        !press.triggers_context_menu(),
        "without a window GDK cannot read the context-menu modifiers"
    );
    // A copy is independent of the original.
    let mut copy = press.copy();
    copy.set_payload(GdkEventPayload::Button {
        pointer: pointer_at(ROOT, 0),
        button: PRIMARY_BUTTON,
    })
    .unwrap();
    assert_eq!(copy.get_button(), Some(PRIMARY_BUTTON));
    assert_eq!(press.get_button(), Some(SECONDARY_BUTTON));
    assert_eq!(press.get_coords(), Some(POSITION));
    copy.free();
    // Payloads must match the immutable type.
    let mut wrong = press.copy();
    let key = GdkEventPayload::Key {
        time: 0,
        state: 0,
        keyval: KEY_Q,
        hardware_keycode: KEYCODE_Q,
        group: 0,
        is_modifier: false,
        text: Vec::new(),
    };
    assert_eq!(wrong.set_payload(key), Err(GdkEventError::PayloadMismatch));
    assert_eq!(wrong.get_button(), Some(SECONDARY_BUTTON));
    // Multi-press types report their click count and drop axis queries, as GDK's tables do.
    let double = button_event(GdkEventType::DoubleButtonPress, PRIMARY_BUTTON, 0);
    assert_eq!(double.get_click_count(), Some(2));
    assert_eq!(double.get_axis(GdkAxisUse::X).unwrap(), None);
    let triple = button_event(GdkEventType::TripleButtonPress, PRIMARY_BUTTON, 0);
    assert_eq!(triple.get_click_count(), Some(3));
    let release = button_event(GdkEventType::ButtonRelease, PRIMARY_BUTTON, BUTTON1_MASK);
    assert_eq!(release.get_click_count(), Some(1));
    assert!(!release.triggers_context_menu());
}

#[test]
fn key_and_scroll_accessors_and_boundaries() {
    let mut key = GdkEvent::new(GdkEventType::KeyPress);
    key.set_payload(GdkEventPayload::Key {
        time: EVENT_TIME,
        state: SHIFT_MASK,
        keyval: KEY_Q,
        hardware_keycode: KEYCODE_Q,
        group: 0,
        is_modifier: false,
        text: b"q".to_vec(),
    })
    .unwrap();
    assert_eq!(key.get_keyval(), Some(KEY_Q));
    assert_eq!(key.get_keycode(), Some(KEYCODE_Q));
    assert_eq!(key.get_state(), Some(SHIFT_MASK));
    assert_eq!(key.get_time(), EVENT_TIME);
    assert_eq!(key.get_button(), None);
    assert_eq!(key.get_coords(), None);
    assert_eq!(key.get_root_coords(), None);
    assert_eq!(key.get_click_count(), None);
    assert_eq!(key.get_axis(GdkAxisUse::X).unwrap(), None);
    key.set_scancode(KEYCODE_Q);
    assert_eq!(key.get_scancode(), KEYCODE_Q);
    // A discrete step has a direction and no deltas; a smooth one the reverse.
    let up = scroll_event(GdkScrollDirection::Up, false);
    assert_eq!(up.get_scroll_direction(), Some(GdkScrollDirection::Up));
    assert_eq!(up.get_scroll_deltas(), None);
    let smooth = scroll_event(GdkScrollDirection::Smooth, false);
    assert_eq!(smooth.get_scroll_direction(), None);
    assert_eq!(smooth.get_scroll_deltas(), Some(SMOOTH_DELTA));
    assert!(!smooth.is_scroll_stop_event());
    let stop = scroll_event(GdkScrollDirection::Smooth, true);
    assert!(stop.is_scroll_stop_event());
    // Scroll axis queries report only the position.
    assert_eq!(up.get_axis(GdkAxisUse::X).unwrap(), Some(POSITION.x));
    assert_eq!(up.get_axis(GdkAxisUse::Pressure).unwrap(), None);
    // A fresh event of a payload-less type answers nothing and has no time.
    let nothing = GdkEvent::new(GdkEventType::Delete);
    assert_eq!(nothing.get_state(), None);
    assert_eq!(nothing.get_time(), 0);
    assert_eq!(nothing.get_coords(), None);
}

#[test]
fn distance_angle_and_center_between_two_events() {
    let origin = {
        let mut event = GdkEvent::new(GdkEventType::MotionNotify);
        event
            .set_payload(GdkEventPayload::Motion {
                pointer: pointer_at(GdkEventPoint { x: 0.0, y: 0.0 }, 0),
                is_hint: false,
            })
            .unwrap();
        event
    };
    let at = |x: f64, y: f64| {
        let mut event = GdkEvent::new(GdkEventType::ButtonPress);
        event
            .set_payload(GdkEventPayload::Button {
                pointer: pointer_at(GdkEventPoint { x, y }, 0),
                button: PRIMARY_BUTTON,
            })
            .unwrap();
        event
    };
    let corner = at(3.0, 4.0);
    assert_eq!(origin.get_distance(&corner), Some(5.0));
    assert_eq!(
        origin.get_center(&corner),
        Some(GdkEventPoint { x: 1.5, y: 2.0 })
    );
    // GDK measures angles from +x towards +y, constrained to [0, 2 pi).
    let right = origin.get_angle(&at(1.0, 0.0)).unwrap();
    assert!(right.abs() < 1e-12, "{right}");
    let down = origin.get_angle(&at(0.0, 1.0)).unwrap();
    assert!((down - std::f64::consts::FRAC_PI_2).abs() < 1e-12, "{down}");
    let key = GdkEvent::new(GdkEventType::KeyPress);
    assert_eq!(origin.get_distance(&key), None);
    assert_eq!(origin.get_angle(&key), None);
    assert_eq!(key.get_center(&origin), None);
}

/// Captures the first button press of the given button a widget's signal sees.
fn first_press(widget: &WidgetState) -> Rc<RefCell<Vec<GdkEvent>>> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    widget
        .connect_specific_event(K::ButtonPress, move |event| {
            sink.borrow_mut().push(event.event.clone());
            false
        })
        .unwrap();
    seen
}

#[test]
fn a_real_press_carries_master_device_slave_source_seat_screen_and_window() {
    on_scenario_stack(|| {
        let target = named_event_box("target", BOX_SIZE, BOX_SIZE);
        let scene = Scene::open(&OwnedWidget::new(target.clone()));
        let presses = first_press(&target.widget());
        scene.click_at(scene.center_of(&target.widget()), SECONDARY_BUTTON);
        assert!(scene.settle_until(|| !presses.borrow().is_empty()));
        scene.settle_for(QUIET_PERIOD);
        let press = presses.borrow()[0].clone();
        assert_eq!(press.get_button(), Some(SECONDARY_BUTTON));
        assert!(!press.send_event(), "XTEST input is not synthetic");
        let device = press.get_device().expect("device");
        assert_eq!(device.get_device_type(), GdkDeviceType::Master);
        assert!(device == scene.pointer());
        let source = press.get_source_device().expect("source device");
        assert_eq!(source.get_device_type(), GdkDeviceType::Slave);
        assert!(source.get_associated_device().as_ref() == Some(&device));
        assert!(press.get_seat() == Some(scene.seat()));
        let (screen, _, _) = scene.pointer().get_position().unwrap();
        assert_eq!(press.get_screen(), Some(screen));
        assert!(press.get_time() > 0);
        assert!(press.get_device_tool().is_none());
        assert!(!press.get_pointer_emulated());
        assert!(press.triggers_context_menu(), "a plain secondary press");
        let owner = scene.events().get_event_widget(&press).unwrap();
        assert!(same_widget(&owner, &target.widget()));
        // The copy keeps the attribution.
        let copy = press.copy();
        assert!(copy.get_device() == Some(device));
        assert_eq!(copy.get_window(), press.get_window());
    });
}

#[test]
fn seat_and_device_queries_describe_the_xvfb_core_pair() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let display = fixture.display();
        let seat = display.get_default_seat().expect("default seat");
        let pointer = seat.get_pointer().expect("pointer");
        let keyboard = seat.get_keyboard().expect("keyboard");
        assert_eq!(pointer.get_device_type(), GdkDeviceType::Master);
        assert_eq!(keyboard.get_device_type(), GdkDeviceType::Master);
        assert_eq!(pointer.get_source(), GdkInputSource::Mouse);
        assert_eq!(keyboard.get_source(), GdkInputSource::Keyboard);
        assert!(pointer.get_associated_device().as_ref() == Some(&keyboard));
        assert!(keyboard.get_associated_device().as_ref() == Some(&pointer));
        assert!(pointer.get_has_cursor() && !keyboard.get_has_cursor());
        assert!(pointer.get_seat().as_ref() == Some(&seat));
        let capabilities = seat.get_capabilities().bits();
        let wanted = GdkSeatCapabilities::POINTER.bits() | GdkSeatCapabilities::KEYBOARD.bits();
        assert_eq!(capabilities & wanted, wanted);
        let slaves = seat.get_slaves(GdkSeatCapabilities::POINTER);
        assert!(!slaves.is_empty());
        for slave in &slaves {
            assert_eq!(slave.get_device_type(), GdkDeviceType::Slave);
            assert!(slave.get_associated_device().as_ref() == Some(&pointer));
        }
        assert!(seat.get_slaves(GdkSeatCapabilities::NONE).is_empty());
        let masters = display
            .get_device_manager()
            .list_devices(GdkDeviceType::Master);
        assert!(masters.contains(&pointer) && masters.contains(&keyboard));
        assert_eq!(pointer.get_display(), seat.get_display());
        // A master pointer lists its attached slaves; a slave lists none.
        assert!(!pointer.list_slave_devices().is_empty());
        assert!(slaves[0].list_slave_devices().is_empty());
        assert!(pointer.get_n_axes() >= 2);
        // GTK's XI2 client pointer on Xvfb has "Rel X"/"Rel Y" valuators, which GDK maps to
        // no axis use (V/probes/gdk-fix-xi2/axisuse_probe.c).
        assert_eq!(pointer.get_axis_use(0).unwrap(), GdkAxisUse::Ignore);
        assert!(pointer.get_axis_use(pointer.get_n_axes()).is_err());
        // No grab is active on the display.
        assert!(!fixture.manager().pointer_is_grabbed().unwrap());
    });
}

#[test]
fn device_position_and_window_at_position_follow_a_warp() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let window = fixture.window();
        let toplevel = window.widget();
        toplevel.set_size_request(BOX_SIZE, BOX_SIZE).unwrap();
        toplevel.show().unwrap();
        assert!(fixture.pump_until(|| toplevel.get_mapped()));
        let native = toplevel.get_window().unwrap();
        let pointer = fixture
            .display()
            .get_default_seat()
            .unwrap()
            .get_pointer()
            .unwrap();
        let (screen, _, _) = pointer.get_position().unwrap();
        let origin = fixture
            .context
            .wait_future(native.get_origin(), crate::fixture::NATIVE_TIMEOUT)
            .unwrap()
            .unwrap();
        let (x, y) = (origin.x as i32 + WARP_X, origin.y as i32 + WARP_Y);
        pointer.warp(&screen, x, y).unwrap();
        assert!(fixture.pump_until(|| {
            pointer
                .get_position()
                .is_ok_and(|(_, px, py)| (px, py) == (x, y))
        }));
        let at = pointer
            .get_window_at_position()
            .unwrap()
            .expect("the toplevel is under the pointer");
        assert_eq!(
            at.window.native_id(),
            u64::from(native.native_window().id())
        );
        assert_eq!((at.x, at.y), (WARP_X, WARP_Y));
        let precise = pointer.get_position_double().unwrap();
        assert_eq!((precise.x, precise.y), (f64::from(x), f64::from(y)));
        fixture.cycle_toplevel(&toplevel);
    });
}

#[test]
fn event_box_window_policies_survive_a_full_lifecycle() {
    on_scenario_stack(|| {
        let event_box = EventBox::new();
        event_box.set_above_child(true).unwrap();
        event_box.set_visible_window(false).unwrap();
        assert!(event_box.above_child() && !event_box.visible_window());
        let object = OwnedWidget::new(event_box.clone());
        OffscreenHost::cycle(&object);
        assert!(event_box.widget().is_destroyed());
        assert!(
            event_box.set_above_child(false).is_err(),
            "a destroyed box refuses"
        );
        assert!(event_box.above_child(), "the policy is kept");
    });
}
