//! Module: hex_toolkit.tests.verify_deep.d01.focus
//! Purpose: Verify GTK 3.24 keyboard focus: grab-focus, set-focus, focus events and notify
//! order, the Tab chain, keynav-failed and focus loss on hide, removal and destroy.
//! Created: 2026-11-17
//! Architecture: A toplevel holds a column of three focusable EventBoxes and one that is not.
//! The native toplevel takes X focus so focus changes deliver focus-in and focus-out events;
//! an offscreen host covers focus without toplevel focus. Traces assert GTK's order.

use crate::deep_d01_harness::{QUIET_PERIOD, Scene, named_event_box, trace_signal};
use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::event_box::EventBox;
use hex_toolkit::widget::{Button, WidgetEventKind as K, WidgetFocusDirection, WidgetState};
use hex_toolkit::widget_box::{WidgetBox, WidgetBoxChildId};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::cell::Cell;
use std::rc::Rc;

const BOX_WIDTH: i32 = 100;
const BOX_HEIGHT: i32 = 30;
const FOCUS_NOTIFIES: [&str; 2] = ["has-focus", "is-focus"];

/// column > [a, b, c focusable EventBoxes, plain unfocusable EventBox].
struct Chain {
    column: WidgetBox,
    boxes: Vec<EventBox>,
    ids: Vec<WidgetBoxChildId>,
    plain: EventBox,
}

impl Chain {
    fn new() -> Self {
        let column = WidgetBox::new(BoxOrientation::Vertical, 0);
        column.widget().set_name(Some("column")).unwrap();
        let mut boxes = Vec::new();
        let mut ids = Vec::new();
        for name in ["a", "b", "c"] {
            let event_box = named_event_box(name, BOX_WIDTH, BOX_HEIGHT);
            event_box.widget().set_can_focus(true).unwrap();
            ids.push(column.add(OwnedWidget::new(event_box.clone())).unwrap());
            boxes.push(event_box);
        }
        let plain = named_event_box("plain", BOX_WIDTH, BOX_HEIGHT);
        column.add(OwnedWidget::new(plain.clone())).unwrap();
        Self {
            column,
            boxes,
            ids,
            plain,
        }
    }

    fn get(&self, index: usize) -> WidgetState {
        self.boxes[index].widget()
    }

    /// Shows the chain with X focus on the toplevel and the focus on "a".
    fn open(&self) -> Scene {
        let scene = Scene::open(&OwnedWidget::new(self.column.clone()));
        scene.focus_native();
        assert!(self.get(0).grab_focus().unwrap());
        assert!(scene.settle_until(|| self.get(0).has_focus()));
        scene
    }
}

fn focus_name(window: &Window) -> Option<String> {
    window
        .get_focus()
        .map(|focus| focus.widget_state().get_name().to_string())
}

/// Logs set-focus (and after) as "set-focus:<name or none>" on a window.
fn trace_set_focus(window: &Window, log: &NameLog) {
    for (after, stage) in [(false, "set-focus"), (true, "set-focus-after")] {
        let sink = log.clone();
        window.connect_set_focus(after, move |request| {
            let target = request.target.as_ref().map_or("none".to_owned(), |target| {
                target.widget_state().get_name().to_string()
            });
            sink.push(&format!("{stage}:{target}"));
        });
    }
}

/// Logs "label:has-focus" and "label:is-focus" notifications of a widget.
fn trace_focus_notify(widget: &WidgetState, label: &str, log: &NameLog) {
    let sink = log.clone();
    let name = label.to_owned();
    widget.connect_notify(None, move |event| {
        if FOCUS_NOTIFIES.contains(&event.name) {
            sink.push(&format!("{name}:{}", event.name));
        }
    });
}

fn sorted(slice: &[String]) -> Vec<String> {
    let mut names = slice.to_vec();
    names.sort();
    names
}

