//! Module: hex_toolkit.tests.verify_deep.gaps.controllers
//! Purpose: Verify GTK 3.24 controller order: newest first in a phase, all of a phase run after
//! a stop, detached ones skip, attached ones wait; a claim denies claimed rivals and cancels the
//! sequence below it, class-handler stand-ins keep GTK's slots, touch masks never block realize.
//! Real XTEST input on Switch, Scale, Paned, ScrolledWindow, TextView and ListBox scenes.
//! Created: 2026-11-19
//! Architecture: Scenes are real Xvfb toplevels from the d01 harness, so every event takes
//! GDK's path through capture, the event signals and bubble. Probe controllers log
//! "name:press" and "name:release" and may stop the event or run a hook once on the press.

use crate::deep_d01_harness::{PRIMARY_BUTTON, QUIET_PERIOD, Scene, named_event_box, trace_signal};
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::TextBuffer;
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::css::CssStylesheet;
use hex_toolkit::event_box::EventBox;
use hex_toolkit::event_controller::{
    ControllerError, EventController, EventControllerClass, EventControllerKey, PropagationPhase,
};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventMask, GdkEventType};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::gesture::{EventSequenceState, Gesture, GestureDrag, GestureMultiPress};
use hex_toolkit::list_box::ListBox;
use hex_toolkit::paned::Paned;
use hex_toolkit::scale::{Scale, ScaleLayoutInput, ScaleLayoutMetrics, ScaleSize};
use hex_toolkit::scale_input::{ScaleInputAdapter, ScaleTroughAction};
use hex_toolkit::scrolled_window::ScrolledWindow;
use hex_toolkit::style_context::STYLE_PROVIDER_PRIORITY_APPLICATION;
use hex_toolkit::switch::Switch;
use hex_toolkit::text_view::TextView;
use hex_toolkit::widget::{Label, WidgetEventKind as K, WidgetState};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::widget_paint::WidgetPaintPadding;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

const BOX_WIDTH: i32 = 160;
const BOX_HEIGHT: i32 = 90;
/// A bordered box leaves a strip of the outer window around the inner box.
const OUTER_BORDER: u16 = 12;
/// Pointer steps of a drag, so recognizers see several motions past their thresholds.
const DRAG_STEPS: i32 = 6;
const STEP_PAUSE: std::time::Duration = std::time::Duration::from_millis(50);
/// A move inside the double-click distance, so a multi-press is not stopped by it.
const SHORT_MOVE: i32 = 2;
const HALVES: i32 = 2;
const QUARTERS: i32 = 4;
const EIGHTHS: i32 = 8;
/// Five eighths of a Switch carries its handle from one quarter well past the middle.
const SWITCH_DRAG_EIGHTHS: i32 = 5;
/// Switch scene size: wide enough that each half is far past the pan threshold.
const SWITCH_WIDTH: i32 = 120;
const SWITCH_HEIGHT: i32 = 40;
const PANE_WIDTH: i32 = 120;
const PANE_HEIGHT: i32 = 80;
/// How far a drag moves the Paned divider.
const PANED_SHIFT: i32 = 40;
/// One logical pixel of the divider may be lost to rounding of the press offset.
const PANED_TOLERANCE: i32 = 1;
const PANED_HANDLE_WIDTH: i32 = 6;
const PANED_HANDLE_CSS: &str = "paned > separator { min-width: 6px; min-height: 6px; }";
const SCROLLED_WIDTH: i32 = 200;
const SCROLLED_HEIGHT: i32 = 150;
const SCROLLED_CONTENT_HEIGHT: i32 = 1000;
const CHILD_DRAG_DX: i32 = 30;
const CHILD_DRAG_DY: i32 = 24;
const SCALE_WIDTH: i32 = 210;
const SCALE_HEIGHT: i32 = 40;
const SCALE_SLIDER: u32 = 10;
const SCALE_UPPER: f64 = 100.0;
const SCALE_PAGE: f64 = 10.0;
/// The adapter's warp keeps the value within one unit of the press position.
const SCALE_TOLERANCE: f64 = 1.0;
const VIEW_WIDTH: i32 = 200;
const VIEW_HEIGHT: i32 = 80;
const ROW_HEIGHT: i32 = 30;
const KEY_A: u32 = 0x61;
const KEY_LEFT: u32 = 0xff51;
const KEY_DOWN: u32 = 0xff54;

/// A controller that logs button presses and releases and answers with its stop flag.
struct Probe {
    name: String,
    log: NameLog,
    stop: bool,
    on_press: RefCell<Option<Box<dyn FnOnce()>>>,
}

impl EventControllerClass for Probe {
    fn handle_event(
        &self,
        _controller: &EventController,
        event: &GdkEvent,
    ) -> Result<bool, ControllerError> {
        let stage = match event.get_event_type() {
            GdkEventType::ButtonPress => "press",
            GdkEventType::ButtonRelease => "release",
            _ => return Ok(false),
        };
        self.log.push(&format!("{}:{stage}", self.name));
        if stage == "press" {
            let hook = self.on_press.borrow_mut().take();
            if let Some(hook) = hook {
                hook();
            }
        }
        Ok(self.stop)
    }
}

