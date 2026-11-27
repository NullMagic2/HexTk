//! Module: hex_toolkit.tests.verify_deep.d01.pointer
//! Purpose: Verify GTK 3.24 pointer event routing through nested windowed widgets under Xvfb.
//! Created: 2026-11-17
//! Architecture: A toplevel holds an outer EventBox whose vertical box carries an inner
//! EventBox and a windowless pad. XTEST clicks, wheel steps, warps and drags reach widgets
//! through gtk_main_do_event; traces assert the event, specific, after and event-after order,
//! handled returns, event masks, crossing details and insensitive stops.

use crate::deep_d01_harness::{
    PRIMARY_BUTTON, QUIET_PERIOD, Scene, named_event_box, only, stages, trace_stages, xdotool,
};
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::event_box::EventBox;
use hex_toolkit::gdk_event::{
    GdkEventMask, GdkEventPayload, GdkEventPoint, GdkEventType, GdkNotifyType, GdkScrollDirection,
};
use hex_toolkit::widget::{WidgetEventKind as K, WidgetState};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const BOX_WIDTH: i32 = 120;
const BOX_HEIGHT: i32 = 60;
/// A point well inside the inner box, in its own coordinates.
const INNER_X: i32 = 17;
const INNER_Y: i32 = 23;
/// GDK_BUTTON1_MASK in a pointer event state.
const BUTTON1_MASK: u32 = 1 << 8;
const DRAG_STEP: i32 = 9;

/// outer EventBox > vertical box > [inner EventBox, windowless pad].
struct Nest {
    outer: EventBox,
    inner: EventBox,
    pad: WidgetState,
}