#[test]
fn grab_focus_runs_set_focus_then_focus_out_then_focus_in_with_frozen_notifies() {
    on_scenario_stack(|| {
        let chain = Chain::new();
        let scene = chain.open();
        let (a, b) = (chain.get(0), chain.get(1));
        let log = NameLog::default();
        trace_set_focus(&scene.window, &log);
        for (widget, label) in [(&a, "a"), (&b, "b")] {
            trace_signal(widget, label, &[K::FocusIn, K::FocusOut], &log);
            trace_focus_notify(widget, label, &log);
        }
        let sink = log.clone();
        b.connect_grab_focus(false, move |_| sink.push("b:grab-focus"))
            .unwrap();
        assert!(b.grab_focus().unwrap());
        let names = log.names();
        assert_eq!(
            names[..4],
            [
                "b:grab-focus",
                "set-focus:b",
                "a:focus-out-event",
                "b:focus-in-event"
            ]
        );
        // Both widgets are frozen while the window switches; the old one thaws first.
        assert_eq!(sorted(&names[4..6]), ["a:has-focus", "a:is-focus"]);
        assert_eq!(sorted(&names[6..8]), ["b:has-focus", "b:is-focus"]);
        assert_eq!(names[8..], ["set-focus-after:b", "b:has-focus"]);
        assert!(b.has_focus() && b.is_focus() && !a.has_focus() && !a.is_focus());
        assert_eq!(focus_name(&scene.window).as_deref(), Some("b"));
        // Grabbing the focus again re-emits grab-focus and has-focus but not set-focus.
        log.clear();
        assert!(b.grab_focus().unwrap());
        assert_eq!(log.names(), ["b:grab-focus", "b:has-focus"]);
    });
}

#[test]
fn grab_focus_on_an_unfocusable_widget_changes_nothing_but_still_notifies() {
    on_scenario_stack(|| {
        let chain = Chain::new();
        let scene = chain.open();
        let plain = chain.plain.widget();
        let log = NameLog::default();
        trace_set_focus(&scene.window, &log);
        trace_focus_notify(&plain, "plain", &log);
        let sink = log.clone();
        plain
            .connect_grab_focus(false, move |_| sink.push("plain:grab-focus"))
            .unwrap();
        assert!(!plain.grab_focus().unwrap());
        assert_eq!(log.names(), ["plain:grab-focus", "plain:has-focus"]);
        assert_eq!(focus_name(&scene.window).as_deref(), Some("a"));
        // An insensitive widget returns before the signal.
        log.clear();
        let b = chain.get(1);
        trace_focus_notify(&b, "b", &log);
        b.set_sensitive(false).unwrap();
        assert!(!b.grab_focus().unwrap());
        assert!(log.names().is_empty(), "{:?}", log.names());
        assert_eq!(focus_name(&scene.window).as_deref(), Some("a"));
        // A destroyed widget refuses.
        let c = chain.get(2);
        c.destroy();
        assert!(c.grab_focus().is_err());
    });
}

#[test]
fn hiding_the_focus_widget_unsets_the_window_focus() {
    on_scenario_stack(|| {
        let chain = Chain::new();
        let scene = chain.open();
        let a = chain.get(0);
        let log = NameLog::default();
        trace_set_focus(&scene.window, &log);
        trace_signal(&a, "a", &[K::FocusOut], &log);
        a.hide().unwrap();
        assert_eq!(
            log.names(),
            [
                "set-focus:none",
                "a:focus-out-event",
                "set-focus-after:none"
            ]
        );
        assert!(scene.window.get_focus().is_none());
        assert!(!a.has_focus());
        // Showing it again does not restore the focus.
        a.show().unwrap();
        scene.settle_for(QUIET_PERIOD);
        assert!(scene.window.get_focus().is_none());
    });
}

#[test]
fn removing_the_focus_widget_from_its_parent_unsets_the_window_focus() {
    on_scenario_stack(|| {
        let chain = Chain::new();
        let scene = chain.open();
        let a = chain.get(0);
        let log = NameLog::default();
        trace_set_focus(&scene.window, &log);
        trace_signal(&a, "a", &[K::FocusOut], &log);
        chain.column.remove(chain.ids[0]).unwrap();
        assert_eq!(
            log.names(),
            [
                "set-focus:none",
                "a:focus-out-event",
                "set-focus-after:none"
            ]
        );
        assert!(scene.window.get_focus().is_none());
        assert!(!a.has_focus() && !a.get_realized());
    });
}