fn probe_with(
    widget: &WidgetState,
    name: &str,
    phase: PropagationPhase,
    log: &NameLog,
    stop: bool,
    on_press: Option<Box<dyn FnOnce()>>,
) -> EventController {
    let class = Rc::new(Probe {
        name: name.to_owned(),
        log: log.clone(),
        stop,
        on_press: RefCell::new(on_press),
    });
    let controller = EventController::with_class(widget, class).unwrap();
    controller.set_propagation_phase(phase).unwrap();
    controller
}

fn probe(
    widget: &WidgetState,
    name: &str,
    phase: PropagationPhase,
    log: &NameLog,
) -> EventController {
    probe_with(widget, name, phase, log, false, None)
}

/// outer EventBox > bordered vertical box > inner EventBox, both listening to buttons.
struct Pair {
    outer: EventBox,
    inner: EventBox,
}

impl Pair {
    fn new() -> Self {
        let outer = named_event_box("outer", -1, -1);
        let frame = WidgetBox::new(BoxOrientation::Vertical, 0);
        frame.set_border_width(OUTER_BORDER).unwrap();
        let inner = named_event_box("inner", BOX_WIDTH, BOX_HEIGHT);
        frame.add(OwnedWidget::new(inner.clone())).unwrap();
        outer.add(&OwnedWidget::new(frame)).unwrap();
        let buttons = GdkEventMask::BUTTON_PRESS.union(GdkEventMask::BUTTON_RELEASE);
        outer.widget().set_events(buttons).unwrap();
        inner.widget().set_events(buttons).unwrap();
        Self { outer, inner }
    }

    fn open(&self) -> Scene {
        Scene::open(&OwnedWidget::new(self.outer.clone()))
    }

    fn inner(&self) -> WidgetState {
        self.inner.widget()
    }

    fn outer(&self) -> WidgetState {
        self.outer.widget()
    }
}

fn logged(log: &NameLog, entry: &str) -> bool {
    log.names().iter().any(|name| name == entry)
}

/// Clicks the inner box and waits until the entry is logged and no more input arrives.
fn click_until(scene: &Scene, widget: &WidgetState, log: &NameLog, entry: &str) {
    scene.click(widget);
    assert!(
        scene.settle_until(|| logged(log, entry)),
        "{entry} never ran: {:?}",
        log.names()
    );
    scene.settle_for(QUIET_PERIOD);
}

/// Presses at start, moves in DRAG_STEPS steps by (dx, dy) and releases there.
fn drag(scene: &Scene, start: (i32, i32), dx: i32, dy: i32) {
    scene.press_at(start, PRIMARY_BUTTON);
    scene.settle_for(QUIET_PERIOD);
    for step in 1..=DRAG_STEPS {
        scene.move_to((
            start.0 + dx * step / DRAG_STEPS,
            start.1 + dy * step / DRAG_STEPS,
        ));
        scene.settle_for(STEP_PAUSE);
    }
    scene.release(PRIMARY_BUTTON);
}

#[test]
fn controllers_of_one_phase_run_newest_first_around_the_event_signals() {
    on_scenario_stack(|| {
        let pair = Pair::new();
        let scene = pair.open();
        let log = NameLog::default();
        let inner = pair.inner();
        let mut kept = Vec::new();
        for index in 1..=3 {
            for (phase, tag) in [
                (PropagationPhase::Bubble, "bubble"),
                (PropagationPhase::Capture, "capture"),
                (PropagationPhase::Target, "target"),
            ] {
                kept.push(probe(&inner, &format!("{tag}{index}"), phase, &log));
            }
        }
        kept.push(probe(
            &pair.outer(),
            "outer-bubble1",
            PropagationPhase::Bubble,
            &log,
        ));
        kept.push(probe(
            &pair.outer(),
            "outer-bubble2",
            PropagationPhase::Bubble,
            &log,
        ));
        kept.push(probe(
            &pair.outer(),
            "outer-capture1",
            PropagationPhase::Capture,
            &log,
        ));
        kept.push(probe(
            &pair.outer(),
            "outer-capture2",
            PropagationPhase::Capture,
            &log,
        ));
        trace_signal(&inner, "inner", &[K::ButtonPress], &log);
        click_until(&scene, &inner, &log, "outer-bubble1:release");
        let presses: Vec<_> = log
            .names()
            .into_iter()
            .filter(|name| !name.ends_with(":release"))
            .collect();
        assert_eq!(
            presses,
            [
                "outer-capture2:press",
                "outer-capture1:press",
                "capture3:press",
                "capture2:press",
                "capture1:press",
                "target3:press",
                "target2:press",
                "target1:press",
                "inner:button-press-event",
                "bubble3:press",
                "bubble2:press",
                "bubble1:press",
                "outer-bubble2:press",
                "outer-bubble1:press"
            ]
        );
        assert!(logged(&log, "bubble3:release") && logged(&log, "target1:release"));
    });
}

