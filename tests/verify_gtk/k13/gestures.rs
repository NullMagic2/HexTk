//! Module: hex_toolkit.tests.verify_gtk.k13.gestures
//! Purpose: Sweep GtkEventController and the gestures: property defaults, round trips and
//! notifies, idle queries, groups, synthetic drag, multi-press, pan, swipe, long-press, scroll and
//! key event streams with their signal order, re-entrant handlers, and controllers whose widget
//! is destroyed.
//! Created: 2026-11-24
//! Architecture: Rows come from probes/gestures.out (V/probes/gtk-k13/gestures.c), which feeds
//! hand-built events to a mapped GtkEventBox. Here the same events reach an unrealized widget's
//! controllers, gestures reading coordinates from the origin, with the master devices of the
//! runner's private Xvfb; timeouts advance with the event clock (advance_time).

use crate::fixture::NativeFixture;
use crate::gtk_k12_support::d;
use crate::gtk_k13_support::{KEY_FIELDS, flag};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::event_controller::{
    ControllerScrollFlags, EventController, EventControllerKey, EventControllerMotion,
    EventControllerScroll, PropagationPhase,
};
use hex_toolkit::gdk_device::{GdkAxisUse, GdkDevice};
use hex_toolkit::gdk_event::{
    GDK_BUTTON1_MASK, GdkEvent, GdkEventPayload, GdkEventPoint, GdkEventType, GdkPointerEvent,
    GdkScrollDirection,
};
use hex_toolkit::geometry::GdkRectangle;
use hex_toolkit::gesture::{
    EventSequenceState, Gesture, GestureDrag, GestureLongPress, GestureMultiPress, GesturePan,
    GesturePanDirection, GestureProperty, GestureRotate, GestureStylus, GestureSwipe, GestureZoom,
};
use hex_toolkit::widget::Label;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/gestures.out");
const GDK_BUTTON3_MASK: u32 = GDK_BUTTON1_MASK << 2;
const GDK_SHIFT_MASK: u32 = 1;
const KEY_A: u32 = 0x61;
const KEY_SHIFT_L: u32 = 0xffe1;
const KEYCODE_A: u16 = 38;
const KEYCODE_SHIFT: u16 = 50;
/// GTK's double-click time and long-press delay are below these event-clock steps.
const PAST_MULTI_PRESS: u32 = 800;
const PAST_LONG_PRESS: u32 = 1200;

fn table() -> ProbeTable {
    ProbeTable::parse(TABLE, KEY_FIELDS)
}

type Log = Rc<RefCell<Vec<String>>>;

fn take(log: &Log) -> String {
    let rows = std::mem::take(&mut *log.borrow_mut());
    if rows.is_empty() {
        "-".to_owned()
    } else {
        rows.join(",")
    }
}

fn push(log: &Log, row: String) {
    log.borrow_mut().push(row);
}

fn phase_number(phase: PropagationPhase) -> i32 {
    match phase {
        PropagationPhase::None => 0,
        PropagationPhase::Capture => 1,
        PropagationPhase::Bubble => 2,
        PropagationPhase::Target => 3,
    }
}

fn orientation_number(orientation: BoxOrientation) -> i32 {
    match orientation {
        BoxOrientation::Horizontal => 0,
        BoxOrientation::Vertical => 1,
    }
}

fn state_number(state: EventSequenceState) -> i32 {
    match state {
        EventSequenceState::None => 0,
        EventSequenceState::Claimed => 1,
        EventSequenceState::Denied => 2,
    }
}

fn pan_number(direction: GesturePanDirection) -> i32 {
    match direction {
        GesturePanDirection::Left => 0,
        GesturePanDirection::Right => 1,
        GesturePanDirection::Up => 2,
        GesturePanDirection::Down => 3,
    }
}

/// The master devices of the runner's Xvfb and an event factory for them.
struct Input {
    _fixture: NativeFixture,
    pointer: GdkDevice,
    keyboard: GdkDevice,
}

impl Input {
    fn open() -> Self {
        let fixture = NativeFixture::open();
        let seat = fixture.display().get_default_seat().expect("default seat");
        let pointer = seat.get_pointer().expect("master pointer");
        let keyboard = seat.get_keyboard().expect("master keyboard");
        Self {
            _fixture: fixture,
            pointer,
            keyboard,
        }
    }

    fn pointer_event(&self, kind: GdkEventType, payload: GdkEventPayload) -> GdkEvent {
        let mut event = GdkEvent::new(kind);
        event.set_payload(payload).unwrap();
        event.set_device(Some(self.pointer.clone())).unwrap();
        event.set_source_device(&self.pointer).unwrap();
        event
    }

    fn button(
        &self,
        kind: GdkEventType,
        x: f64,
        y: f64,
        button: u32,
        time: u32,
        state: u32,
    ) -> GdkEvent {
        let pointer = pointer(x, y, time, state);
        self.pointer_event(kind, GdkEventPayload::Button { pointer, button })
    }

    fn motion(&self, x: f64, y: f64, time: u32, state: u32) -> GdkEvent {
        let pointer = pointer(x, y, time, state);
        self.pointer_event(
            GdkEventType::MotionNotify,
            GdkEventPayload::Motion {
                pointer,
                is_hint: false,
            },
        )
    }

    fn scroll(
        &self,
        direction: GdkScrollDirection,
        dx: f64,
        dy: f64,
        time: u32,
        stop: bool,
    ) -> GdkEvent {
        self.pointer_event(
            GdkEventType::Scroll,
            GdkEventPayload::Scroll {
                pointer: pointer(10.0, 10.0, time, 0),
                direction,
                delta: GdkEventPoint { x: dx, y: dy },
                is_stop: stop,
            },
        )
    }

    fn key(
        &self,
        kind: GdkEventType,
        keyval: u32,
        keycode: u16,
        state: u32,
        modifier: bool,
    ) -> GdkEvent {
        let mut event = GdkEvent::new(kind);
        event
            .set_payload(GdkEventPayload::Key {
                time: 300,
                state,
                keyval,
                hardware_keycode: keycode,
                group: 0,
                is_modifier: modifier,
                text: Vec::new(),
            })
            .unwrap();
        event.set_device(Some(self.keyboard.clone())).unwrap();
        event.set_source_device(&self.keyboard).unwrap();
        event
    }
}