#[test]
fn destroying_the_focus_widget_unsets_the_window_focus() {
    on_scenario_stack(|| {
        let chain = Chain::new();
        let scene = chain.open();
        let a = chain.get(0);
        let log = NameLog::default();
        trace_set_focus(&scene.window, &log);
        let sink = log.clone();
        a.connect_specific_event(K::FocusOut, move |_| {
            sink.push("a:focus-out-event");
            false
        })
        .unwrap();
        a.destroy();
        assert_eq!(
            log.names(),
            [
                "set-focus:none",
                "a:focus-out-event",
                "set-focus-after:none"
            ]
        );
        assert!(scene.window.get_focus().is_none());
        // The window keeps working: another box takes the focus with focus events.
        assert!(chain.get(1).grab_focus().unwrap());
        assert!(chain.get(1).has_focus());
        assert_eq!(focus_name(&scene.window).as_deref(), Some("b"));
    });
}

#[test]
fn losing_and_regaining_toplevel_focus_sends_focus_events_to_the_focus_widget() {
    on_scenario_stack(|| {
        let chain = Chain::new();
        let scene = chain.open();
        let a = chain.get(0);
        let log = NameLog::default();
        trace_signal(&a, "a", &[K::FocusIn, K::FocusOut], &log);
        let window_log = NameLog::watch_widget(&scene.toplevel());
        let other = Window::with_environment(&scene.runtime.window_environment()).unwrap();
        other.widget().set_name(Some("other")).unwrap();
        other.widget().show().unwrap();
        assert!(scene.settle_until(|| other.widget().get_mapped()));
        let native = other.widget().get_window().unwrap();
        scene
            .runtime
            .context()
            .wait_future(
                native.focus(hex_toolkit::x11::X11FocusTime::current_time()),
                crate::deep_d01_harness::SETTLE_DEADLINE,
            )
            .unwrap()
            .unwrap();
        assert!(scene.settle_until(|| !scene.window.has_toplevel_focus()));
        assert!(scene.settle_until(|| log.len() == 1), "{:?}", log.names());
        assert_eq!(log.names(), ["a:focus-out-event"]);
        assert!(!a.has_focus() && a.is_focus(), "the selection survives");
        assert!(window_log.count("has-toplevel-focus") >= 1);
        scene.focus_native();
        assert!(scene.settle_until(|| log.len() == 2), "{:?}", log.names());
        assert_eq!(log.names(), ["a:focus-out-event", "a:focus-in-event"]);
        assert!(a.has_focus());
        other.widget().destroy();
    });
}

#[test]
fn tab_walks_the_focus_chain_and_wraps_and_shift_tab_walks_back() {
    on_scenario_stack(|| {
        let chain = Chain::new();
        let scene = chain.open();
        let focused = |name: &str| focus_name(&scene.window).as_deref() == Some(name);
        for name in ["b", "c", "a"] {
            scene.key("Tab");
            assert!(
                scene.settle_until(|| focused(name)),
                "Tab to {name}: {:?}",
                focus_name(&scene.window)
            );
        }
        scene.key("shift+Tab");
        assert!(
            scene.settle_until(|| focused("c")),
            "{:?}",
            focus_name(&scene.window)
        );
        // The unfocusable and insensitive boxes are skipped.
        chain.get(1).set_sensitive(false).unwrap();
        scene.key("shift+Tab");
        assert!(
            scene.settle_until(|| focused("a")),
            "{:?}",
            focus_name(&scene.window)
        );
    });
}

