//! Module: hex_toolkit.tests.verify_deep.d01.grabs
//! Purpose: Verify GTK 3.24 toolkit grabs: grab_add/grab_remove, grab-notify on shadowed
//! widgets, event redirection to the grab widget, device grabs, shadow queries and
//! grab-broken delivery.
//! Created: 2026-11-17
//! Architecture: A toplevel holds an outer EventBox whose column carries an inner EventBox and
//! a sibling EventBox. XTEST clicks on the sibling show where gtk_main_do_event routes input
//! while a grab is active; a grab-broken event built from a real press window is dispatched
//! through the runtime as GDK would queue it.

use crate::deep_d01_harness::{QUIET_PERIOD, Scene, named_event_box, trace_signal};
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::event_box::EventBox;
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType, GdkEventWindow};
use hex_toolkit::widget::{WidgetEventKind as K, WidgetState};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window_group::{device_grab_add, device_grab_remove, grab_get_current};
use std::cell::RefCell;
use std::rc::Rc;

const BOX_WIDTH: i32 = 110;
const BOX_HEIGHT: i32 = 50;

/// outer EventBox > column > [inner, sibling EventBoxes].
struct Grabs {
    outer: EventBox,
    inner: EventBox,
    sibling: EventBox,
}

impl Grabs {
    fn new() -> Self {
        let outer = named_event_box("outer", -1, -1);
        let column = WidgetBox::new(BoxOrientation::Vertical, 0);
        let inner = named_event_box("inner", BOX_WIDTH, BOX_HEIGHT);
        let sibling = named_event_box("sibling", BOX_WIDTH, BOX_HEIGHT);
        column.add(OwnedWidget::new(inner.clone())).unwrap();
        column.add(OwnedWidget::new(sibling.clone())).unwrap();
        outer.add(&OwnedWidget::new(column)).unwrap();
        Self {
            outer,
            inner,
            sibling,
        }
    }

    fn open(&self) -> Scene {
        Scene::open(&OwnedWidget::new(self.outer.clone()))
    }

    fn inner(&self) -> WidgetState {
        self.inner.widget()
    }

    fn sibling(&self) -> WidgetState {
        self.sibling.widget()
    }

    fn outer(&self) -> WidgetState {
        self.outer.widget()
    }
}

/// Logs "label:grab-notify:<was_shadowed>" for each widget.
fn trace_grab_notify(widgets: &[(&WidgetState, &str)], log: &NameLog) {
    for (widget, label) in widgets {
        let sink = log.clone();
        let name = label.to_string();
        widget
            .connect_grab_notify(false, move |request| {
                sink.push(&format!("{name}:grab-notify:{}", request.was_shadowed));
            })
            .unwrap();
    }
}

/// Records whether each button press a widget's signal sees targets it.
fn press_targets(widget: &WidgetState) -> Rc<RefCell<Vec<bool>>> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    widget
        .connect_specific_event(K::ButtonPress, move |event| {
            sink.borrow_mut().push(event.target);
            false
        })
        .unwrap();
    seen
}

fn current_grab_name(scene: &Scene) -> Option<String> {
    grab_get_current(&scene.runtime.window_environment())
        .map(|grab| grab.widget_state().get_name().to_string())
}

#[test]
fn grab_add_notifies_shadowed_widgets_innermost_first_and_grab_remove_reverses() {
    on_scenario_stack(|| {
        let grabs = Grabs::new();
        let scene = grabs.open();
        let log = NameLog::default();
        let toplevel = scene.toplevel();
        trace_grab_notify(
            &[
                (&grabs.inner(), "inner"),
                (&grabs.sibling(), "sibling"),
                (&grabs.outer(), "outer"),
                (&toplevel, "window"),
            ],
            &log,
        );
        assert!(!grabs.inner().has_grab().unwrap());
        assert!(grabs.inner().grab_add().unwrap());
        assert!(grabs.inner().has_grab().unwrap());
        assert_eq!(current_grab_name(&scene).as_deref(), Some("inner"));
        assert_eq!(
            log.names(),
            [
                "sibling:grab-notify:false",
                "outer:grab-notify:false",
                "window:grab-notify:false"
            ]
        );
        assert!(
            !grabs.inner().grab_add().unwrap(),
            "a second grab_add is a no-op"
        );
        log.clear();
        assert!(grabs.inner().grab_remove().unwrap());
        assert!(!grabs.inner().has_grab().unwrap());
        assert!(current_grab_name(&scene).is_none());
        assert_eq!(
            log.names(),
            [
                "sibling:grab-notify:true",
                "outer:grab-notify:true",
                "window:grab-notify:true"
            ]
        );
        assert!(
            !grabs.inner().grab_remove().unwrap(),
            "nothing left to remove"
        );
    });
}