fn pointer(x: f64, y: f64, time: u32, state: u32) -> GdkPointerEvent {
    GdkPointerEvent {
        time,
        position: GdkEventPoint { x, y },
        root: GdkEventPoint { x, y },
        state,
        axes: None,
        device: None,
    }
}

/// A fresh unrealized target label; gestures on its widget read coordinates from the origin.
fn target() -> Label {
    Label::new("target")
}

fn origin(gesture: &Gesture) {
    gesture
        .set_coordinate_origin(GdkEventPoint { x: 0.0, y: 0.0 })
        .unwrap();
}

fn feed(controller: &EventController, event: GdkEvent) -> String {
    flag(controller.handle_event(&event).unwrap_or(false))
}

/// Notify names of a gesture as the probe's on_notify_log.
fn notes(gesture: &Gesture) -> Log {
    let log: Log = Rc::default();
    let sink = log.clone();
    gesture.connect_property_changed(move |name| push(&sink, format!("notify:{name}")));
    log
}

fn base_log(gesture: &Gesture, log: &Log) {
    let sink = log.clone();
    gesture.connect_begin(move |_| push(&sink, "begin".into()));
    let sink = log.clone();
    gesture.connect_update(move |_| push(&sink, "update".into()));
    let sink = log.clone();
    gesture.connect_end(move |_| push(&sink, "end".into()));
    let sink = log.clone();
    gesture.connect_cancel(move |_| push(&sink, "cancel".into()));
    let sink = log.clone();
    gesture.connect_sequence_state_changed(move |change| {
        push(&sink, format!("state:{}", state_number(change.state)))
    });
}

fn drag_log(gesture: &Gesture, log: &Log) {
    let sink = log.clone();
    gesture.connect_drag_begin(move |p| push(&sink, format!("drag-begin({},{})", d(p.x), d(p.y))));
    let sink = log.clone();
    gesture
        .connect_drag_update(move |p| push(&sink, format!("drag-update({},{})", d(p.x), d(p.y))));
    let sink = log.clone();
    gesture.connect_drag_end(move |p| push(&sink, format!("drag-end({},{})", d(p.x), d(p.y))));
}

