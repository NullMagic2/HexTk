//! Module: hex_toolkit.tests.verify_deep.d01.gestures
//! Purpose: Verify GTK 3.24 gesture and event-controller phases and recognition under Xvfb.
//! Created: 2026-11-17
//! Architecture: The scene holds an outer EventBox around an inner one. Gestures and motion or
//! scroll controllers attach to the inner box, the outer box and the toplevel in chosen
//! propagation phases; XTEST input drives them through gtk_main_do_event. Traces assert the
//! capture, target and bubble order, sequence claims and denials and recognizer results.

use crate::deep_d01_harness::{
    PRIMARY_BUTTON, QUIET_PERIOD, SECONDARY_BUTTON, Scene, named_event_box, trace_signal, xdotool,
};
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::event_box::EventBox;
use hex_toolkit::event_controller::{
    ControllerScrollFlags, EventControllerMotion, EventControllerScroll, PropagationPhase,
};
use hex_toolkit::gdk_event::{GdkEventMask, GdkEventPoint};
use hex_toolkit::gesture::{
    EventSequenceState, Gesture, GestureDrag, GestureLongPress, GestureMultiPress, GestureSingle,
    GestureSwipe,
};
use hex_toolkit::widget::{WidgetEventKind as K, WidgetState};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const INNER_WIDTH: i32 = 160;
const INNER_HEIGHT: i32 = 90;
/// A bordered box leaves a strip of the outer window around the inner box.
const OUTER_BORDER: u16 = 12;
const START_X: i32 = 20;
const START_Y: i32 = 30;
const DRAG_DX: i32 = 31;
const DRAG_DY: i32 = 17;
/// GTK's smallest long-press delay factor keeps the hold short (default time 500 ms).
const QUICK_LONG_PRESS: f64 = 0.5;
const LONG_HOLD: std::time::Duration = std::time::Duration::from_millis(450);
const SWIPE_STEPS: i32 = 5;
const SWIPE_STEP_X: i32 = 20;
const SWIPE_STEP_DELAY: &str = "0.015";
/// Milliseconds between the two clicks of a double click (GTK double-click time 400 ms).
const DOUBLE_CLICK_GAP: &str = "60";

/// outer EventBox > bordered vertical box > inner EventBox.
struct Pair {
    outer: EventBox,
    inner: EventBox,
}

impl Pair {
    fn new() -> Self {
        let outer = named_event_box("outer", -1, -1);
        let frame = WidgetBox::new(BoxOrientation::Vertical, 0);
        frame.set_border_width(OUTER_BORDER).unwrap();
        let inner = named_event_box("inner", INNER_WIDTH, INNER_HEIGHT);
        frame.add(OwnedWidget::new(inner.clone())).unwrap();
        outer.add(&OwnedWidget::new(frame)).unwrap();
        Self { outer, inner }
    }

    fn content(&self) -> OwnedWidget {
        OwnedWidget::new(self.outer.clone())
    }

    fn inner(&self) -> WidgetState {
        self.inner.widget()
    }

    fn outer(&self) -> WidgetState {
        self.outer.widget()
    }
}

/// A multi-press gesture in the phase that logs "label:pressed:n" and "label:released:n".
fn presses(widget: &WidgetState, label: &str, phase: PropagationPhase, log: &NameLog) -> Gesture {
    let gesture = GestureMultiPress::new(widget).unwrap();
    gesture.controller().set_propagation_phase(phase).unwrap();
    let sink = log.clone();
    let name = label.to_owned();
    gesture.connect_pressed(move |press| sink.push(&format!("{name}:pressed:{}", press.count)));
    let sink = log.clone();
    let name = label.to_owned();
    gesture.connect_released(move |press| sink.push(&format!("{name}:released:{}", press.count)));
    gesture.gesture()
}

fn contains(log: &NameLog, entry: &str) -> bool {
    log.names().iter().any(|name| name == entry)
}