#[test]
fn move_focus_signal_runs_on_the_widget_then_on_its_toplevel() {
    on_scenario_stack(|| {
        let chain = Chain::new();
        let scene = chain.open();
        let log = NameLog::default();
        let sink = log.clone();
        chain
            .get(0)
            .connect_move_focus(move |request| {
                sink.push(&format!("a:move-focus:{:?}", request.direction));
            })
            .unwrap();
        let sink = log.clone();
        scene
            .toplevel()
            .connect_move_focus(move |request| {
                sink.push(&format!("window:move-focus:{:?}", request.direction));
            })
            .unwrap();
        chain
            .get(0)
            .move_focus(WidgetFocusDirection::TabForward)
            .unwrap();
        assert_eq!(
            log.names(),
            ["a:move-focus:TabForward", "window:move-focus:TabForward"]
        );
        // A widget outside a toplevel has no window to forward to.
        log.clear();
        let loose = named_event_box("loose", BOX_WIDTH, BOX_HEIGHT);
        let sink = log.clone();
        loose
            .widget()
            .connect_move_focus(move |_| sink.push("loose:move-focus"))
            .unwrap();
        loose
            .widget()
            .move_focus(WidgetFocusDirection::Down)
            .unwrap();
        assert_eq!(log.names(), ["loose:move-focus"]);
        loose.widget().destroy();
        assert!(
            loose
                .widget()
                .move_focus(WidgetFocusDirection::Down)
                .is_err()
        );
    });
}

#[test]
fn move_focus_and_child_focus_on_the_toplevel_move_the_focus_and_wrap() {
    on_scenario_stack(|| {
        let chain = Chain::new();
        let scene = chain.open();
        chain
            .get(0)
            .move_focus(WidgetFocusDirection::TabForward)
            .unwrap();
        assert_eq!(focus_name(&scene.window).as_deref(), Some("b"));
        assert!(
            scene
                .toplevel()
                .child_focus(WidgetFocusDirection::TabForward)
                .unwrap()
        );
        assert_eq!(focus_name(&scene.window).as_deref(), Some("c"));
        assert!(
            scene
                .toplevel()
                .child_focus(WidgetFocusDirection::TabForward)
                .unwrap()
        );
        assert_eq!(
            focus_name(&scene.window).as_deref(),
            Some("a"),
            "the chain wraps"
        );
    });
}

#[test]
fn keynav_failed_defaults_by_direction_and_handlers_decide() {
    on_scenario_stack(|| {
        let chain = Chain::new();
        let _scene = chain.open();
        let a = chain.get(0);
        assert!(
            !a.keynav_failed(WidgetFocusDirection::TabForward).unwrap(),
            "Tab directions are never consumed"
        );
        assert!(
            a.keynav_failed(WidgetFocusDirection::Down).unwrap(),
            "arrows ring the bell and stop"
        );
        let log = NameLog::default();
        let answer = Rc::new(Cell::new(false));
        let sink = log.clone();
        let reply = answer.clone();
        let normal = a.connect_keynav_failed(move |request| {
            sink.push(&format!("normal:{:?}", request.direction));
            reply.get()
        });
        let sink = log.clone();
        a.connect_keynav_failed_after(move |request| {
            sink.push(&format!("after:{:?}", request.direction));
            false
        });
        assert!(!a.keynav_failed(WidgetFocusDirection::TabBackward).unwrap());
        assert_eq!(log.names(), ["normal:TabBackward", "after:TabBackward"]);
        log.clear();
        answer.set(true);
        assert!(a.keynav_failed(WidgetFocusDirection::TabBackward).unwrap());
        assert_eq!(
            log.names(),
            ["normal:TabBackward"],
            "TRUE stops the emission"
        );
        // A blocked handler is skipped; a class handler returning TRUE ends the emission
        // before the after handlers, as with g_signal_accumulator_true_handled.
        log.clear();
        assert!(a.set_keynav_failed_handler_blocked(normal, true));
        assert!(a.keynav_failed(WidgetFocusDirection::Left).unwrap());
        assert!(log.names().is_empty(), "{:?}", log.names());
        assert!(!a.keynav_failed(WidgetFocusDirection::TabForward).unwrap());
        assert_eq!(log.names(), ["after:TabForward"]);
    });
}