#[test]
fn controller_and_gesture_properties_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("controller and gesture properties");
    let label = target();
    let widget = label.widget().clone();
    let drag = GestureDrag::new(&widget).unwrap();
    let controller = drag.controller();
    let log = notes(&drag);
    let sink = log.clone();
    controller.connect_phase_changed(move |_| push(&sink, "notify:propagation-phase".into()));
    let phase = |c: &EventController| phase_number(c.get_propagation_phase());
    sweep.check(
        "EventController",
        "defaults",
        format!(
            "phase={}|widget={}",
            phase(&controller),
            flag(controller.get_widget().is_some())
        ),
        table.want("prop|controller_defaults").into(),
    );
    let mut step = |sweep: &mut Sweep, case: &str, got: String| {
        sweep.check(
            "property",
            case,
            format!("{got}|{}", take(&log)),
            table.want(&format!("prop|{case}")).into(),
        );
    };
    controller
        .set_propagation_phase(PropagationPhase::Capture)
        .unwrap();
    step(&mut sweep, "phase_set", phase(&controller).to_string());
    controller
        .set_propagation_phase(PropagationPhase::Capture)
        .unwrap();
    step(&mut sweep, "phase_same", phase(&controller).to_string());
    controller
        .set_property(
            "propagation-phase",
            hex_toolkit::event_controller::ControllerProperty::Phase(PropagationPhase::Capture),
        )
        .unwrap();
    step(
        &mut sweep,
        "phase_gset_same",
        phase(&controller).to_string(),
    );
    controller
        .set_propagation_phase(PropagationPhase::None)
        .unwrap();
    step(&mut sweep, "phase_none", phase(&controller).to_string());
    sweep.check(
        "GestureSingle",
        "defaults",
        format!(
            "button={}|exclusive={}|touch_only={}|current_button={}|current_sequence={}",
            drag.get_button(),
            flag(drag.get_exclusive()),
            flag(drag.get_touch_only()),
            drag.get_current_button(),
            if drag.get_current_sequence().is_some() {
                "set"
            } else {
                "null"
            }
        ),
        table.want("prop|single_defaults").into(),
    );
    drag.set_button(3);
    step(&mut sweep, "button_set", drag.get_button().to_string());
    drag.set_button(3);
    step(&mut sweep, "button_same", drag.get_button().to_string());
    drag.set_property("button", GestureProperty::Button(3))
        .unwrap();
    step(
        &mut sweep,
        "button_gset_same",
        drag.get_button().to_string(),
    );
    drag.set_button(0);
    step(&mut sweep, "button_any", drag.get_button().to_string());
    drag.set_exclusive(true);
    step(&mut sweep, "exclusive_set", flag(drag.get_exclusive()));
    drag.set_exclusive(true);
    step(&mut sweep, "exclusive_same", flag(drag.get_exclusive()));
    drag.set_touch_only(true);
    step(&mut sweep, "touch_only_set", flag(drag.get_touch_only()));
    drag.set_touch_only(true);
    step(&mut sweep, "touch_only_same", flag(drag.get_touch_only()));
    drag.set_property("touch-only", GestureProperty::Bool(true))
        .unwrap();
    drag.set_property("exclusive", GestureProperty::Bool(false))
        .unwrap();
    step(
        &mut sweep,
        "gset_two",
        format!(
            "touch={}|excl={}",
            flag(drag.get_touch_only()),
            flag(drag.get_exclusive())
        ),
    );
    let points = [
        ("rotate", GestureRotate::new(&widget).unwrap().n_points()),
        ("zoom", GestureZoom::new(&widget).unwrap().n_points()),
        ("swipe", GestureSwipe::new(&widget).unwrap().n_points()),
        (
            "long_press",
            GestureLongPress::new(&widget).unwrap().n_points(),
        ),
        (
            "multi_press",
            GestureMultiPress::new(&widget).unwrap().n_points(),
        ),
        ("pan", GesturePan::new(&widget).unwrap().n_points()),
        ("stylus", GestureStylus::new(&widget).unwrap().n_points()),
    ];
    let mut row = format!("drag={}", drag.n_points());
    for (name, count) in points {
        row.push_str(&format!("|{name}={count}"));
    }
    sweep.check(
        "n-points",
        "every gesture",
        row,
        table.want("prop|n_points").into(),
    );
    sweep.check(
        "Gesture",
        "window default",
        if drag.get_window().is_some() {
            "set"
        } else {
            "null"
        },
        table.want("prop|window_default"),
    );

    let long_press = GestureLongPress::new(&widget).unwrap();
    let long_log = notes(&long_press);
    let mut long_step = |sweep: &mut Sweep, case: &str| {
        let got = format!("{}|{}", d(long_press.delay_factor()), take(&long_log));
        sweep.check(
            "delay-factor",
            case,
            got,
            table.want(&format!("prop|{case}")).into(),
        );
    };
    sweep.check(
        "delay-factor",
        "default",
        d(long_press.delay_factor()),
        table.want("prop|delay_default").into(),
    );
    long_press.set_delay_factor(1.5).unwrap();
    long_step(&mut sweep, "delay_set");
    // GTK has no typed setter: g_object_set always notifies, even an equal value.
    long_press
        .set_property("delay-factor", GestureProperty::DelayFactor(1.5))
        .unwrap();
    long_step(&mut sweep, "delay_same");
    long_press.set_delay_factor(0.5).unwrap();
    long_step(&mut sweep, "delay_min");
    // Out of [0.5, 2]: GLib refuses the value (a CRITICAL) yet still queues the notify; HexTk
    // refuses with an error and no notify (misuse GTK only warns about, k04).
    assert!(long_press.set_delay_factor(3.0).is_err());
    sweep.check(
        "delay-factor",
        "out of range keeps the value",
        d(long_press.delay_factor()),
        d(0.5),
    );
    assert!(long_log.borrow().is_empty());

    let pan = GesturePan::new(&widget).unwrap();
    let pan_log = notes(&pan);
    sweep.check(
        "orientation",
        "default",
        orientation_number(pan.get_orientation()).to_string(),
        table.want("prop|pan_default").into(),
    );
    let mut pan_step = |sweep: &mut Sweep, case: &str| {
        let got = format!(
            "{}|{}",
            orientation_number(pan.get_orientation()),
            take(&pan_log)
        );
        sweep.check(
            "orientation",
            case,
            got,
            table.want(&format!("prop|{case}")).into(),
        );
    };
    pan.set_orientation(BoxOrientation::Vertical);
    pan_step(&mut sweep, "pan_set");
    pan.set_orientation(BoxOrientation::Vertical);
    pan_step(&mut sweep, "pan_same");
    pan.set_property(
        "orientation",
        GestureProperty::Orientation(BoxOrientation::Vertical),
    )
    .unwrap();
    pan_step(&mut sweep, "pan_gset_same");

    let multi = GestureMultiPress::new(&widget).unwrap();
    sweep.check(
        "area",
        "default",
        flag(multi.get_area().is_some()),
        table.want("prop|area_default").into(),
    );
    multi.set_area(Some(GdkRectangle {
        x: 1,
        y: 2,
        width: 30,
        height: 40,
    }));
    let area = multi.get_area().map_or("0".to_owned(), |r| {
        format!("1|{},{},{},{}", r.x, r.y, r.width, r.height)
    });
    sweep.check("area", "set", area, table.want("prop|area_set").into());
    multi.set_area(None);
    sweep.check(
        "area",
        "unset",
        flag(multi.get_area().is_some()),
        table.want("prop|area_unset").into(),
    );

    let scroll = EventControllerScroll::new(&widget, ControllerScrollFlags::VERTICAL).unwrap();
    let scroll_log: Log = Rc::default();
    let sink = scroll_log.clone();
    scroll.connect_flags_changed(move |_| push(&sink, "notify:flags".into()));
    let bits = |flags: ControllerScrollFlags| {
        [
            (ControllerScrollFlags::VERTICAL, 1),
            (ControllerScrollFlags::HORIZONTAL, 2),
            (ControllerScrollFlags::DISCRETE, 4),
            (ControllerScrollFlags::KINETIC, 8),
        ]
        .iter()
        .filter(|(flag, _)| flags.contains(*flag))
        .map(|(_, bit)| bit)
        .sum::<u32>()
    };
    sweep.check(
        "scroll flags",
        "default",
        bits(scroll.get_flags()).to_string(),
        table.want("prop|scroll_flags").into(),
    );
    let both = ControllerScrollFlags::BOTH_AXES.union(ControllerScrollFlags::KINETIC);
    for (case, flags) in [
        ("scroll_set", both),
        ("scroll_same", both),
        ("scroll_none", ControllerScrollFlags::NONE),
    ] {
        scroll.set_flags(flags);
        let got = format!("{}|{}", bits(scroll.get_flags()), take(&scroll_log));
        sweep.check(
            "scroll flags",
            case,
            got,
            table.want(&format!("prop|{case}")).into(),
        );
    }
    let key = EventControllerKey::new(&widget).unwrap();
    sweep.check(
        "EventControllerKey",
        "defaults",
        format!(
            "group={}|im={}|phase={}",
            key.get_group(),
            if key.get_im_context().is_some() {
                "set"
            } else {
                "null"
            },
            phase(&key.controller())
        ),
        table.want("prop|key").into(),
    );
    let motion = EventControllerMotion::new(&widget).unwrap();
    sweep.check(
        "EventControllerMotion",
        "defaults",
        format!(
            "phase={}|widget={}",
            phase(&motion.controller()),
            flag(motion.controller().get_widget().is_some())
        ),
        table.want("prop|motion").into(),
    );
    sweep.finish();
}