#[test]
fn capture_target_and_bubble_controllers_wrap_the_event_signals() {
    on_scenario_stack(|| {
        let pair = Pair::new();
        let scene = Scene::open(&pair.content());
        let log = NameLog::default();
        let _capture = presses(&scene.toplevel(), "window", PropagationPhase::Capture, &log);
        let _target = presses(&pair.inner(), "inner", PropagationPhase::Target, &log);
        let _bubble = presses(&pair.outer(), "outer", PropagationPhase::Bubble, &log);
        let _ignored = presses(&pair.inner(), "idle", PropagationPhase::None, &log);
        trace_signal(&pair.inner(), "inner", &[K::ButtonPress], &log);
        trace_signal(&pair.outer(), "outer", &[K::ButtonPress], &log);
        scene.click(&pair.inner());
        assert!(
            scene.settle_until(|| contains(&log, "outer:released:1")),
            "{:?}",
            log.names()
        );
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(
            log.names(),
            [
                "window:pressed:1",
                "inner:pressed:1",
                "inner:button-press-event",
                "outer:button-press-event",
                "outer:pressed:1",
                "window:released:1",
                "inner:released:1",
                "outer:released:1"
            ]
        );
    });
}

#[test]
fn a_target_phase_controller_ignores_events_aimed_at_a_descendant() {
    on_scenario_stack(|| {
        let pair = Pair::new();
        let scene = Scene::open(&pair.content());
        let log = NameLog::default();
        let _target = presses(&pair.outer(), "outer", PropagationPhase::Target, &log);
        scene.click(&pair.inner());
        scene.settle_for(QUIET_PERIOD);
        assert!(log.names().is_empty(), "{:?}", log.names());
        // A press on the outer border targets the outer window itself.
        let border = scene.point_in(&pair.outer(), 2, 2);
        scene.click_at(border, PRIMARY_BUTTON);
        assert!(scene.settle_until(|| contains(&log, "outer:released:1")));
        assert_eq!(log.names(), ["outer:pressed:1", "outer:released:1"]);
    });
}

#[test]
fn claiming_in_the_capture_phase_consumes_the_sequence_before_the_target() {
    on_scenario_stack(|| {
        let pair = Pair::new();
        let scene = Scene::open(&pair.content());
        let log = NameLog::default();
        let claimer = presses(&scene.toplevel(), "window", PropagationPhase::Capture, &log);
        let states = log.clone();
        claimer.connect_sequence_state_changed(move |change| {
            states.push(&format!("window:state:{:?}", change.state));
        });
        let weak = claimer.downgrade();
        claimer.connect_begin(move |_| {
            let gesture = weak.upgrade().unwrap();
            assert!(gesture.set_state(EventSequenceState::Claimed).unwrap());
        });
        let _bubble = presses(&pair.inner(), "inner", PropagationPhase::Bubble, &log);
        trace_signal(
            &pair.inner(),
            "inner",
            &[K::ButtonPress, K::ButtonRelease],
            &log,
        );
        scene.click(&pair.inner());
        assert!(
            scene.settle_until(|| contains(&log, "window:released:1")),
            "{:?}",
            log.names()
        );
        scene.settle_for(QUIET_PERIOD);
        // GTK reports an ending event unhandled, so the target's release signal still runs
        // (probe V/probes/gtk2-r09/claimrel.c); the inner gesture and press never see it.
        assert_eq!(
            log.names(),
            [
                "window:state:Claimed",
                "window:pressed:1",
                "window:released:1",
                "inner:button-release-event"
            ]
        );
        assert!(!claimer.is_active(), "the sequence ended with the release");
    });
}

