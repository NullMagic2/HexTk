//! Module: hex_toolkit.tests.verify_deep.d01.reentrancy
//! Purpose: Verify GTK 3.24 re-entrant event handlers: destroying, hiding or removing the
//! target, disconnecting or connecting handlers, starting a grab or destroying the toplevel
//! during a press, and delete-event return values.
//! Created: 2026-11-17
//! Architecture: A toplevel holds an outer EventBox whose column carries an inner EventBox and a
//! sibling. Real XTEST presses start each emission; delete events are dispatched through the
//! runtime as GDK queues them. Traces assert which later stages and parents still run.

use crate::deep_d01_harness::{QUIET_PERIOD, Scene, named_event_box, stages, trace_stages};
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::event_box::EventBox;
use hex_toolkit::gdk_event::{GdkEvent, GdkEventType};
use hex_toolkit::gesture::GestureMultiPress;
use hex_toolkit::signal::HandlerId;
use hex_toolkit::widget::{WidgetEventKind as K, WidgetState};
use hex_toolkit::widget_box::{WidgetBox, WidgetBoxChildId};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const BOX_WIDTH: i32 = 110;
const BOX_HEIGHT: i32 = 50;

/// outer EventBox > column > [inner, sibling EventBoxes].
struct Nest {
    outer: EventBox,
    column: WidgetBox,
    inner: EventBox,
    inner_id: WidgetBoxChildId,
    sibling: EventBox,
}