#[test]
fn gesture_idle_queries_and_groups_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("gesture idle queries and groups");
    let label = target();
    let widget = label.widget().clone();
    let drag = GestureDrag::new(&widget).unwrap();
    sweep.check(
        "idle",
        "drag",
        format!(
            "active={}|recognized={}|sequences={}|bbox={}",
            flag(drag.is_active()),
            flag(drag.is_recognized()),
            drag.get_sequences().len(),
            flag(drag.get_bounding_box().unwrap().is_some())
        ),
        table.want("idle|drag").into(),
    );
    // GTK 3.24.52 crashes in get_bounding_box_center without points (probe row "crash"); HexTk
    // answers no center.
    assert!(table.want("idle|center_without_points") == "crash");
    assert!(drag.get_bounding_box_center().unwrap().is_none());
    sweep.check(
        "idle",
        "drag rest",
        format!(
            "device={}|last_seq={}|start={}|offset={}",
            if drag.get_device().is_some() {
                "set"
            } else {
                "null"
            },
            if drag.get_last_updated_sequence().is_some() {
                "set"
            } else {
                "null"
            },
            flag(drag.get_start_point().is_some()),
            flag(drag.get_offset().is_some())
        ),
        table.want("idle|drag_rest").into(),
    );
    let rows = [
        ("point_null_seq", flag(drag.get_point(None).is_some())),
        (
            "seq_state_null",
            state_number(drag.get_sequence_state(None)).to_string(),
        ),
        ("handles_null", flag(drag.handles_sequence(None))),
        (
            "last_event_null",
            if drag.get_last_event(None).is_some() {
                "event"
            } else {
                "null"
            }
            .into(),
        ),
        (
            "set_state_claimed",
            flag(drag.set_state(EventSequenceState::Claimed).unwrap()),
        ),
        (
            "set_seq_state_null",
            flag(
                drag.set_sequence_state(None, EventSequenceState::Claimed)
                    .unwrap(),
            ),
        ),
        (
            "rotate_angle",
            d(GestureRotate::new(&widget).unwrap().get_angle_delta()),
        ),
        (
            "zoom_scale",
            d(GestureZoom::new(&widget).unwrap().get_scale_delta()),
        ),
        (
            "swipe_velocity",
            flag(GestureSwipe::new(&widget).unwrap().get_velocity().is_some()),
        ),
    ];
    for (case, got) in rows {
        sweep.check(
            "idle",
            case,
            got,
            table.want(&format!("idle|{case}")).into(),
        );
    }
    let stylus = GestureStylus::new(&widget).unwrap();
    sweep.check(
        "idle",
        "stylus",
        format!(
            "axis={}|tool={}",
            flag(stylus.get_axis(GdkAxisUse::Pressure).unwrap().is_some()),
            if stylus.get_device_tool().is_some() {
                "set"
            } else {
                "null"
            }
        ),
        table.want("idle|stylus").into(),
    );
    let multi = GestureMultiPress::new(&widget).unwrap();
    let long = GestureLongPress::new(&widget).unwrap();
    sweep.check(
        "group",
        "initial",
        format!(
            "n={}|grouped={}",
            drag.get_group().len(),
            flag(drag.is_grouped_with(&multi))
        ),
        table.want("group|initial").into(),
    );
    // GTK groups only gestures of one widget whose... both calls below as the probe makes them.
    let _ = drag.group(&multi);
    let _ = drag.group(&long);
    sweep.check(
        "group",
        "after group",
        format!(
            "n={}|drag_mp={}|mp_lp={}|drag_self={}",
            multi.get_group().len(),
            flag(drag.is_grouped_with(&multi)),
            flag(multi.is_grouped_with(&long)),
            flag(drag.is_grouped_with(&drag))
        ),
        table.want("group|after_group").into(),
    );
    multi.ungroup();
    sweep.check(
        "group",
        "after ungroup",
        format!(
            "n_drag={}|n_mp={}|drag_mp={}|drag_lp={}",
            drag.get_group().len(),
            multi.get_group().len(),
            flag(drag.is_grouped_with(&multi)),
            flag(drag.is_grouped_with(&long))
        ),
        table.want("group|after_ungroup").into(),
    );
    multi.ungroup();
    sweep.check(
        "group",
        "ungroup alone",
        format!("n={}", multi.get_group().len()),
        table.want("group|ungroup_alone").into(),
    );
    sweep.finish();
}

#[test]
fn controllers_after_widget_destroy_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("controllers after widget destroy");
    let label = target();
    let widget = label.widget().clone();
    let drag = GestureDrag::new(&widget).unwrap();
    let controller = drag.controller();
    controller
        .set_propagation_phase(PropagationPhase::None)
        .unwrap();
    let log = notes(&drag);
    let sink = log.clone();
    controller.connect_phase_changed(move |_| push(&sink, "notify:propagation-phase".into()));
    widget.destroy();
    sweep.check(
        "destroyed widget",
        "controller",
        format!(
            "widget={}|phase={}",
            if controller.get_widget().is_some() {
                "set"
            } else {
                "null"
            },
            phase_number(controller.get_propagation_phase())
        ),
        table.want("destroyed|drag").into(),
    );
    // The controller is not destroyed with its widget: its own properties stay writable.
    controller
        .set_propagation_phase(PropagationPhase::Target)
        .unwrap();
    sweep.check(
        "destroyed widget",
        "phase write",
        format!(
            "{}|{}",
            phase_number(controller.get_propagation_phase()),
            take(&log)
        ),
        table.want("destroyed|phase_write").into(),
    );
    drag.set_button(2);
    sweep.check(
        "destroyed widget",
        "button write",
        format!("{}|{}", drag.get_button(), take(&log)),
        table.want("destroyed|button_write").into(),
    );
    drop(widget);
    drop(label);
    sweep.check(
        "dropped widget",
        "controller",
        format!(
            "widget={}",
            if controller.get_widget().is_some() {
                "set"
            } else {
                "null"
            }
        ),
        table.want("finalized|drag").into(),
    );

    // A drag in progress when its widget is destroyed: no cancel or end, and nothing after.
    let input = Input::open();
    let label = target();
    let widget = label.widget().clone();
    let drag = GestureDrag::new(&widget).unwrap();
    origin(&drag);
    let log: Log = Rc::default();
    base_log(&drag, &log);
    drag_log(&drag, &log);
    feed(
        &drag.controller(),
        input.button(GdkEventType::ButtonPress, 10.0, 10.0, 1, 9500, 0),
    );
    sweep.check(
        "destroy mid-drag",
        "pressed",
        take(&log),
        table.want("destroy|pressed").into(),
    );
    widget.destroy();
    let want = table.want("destroy|after_destroy");
    let got = format!(
        "{}|widget={}",
        take(&log),
        if drag.controller().get_widget().is_some() {
            "set"
        } else {
            "null"
        }
    );
    sweep.check(
        "destroy mid-drag",
        "after destroy",
        got,
        want.rsplit_once("|active").unwrap().0.to_owned(),
    );
    feed(
        &drag.controller(),
        input.button(
            GdkEventType::ButtonRelease,
            10.0,
            10.0,
            1,
            9510,
            GDK_BUTTON1_MASK,
        ),
    );
    sweep.check(
        "destroy mid-drag",
        "events after destroy",
        take(&log),
        "-".to_owned(),
    );
    sweep.finish();
}