#[test]
fn denying_an_active_sequence_ends_the_gesture_and_suppresses_released() {
    on_scenario_stack(|| {
        let pair = Pair::new();
        let scene = Scene::open(&pair.content());
        let log = NameLog::default();
        let gesture = presses(&scene.toplevel(), "window", PropagationPhase::Capture, &log);
        let sink = log.clone();
        gesture.connect_sequence_state_changed(move |change| {
            sink.push(&format!("window:state:{:?}", change.state));
        });
        let sink = log.clone();
        gesture.connect_end(move |_| sink.push("window:end"));
        let weak = gesture.downgrade();
        let sink = log.clone();
        pair.inner()
            .connect_specific_event(K::ButtonPress, move |_| {
                let gesture = weak.upgrade().unwrap();
                sink.push(&format!("inner:active:{}", gesture.is_active()));
                gesture
                    .set_sequence_state(None, EventSequenceState::Denied)
                    .unwrap();
                sink.push(&format!(
                    "inner:state:{:?}",
                    gesture.get_sequence_state(None)
                ));
                false
            })
            .unwrap();
        trace_signal(
            &pair.outer(),
            "outer",
            &[K::ButtonPress, K::ButtonRelease],
            &log,
        );
        scene.click(&pair.inner());
        assert!(
            scene.settle_until(|| contains(&log, "outer:button-release-event")),
            "{:?}",
            log.names()
        );
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(
            log.names(),
            [
                "window:pressed:1",
                "inner:active:true",
                "window:state:Denied",
                "window:end",
                "inner:state:Denied",
                "outer:button-press-event",
                "outer:button-release-event"
            ]
        );
    });
}

#[test]
fn multi_press_counts_a_double_click_then_stops_after_the_timeout() {
    on_scenario_stack(|| {
        let pair = Pair::new();
        let scene = Scene::open(&pair.content());
        let log = NameLog::default();
        let gesture = presses(&pair.inner(), "inner", PropagationPhase::Bubble, &log);
        let sink = log.clone();
        gesture.connect_stopped(move |_| sink.push("inner:stopped"));
        scene.move_to(scene.center_of(&pair.inner()));
        xdotool(&["click", "--repeat", "2", "--delay", DOUBLE_CLICK_GAP, "1"]);
        assert!(
            scene.settle_until(|| contains(&log, "inner:stopped")),
            "{:?}",
            log.names()
        );
        assert_eq!(
            log.names(),
            [
                "inner:pressed:1",
                "inner:released:1",
                "inner:pressed:2",
                "inner:released:2",
                "inner:stopped"
            ]
        );
    });
}

#[test]
fn single_gesture_button_filter_and_current_button() {
    on_scenario_stack(|| {
        let pair = Pair::new();
        let scene = Scene::open(&pair.content());
        let single = GestureSingle::new(&pair.inner()).unwrap();
        single.set_button(SECONDARY_BUTTON);
        let begun = Rc::new(RefCell::new(Vec::new()));
        let sink = begun.clone();
        let weak = single.downgrade();
        single.connect_begin(move |_| {
            let gesture = weak.upgrade().unwrap();
            sink.borrow_mut().push(gesture.get_current_button());
        });
        let center = scene.center_of(&pair.inner());
        scene.click_at(center, PRIMARY_BUTTON);
        scene.settle_for(QUIET_PERIOD);
        assert!(begun.borrow().is_empty(), "button 1 is filtered out");
        scene.click_at(center, SECONDARY_BUTTON);
        assert!(scene.settle_until(|| begun.borrow().len() == 1));
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(*begun.borrow(), [SECONDARY_BUTTON]);
        assert_eq!(
            single.get_current_button(),
            0,
            "no button after the release"
        );
        // Button 0 listens to every button.
        single.set_button(0);
        scene.click_at(center, PRIMARY_BUTTON);
        assert!(scene.settle_until(|| begun.borrow().len() == 2));
        assert_eq!(*begun.borrow(), [SECONDARY_BUTTON, PRIMARY_BUTTON]);
    });
}