#[test]
fn set_focus_rejects_foreign_unfocusable_and_destroyed_widgets() {
    on_scenario_stack(|| {
        let chain = Chain::new();
        let scene = chain.open();
        let log = NameLog::default();
        trace_set_focus(&scene.window, &log);
        let stranger = named_event_box("stranger", BOX_WIDTH, BOX_HEIGHT);
        stranger.widget().set_can_focus(true).unwrap();
        assert!(
            scene
                .window
                .set_focus(Some(&OwnedWidget::new(stranger.clone())))
                .is_err()
        );
        assert!(
            scene
                .window
                .set_focus(Some(&OwnedWidget::new(chain.plain.clone())))
                .is_err()
        );
        assert!(log.names().is_empty());
        assert_eq!(focus_name(&scene.window).as_deref(), Some("a"));
        scene
            .window
            .set_focus(Some(&OwnedWidget::new(chain.boxes[2].clone())))
            .unwrap();
        assert_eq!(focus_name(&scene.window).as_deref(), Some("c"));
        scene.window.set_focus(None).unwrap();
        assert!(scene.window.get_focus().is_none());
        assert!(!chain.get(2).has_focus());
        assert_eq!(
            log.names(),
            [
                "set-focus:c",
                "set-focus-after:c",
                "set-focus:none",
                "set-focus-after:none"
            ]
        );
    });
}

#[test]
fn without_toplevel_focus_grab_focus_selects_without_focus_events() {
    on_scenario_stack(|| {
        let event_box = named_event_box("solo", BOX_WIDTH, BOX_HEIGHT);
        let widget = event_box.widget();
        widget.set_can_focus(true).unwrap();
        let log = NameLog::default();
        trace_signal(&widget, "solo", &[K::FocusIn, K::FocusOut], &log);
        trace_focus_notify(&widget, "solo", &log);
        let object = OwnedWidget::new(event_box.clone());
        let host = OffscreenHost::new();
        host.map(&object);
        assert!(widget.grab_focus().unwrap());
        assert!(widget.is_focus(), "the offscreen window selects it");
        assert!(!widget.has_focus(), "no toplevel focus, no keyboard focus");
        assert_eq!(log.count("solo:focus-in-event"), 0);
        assert_eq!(log.count("solo:is-focus"), 1);
        host.unmap_and_destroy(&object);
    });
}

#[test]
fn focus_on_click_decides_whether_a_clicked_button_takes_the_focus() {
    on_scenario_stack(|| {
        let column = WidgetBox::new(BoxOrientation::Vertical, 0);
        let first = named_event_box("first", BOX_WIDTH, BOX_HEIGHT);
        first.widget().set_can_focus(true).unwrap();
        let button = Button::new("press");
        button.widget().set_name(Some("button")).unwrap();
        column.add(OwnedWidget::new(first.clone())).unwrap();
        column.add(OwnedWidget::new(button.clone())).unwrap();
        let scene = Scene::open(&OwnedWidget::new(column));
        scene.focus_native();
        let widget = button.widget().clone();
        assert!(widget.focus_on_click(), "GTK default");
        let notes = NameLog::watch_widget(&widget);
        widget.set_focus_on_click(false).unwrap();
        widget.set_focus_on_click(false).unwrap();
        assert_eq!(notes.count("focus-on-click"), 1);
        assert!(first.widget().grab_focus().unwrap());
        let clicks = Rc::new(Cell::new(0));
        let count = clicks.clone();
        button
            .connect_clicked(move |_| count.set(count.get() + 1))
            .unwrap();
        scene.click(&widget);
        assert!(scene.settle_until(|| clicks.get() == 1));
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(focus_name(&scene.window).as_deref(), Some("first"));
        widget.set_focus_on_click(true).unwrap();
        scene.click(&widget);
        assert!(scene.settle_until(|| clicks.get() == 2));
        assert!(scene.settle_until(|| widget.has_focus()));
        assert_eq!(focus_name(&scene.window).as_deref(), Some("button"));
    });
}

#[test]
fn keys_make_focus_visible_and_has_visible_focus_follows_it() {
    on_scenario_stack(|| {
        let chain = Chain::new();
        let scene = chain.open();
        let a = chain.get(0);
        scene.window.set_focus_visible(false).unwrap();
        assert!(a.has_focus());
        assert!(!a.has_visible_focus().unwrap());
        let notes = NameLog::watch_widget(&scene.toplevel());
        scene.key("x");
        assert!(scene.settle_until(|| scene.window.get_focus_visible()));
        assert!(a.has_visible_focus().unwrap());
        assert_eq!(notes.count("focus-visible"), 1);
        assert!(
            !chain.get(1).has_visible_focus().unwrap(),
            "only the focus widget"
        );
    });
}