#[test]
fn drag_stream_matches_gtk() {
    let table = table();
    let mut sweep = Sweep::new("GestureDrag stream");
    let input = Input::open();
    let label = target();
    let widget = label.widget().clone();
    let drag = GestureDrag::new(&widget).unwrap();
    origin(&drag);
    let controller = drag.controller();
    let log: Log = Rc::default();
    base_log(&drag, &log);
    drag_log(&drag, &log);
    let ret = feed(
        &controller,
        input.button(GdkEventType::ButtonPress, 10.0, 10.0, 1, 1000, 0),
    );
    sweep.check(
        "press",
        "signals and state",
        format!(
            "ret={ret}|{}|active={}|recognized={}|current_button={}",
            take(&log),
            flag(drag.is_active()),
            flag(drag.is_recognized()),
            drag.get_current_button()
        ),
        table.want("drag|press").into(),
    );
    let start = drag.get_start_point().unwrap();
    sweep.check(
        "get_start_point",
        "during",
        format!("{},{}", d(start.x), d(start.y)),
        table.want("drag|start_point").into(),
    );
    let ret = feed(
        &controller,
        input.motion(20.0, 15.0, 1010, GDK_BUTTON1_MASK),
    );
    let offset = drag.get_offset().unwrap();
    sweep.check(
        "motion",
        "first",
        format!(
            "ret={ret}|{}|offset={},{}",
            take(&log),
            d(offset.x),
            d(offset.y)
        ),
        table.want("drag|motion1").into(),
    );
    let ret = feed(
        &controller,
        input.motion(40.0, 30.0, 1020, GDK_BUTTON1_MASK),
    );
    let bbox = drag.get_bounding_box().unwrap().unwrap();
    let center = drag.get_bounding_box_center().unwrap().unwrap();
    sweep.check(
        "motion",
        "second",
        format!(
            "ret={ret}|{}|bbox={},{},{},{}|center={},{}|sequences={}",
            take(&log),
            bbox.x,
            bbox.y,
            bbox.width,
            bbox.height,
            d(center.x),
            d(center.y),
            drag.get_sequences().len()
        ),
        table.want("drag|motion2").into(),
    );
    let ret = feed(&controller, input.motion(45.0, 35.0, 1025, 0));
    sweep.check(
        "motion",
        "without the button",
        format!("ret={ret}|{}", take(&log)),
        table.want("drag|motion_no_button").into(),
    );
    let ret = feed(
        &controller,
        input.button(
            GdkEventType::ButtonRelease,
            40.0,
            30.0,
            1,
            1030,
            GDK_BUTTON1_MASK,
        ),
    );
    sweep.check(
        "release",
        "after cancel",
        format!(
            "ret={ret}|{}|active={}|offset_after={}",
            take(&log),
            flag(drag.is_active()),
            flag(drag.get_offset().is_some())
        ),
        table.want("drag|release").into(),
    );
    let ret = feed(
        &controller,
        input.button(GdkEventType::ButtonPress, 5.0, 5.0, 3, 1100, 0),
    );
    sweep.check(
        "press",
        "another button",
        format!("ret={ret}|{}", take(&log)),
        table.want("drag|button3_press").into(),
    );
    feed(
        &controller,
        input.button(
            GdkEventType::ButtonRelease,
            5.0,
            5.0,
            3,
            1110,
            GDK_BUTTON3_MASK,
        ),
    );
    take(&log);
    feed(
        &controller,
        input.button(GdkEventType::ButtonPress, 10.0, 10.0, 1, 1200, 0),
    );
    sweep.check(
        "press",
        "again",
        take(&log),
        table.want("drag|pressed_again").into(),
    );
    let claimed = drag.set_state(EventSequenceState::Claimed).unwrap();
    sweep.check(
        "set_state",
        "claim",
        format!(
            "set={}|{}|state={}",
            flag(claimed),
            take(&log),
            state_number(drag.get_sequence_state(None))
        ),
        table.want("drag|claim").into(),
    );
    let again = drag.set_state(EventSequenceState::Claimed).unwrap();
    sweep.check(
        "set_state",
        "claim again",
        format!("set={}|{}", flag(again), take(&log)),
        table.want("drag|claim_again").into(),
    );
    let denied = drag.set_state(EventSequenceState::Denied).unwrap();
    sweep.check(
        "set_state",
        "deny claimed",
        format!("set={}|{}", flag(denied), take(&log)),
        table.want("drag|deny_claimed").into(),
    );
    controller.reset().unwrap();
    sweep.check(
        "reset",
        "signals",
        format!("{}|active={}", take(&log), flag(drag.is_active())),
        table.want("drag|reset").into(),
    );
    feed(
        &controller,
        input.button(
            GdkEventType::ButtonRelease,
            10.0,
            10.0,
            1,
            1210,
            GDK_BUTTON1_MASK,
        ),
    );
    sweep.check(
        "release",
        "after reset",
        take(&log),
        table.want("drag|release_after_reset").into(),
    );
    sweep.finish();
}