#[test]
fn nested_grabs_stack_and_shadow_the_earlier_grab_widget() {
    on_scenario_stack(|| {
        let grabs = Grabs::new();
        let scene = grabs.open();
        let log = NameLog::default();
        trace_grab_notify(
            &[(&grabs.inner(), "inner"), (&grabs.sibling(), "sibling")],
            &log,
        );
        assert!(grabs.inner().grab_add().unwrap());
        log.clear();
        assert!(grabs.sibling().grab_add().unwrap());
        assert_eq!(current_grab_name(&scene).as_deref(), Some("sibling"));
        // The old grab widget becomes shadowed, the new one stops being shadowed.
        assert_eq!(
            log.names(),
            ["inner:grab-notify:false", "sibling:grab-notify:true"]
        );
        log.clear();
        assert!(grabs.sibling().grab_remove().unwrap());
        assert_eq!(current_grab_name(&scene).as_deref(), Some("inner"));
        assert_eq!(
            log.names(),
            ["inner:grab-notify:true", "sibling:grab-notify:false"]
        );
        assert!(grabs.inner().grab_remove().unwrap());
        assert!(current_grab_name(&scene).is_none());
    });
}

#[test]
fn clicks_outside_the_grab_widget_are_delivered_to_it_and_bubble_from_it() {
    on_scenario_stack(|| {
        let grabs = Grabs::new();
        let scene = grabs.open();
        let inner_seen = press_targets(&grabs.inner());
        let sibling_seen = press_targets(&grabs.sibling());
        let outer_seen = press_targets(&grabs.outer());
        assert!(grabs.inner().grab_add().unwrap());
        scene.click(&grabs.sibling());
        assert!(scene.settle_until(|| !outer_seen.borrow().is_empty()));
        scene.settle_for(QUIET_PERIOD);
        assert!(sibling_seen.borrow().is_empty(), "the sibling is shadowed");
        assert_eq!(
            *inner_seen.borrow(),
            [false],
            "the grab widget is not the event window"
        );
        assert_eq!(*outer_seen.borrow(), [false]);
        // Inside the grab widget, its own window is the target.
        scene.click(&grabs.inner());
        assert!(scene.settle_until(|| inner_seen.borrow().len() == 2));
        assert_eq!(inner_seen.borrow()[1], true);
        // Without the grab the sibling gets its clicks again.
        assert!(grabs.inner().grab_remove().unwrap());
        scene.click(&grabs.sibling());
        assert!(scene.settle_until(|| sibling_seen.borrow().len() == 1));
        assert_eq!(*sibling_seen.borrow(), [true]);
        assert_eq!(inner_seen.borrow().len(), 2);
    });
}

#[test]
fn shadow_queries_follow_the_grab_and_unrealized_widgets_count_as_shadowed() {
    on_scenario_stack(|| {
        let grabs = Grabs::new();
        let scene = grabs.open();
        let pointer = scene.pointer();
        let environment = scene.runtime.window_environment();
        let shadowed =
            |widget: &WidgetState| widget.device_is_shadowed(&pointer, &environment).unwrap();
        assert!(!shadowed(&grabs.inner()) && !shadowed(&grabs.sibling()));
        assert!(!grabs.sibling().event_is_shadowed(None).unwrap());
        assert!(grabs.inner().grab_add().unwrap());
        assert!(!shadowed(&grabs.inner()));
        assert!(shadowed(&grabs.sibling()));
        assert!(shadowed(&grabs.outer()), "ancestors are outside the grab");
        assert!(grabs.sibling().event_is_shadowed(None).unwrap());
        assert!(grabs.inner().grab_remove().unwrap());
        assert!(!shadowed(&grabs.sibling()));
        let loose = named_event_box("loose", BOX_WIDTH, BOX_HEIGHT);
        assert!(
            shadowed(&loose.widget()),
            "gtk_widget_device_is_shadowed: unrealized"
        );
        loose.widget().destroy();
        assert!(
            loose
                .widget()
                .device_is_shadowed(&pointer, &environment)
                .is_err()
        );
    });
}

#[test]
fn destroying_the_grab_widget_drops_the_grab_and_unshadows_the_rest() {
    on_scenario_stack(|| {
        let grabs = Grabs::new();
        let scene = grabs.open();
        let log = NameLog::default();
        trace_grab_notify(&[(&grabs.sibling(), "sibling")], &log);
        let sibling_seen = press_targets(&grabs.sibling());
        assert!(grabs.inner().grab_add().unwrap());
        log.clear();
        grabs.inner().destroy();
        assert!(current_grab_name(&scene).is_none());
        assert_eq!(log.names(), ["sibling:grab-notify:true"]);
        scene.click(&grabs.sibling());
        assert!(scene.settle_until(|| sibling_seen.borrow().len() == 1));
        assert_eq!(*sibling_seen.borrow(), [true]);
    });
}