#[test]
fn a_stop_from_the_newest_controller_still_runs_its_phase_but_ends_propagation() {
    on_scenario_stack(|| {
        let pair = Pair::new();
        let scene = pair.open();
        let log = NameLog::default();
        let inner = pair.inner();
        let _older = probe(&inner, "older", PropagationPhase::Bubble, &log);
        let _newer = probe_with(&inner, "newer", PropagationPhase::Bubble, &log, true, None);
        let _parent = probe(&pair.outer(), "outer", PropagationPhase::Bubble, &log);
        trace_signal(&pair.outer(), "outer", &[K::ButtonPress], &log);
        click_until(&scene, &inner, &log, "older:release");
        // _gtk_widget_run_controllers ORs the phase: the older controller still runs, but the
        // handled event never bubbles to the parent's signals or controllers.
        assert_eq!(
            log.names(),
            [
                "newer:press",
                "older:press",
                "newer:release",
                "older:release"
            ]
        );

        log.clear();
        let _late_capture = probe(&inner, "capture-old", PropagationPhase::Capture, &log);
        let _stopper = probe_with(
            &inner,
            "capture-new",
            PropagationPhase::Capture,
            &log,
            true,
            None,
        );
        let _target = probe(&inner, "target", PropagationPhase::Target, &log);
        trace_signal(&inner, "inner", &[K::ButtonPress], &log);
        click_until(&scene, &inner, &log, "capture-old:release");
        // A capture stop ends the delivery before the target phase and the event signals.
        assert_eq!(
            log.names(),
            [
                "capture-new:press",
                "capture-old:press",
                "capture-new:release",
                "capture-old:release"
            ]
        );
    });
}

#[test]
fn an_ancestor_capture_stop_keeps_every_inner_controller_from_running() {
    on_scenario_stack(|| {
        let pair = Pair::new();
        let scene = pair.open();
        let log = NameLog::default();
        let _inner = probe(&pair.inner(), "inner", PropagationPhase::Capture, &log);
        let _older = probe(&pair.outer(), "outer-old", PropagationPhase::Capture, &log);
        let _stopper = probe_with(
            &pair.outer(),
            "outer-new",
            PropagationPhase::Capture,
            &log,
            true,
            None,
        );
        click_until(&scene, &pair.inner(), &log, "outer-old:release");
        assert_eq!(
            log.names(),
            [
                "outer-new:press",
                "outer-old:press",
                "outer-new:release",
                "outer-old:release"
            ]
        );
    });
}

#[test]
fn a_controller_detached_during_dispatch_does_not_run() {
    on_scenario_stack(|| {
        let pair = Pair::new();
        let scene = pair.open();
        let log = NameLog::default();
        let inner = pair.inner();
        let _oldest = probe(&inner, "oldest", PropagationPhase::Bubble, &log);
        let victim = probe(&inner, "victim", PropagationPhase::Bubble, &log);
        let sink = log.clone();
        let target = victim.clone();
        let detach: Box<dyn FnOnce()> = Box::new(move || {
            sink.push(&format!("detached:{}", target.detach().unwrap()));
        });
        let _detacher = probe_with(
            &inner,
            "detacher",
            PropagationPhase::Bubble,
            &log,
            false,
            Some(detach),
        );
        click_until(&scene, &inner, &log, "oldest:release");
        assert_eq!(
            log.names(),
            [
                "detacher:press",
                "detached:true",
                "oldest:press",
                "detacher:release",
                "oldest:release"
            ]
        );
        assert!(
            victim.get_widget().is_none(),
            "a detached controller has no widget"
        );
    });
}

#[test]
fn a_controller_that_detaches_itself_finishes_and_older_ones_still_run() {
    on_scenario_stack(|| {
        let pair = Pair::new();
        let scene = pair.open();
        let log = NameLog::default();
        let inner = pair.inner();
        let _older = probe(&inner, "older", PropagationPhase::Bubble, &log);
        let slot: Rc<RefCell<Option<EventController>>> = Rc::default();
        let own = slot.clone();
        let detach: Box<dyn FnOnce()> = Box::new(move || {
            let controller = own.borrow_mut().take().unwrap();
            assert!(controller.detach().unwrap());
        });
        let once = probe_with(
            &inner,
            "once",
            PropagationPhase::Bubble,
            &log,
            false,
            Some(detach),
        );
        slot.replace(Some(once));
        click_until(&scene, &inner, &log, "older:release");
        assert_eq!(log.names(), ["once:press", "older:press", "older:release"]);
    });
}

#[test]
fn a_controller_attached_during_dispatch_waits_for_the_next_event_and_then_runs_first() {
    on_scenario_stack(|| {
        let pair = Pair::new();
        let scene = pair.open();
        let log = NameLog::default();
        let inner = pair.inner();
        let _older = probe(&inner, "older", PropagationPhase::Bubble, &log);
        let added: Rc<RefCell<Vec<EventController>>> = Rc::default();
        let (sink, widget, keep) = (log.clone(), inner.clone(), added.clone());
        let attach: Box<dyn FnOnce()> = Box::new(move || {
            for (name, phase) in [
                ("late-bubble", PropagationPhase::Bubble),
                ("late-capture", PropagationPhase::Capture),
            ] {
                keep.borrow_mut().push(probe(&widget, name, phase, &sink));
            }
        });
        let _adder = probe_with(
            &inner,
            "adder",
            PropagationPhase::Bubble,
            &log,
            false,
            Some(attach),
        );
        click_until(&scene, &inner, &log, "older:release");
        assert_eq!(
            log.names(),
            [
                "adder:press",
                "older:press",
                "late-capture:release",
                "late-bubble:release",
                "adder:release",
                "older:release"
            ]
        );
        assert_eq!(added.borrow().len(), 2);
    });
}