#[test]
fn drag_reentrant_handlers_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("GestureDrag re-entrancy");
    let input = Input::open();
    for (mode, case) in [(1, "reset_in_drag_begin"), (2, "deny_in_drag_begin")] {
        let label = target();
        let widget = label.widget().clone();
        let drag = GestureDrag::new(&widget).unwrap();
        origin(&drag);
        let log: Log = Rc::default();
        base_log(&drag, &log);
        let sink = log.clone();
        let weak = drag.downgrade();
        drag.connect_drag_begin(move |_| {
            push(&sink, "drag-begin".into());
            let Some(gesture) = weak.upgrade() else {
                return;
            };
            if mode == 1 {
                gesture.controller().reset().unwrap();
            } else {
                gesture.set_state(EventSequenceState::Denied).unwrap();
            }
        });
        let sink = log.clone();
        drag.connect_drag_update(move |p| {
            push(&sink, format!("drag-update({},{})", d(p.x), d(p.y)))
        });
        let sink = log.clone();
        drag.connect_drag_end(move |p| push(&sink, format!("drag-end({},{})", d(p.x), d(p.y))));
        let controller = drag.controller();
        feed(
            &controller,
            input.button(GdkEventType::ButtonPress, 10.0, 10.0, 1, 2000, 0),
        );
        feed(
            &controller,
            input.motion(30.0, 10.0, 2010, GDK_BUTTON1_MASK),
        );
        feed(
            &controller,
            input.button(
                GdkEventType::ButtonRelease,
                30.0,
                10.0,
                1,
                2020,
                GDK_BUTTON1_MASK,
            ),
        );
        sweep.check(
            "drag-begin handler",
            case,
            take(&log),
            table.want(&format!("reenter|{case}")).into(),
        );
    }
    sweep.finish();
}

#[test]
fn multi_press_stream_matches_gtk() {
    let table = table();
    let mut sweep = Sweep::new("GestureMultiPress stream");
    let input = Input::open();
    let label = target();
    let widget = label.widget().clone();
    let multi = GestureMultiPress::new(&widget).unwrap();
    origin(&multi);
    let log: Log = Rc::default();
    let sink = log.clone();
    multi.connect_pressed(move |p| {
        push(
            &sink,
            format!(
                "pressed({},{},{})",
                p.count,
                d(p.position.x),
                d(p.position.y)
            ),
        )
    });
    let sink = log.clone();
    multi.connect_released(move |p| {
        push(
            &sink,
            format!(
                "released({},{},{})",
                p.count,
                d(p.position.x),
                d(p.position.y)
            ),
        )
    });
    let sink = log.clone();
    multi.connect_stopped(move |_| push(&sink, "stopped".into()));
    let c = multi.controller();
    let click = |x: f64, y: f64, time: u32| {
        feed(
            &c,
            input.button(GdkEventType::ButtonPress, x, y, 1, time, 0),
        );
        feed(
            &c,
            input.button(
                GdkEventType::ButtonRelease,
                x,
                y,
                1,
                time + 10,
                GDK_BUTTON1_MASK,
            ),
        );
    };
    click(10.0, 10.0, 3000);
    sweep.check(
        "click",
        "first",
        take(&log),
        table.want("multipress|first").into(),
    );
    click(11.0, 10.0, 3100);
    sweep.check(
        "click",
        "second",
        take(&log),
        table.want("multipress|second").into(),
    );
    feed(
        &c,
        input.button(GdkEventType::ButtonPress, 60.0, 60.0, 1, 3200, 0),
    );
    sweep.check(
        "press",
        "far away",
        take(&log),
        table.want("multipress|far_press").into(),
    );
    feed(
        &c,
        input.button(
            GdkEventType::ButtonRelease,
            60.0,
            60.0,
            1,
            3210,
            GDK_BUTTON1_MASK,
        ),
    );
    take(&log);
    multi.advance_time(3210 + PAST_MULTI_PRESS).unwrap();
    sweep.check(
        "timeout",
        "stopped",
        take(&log),
        table.want("multipress|after_timeout").into(),
    );
    multi.set_area(Some(GdkRectangle {
        x: 0,
        y: 0,
        width: 20,
        height: 20,
    }));
    feed(
        &c,
        input.button(GdkEventType::ButtonPress, 50.0, 50.0, 1, 4000, 0),
    );
    sweep.check(
        "area",
        "outside",
        take(&log),
        table.want("multipress|outside_area").into(),
    );
    feed(
        &c,
        input.button(
            GdkEventType::ButtonRelease,
            50.0,
            50.0,
            1,
            4010,
            GDK_BUTTON1_MASK,
        ),
    );
    feed(
        &c,
        input.button(GdkEventType::ButtonPress, 5.0, 5.0, 1, 4100, 0),
    );
    sweep.check(
        "area",
        "inside",
        take(&log),
        table.want("multipress|inside_area").into(),
    );
    sweep.finish();
}