impl Nest {
    fn new() -> Self {
        let outer = named_event_box("outer", -1, -1);
        let column = WidgetBox::new(BoxOrientation::Vertical, 0);
        let inner = named_event_box("inner", BOX_WIDTH, BOX_HEIGHT);
        let sibling = named_event_box("sibling", BOX_WIDTH, BOX_HEIGHT);
        let inner_id = column.add(OwnedWidget::new(inner.clone())).unwrap();
        column.add(OwnedWidget::new(sibling.clone())).unwrap();
        outer.add(&OwnedWidget::new(column.clone())).unwrap();
        Self {
            outer,
            column,
            inner,
            inner_id,
            sibling,
        }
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

/// A press handler on the widget that logs "label:<tag>" and runs the action once.
fn on_press(widget: &WidgetState, tag: &str, log: &NameLog, action: impl Fn() + 'static) {
    let sink = log.clone();
    let tag = tag.to_owned();
    widget
        .connect_specific_event(K::ButtonPress, move |_| {
            sink.push(&tag);
            action();
            false
        })
        .unwrap();
}

#[test]
fn destroying_the_target_in_a_press_handler_skips_later_handlers_event_after_and_parents() {
    on_scenario_stack(|| {
        let nest = Nest::new();
        let scene = nest.open();
        let log = NameLog::default();
        trace_stages(&nest.outer(), "outer", &[K::ButtonPress], &log);
        let sink = log.clone();
        nest.inner()
            .connect_event_after(move |event| {
                if event.event.get_event_type() == GdkEventType::ButtonPress {
                    sink.push("inner:event-after");
                }
            })
            .unwrap();
        let target = nest.inner();
        on_press(&nest.inner(), "inner:destroying", &log, move || {
            target.destroy()
        });
        on_press(&nest.inner(), "inner:second-handler", &log, || {});
        scene.click(&nest.inner());
        assert!(scene.settle_until(|| log.len() >= 1));
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(log.names(), ["inner:destroying"]);
        assert!(nest.inner().is_destroyed());
        // The area now belongs to the outer window.
        let point = scene.point_in(&nest.outer(), 2, 2);
        scene.click_at(point, 1);
        assert!(scene.settle_until(|| log.len() == 5), "{:?}", log.names());
        assert_eq!(log.names()[1..], stages("outer", K::ButtonPress));
    });
}

#[test]
fn hiding_the_target_in_a_press_handler_still_runs_event_after_and_the_parents() {
    on_scenario_stack(|| {
        let nest = Nest::new();
        let scene = nest.open();
        let log = NameLog::default();
        let target = nest.inner();
        on_press(&nest.inner(), "inner:hiding", &log, move || {
            target.hide().unwrap()
        });
        trace_stages(&nest.inner(), "inner", &[K::ButtonPress], &log);
        trace_stages(&nest.outer(), "outer", &[K::ButtonPress], &log);
        scene.click(&nest.inner());
        assert!(
            scene.settle_until(|| log.names().contains(&"outer:event-after".to_owned())),
            "{:?}",
            log.names()
        );
        scene.settle_for(QUIET_PERIOD);
        let mut want = vec!["inner:event".to_owned(), "inner:hiding".to_owned()];
        want.extend(stages("inner", K::ButtonPress)[1..].iter().cloned());
        want.extend(stages("outer", K::ButtonPress));
        assert_eq!(log.names(), want);
        assert!(!nest.inner().get_mapped() && nest.inner().get_realized());
    });
}

#[test]
fn removing_the_target_from_its_parent_in_a_press_handler_ends_propagation() {
    on_scenario_stack(|| {
        let nest = Nest::new();
        let scene = nest.open();
        let log = NameLog::default();
        let column = nest.column.clone();
        let id = nest.inner_id;
        on_press(&nest.inner(), "inner:removing", &log, move || {
            column.remove(id).unwrap();
        });
        let sink = log.clone();
        nest.inner()
            .connect_event_after(move |event| {
                if event.event.get_event_type() == GdkEventType::ButtonPress {
                    sink.push("inner:event-after");
                }
            })
            .unwrap();
        trace_stages(&nest.outer(), "outer", &[K::ButtonPress], &log);
        scene.click(&nest.inner());
        assert!(scene.settle_until(|| log.len() >= 1));
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(log.names(), ["inner:removing"]);
        assert!(!nest.inner().get_realized() && !nest.inner().is_destroyed());
        assert!(nest.inner().container_parent().is_none());
    });
}

#[test]
fn a_handler_that_disconnects_itself_runs_once_and_later_handlers_still_run() {
    on_scenario_stack(|| {
        let nest = Nest::new();
        let scene = nest.open();
        let log = NameLog::default();
        let slot: Rc<Cell<Option<HandlerId>>> = Rc::new(Cell::new(None));
        let own = slot.clone();
        let sink = log.clone();
        let widget = nest.inner();
        let id = nest
            .inner()
            .connect_specific_event(K::ButtonPress, move |_| {
                sink.push("once");
                assert!(widget.disconnect_event(own.get().unwrap()));
                false
            })
            .unwrap();
        slot.set(Some(id));
        on_press(&nest.inner(), "always", &log, || {});
        scene.click(&nest.inner());
        assert!(scene.settle_until(|| log.len() == 2));
        scene.click(&nest.inner());
        assert!(scene.settle_until(|| log.len() == 3));
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(log.names(), ["once", "always", "always"]);
        assert!(!nest.inner().disconnect_event(id), "already disconnected");
    });
}

#[test]
fn a_handler_connected_during_emission_first_runs_on_the_next_event() {
    on_scenario_stack(|| {
        let nest = Nest::new();
        let scene = nest.open();
        let log = NameLog::default();
        let added = Rc::new(Cell::new(false));
        let widget = nest.inner();
        let sink = log.clone();
        let flag = added.clone();
        nest.inner()
            .connect_specific_event(K::ButtonPress, move |_| {
                sink.push("first");
                if !flag.replace(true) {
                    let late = sink.clone();
                    widget
                        .connect_specific_event(K::ButtonPress, move |_| {
                            late.push("late");
                            false
                        })
                        .unwrap();
                }
                false
            })
            .unwrap();
        scene.click(&nest.inner());
        assert!(scene.settle_until(|| log.len() == 1));
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(log.names(), ["first"]);
        scene.click(&nest.inner());
        assert!(scene.settle_until(|| log.len() == 3));
        assert_eq!(log.names(), ["first", "first", "late"]);
    });
}

#[test]
fn a_grab_started_in_a_press_handler_redirects_the_release() {
    on_scenario_stack(|| {
        let nest = Nest::new();
        let scene = nest.open();
        let log = NameLog::default();
        let grabber = nest.inner();
        let sibling = nest.sibling.widget();
        on_press(&sibling, "sibling:press", &log, move || {
            assert!(grabber.grab_add().unwrap());
        });
        let sink = log.clone();
        sibling
            .connect_grab_notify(false, move |request| {
                sink.push(&format!("sibling:grab-notify:{}", request.was_shadowed));
            })
            .unwrap();
        for (widget, label) in [(nest.inner(), "inner"), (sibling.clone(), "sibling")] {
            let sink = log.clone();
            widget
                .connect_specific_event(K::ButtonRelease, move |event| {
                    sink.push(&format!("{label}:release:{}", event.target));
                    false
                })
                .unwrap();
        }
        scene.click(&sibling);
        assert!(
            scene.settle_until(|| log.names().iter().any(|name| name.contains("release"))),
            "{:?}",
            log.names()
        );
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(
            log.names(),
            [
                "sibling:press",
                "sibling:grab-notify:false",
                "inner:release:false"
            ]
        );
        assert!(nest.inner().grab_remove().unwrap());
    });
}

#[test]
fn destroying_the_toplevel_in_a_press_handler_is_safe() {
    on_scenario_stack(|| {
        let nest = Nest::new();
        let scene = nest.open();
        let log = NameLog::default();
        let toplevel = scene.toplevel();
        on_press(&nest.inner(), "inner:destroying-window", &log, move || {
            toplevel.destroy();
        });
        trace_stages(&nest.outer(), "outer", &[K::ButtonPress], &log);
        let sink = log.clone();
        nest.inner()
            .connect_event_after(move |event| {
                if event.event.get_event_type() == GdkEventType::ButtonPress {
                    sink.push("inner:event-after");
                }
            })
            .unwrap();
        scene.click(&nest.inner());
        assert!(scene.settle_until(|| log.len() >= 1));
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(log.names(), ["inner:destroying-window"]);
        assert!(scene.toplevel().is_destroyed());
        assert!(
            nest.outer().is_destroyed(),
            "the toplevel destroys its child"
        );
        assert!(nest.inner().is_destroyed(), "and the child's descendants");
    });
}

#[test]
fn destroying_the_widget_from_a_gesture_signal_is_safe() {
    on_scenario_stack(|| {
        let nest = Nest::new();
        let scene = nest.open();
        let gesture = GestureMultiPress::new(&nest.inner()).unwrap();
        let log = NameLog::default();
        let widget = nest.inner();
        let sink = log.clone();
        gesture.connect_pressed(move |_| {
            sink.push("pressed");
            widget.destroy();
        });
        let sink = log.clone();
        gesture.connect_released(move |_| sink.push("released"));
        let sink = log.clone();
        nest.inner()
            .connect_event_after(move |event| {
                if event.event.get_event_type() == GdkEventType::ButtonPress {
                    sink.push("inner:event-after");
                }
            })
            .unwrap();
        scene.click(&nest.inner());
        assert!(scene.settle_until(|| log.len() >= 1));
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(log.names(), ["pressed"]);
        // GTK's dispose detaches the gesture without a reset (gtk-k13 probe): no widget, no
        // cancel or end, and its sequence stays as it was.
        assert!(gesture.controller().get_widget().is_none());
        assert!(nest.inner().is_destroyed());
    });
}

/// A delete event for the toplevel's own window, as the window manager would request it.
fn delete_event(scene: &Scene) -> GdkEvent {
    let mut event = GdkEvent::new(GdkEventType::Delete);
    event
        .set_window(Some(scene.event_window(&scene.toplevel())))
        .unwrap();
    event
}

#[test]
fn delete_event_true_keeps_the_window_and_false_destroys_it() {
    on_scenario_stack(|| {
        let nest = Nest::new();
        let scene = nest.open();
        let log = NameLog::default();
        let keep = Rc::new(Cell::new(true));
        let answer = keep.clone();
        let sink = log.clone();
        scene
            .toplevel()
            .connect_specific_event(K::Delete, move |_| {
                sink.push("delete-event");
                answer.get()
            })
            .unwrap();
        let handled = scene.events().main_do_event(&delete_event(&scene)).unwrap();
        assert!(handled);
        assert!(!scene.toplevel().is_destroyed());
        assert_eq!(log.count("delete-event"), 1);
        keep.set(false);
        let handled = scene.events().main_do_event(&delete_event(&scene)).unwrap();
        assert!(!handled);
        assert!(
            scene.toplevel().is_destroyed(),
            "an unhandled delete destroys"
        );
        assert_eq!(log.count("delete-event"), 2);
    });
}

#[test]
fn a_delete_handler_that_hides_the_window_with_hide_on_delete_keeps_it() {
    on_scenario_stack(|| {
        let nest = Nest::new();
        let scene = nest.open();
        let toplevel = scene.toplevel();
        scene
            .toplevel()
            .connect_specific_event(K::Delete, move |_| toplevel.hide_on_delete().unwrap())
            .unwrap();
        let handled = scene.events().main_do_event(&delete_event(&scene)).unwrap();
        assert!(handled);
        assert!(!scene.toplevel().is_destroyed());
        assert!(!scene.toplevel().is_visible());
        assert!(scene.settle_until(|| !scene.toplevel().get_mapped()));
    });
}

#[test]
fn destroying_an_event_box_destroys_its_descendants_shown_or_not() {
    on_scenario_stack(|| {
        let nest = Nest::new();
        let scene = nest.open();
        let realized = nest.inner().get_realized();
        assert!(realized);
        nest.outer().destroy();
        assert!(nest.column.widget().is_destroyed() && nest.inner().is_destroyed());
        assert!(!nest.inner().get_realized() && !nest.inner().get_mapped());
        assert!(nest.outer.child().is_none());
        assert!(
            !scene.toplevel().is_destroyed(),
            "the window survives its child"
        );
        // An unparented box behaves the same.
        let loose = Nest::new();
        loose.outer().destroy();
        assert!(loose.column.widget().is_destroyed() && loose.inner().is_destroyed());
    });
}