#[test]
fn drag_reports_start_point_offsets_and_end_offset() {
    on_scenario_stack(|| {
        let pair = Pair::new();
        let scene = Scene::open(&pair.content());
        let drag = GestureDrag::new(&pair.inner()).unwrap();
        let log = Rc::new(RefCell::new(Vec::new()));
        let sink = log.clone();
        drag.connect_drag_begin(move |point| sink.borrow_mut().push(("begin", *point)));
        let sink = log.clone();
        let weak = drag.downgrade();
        drag.connect_drag_update(move |offset| {
            let gesture = weak.upgrade().unwrap();
            assert!(gesture.is_active());
            sink.borrow_mut().push(("update", *offset));
        });
        let sink = log.clone();
        drag.connect_drag_end(move |offset| sink.borrow_mut().push(("end", *offset)));
        let start = scene.point_in(&pair.inner(), START_X, START_Y);
        scene.press_at(start, PRIMARY_BUTTON);
        scene.move_to((start.0 + DRAG_DX, start.1 + DRAG_DY));
        scene.release(PRIMARY_BUTTON);
        assert!(
            scene.settle_until(|| log.borrow().iter().any(|(stage, _)| *stage == "end")),
            "{:?}",
            log.borrow()
        );
        let log = log.borrow();
        let offset = GdkEventPoint {
            x: f64::from(DRAG_DX),
            y: f64::from(DRAG_DY),
        };
        assert_eq!(
            log.first(),
            Some(&(
                "begin",
                GdkEventPoint {
                    x: f64::from(START_X),
                    y: f64::from(START_Y)
                }
            ))
        );
        assert_eq!(log.last(), Some(&("end", offset)));
        assert!(log.contains(&("update", offset)), "{log:?}");
        assert_eq!(
            drag.get_start_point(),
            None,
            "the start point belongs to an active drag"
        );
        assert!(drag.get_offset().is_none());
    });
}

#[test]
fn long_press_fires_after_the_delay_and_a_quick_release_cancels() {
    on_scenario_stack(|| {
        let pair = Pair::new();
        let scene = Scene::open(&pair.content());
        let long_press = GestureLongPress::new(&pair.inner()).unwrap();
        long_press.set_delay_factor(QUICK_LONG_PRESS).unwrap();
        let log = NameLog::default();
        let sink = log.clone();
        long_press.connect_long_pressed(move |point| {
            sink.push(&format!("pressed:{}:{}", point.x, point.y));
        });
        let sink = log.clone();
        long_press.connect_cancelled(move |_| sink.push("cancelled"));
        let start = scene.point_in(&pair.inner(), START_X, START_Y);
        scene.press_at(start, PRIMARY_BUTTON);
        assert!(
            scene.settle_until(|| log.len() == 1),
            "the hold triggers: {:?}",
            log.names()
        );
        assert_eq!(log.names(), [format!("pressed:{START_X}:{START_Y}")]);
        scene.release(PRIMARY_BUTTON);
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(log.len(), 1, "a triggered press is not cancelled");
        log.clear();
        scene.click_at(start, PRIMARY_BUTTON);
        assert!(scene.settle_until(|| log.len() == 1), "{:?}", log.names());
        scene.settle_for(LONG_HOLD);
        assert_eq!(log.names(), ["cancelled"]);
    });
}

#[test]
fn swipe_reports_a_rightward_velocity_on_release() {
    on_scenario_stack(|| {
        let pair = Pair::new();
        let scene = Scene::open(&pair.content());
        let swipe = GestureSwipe::new(&pair.inner()).unwrap();
        let velocity = Rc::new(Cell::new(None));
        let sink = velocity.clone();
        swipe.connect_swipe(move |point| sink.set(Some(*point)));
        let start = scene.point_in(&pair.inner(), START_X, START_Y);
        scene.press_at(start, PRIMARY_BUTTON);
        let window = scene
            .toplevel()
            .get_window()
            .unwrap()
            .native_window()
            .id()
            .to_string();
        let mut arguments = Vec::new();
        for step in 1..=SWIPE_STEPS {
            arguments.push("mousemove".to_owned());
            arguments.push("--window".to_owned());
            arguments.push(window.clone());
            arguments.push((start.0 + step * SWIPE_STEP_X).to_string());
            arguments.push(start.1.to_string());
            arguments.push("sleep".to_owned());
            arguments.push(SWIPE_STEP_DELAY.to_owned());
        }
        arguments.push("mouseup".to_owned());
        arguments.push("1".to_owned());
        let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
        xdotool(&arguments);
        assert!(scene.settle_until(|| velocity.get().is_some()));
        let point = velocity.get().unwrap();
        assert!(point.x > 0.0 && point.x.is_finite(), "{point:?}");
        assert_eq!(point.y, 0.0);
    });
}