/// A multi-press gesture in the bubble phase that logs "label:pressed" and "label:released".
fn logged_press(widget: &WidgetState, label: &str, log: &NameLog) -> Gesture {
    let gesture = GestureMultiPress::new(widget).unwrap();
    let sink = log.clone();
    let name = label.to_owned();
    gesture.connect_pressed(move |_| sink.push(&format!("{name}:pressed")));
    let sink = log.clone();
    let name = label.to_owned();
    gesture.connect_released(move |_| sink.push(&format!("{name}:released")));
    let sink = log.clone();
    let name = label.to_owned();
    gesture.connect_sequence_state_changed(move |change| {
        sink.push(&format!("{name}:{:?}", change.state));
    });
    gesture.gesture()
}

#[test]
fn a_newer_gesture_holds_the_press_before_an_older_one_can_deny_it() {
    on_scenario_stack(|| {
        let pair = Pair::new();
        let scene = pair.open();
        let log = NameLog::default();
        let inner = pair.inner();
        let older = logged_press(&inner, "older", &log);
        let newer = logged_press(&inner, "newer", &log);
        let (weak_older, weak_newer) = (older.downgrade(), newer.downgrade());
        let sink = log.clone();
        older.connect_pressed(move |_| {
            // The older gesture runs second, so the newer one already holds the sequence: a
            // denial reaches it, while the newer one could not have denied this gesture yet.
            let newer = weak_newer.upgrade().unwrap();
            sink.push(&format!(
                "deny:{}",
                newer.set_state(EventSequenceState::Denied).unwrap()
            ));
            let older = weak_older.upgrade().unwrap();
            older.set_state(EventSequenceState::Claimed).unwrap();
        });
        click_until(&scene, &inner, &log, "older:released");
        assert_eq!(
            log.names(),
            [
                "newer:pressed",
                "older:pressed",
                "newer:Denied",
                "deny:true",
                "older:Claimed",
                "older:released"
            ]
        );
    });
}

#[test]
fn a_claim_denies_the_other_claimed_gestures_of_the_widget_but_not_its_group_or_idle_ones() {
    on_scenario_stack(|| {
        let pair = Pair::new();
        let scene = pair.open();
        let log = NameLog::default();
        let inner = pair.inner();
        let first = logged_press(&inner, "first", &log);
        let idle = logged_press(&inner, "idle", &log);
        let grouped = logged_press(&inner, "grouped", &log);
        let claimer = logged_press(&inner, "claimer", &log);
        grouped.group(&claimer).unwrap();
        let (sink, target) = (log.clone(), claimer.downgrade());
        idle.connect_pressed(move |_| {
            sink.push("claiming");
            let claimer = target.upgrade().unwrap();
            claimer.set_state(EventSequenceState::Claimed).unwrap();
        });
        let weak = first.downgrade();
        first.connect_pressed(move |_| {
            let first = weak.upgrade().unwrap();
            first.set_state(EventSequenceState::Claimed).unwrap();
        });
        click_until(&scene, &inner, &log, "first:released");
        // Newest first; the widget's handler runs before the claimant's own, so group and
        // rivals change first. Idle never claimed and keeps its state.
        assert_eq!(
            log.names(),
            [
                "claimer:pressed",
                "grouped:pressed",
                "idle:pressed",
                "claiming",
                "grouped:Claimed",
                "claimer:Claimed",
                "first:pressed",
                "claimer:Denied",
                "grouped:Denied",
                "first:Claimed",
                "idle:released",
                "first:released"
            ]
        );
    });
}

/// Logs "label:cancel", "label:stopped" and "label:end" of a gesture.
fn log_cancellation(gesture: &Gesture, label: &str, log: &NameLog) {
    let sink = log.clone();
    let name = label.to_owned();
    gesture.connect_cancel(move |_| sink.push(&format!("{name}:cancel")));
    let sink = log.clone();
    let name = label.to_owned();
    gesture.connect_stopped(move |_| sink.push(&format!("{name}:stopped")));
    let sink = log.clone();
    let name = label.to_owned();
    gesture.connect_end(move |_| sink.push(&format!("{name}:end")));
}