#[test]
fn pan_and_swipe_streams_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("GesturePan and GestureSwipe streams");
    let input = Input::open();
    let label = target();
    let widget = label.widget().clone();
    let pan = GesturePan::new_with_orientation(&widget, BoxOrientation::Horizontal).unwrap();
    origin(&pan);
    let log: Log = Rc::default();
    let sink = log.clone();
    pan.connect_pan(move |p| {
        push(
            &sink,
            format!("pan({},{})", pan_number(p.direction), d(p.offset)),
        )
    });
    let sink = log.clone();
    pan.connect_begin(move |_| push(&sink, "begin".into()));
    let sink = log.clone();
    pan.connect_end(move |_| push(&sink, "end".into()));
    let sink = log.clone();
    pan.connect_cancel(move |_| push(&sink, "cancel".into()));
    let c = pan.controller();
    feed(
        &c,
        input.button(GdkEventType::ButtonPress, 10.0, 10.0, 1, 5000, 0),
    );
    feed(&c, input.motion(15.0, 11.0, 5010, GDK_BUTTON1_MASK));
    sweep.check(
        "pan",
        "small move",
        take(&log),
        table.want("pan|small_move").into(),
    );
    feed(&c, input.motion(40.0, 12.0, 5020, GDK_BUTTON1_MASK));
    sweep.check(
        "pan",
        "past threshold",
        format!("{}|recognized={}", take(&log), flag(pan.is_recognized())),
        table.want("pan|past_threshold").into(),
    );
    feed(&c, input.motion(30.0, 12.0, 5030, GDK_BUTTON1_MASK));
    sweep.check("pan", "back", take(&log), table.want("pan|back").into());
    feed(
        &c,
        input.button(
            GdkEventType::ButtonRelease,
            30.0,
            12.0,
            1,
            5040,
            GDK_BUTTON1_MASK,
        ),
    );
    sweep.check(
        "pan",
        "release",
        take(&log),
        table.want("pan|release").into(),
    );
    feed(
        &c,
        input.button(GdkEventType::ButtonPress, 10.0, 10.0, 1, 5100, 0),
    );
    feed(&c, input.motion(11.0, 40.0, 5110, GDK_BUTTON1_MASK));
    sweep.check(
        "pan",
        "wrong axis",
        take(&log),
        table.want("pan|wrong_axis").into(),
    );
    feed(
        &c,
        input.button(
            GdkEventType::ButtonRelease,
            11.0,
            40.0,
            1,
            5120,
            GDK_BUTTON1_MASK,
        ),
    );

    let swipe = GestureSwipe::new(&widget).unwrap();
    origin(&swipe);
    let sink = log.clone();
    swipe.connect_swipe(move |v| push(&sink, format!("swipe({},{})", d(v.x), d(v.y))));
    let c = swipe.controller();
    take(&log);
    feed(
        &c,
        input.button(GdkEventType::ButtonPress, 10.0, 10.0, 1, 6000, 0),
    );
    feed(&c, input.motion(20.0, 10.0, 6010, GDK_BUTTON1_MASK));
    feed(&c, input.motion(30.0, 15.0, 6020, GDK_BUTTON1_MASK));
    let velocity = swipe
        .get_velocity()
        .map_or("ok=0|0.000000,0.000000".to_owned(), |v| {
            format!("ok=1|{},{}", d(v.x), d(v.y))
        });
    sweep.check(
        "swipe",
        "velocity during",
        velocity,
        table.want("swipe|during").into(),
    );
    feed(
        &c,
        input.button(
            GdkEventType::ButtonRelease,
            30.0,
            15.0,
            1,
            6030,
            GDK_BUTTON1_MASK,
        ),
    );
    sweep.check(
        "swipe",
        "release",
        take(&log),
        table.want("swipe|release").into(),
    );
    sweep.finish();
}

#[test]
fn long_press_matches_gtk() {
    let table = table();
    let mut sweep = Sweep::new("GestureLongPress");
    let input = Input::open();
    let label = target();
    let widget = label.widget().clone();
    let long = GestureLongPress::new(&widget).unwrap();
    origin(&long);
    let log: Log = Rc::default();
    let sink = log.clone();
    long.connect_long_pressed(move |p| push(&sink, format!("long-pressed({},{})", d(p.x), d(p.y))));
    let sink = log.clone();
    long.connect_cancelled(move |_| push(&sink, "cancelled".into()));
    let sink = log.clone();
    long.connect_end(move |_| push(&sink, "end".into()));
    let c = long.controller();
    feed(
        &c,
        input.button(GdkEventType::ButtonPress, 10.0, 10.0, 1, 7000, 0),
    );
    long.advance_time(7000 + PAST_LONG_PRESS).unwrap();
    sweep.check(
        "held",
        "long-pressed",
        format!("{}|recognized={}", take(&log), flag(long.is_recognized())),
        table.want("long_press|held").into(),
    );
    feed(
        &c,
        input.button(
            GdkEventType::ButtonRelease,
            10.0,
            10.0,
            1,
            8200,
            GDK_BUTTON1_MASK,
        ),
    );
    sweep.check(
        "held",
        "release",
        take(&log),
        table.want("long_press|release").into(),
    );
    feed(
        &c,
        input.button(GdkEventType::ButtonPress, 10.0, 10.0, 1, 9000, 0),
    );
    feed(
        &c,
        input.button(
            GdkEventType::ButtonRelease,
            10.0,
            10.0,
            1,
            9050,
            GDK_BUTTON1_MASK,
        ),
    );
    sweep.check(
        "short",
        "cancelled",
        take(&log),
        table.want("long_press|short").into(),
    );
    long.advance_time(9000 + PAST_LONG_PRESS).unwrap();
    sweep.check(
        "short",
        "nothing after the delay",
        take(&log),
        table.want("long_press|short_after_wait").into(),
    );
    sweep.finish();
}

#[test]
fn scroll_controller_streams_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("EventControllerScroll streams");
    let input = Input::open();
    let label = target();
    let widget = label.widget().clone();
    let flags = [
        ("vertical", ControllerScrollFlags::VERTICAL),
        ("both", ControllerScrollFlags::BOTH_AXES),
        (
            "vertical_discrete",
            ControllerScrollFlags::VERTICAL.union(ControllerScrollFlags::DISCRETE),
        ),
        ("none", ControllerScrollFlags::NONE),
    ];
    for (name, flags) in flags {
        let scroll = EventControllerScroll::new(&widget, flags).unwrap();
        let log: Log = Rc::default();
        let sink = log.clone();
        scroll.connect_scroll(move |p| push(&sink, format!("scroll({},{})", d(p.x), d(p.y))));
        let sink = log.clone();
        scroll.connect_scroll_begin(move |_| push(&sink, "scroll-begin".into()));
        let sink = log.clone();
        scroll.connect_scroll_end(move |_| push(&sink, "scroll-end".into()));
        let sink = log.clone();
        scroll.connect_decelerate(move |_| push(&sink, "decelerate".into()));
        let c = scroll.controller();
        let r1 = feed(
            &c,
            input.scroll(GdkScrollDirection::Smooth, 0.4, 0.6, 100, false),
        );
        let r2 = feed(
            &c,
            input.scroll(GdkScrollDirection::Smooth, 0.3, 0.7, 110, false),
        );
        let r3 = feed(
            &c,
            input.scroll(GdkScrollDirection::Smooth, 0.0, 0.0, 120, true),
        );
        sweep.check(
            "smooth",
            name,
            format!("ret={r1},{r2},{r3}|{}", take(&log)),
            table.want(&format!("scroll|{name}_smooth")).into(),
        );
        let r4 = feed(
            &c,
            input.scroll(GdkScrollDirection::Down, 0.0, 0.0, 200, false),
        );
        let r5 = feed(
            &c,
            input.scroll(GdkScrollDirection::Left, 0.0, 0.0, 210, false),
        );
        sweep.check(
            "discrete",
            name,
            format!("ret={r4},{r5}|{}", take(&log)),
            table.want(&format!("scroll|{name}_discrete")).into(),
        );
    }
    sweep.finish();
}