#[test]
fn motion_controller_reports_enter_motion_and_leave_in_order() {
    on_scenario_stack(|| {
        let pair = Pair::new();
        pair.inner()
            .set_events(GdkEventMask::POINTER_MOTION)
            .unwrap();
        let scene = Scene::open(&pair.content());
        let border = scene.point_in(&pair.outer(), 2, 2);
        scene.move_to(border);
        scene.settle_for(QUIET_PERIOD);
        let motion = EventControllerMotion::new(&pair.inner()).unwrap();
        let log = NameLog::default();
        let sink = log.clone();
        motion.connect_enter(move |point| sink.push(&format!("enter:{}:{}", point.x, point.y)));
        let sink = log.clone();
        motion.connect_motion(move |point| sink.push(&format!("motion:{}:{}", point.x, point.y)));
        let sink = log.clone();
        motion.connect_leave(move |_| sink.push("leave"));
        scene.move_to(scene.point_in(&pair.inner(), START_X, START_Y));
        scene.move_to(scene.point_in(&pair.inner(), START_X + DRAG_DX, START_Y));
        scene.move_to(border);
        assert!(
            scene.settle_until(|| contains(&log, "leave")),
            "{:?}",
            log.names()
        );
        scene.settle_for(QUIET_PERIOD);
        let names = log.names();
        assert_eq!(
            names.first().unwrap(),
            &format!("enter:{START_X}:{START_Y}")
        );
        assert_eq!(names.last().unwrap(), "leave");
        assert!(
            names.contains(&format!("motion:{}:{START_Y}", START_X + DRAG_DX)),
            "{names:?}"
        );
        assert_eq!(log.count("leave"), 1);
    });
}

#[test]
fn scroll_controller_maps_wheel_steps_and_consumes_them_while_it_has_an_axis() {
    on_scenario_stack(|| {
        let pair = Pair::new();
        pair.inner().set_events(GdkEventMask::SCROLL).unwrap();
        let scene = Scene::open(&pair.content());
        let scroll =
            EventControllerScroll::new(&pair.inner(), ControllerScrollFlags::VERTICAL).unwrap();
        let deltas = Rc::new(RefCell::new(Vec::new()));
        let sink = deltas.clone();
        scroll.connect_scroll(move |delta| sink.borrow_mut().push((delta.x, delta.y)));
        let log = NameLog::default();
        trace_signal(&pair.inner(), "inner", &[K::Scroll], &log);
        trace_signal(&pair.outer(), "outer", &[K::Scroll], &log);
        let center = scene.center_of(&pair.inner());
        scene.scroll_at(center, true);
        scene.scroll_at(center, false);
        assert!(scene.settle_until(|| deltas.borrow().len() == 2));
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(*deltas.borrow(), [(0.0, -1.0), (0.0, 1.0)]);
        assert_eq!(log.names(), ["inner:scroll-event", "inner:scroll-event"]);
        // A horizontal-only controller drops vertical steps but still consumes the event.
        scroll.set_flags(ControllerScrollFlags::HORIZONTAL);
        log.clear();
        scene.scroll_at(center, true);
        assert!(scene.settle_until(|| log.len() == 1), "{:?}", log.names());
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(log.names(), ["inner:scroll-event"]);
        // Without an axis the controller declines, so the step bubbles on.
        scroll.set_flags(ControllerScrollFlags::NONE);
        log.clear();
        scene.scroll_at(center, true);
        assert!(scene.settle_until(|| log.len() == 2), "{:?}", log.names());
        assert_eq!(log.names(), ["inner:scroll-event", "outer:scroll-event"]);
        assert_eq!(deltas.borrow().len(), 2);
    });
}