#[test]
fn grab_add_refuses_insensitive_and_destroyed_widgets() {
    on_scenario_stack(|| {
        let grabs = Grabs::new();
        let scene = grabs.open();
        grabs.sibling().set_sensitive(false).unwrap();
        assert!(!grabs.sibling().grab_add().unwrap());
        assert!(current_grab_name(&scene).is_none());
        grabs.inner().destroy();
        assert!(grabs.inner().grab_add().is_err());
        assert!(!grabs.inner().grab_remove().unwrap());
        // A widget outside any window group has nowhere to grab.
        let loose = named_event_box("loose", BOX_WIDTH, BOX_HEIGHT);
        assert!(loose.widget().grab_add().is_err());
    });
}

#[test]
fn a_device_grab_routes_that_device_to_the_grab_widget_without_has_grab() {
    on_scenario_stack(|| {
        let grabs = Grabs::new();
        let scene = grabs.open();
        let pointer = scene.pointer();
        let log = NameLog::default();
        trace_grab_notify(&[(&grabs.sibling(), "sibling")], &log);
        let inner_seen = press_targets(&grabs.inner());
        let sibling_seen = press_targets(&grabs.sibling());
        let object = OwnedWidget::new(grabs.inner.clone());
        assert!(device_grab_add(&object, &pointer, true).unwrap());
        assert!(
            !grabs.inner().has_grab().unwrap(),
            "device grabs are not gtk_grab_add"
        );
        assert!(current_grab_name(&scene).is_none());
        let group = scene.runtime.window_environment().default_group();
        assert_eq!(
            group
                .get_current_device_grab(&pointer)
                .map(|grab| grab.widget_state().get_name().to_string())
                .as_deref(),
            Some("inner")
        );
        assert_eq!(log.names(), ["sibling:grab-notify:false"]);
        scene.click(&grabs.sibling());
        assert!(scene.settle_until(|| inner_seen.borrow().len() == 1));
        scene.settle_for(QUIET_PERIOD);
        assert!(sibling_seen.borrow().is_empty());
        assert!(device_grab_remove(&grabs.inner(), &pointer).unwrap());
        assert_eq!(
            log.names(),
            ["sibling:grab-notify:false", "sibling:grab-notify:true"]
        );
        scene.click(&grabs.sibling());
        assert!(scene.settle_until(|| sibling_seen.borrow().len() == 1));
        assert!(!device_grab_remove(&grabs.inner(), &pointer).unwrap());
    });
}

#[test]
fn a_grab_broken_event_reaches_its_window_widget_without_bubbling() {
    on_scenario_stack(|| {
        let grabs = Grabs::new();
        let scene = grabs.open();
        let press = Rc::new(RefCell::new(None));
        let sink = press.clone();
        grabs
            .inner()
            .connect_specific_event(K::ButtonPress, move |event| {
                sink.borrow_mut().replace(event.event.clone());
                false
            })
            .unwrap();
        scene.click(&grabs.inner());
        assert!(scene.settle_until(|| press.borrow().is_some()));
        let press = press.borrow().clone().unwrap();
        let mut broken = GdkEvent::new(GdkEventType::GrabBroken);
        broken
            .set_payload(GdkEventPayload::GrabBroken {
                keyboard: false,
                implicit: true,
                grab_window: None,
            })
            .unwrap();
        let window = GdkEventWindow::new(
            press.get_window().unwrap(),
            press.get_screen().unwrap(),
            Some(scene.pointer()),
            scene.seat().get_keyboard(),
            0,
        )
        .unwrap();
        broken.set_window(Some(window)).unwrap();
        let log = NameLog::default();
        let targets = Rc::new(RefCell::new(Vec::new()));
        let sink = targets.clone();
        grabs
            .inner()
            .connect_specific_event(K::GrabBroken, move |event| {
                sink.borrow_mut().push(event.target);
                false
            })
            .unwrap();
        trace_signal(&grabs.inner(), "inner", &[K::GrabBroken], &log);
        trace_signal(&grabs.outer(), "outer", &[K::GrabBroken], &log);
        let handled = scene.events().main_do_event(&broken).unwrap();
        assert!(!handled, "the default class handler does not handle it");
        assert_eq!(log.names(), ["inner:grab-broken-event"]);
        assert_eq!(*targets.borrow(), [true]);
        let widget = scene.events().get_event_widget(&broken).unwrap();
        assert_eq!(&*widget.get_name(), "inner");
    });
}