impl Nest {
    fn new() -> Self {
        let outer = named_event_box("outer", -1, -1);
        let column = WidgetBox::new(BoxOrientation::Vertical, 0);
        let inner = named_event_box("inner", BOX_WIDTH, BOX_HEIGHT);
        let pad = WidgetBox::new(BoxOrientation::Vertical, 0);
        pad.widget().set_name(Some("pad")).unwrap();
        pad.widget()
            .set_size_request(BOX_WIDTH, BOX_HEIGHT)
            .unwrap();
        column.add(OwnedWidget::new(inner.clone())).unwrap();
        column.add(OwnedWidget::new(pad.clone())).unwrap();
        outer.add(&OwnedWidget::new(column)).unwrap();
        Self {
            outer,
            inner,
            pad: pad.widget().clone(),
        }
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

/// Events of one type a widget's event signal saw: target flag, coordinates and state.
#[derive(Clone, Debug)]
struct Seen {
    kind: GdkEventType,
    target: bool,
    point: Option<GdkEventPoint>,
    state: Option<u32>,
    detail: Option<u32>,
    direction: Option<GdkScrollDirection>,
}

/// Records every event a widget's generic event signal sees, never stopping one.
fn record(widget: &WidgetState) -> Rc<RefCell<Vec<Seen>>> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    widget
        .connect_event(move |event| {
            let detail = match event.event.payload() {
                GdkEventPayload::Crossing { detail, .. } => Some(*detail),
                _ => None,
            };
            sink.borrow_mut().push(Seen {
                kind: event.event.get_event_type(),
                target: event.target,
                point: event.event.get_coords(),
                state: event.event.get_state(),
                detail,
                direction: event.event.get_scroll_direction(),
            });
            false
        })
        .unwrap();
    seen
}

fn of_kind(seen: &Rc<RefCell<Vec<Seen>>>, kind: GdkEventType) -> Vec<Seen> {
    seen.borrow()
        .iter()
        .filter(|event| event.kind == kind)
        .cloned()
        .collect()
}

fn expected(parts: &[(&str, K)]) -> Vec<String> {
    parts
        .iter()
        .flat_map(|(label, kind)| stages(label, *kind))
        .collect()
}

#[test]
fn press_and_release_run_all_stages_on_each_widget_from_target_up() {
    on_scenario_stack(|| {
        let nest = Nest::new();
        let scene = Scene::open(&nest.content());
        let log = NameLog::default();
        let kinds = [K::ButtonPress, K::ButtonRelease];
        trace_stages(&nest.inner(), "inner", &kinds, &log);
        trace_stages(&nest.outer(), "outer", &kinds, &log);
        trace_stages(&scene.toplevel(), "window", &kinds, &log);
        let inner_seen = record(&nest.inner());
        let outer_seen = record(&nest.outer());
        scene.click(&nest.inner());
        let want = expected(&[
            ("inner", K::ButtonPress),
            ("outer", K::ButtonPress),
            ("window", K::ButtonPress),
            ("inner", K::ButtonRelease),
            ("outer", K::ButtonRelease),
            ("window", K::ButtonRelease),
        ]);
        assert!(
            scene.settle_until(|| log.len() >= want.len()),
            "{:?}",
            log.names()
        );
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(log.names(), want);
        // The inner window is the event window; parents see the bubbled press as non-target.
        let presses = of_kind(&inner_seen, GdkEventType::ButtonPress);
        assert_eq!(presses.len(), 1);
        assert!(presses[0].target);
        let point = presses[0].point.unwrap();
        let center = nest.inner().allocation();
        assert_eq!(
            (point.x, point.y),
            (f64::from(center.width / 2), f64::from(center.height / 2))
        );
        let bubbled = of_kind(&outer_seen, GdkEventType::ButtonPress);
        assert_eq!(bubbled.len(), 1);
        assert!(!bubbled[0].target);
        // The release reports the held button in its state, the press does not.
        let releases = of_kind(&inner_seen, GdkEventType::ButtonRelease);
        assert_eq!(releases[0].state.unwrap() & BUTTON1_MASK, BUTTON1_MASK);
        assert_eq!(presses[0].state.unwrap() & BUTTON1_MASK, 0);
    });
}

#[test]
fn true_from_the_specific_signal_stops_parents_and_after_handlers_not_event_after() {
    on_scenario_stack(|| {
        let nest = Nest::new();
        let scene = Scene::open(&nest.content());
        let log = NameLog::default();
        let kinds = [K::ButtonPress, K::ButtonRelease];
        trace_stages(&nest.inner(), "inner", &kinds, &log);
        let stopper = log.clone();
        nest.inner()
            .connect_specific_event(K::ButtonPress, move |_| {
                stopper.push("inner:stop");
                true
            })
            .unwrap();
        trace_stages(&nest.outer(), "outer", &kinds, &log);
        trace_stages(&scene.toplevel(), "window", &kinds, &log);
        scene.click(&nest.inner());
        assert!(
            scene.settle_until(|| log.names().contains(&"window:event-after".to_owned())),
            "{:?}",
            log.names()
        );
        scene.settle_for(QUIET_PERIOD);
        let mut want = vec![
            "inner:event".to_owned(),
            "inner:button-press-event".to_owned(),
            "inner:stop".to_owned(),
            "inner:event-after".to_owned(),
        ];
        want.extend(expected(&[
            ("inner", K::ButtonRelease),
            ("outer", K::ButtonRelease),
            ("window", K::ButtonRelease),
        ]));
        assert_eq!(log.names(), want);
    });
}

#[test]
fn true_from_the_event_signal_skips_the_specific_signal_and_parents() {
    on_scenario_stack(|| {
        let nest = Nest::new();
        let scene = Scene::open(&nest.content());
        let log = NameLog::default();
        let kinds = [K::ButtonPress];
        trace_stages(&nest.inner(), "inner", &kinds, &log);
        nest.inner()
            .connect_event(|event| event.event.get_event_type() == GdkEventType::ButtonPress)
            .unwrap();
        trace_stages(&nest.outer(), "outer", &kinds, &log);
        scene.click(&nest.inner());
        assert!(
            scene.settle_until(|| log.names().contains(&"inner:event-after".to_owned())),
            "{:?}",
            log.names()
        );
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(log.names(), ["inner:event", "inner:event-after"]);
    });
}

#[test]
fn a_press_on_a_windowless_child_targets_the_widget_owning_the_window() {
    on_scenario_stack(|| {
        let nest = Nest::new();
        let scene = Scene::open(&nest.content());
        let inner_seen = record(&nest.inner());
        let pad_seen = record(&nest.pad);
        let outer_seen = record(&nest.outer());
        let point = scene.point_in(&nest.pad, INNER_X, INNER_Y);
        scene.click_at(point, PRIMARY_BUTTON);
        assert!(
            scene
                .settle_until(|| { !of_kind(&outer_seen, GdkEventType::ButtonRelease).is_empty() })
        );
        scene.settle_for(QUIET_PERIOD);
        let presses = of_kind(&outer_seen, GdkEventType::ButtonPress);
        assert_eq!(presses.len(), 1);
        assert!(presses[0].target, "the outer box owns the pad's window");
        // Coordinates are relative to the outer window, which starts at the outer allocation.
        let pad = nest.pad.allocation();
        let outer = nest.outer().allocation();
        let got = presses[0].point.unwrap();
        assert_eq!(
            (got.x, got.y),
            (
                f64::from(pad.x - outer.x + INNER_X),
                f64::from(pad.y - outer.y + INNER_Y)
            )
        );
        assert!(of_kind(&pad_seen, GdkEventType::ButtonPress).is_empty());
        assert!(of_kind(&inner_seen, GdkEventType::ButtonPress).is_empty());
    });
}

#[test]
fn plain_motion_needs_the_pointer_motion_mask_and_button_motion_is_default() {
    on_scenario_stack(|| {
        let nest = Nest::new();
        let scene = Scene::open(&nest.content());
        let seen = record(&nest.inner());
        scene.move_to(scene.center_of(&nest.pad));
        scene.move_to(scene.point_in(&nest.inner(), INNER_X, INNER_Y));
        scene.move_to(scene.point_in(&nest.inner(), INNER_X + DRAG_STEP, INNER_Y));
        assert!(scene.settle_until(|| !of_kind(&seen, GdkEventType::EnterNotify).is_empty()));
        scene.settle_for(QUIET_PERIOD);
        assert!(
            of_kind(&seen, GdkEventType::MotionNotify).is_empty(),
            "no POINTER_MOTION mask, no plain motion: {:?}",
            seen.borrow()
        );
        // A drag with button 1 held is selected by the EventBox's BUTTON_MOTION mask.
        xdotool(&["mousedown", "1"]);
        scene.move_to(scene.point_in(&nest.inner(), INNER_X, INNER_Y + DRAG_STEP));
        assert!(scene.settle_until(|| !of_kind(&seen, GdkEventType::MotionNotify).is_empty()));
        scene.release(PRIMARY_BUTTON);
        let motion = of_kind(&seen, GdkEventType::MotionNotify)[0].clone();
        assert!(motion.target);
        assert_eq!(motion.state.unwrap() & BUTTON1_MASK, BUTTON1_MASK);
        let point = motion.point.unwrap();
        assert_eq!(
            (point.x, point.y),
            (f64::from(INNER_X), f64::from(INNER_Y + DRAG_STEP))
        );
    });
}

#[test]
fn set_events_pointer_motion_before_realize_delivers_plain_motion() {
    on_scenario_stack(|| {
        let nest = Nest::new();
        let events = NameLog::watch_widget(&nest.inner());
        nest.inner()
            .set_events(GdkEventMask::POINTER_MOTION)
            .unwrap();
        assert_eq!(events.names(), ["events"], "set_events notifies events");
        nest.inner()
            .set_events(GdkEventMask::POINTER_MOTION)
            .unwrap();
        assert_eq!(events.len(), 1, "an unchanged mask does not notify");
        let scene = Scene::open(&nest.content());
        assert!(
            nest.inner().set_events(GdkEventMask::SCROLL).is_err(),
            "GTK refuses set_events on a realized widget"
        );
        assert_eq!(nest.inner().get_events(), GdkEventMask::POINTER_MOTION);
        let seen = record(&nest.inner());
        scene.move_to(scene.center_of(&nest.pad));
        scene.move_to(scene.point_in(&nest.inner(), INNER_X, INNER_Y));
        scene.move_to(scene.point_in(&nest.inner(), INNER_X + DRAG_STEP, INNER_Y));
        let reached = || {
            of_kind(&seen, GdkEventType::MotionNotify)
                .iter()
                .any(|event| {
                    event
                        .point
                        .is_some_and(|p| p.x == f64::from(INNER_X + DRAG_STEP))
                })
        };
        assert!(scene.settle_until(reached), "{:?}", seen.borrow());
        let motion = of_kind(&seen, GdkEventType::MotionNotify);
        assert!(motion.iter().all(|event| event.target));
        assert!(
            motion
                .iter()
                .all(|event| event.state.unwrap() & BUTTON1_MASK == 0)
        );
    });
}

#[test]
fn scroll_reaches_the_nearest_window_that_selects_scroll() {
    on_scenario_stack(|| {
        let nest = Nest::new();
        nest.outer().set_events(GdkEventMask::SCROLL).unwrap();
        let scene = Scene::open(&nest.content());
        let inner_seen = record(&nest.inner());
        let outer_seen = record(&nest.outer());
        let log = NameLog::default();
        trace_stages(&nest.outer(), "outer", &[K::Scroll], &log);
        trace_stages(&scene.toplevel(), "window", &[K::Scroll], &log);
        let point = scene.center_of(&nest.inner());
        scene.scroll_at(point, true);
        assert!(scene.settle_until(|| !of_kind(&outer_seen, GdkEventType::Scroll).is_empty()));
        scene.scroll_at(point, false);
        assert!(scene.settle_until(|| of_kind(&outer_seen, GdkEventType::Scroll).len() == 2));
        scene.settle_for(QUIET_PERIOD);
        let scrolls = of_kind(&outer_seen, GdkEventType::Scroll);
        assert!(scrolls.iter().all(|event| event.target), "{scrolls:?}");
        assert_eq!(
            scrolls
                .iter()
                .map(|event| event.direction)
                .collect::<Vec<_>>(),
            [Some(GdkScrollDirection::Up), Some(GdkScrollDirection::Down)]
        );
        assert!(
            inner_seen
                .borrow()
                .iter()
                .all(|event| event.kind != GdkEventType::Scroll),
            "the inner box does not select scroll"
        );
        // Unhandled scrolls bubble from the outer box to the toplevel, stage by stage.
        let mut want = expected(&[("outer", K::Scroll), ("window", K::Scroll)]);
        want.extend(want.clone());
        assert_eq!(log.names(), want);
    });
}

#[test]
fn crossing_between_nested_windows_reports_inferior_and_ancestor_details() {
    on_scenario_stack(|| {
        let nest = Nest::new();
        let scene = Scene::open(&nest.content());
        scene.move_to(scene.center_of(&nest.pad));
        let log = NameLog::default();
        let crossings = [K::Enter, K::Leave];
        let inner_seen = record(&nest.inner());
        let outer_seen = record(&nest.outer());
        scene.settle_for(QUIET_PERIOD);
        inner_seen.borrow_mut().clear();
        outer_seen.borrow_mut().clear();
        crate::deep_d01_harness::trace_signal(&nest.inner(), "inner", &crossings, &log);
        crate::deep_d01_harness::trace_signal(&nest.outer(), "outer", &crossings, &log);
        scene.move_to(scene.center_of(&nest.inner()));
        assert!(scene.settle_until(|| log.len() >= 2), "{:?}", log.names());
        scene.move_to(scene.center_of(&nest.pad));
        assert!(scene.settle_until(|| log.len() >= 4), "{:?}", log.names());
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(
            log.names(),
            [
                "outer:leave-notify-event",
                "inner:enter-notify-event",
                "inner:leave-notify-event",
                "outer:enter-notify-event"
            ]
        );
        let details = |seen: &Rc<RefCell<Vec<Seen>>>| {
            seen.borrow()
                .iter()
                .map(|event| (event.kind, event.detail, event.target))
                .collect::<Vec<_>>()
        };
        let inferior = Some(GdkNotifyType::Inferior as u32);
        let ancestor = Some(GdkNotifyType::Ancestor as u32);
        assert_eq!(
            details(&outer_seen),
            [
                (GdkEventType::LeaveNotify, inferior, true),
                (GdkEventType::EnterNotify, inferior, true)
            ]
        );
        assert_eq!(
            details(&inner_seen),
            [
                (GdkEventType::EnterNotify, ancestor, true),
                (GdkEventType::LeaveNotify, ancestor, true)
            ]
        );
        // Crossing events go to their widget only; nothing bubbles to the parent.
        assert!(only(&log, "enter-notify-event").len() == 2);
    });
}

#[test]
fn an_insensitive_ancestor_swallows_presses_but_lets_scroll_bubble() {
    on_scenario_stack(|| {
        let nest = Nest::new();
        nest.inner().set_events(GdkEventMask::SCROLL).unwrap();
        let scene = Scene::open(&nest.content());
        let log = NameLog::default();
        let kinds = [K::ButtonPress, K::Scroll];
        trace_stages(&nest.inner(), "inner", &kinds, &log);
        trace_stages(&nest.outer(), "outer", &kinds, &log);
        trace_stages(&scene.toplevel(), "window", &kinds, &log);
        nest.outer().set_sensitive(false).unwrap();
        assert!(!nest.inner().is_effectively_sensitive());
        let point = scene.center_of(&nest.inner());
        scene.click_at(point, PRIMARY_BUTTON);
        scene.scroll_at(point, true);
        assert!(
            scene.settle_until(|| log.names().contains(&"window:event-after".to_owned())),
            "{:?}",
            log.names()
        );
        scene.settle_for(QUIET_PERIOD);
        // Presses stop silently at the insensitive widgets; the scroll skips them to the window.
        assert_eq!(log.names(), stages("window", K::Scroll));
        nest.outer().set_sensitive(true).unwrap();
        log.clear();
        scene.click_at(point, PRIMARY_BUTTON);
        assert!(scene.settle_until(|| log.len() >= 12), "{:?}", log.names());
        assert_eq!(
            log.names(),
            expected(&[
                ("inner", K::ButtonPress),
                ("outer", K::ButtonPress),
                ("window", K::ButtonPress)
            ])
        );
    });
}

#[test]
fn above_child_puts_the_event_box_input_window_over_its_child() {
    on_scenario_stack(|| {
        let outer = named_event_box("outer", -1, -1);
        let inner = named_event_box("inner", BOX_WIDTH, BOX_HEIGHT);
        outer.add(&OwnedWidget::new(inner.clone())).unwrap();
        outer.set_above_child(true).unwrap();
        let scene = Scene::open(&OwnedWidget::new(outer.clone()));
        let outer_seen = record(&outer.widget());
        let inner_seen = record(&inner.widget());
        let point = scene.center_of(&inner.widget());
        scene.click_at(point, PRIMARY_BUTTON);
        assert!(
            scene.settle_until(|| !of_kind(&outer_seen, GdkEventType::ButtonRelease).is_empty())
        );
        scene.settle_for(QUIET_PERIOD);
        let presses = of_kind(&outer_seen, GdkEventType::ButtonPress);
        assert_eq!(presses.len(), 1);
        assert!(
            presses[0].target,
            "the input-only window above the child gets the press"
        );
        assert!(of_kind(&inner_seen, GdkEventType::ButtonPress).is_empty());
        // Switching the policy on a realized box puts the child's window back on top.
        outer.set_above_child(false).unwrap();
        assert!(!outer.above_child());
        scene.settle_for(QUIET_PERIOD);
        scene.click_at(point, PRIMARY_BUTTON);
        assert!(scene.settle_until(|| !of_kind(&inner_seen, GdkEventType::ButtonPress).is_empty()));
        let presses = of_kind(&inner_seen, GdkEventType::ButtonPress);
        assert!(presses[0].target);
        let bubbled = of_kind(&outer_seen, GdkEventType::ButtonPress);
        assert_eq!(bubbled.len(), 2);
        assert!(!bubbled[1].target, "the press now bubbles from the child");
    });
}

#[test]
fn add_events_on_a_realized_widget_selects_motion_at_once_and_notifies() {
    on_scenario_stack(|| {
        let nest = Nest::new();
        let scene = Scene::open(&nest.content());
        let seen = record(&nest.inner());
        let events = NameLog::watch_widget(&nest.inner());
        scene
            .runtime
            .context()
            .wait_future(
                nest.inner().add_events(GdkEventMask::POINTER_MOTION),
                crate::deep_d01_harness::SETTLE_DEADLINE,
            )
            .unwrap()
            .unwrap();
        assert_eq!(events.names(), ["events"]);
        assert!(
            nest.inner()
                .get_events()
                .contains(GdkEventMask::POINTER_MOTION)
        );
        scene.move_to(scene.center_of(&nest.pad));
        scene.move_to(scene.point_in(&nest.inner(), INNER_X, INNER_Y));
        scene.move_to(scene.point_in(&nest.inner(), INNER_X + DRAG_STEP, INNER_Y));
        assert!(
            scene.settle_until(|| !of_kind(&seen, GdkEventType::MotionNotify).is_empty()),
            "{:?}",
            seen.borrow()
        );
        assert!(of_kind(&seen, GdkEventType::MotionNotify)[0].target);
    });
}