#[test]
fn an_ancestor_claim_cancels_the_sequence_in_the_gestures_below_it_first() {
    on_scenario_stack(|| {
        let pair = Pair::new();
        let scene = pair.open();
        let log = NameLog::default();
        let inner_press = logged_press(&pair.inner(), "inner", &log);
        log_cancellation(&inner_press, "inner", &log);
        let inner_drag = GestureDrag::new(&pair.inner()).unwrap();
        let sink = log.clone();
        inner_drag.connect_drag_begin(move |_| sink.push("inner-drag:begin"));
        let sink = log.clone();
        inner_drag.connect_cancel(move |_| sink.push("inner-drag:cancel"));
        let sink = log.clone();
        inner_drag.connect_drag_end(move |_| sink.push("inner-drag:drag-end"));
        let ancestor = GestureDrag::new(&pair.outer()).unwrap();
        ancestor
            .controller()
            .set_propagation_phase(PropagationPhase::Capture)
            .unwrap();
        let sink = log.clone();
        ancestor.connect_sequence_state_changed(move |change| {
            sink.push(&format!("ancestor:{:?}", change.state));
        });
        let sink = log.clone();
        ancestor.connect_drag_end(move |_| sink.push("ancestor:drag-end"));
        let (weak, target, sink, done) = (
            ancestor.downgrade(),
            inner_press.downgrade(),
            log.clone(),
            Cell::new(false),
        );
        ancestor.connect_drag_update(move |_| {
            if done.replace(true) {
                return;
            }
            weak.upgrade()
                .unwrap()
                .set_state(EventSequenceState::Claimed)
                .unwrap();
            let claimed = target
                .upgrade()
                .unwrap()
                .set_state(EventSequenceState::Claimed)
                .unwrap();
            sink.push(&format!("inner-claim:{claimed}"));
        });
        let start = scene.center_of(&pair.inner());
        scene.press_at(start, PRIMARY_BUTTON);
        assert!(scene.settle_until(|| logged(&log, "inner:pressed")));
        // A short move stays inside the double-click distance, so the press is not stopped.
        scene.move_to((start.0 + SHORT_MOVE, start.1));
        assert!(
            scene.settle_until(|| logged(&log, "inner-claim:false")),
            "{:?}",
            log.names()
        );
        scene.release(PRIMARY_BUTTON);
        assert!(scene.settle_until(|| logged(&log, "ancestor:drag-end")));
        scene.settle_for(QUIET_PERIOD);
        // event_controller_sequence_state_changed runs before the claimant's user handlers:
        // the inner gestures, newest first, are cancelled, end and never see the release.
        assert_eq!(
            log.names(),
            [
                "inner-drag:begin",
                "inner:pressed",
                "inner-drag:cancel",
                "inner-drag:drag-end",
                "inner:cancel",
                "inner:stopped",
                "inner:end",
                "ancestor:Claimed",
                "inner-claim:false",
                "ancestor:drag-end"
            ]
        );
        assert!(inner_press.get_sequences().is_empty() && !inner_drag.is_active());
    });
}

#[test]
fn a_claim_cancels_every_widget_between_the_event_widget_and_the_claimant_but_not_its_own() {
    on_scenario_stack(|| {
        let outer = named_event_box("outer", -1, -1);
        let middle = named_event_box("middle", -1, -1);
        let inner = named_event_box("inner", BOX_WIDTH, BOX_HEIGHT);
        let frame = WidgetBox::new(BoxOrientation::Vertical, 0);
        frame.set_border_width(OUTER_BORDER).unwrap();
        frame.add(OwnedWidget::new(inner.clone())).unwrap();
        middle.add(&OwnedWidget::new(frame)).unwrap();
        outer.add(&OwnedWidget::new(middle.clone())).unwrap();
        let buttons = GdkEventMask::BUTTON_PRESS.union(GdkEventMask::BUTTON_RELEASE);
        for widget in [&outer, &middle, &inner] {
            widget.widget().set_events(buttons).unwrap();
        }
        let scene = Scene::open(&OwnedWidget::new(outer.clone()));
        let log = NameLog::default();
        let mut kept = Vec::new();
        for (widget, label) in [(&inner, "inner"), (&middle, "middle")] {
            let gesture = logged_press(&widget.widget(), label, &log);
            log_cancellation(&gesture, label, &log);
            kept.push(gesture);
        }
        let idle = logged_press(&outer.widget(), "outer-idle", &log);
        let claimant = GestureDrag::new(&outer.widget()).unwrap();
        let sink = log.clone();
        claimant.connect_sequence_state_changed(move |change| {
            sink.push(&format!("outer:{:?}", change.state));
        });
        let sink = log.clone();
        claimant.connect_drag_end(move |_| sink.push("outer:drag-end"));
        let (weak, done) = (claimant.downgrade(), Cell::new(false));
        claimant.connect_drag_update(move |_| {
            if !done.replace(true) {
                let claimant = weak.upgrade().unwrap();
                claimant.set_state(EventSequenceState::Claimed).unwrap();
            }
        });
        let start = scene.center_of(&inner.widget());
        scene.press_at(start, PRIMARY_BUTTON);
        assert!(scene.settle_until(|| logged(&log, "outer-idle:pressed")));
        scene.move_to((start.0 + SHORT_MOVE, start.1));
        assert!(
            scene.settle_until(|| logged(&log, "outer:Claimed")),
            "{:?}",
            log.names()
        );
        scene.release(PRIMARY_BUTTON);
        assert!(scene.settle_until(|| logged(&log, "outer-idle:released")));
        scene.settle_for(QUIET_PERIOD);
        // cancel_event_sequence_on_hierarchy cancels inner, then middle; the claimant's
        // unclaimed sibling keeps the sequence and still reports its release.
        assert_eq!(
            log.names(),
            [
                "inner:pressed",
                "middle:pressed",
                "outer-idle:pressed",
                "inner:cancel",
                "inner:stopped",
                "inner:end",
                "middle:cancel",
                "middle:stopped",
                "middle:end",
                "outer:Claimed",
                "outer:drag-end",
                "outer-idle:released"
            ]
        );
        drop(idle);
    });
}