#[test]
fn key_controller_streams_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("EventControllerKey streams");
    let input = Input::open();
    let label = target();
    let widget = label.widget().clone();
    for (handled, case) in [(false, "unhandled"), (true, "handled")] {
        let key = EventControllerKey::new(&widget).unwrap();
        let log: Log = Rc::default();
        let sink = log.clone();
        key.connect_key_pressed(move |k| {
            push(
                &sink,
                format!("key-pressed({},{},{})", k.keyval, k.keycode, k.state),
            );
            handled
        });
        let sink = log.clone();
        key.connect_key_released(move |k| {
            push(
                &sink,
                format!("key-released({},{},{})", k.keyval, k.keycode, k.state),
            )
        });
        let sink = log.clone();
        key.connect_modifiers(move |state| {
            push(&sink, format!("modifiers({state})"));
            false
        });
        let c = key.controller();
        let r1 = feed(
            &c,
            input.key(GdkEventType::KeyPress, KEY_A, KEYCODE_A, 0, false),
        );
        let r2 = feed(
            &c,
            input.key(GdkEventType::KeyRelease, KEY_A, KEYCODE_A, 0, false),
        );
        let r3 = feed(
            &c,
            input.key(GdkEventType::KeyPress, KEY_SHIFT_L, KEYCODE_SHIFT, 0, true),
        );
        let r4 = feed(
            &c,
            input.key(
                GdkEventType::KeyRelease,
                KEY_SHIFT_L,
                KEYCODE_SHIFT,
                GDK_SHIFT_MASK,
                true,
            ),
        );
        sweep.check(
            "key stream",
            case,
            format!(
                "ret={r1},{r2},{r3},{r4}|{}|group={}",
                take(&log),
                key.get_group()
            ),
            table.want(&format!("key|{case}")).into(),
        );
    }
    sweep.finish();
}

/// GDK_NOTIFY_ANCESTOR and GDK_NOTIFY_INFERIOR, the crossing details of the probe's stream.
const NOTIFY_ANCESTOR: u32 = 0;
const NOTIFY_INFERIOR: u32 = 2;

impl Input {
    fn crossing(&self, kind: GdkEventType, x: f64, y: f64, detail: u32) -> GdkEvent {
        self.pointer_event(
            kind,
            GdkEventPayload::Crossing {
                pointer: pointer(x, y, 400, 0),
                subwindow: None,
                mode: 0,
                detail,
                focus: false,
            },
        )
    }

    fn focus(&self, in_: bool) -> GdkEvent {
        let mut event = GdkEvent::new(GdkEventType::FocusChange);
        event.set_payload(GdkEventPayload::Focus { in_ }).unwrap();
        event.set_device(Some(self.keyboard.clone())).unwrap();
        event
    }
}

#[test]
fn motion_and_key_focus_streams_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("EventControllerMotion and key focus");
    let input = Input::open();
    let label = target();
    let widget = label.widget().clone();
    let motion = EventControllerMotion::new(&widget).unwrap();
    let log: Log = Rc::default();
    let sink = log.clone();
    motion.connect_enter(move |p| push(&sink, format!("enter({},{})", d(p.x), d(p.y))));
    let sink = log.clone();
    motion.connect_leave(move |_| push(&sink, "leave".into()));
    let sink = log.clone();
    motion.connect_motion(move |p| push(&sink, format!("motion({},{})", d(p.x), d(p.y))));
    let c = motion.controller();
    let r1 = feed(
        &c,
        input.crossing(GdkEventType::EnterNotify, 5.0, 6.0, NOTIFY_ANCESTOR),
    );
    let r2 = feed(&c, input.motion(7.0, 8.0, 410, 0));
    let r3 = feed(&c, input.motion(9.0, 10.0, 420, GDK_BUTTON1_MASK));
    let r4 = feed(
        &c,
        input.crossing(GdkEventType::LeaveNotify, 50.0, 60.0, NOTIFY_ANCESTOR),
    );
    let r5 = feed(
        &c,
        input.crossing(GdkEventType::EnterNotify, 5.0, 6.0, NOTIFY_INFERIOR),
    );
    sweep.check(
        "motion stream",
        "enter, motion, leave",
        format!("ret={r1},{r2},{r3},{r4},{r5}|{}", take(&log)),
        table.want("motion|stream").into(),
    );
    let key = EventControllerKey::new(&widget).unwrap();
    let sink = log.clone();
    key.connect_focus_in(move |_| push(&sink, "focus-in".into()));
    let sink = log.clone();
    key.connect_focus_out(move |_| push(&sink, "focus-out".into()));
    let c = key.controller();
    let f1 = feed(&c, input.focus(true));
    let f2 = feed(&c, input.focus(false));
    sweep.check(
        "key focus",
        "in then out",
        format!("ret={f1},{f2}|{}", take(&log)),
        table.want("key|focus").into(),
    );
    // A destroyed widget's controllers emit nothing (GTK detached them in dispose).
    widget.destroy();
    let _ = c.handle_event(&input.focus(true));
    sweep.check("key focus", "after destroy", take(&log), "-".to_owned());
    sweep.finish();
}