#[test]
fn a_real_switch_click_animates_once_and_handle_drags_commit_without_a_second_toggle() {
    on_scenario_stack(|| {
        let switch = Switch::new();
        let widget = switch.widget();
        widget
            .set_size_request(SWITCH_WIDTH, SWITCH_HEIGHT)
            .unwrap();
        let scene = Scene::open(&OwnedWidget::new(switch.clone()));
        switch.set_animations_enabled(true);
        scene.click(&widget);
        assert!(
            scene.settle_until(|| switch.snapshot().animating),
            "the release starts the toggle animation: {:?}",
            switch.snapshot()
        );
        assert!(
            scene.settle_until(|| switch.is_active() && !switch.snapshot().animating),
            "the pan's drag-end leaves the animation running to completion"
        );
        switch.set_animations_enabled(false);
        let allocation = widget.allocation();
        let (width, middle) = (allocation.width, allocation.height / HALVES);
        // The active handle sits in the right half; dragging it past the middle turns it off.
        let start = scene.point_in(&widget, width * 3 / QUARTERS, middle);
        drag(&scene, start, -(width * SWITCH_DRAG_EIGHTHS / EIGHTHS), 0);
        assert!(
            scene.settle_until(|| !switch.is_active()),
            "{:?}",
            switch.snapshot()
        );
        scene.settle_for(QUIET_PERIOD);
        assert!(
            !switch.is_active(),
            "the claimed pan denies the press: no second toggle"
        );
        assert_eq!(switch.snapshot().handle_position, 0.0);
        let start = scene.point_in(&widget, width / QUARTERS, middle);
        drag(&scene, start, width * SWITCH_DRAG_EIGHTHS / EIGHTHS, 0);
        assert!(
            scene.settle_until(|| switch.is_active()),
            "{:?}",
            switch.snapshot()
        );
        scene.settle_for(QUIET_PERIOD);
        assert!(switch.is_active());
        assert_eq!(switch.snapshot().handle_position, 1.0);
        // A plain click still toggles through the press gesture.
        scene.click(&widget);
        assert!(scene.settle_until(|| !switch.is_active()));
    });
}

fn scale_metrics() -> ScaleLayoutMetrics {
    ScaleLayoutMetrics {
        slider: ScaleSize {
            width: SCALE_SLIDER,
            height: SCALE_SLIDER,
        },
        value: ScaleSize {
            width: 0,
            height: 0,
        },
        highlight_minimum_length: 0,
        mark_separation: 0,
        marks: Vec::new(),
        marks_insets: [WidgetPaintPadding::default(); 2],
    }
}

/// The adapter value for a slider centered at x in a trough of the given width.
fn scale_value_at(x: i32, width: i32) -> f64 {
    let half = SCALE_SLIDER as i32 / 2;
    f64::from(x - half) / f64::from(width - SCALE_SLIDER as i32) * SCALE_UPPER
}

#[test]
fn a_real_press_and_drag_through_scale_gestures_warp_and_track_the_value_newest_first() {
    on_scenario_stack(|| {
        let adjustment = Adjustment::new(0.0, 0.0, SCALE_UPPER, 1.0, SCALE_PAGE, 0.0).unwrap();
        let scale = Scale::horizontal(Some(adjustment.clone())).unwrap();
        scale.set_draw_value(false).unwrap();
        let event_box = EventBox::new();
        event_box
            .widget()
            .set_size_request(SCALE_WIDTH, SCALE_HEIGHT)
            .unwrap();
        event_box.add(&OwnedWidget::new(scale.clone())).unwrap();
        let surface = event_box.widget();
        let scene = Scene::open(&OwnedWidget::new(event_box.clone()));
        let adapter = ScaleInputAdapter::new(&scale);
        let log = NameLog::default();
        let drag_gesture = GestureDrag::new(&surface).unwrap();
        let (sink, input) = (log.clone(), adapter.clone());
        drag_gesture.connect_drag_begin(move |start| {
            sink.push("drag:begin");
            let pressed =
                input.primary_press(start.x as i64, start.y as i64, ScaleTroughAction::Warp);
            assert!(pressed.is_ok(), "{pressed:?}");
        });
        let (input, weak) = (adapter.clone(), drag_gesture.downgrade());
        drag_gesture.connect_drag_update(move |offset| {
            let start = weak.upgrade().unwrap().get_start_point().unwrap();
            let moved =
                input.pointer_move((start.x + offset.x) as i64, (start.y + offset.y) as i64);
            assert!(moved.is_ok(), "{moved:?}");
        });
        let (sink, input) = (log.clone(), adapter.clone());
        drag_gesture.connect_drag_end(move |_| {
            sink.push("drag:end");
            input.primary_release();
        });
        let press = logged_press(&surface, "press", &log);
        let bounds = scale.widget().allocation();
        let local = PixelRect::new(0, 0, bounds.width as u32, bounds.height as u32).unwrap();
        adapter
            .install_frame(
                ScaleLayoutInput {
                    widget_bounds: local,
                    range_margin: local,
                    contents_margin: local,
                    trough_content: local,
                },
                scale_metrics(),
            )
            .unwrap();
        let press_x = bounds.width * 3 / QUARTERS;
        let start = scene.point_in(&surface, press_x, bounds.height / HALVES);
        let shift = -(bounds.width / QUARTERS);
        drag(&scene, start, shift, 0);
        assert!(
            scene.settle_until(|| logged(&log, "drag:end")),
            "{:?}",
            log.names()
        );
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(
            log.names()[..2],
            ["press:pressed", "drag:begin"],
            "the newer press gesture runs first"
        );
        let expected = scale_value_at(press_x + shift, bounds.width);
        assert!(
            (adjustment.get_value() - expected).abs() <= SCALE_TOLERANCE,
            "the dragged slider follows the pointer: {} vs {expected}",
            adjustment.get_value()
        );
        assert!(!adapter.is_capturing(), "the release ended the capture");
        drop(press);
    });
}

#[test]
fn a_real_drag_on_the_paned_handle_moves_the_divider_with_the_pointer() {
    on_scenario_stack(|| {
        let paned = Paned::horizontal();
        let first = named_event_box("first", PANE_WIDTH, PANE_HEIGHT);
        let second = named_event_box("second", PANE_WIDTH, PANE_HEIGHT);
        paned.add_first(OwnedWidget::new(first.clone())).unwrap();
        paned.add_second(OwnedWidget::new(second.clone())).unwrap();
        // Without a theme the separator node has no size; give the handle a grabbable width.
        let sheet =
            CssStylesheet::parse(PANED_HANDLE_CSS, STYLE_PROVIDER_PRIORITY_APPLICATION).unwrap();
        paned
            .widget()
            .get_style_context()
            .unwrap()
            .add_provider(Arc::new(sheet));
        let log = NameLog::default();
        let _user = probe(&paned.widget(), "user", PropagationPhase::Capture, &log);
        let scene = Scene::open(&OwnedWidget::new(paned.clone()));
        let before = paned.position();
        let start = scene.point_in(
            &paned.widget(),
            before + PANED_HANDLE_WIDTH / 2,
            PANE_HEIGHT / 2,
        );
        let (left, right, origin) = (
            first.widget().allocation(),
            second.widget().allocation(),
            paned.widget().allocation(),
        );
        drag(&scene, start, -PANED_SHIFT, 0);
        assert!(
            scene.settle_until(
                || (paned.position() - (before - PANED_SHIFT)).abs() <= PANED_TOLERANCE
            ),
            "the divider follows the drag: {} from {before}; {left:?} {right:?} {origin:?} \
             start {start:?} handle {:?} log {:?}",
            paned.position(),
            paned
                .get_handle_window()
                .map(|window| window.native_window().id()),
            log.names()
        );
        scene.settle_for(QUIET_PERIOD);
        assert!((paned.position() - (before - PANED_SHIFT)).abs() <= PANED_TOLERANCE);
        assert_eq!(
            log.names(),
            ["user:press", "user:release"],
            "a capture controller added later still sees the handle press first"
        );
        // A press away from the handle is denied by the drag gesture and moves nothing.
        let moved = paned.position();
        let inside = scene.center_of(&first.widget());
        drag(&scene, inside, PANED_SHIFT, 0);
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(paned.position(), moved);
    });
}

#[test]
fn a_real_drag_inside_a_scrolled_window_reaches_the_child_and_the_wheel_still_scrolls() {
    on_scenario_stack(|| {
        let scrolled = ScrolledWindow::new().unwrap();
        scrolled
            .widget()
            .set_size_request(SCROLLED_WIDTH, SCROLLED_HEIGHT)
            .unwrap();
        let child = named_event_box("tall", BOX_WIDTH, SCROLLED_CONTENT_HEIGHT);
        scrolled
            .add_with_viewport(OwnedWidget::new(child.clone()))
            .unwrap();
        let scene = Scene::open(&OwnedWidget::new(scrolled.clone()));
        let log = NameLog::default();
        let child_drag = GestureDrag::new(&child.widget()).unwrap();
        let sink = log.clone();
        child_drag.connect_drag_begin(move |_| sink.push("child:begin"));
        let sink = log.clone();
        child_drag.connect_drag_end(move |offset| {
            sink.push(&format!("child:end:{}:{}", offset.x, offset.y));
        });
        let _user = probe(
            &scrolled.widget(),
            "scrolled",
            PropagationPhase::Capture,
            &log,
        );
        let vertical = scrolled.vadjustment();
        let start = scene.point_in(&scrolled.widget(), SCROLLED_WIDTH / 4, SCROLLED_HEIGHT / 4);
        drag(&scene, start, CHILD_DRAG_DX, CHILD_DRAG_DY);
        let end = format!("child:end:{CHILD_DRAG_DX}:{CHILD_DRAG_DY}");
        assert!(
            scene.settle_until(|| logged(&log, &end)),
            "{:?}",
            log.names()
        );
        scene.settle_for(QUIET_PERIOD);
        // The touch-only kinetic gestures and the indicator observer leave pointer drags alone.
        assert_eq!(
            log.names(),
            [
                "scrolled:press",
                "child:begin",
                "scrolled:release",
                end.as_str()
            ]
        );
        assert_eq!(vertical.get_value(), 0.0, "a pointer drag does not scroll");
        scene.scroll_at(start, false);
        assert!(
            scene.settle_until(|| vertical.get_value() > 0.0),
            "a wheel step scrolls the vertical axis"
        );
    });
}

#[test]
fn a_windowed_child_with_a_touch_mask_before_realize_still_realizes_and_takes_clicks() {
    on_scenario_stack(|| {
        let pair = Pair::new();
        let touch = GdkEventMask::BUTTON_PRESS
            .union(GdkEventMask::BUTTON_RELEASE)
            .union(GdkEventMask::TOUCH);
        pair.inner().set_events(touch).unwrap();
        let log = NameLog::default();
        // A gesture that is not touch-only adds GDK_TOUCH_MASK to the outer box before realize.
        let _drag = GestureDrag::new(&pair.outer()).unwrap();
        let scene = pair.open();
        assert!(pair.inner().get_realized() && pair.outer().get_realized());
        let native = pair
            .inner()
            .get_window()
            .expect("the inner box has its own window");
        assert!(native.get_events().contains(GdkEventMask::TOUCH));
        let _probe = probe(&pair.inner(), "inner", PropagationPhase::Bubble, &log);
        click_until(&scene, &pair.inner(), &log, "inner:release");
        assert_eq!(log.names(), ["inner:press", "inner:release"]);
    });
}

/// A user key controller attached after the widget's own: logs "user:<keyval>" for presses
/// and stops the first press of the stopped keyval.
fn stopping_keys(widget: &WidgetState, stopped: u32, log: &NameLog) -> EventControllerKey {
    let keys = EventControllerKey::new(widget).unwrap();
    let (sink, once) = (log.clone(), Cell::new(true));
    keys.connect_key_pressed(move |event| {
        sink.push(&format!("user:{:#x}", event.keyval));
        event.keyval == stopped && once.replace(false)
    });
    keys
}

/// Focuses a widget of an open scene, with the pointer over it.
fn focus(scene: &Scene, widget: &WidgetState) {
    scene.focus_native();
    assert!(widget.grab_focus().unwrap());
    assert!(scene.settle_until(|| widget.has_focus()));
    scene.move_to(scene.center_of(widget));
}

#[test]
fn text_view_input_method_runs_before_user_bubble_controllers_and_bindings_after_them() {
    on_scenario_stack(|| {
        let view = TextView::new_with_buffer(TextBuffer::from_text("").unwrap()).unwrap();
        view.widget()
            .set_size_request(VIEW_WIDTH, VIEW_HEIGHT)
            .unwrap();
        let scene = Scene::open(&OwnedWidget::new(view.clone()));
        focus(&scene, &view.widget());
        let log = NameLog::default();
        let _user = stopping_keys(&view.widget(), KEY_LEFT, &log);
        // gtk_text_view_key_press_event filters through the input method before chaining up
        // to GtkWidget's handler, which runs the bubble controllers and then the bindings.
        scene.key("a");
        assert!(scene.settle_until(|| view.get_buffer().text() == "a"));
        scene.key("Left");
        assert!(scene.settle_until(|| logged(&log, &format!("user:{KEY_LEFT:#x}"))));
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(
            view.get_buffer().cursor_position(),
            1,
            "a handled bubble controller skips the move-cursor binding"
        );
        scene.key("Left");
        assert!(scene.settle_until(|| view.get_buffer().cursor_position() == 0));
        assert_eq!(
            log.names(),
            [format!("user:{KEY_LEFT:#x}"), format!("user:{KEY_LEFT:#x}")],
            "the input method consumed the printable key {KEY_A:#x} first"
        );
    });
}

#[test]
fn list_box_key_bindings_run_only_when_no_user_bubble_controller_handled_the_key() {
    on_scenario_stack(|| {
        let list = ListBox::new();
        let rows: Vec<_> = ["r0", "r1"]
            .into_iter()
            .map(|name| {
                let label = Label::new(name);
                label.widget().set_size_request(-1, ROW_HEIGHT).unwrap();
                let row = list.insert(OwnedWidget::new(label), -1).unwrap();
                row.widget().set_name(Some(name)).unwrap();
                row
            })
            .collect();
        let scene = Scene::open(&OwnedWidget::new(list.clone()));
        focus(&scene, &rows[0].widget());
        let log = NameLog::default();
        let _user = stopping_keys(&list.widget(), KEY_DOWN, &log);
        let down = format!("user:{KEY_DOWN:#x}");
        scene.key("Down");
        assert!(scene.settle_until(|| logged(&log, &down)));
        scene.settle_for(QUIET_PERIOD);
        assert!(
            rows[0].widget().has_focus(),
            "the stopped Down never reaches GtkListBox's move-cursor binding"
        );
        scene.key("Down");
        assert!(
            scene.settle_until(|| rows[1].widget().has_focus()),
            "{:?}",
            log.names()
        );
        assert_eq!(log.names(), [down.clone(), down]);
    });
}
