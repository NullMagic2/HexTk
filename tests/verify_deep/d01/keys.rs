//! Module: hex_toolkit.tests.verify_deep.d01.keys
//! Purpose: Verify GTK 3.24 key routing: Window first, then mnemonics and accelerators, the
//! focus chain and the Window's own bindings, with snoopers and key controllers.
//! Created: 2026-11-17
//! Architecture: The toplevel holds an outer EventBox whose column carries two focusable inner
//! EventBoxes and a Button. The native toplevel takes X focus and XTEST types into it; traces
//! assert the stage order on the Window, the focus widget and its parents.

use crate::deep_d01_harness::{QUIET_PERIOD, Scene, named_event_box, stages, trace_stages};
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::accelerator::{AcceleratorClosure, AcceleratorFlags, AcceleratorGroup};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::event_box::EventBox;
use hex_toolkit::event_controller::EventControllerKey;
use hex_toolkit::gdk_event::{GdkEventPayload, GdkEventType};
use hex_toolkit::widget::{Button, WidgetEventKind as K, WidgetState};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const BOX_WIDTH: i32 = 100;
const BOX_HEIGHT: i32 = 40;
const KEY_A: u32 = 0x61;
const KEY_M: u32 = 0x6d;
const KEY_K: u32 = 0x6b;
/// GDK_MOD1_MASK, the default mnemonic modifier (Alt).
const ALT_MASK: u32 = 1 << 3;

/// outer EventBox > column > [first, second focusable EventBoxes, a Button].
struct Keys {
    outer: EventBox,
    first: EventBox,
    second: EventBox,
    button: Button,
}

impl Keys {
    fn new() -> Self {
        let outer = named_event_box("outer", -1, -1);
        let column = WidgetBox::new(BoxOrientation::Vertical, 0);
        let first = named_event_box("first", BOX_WIDTH, BOX_HEIGHT);
        let second = named_event_box("second", BOX_WIDTH, BOX_HEIGHT);
        first.widget().set_can_focus(true).unwrap();
        second.widget().set_can_focus(true).unwrap();
        let button = Button::new("button");
        button.widget().set_name(Some("button")).unwrap();
        column.add(OwnedWidget::new(first.clone())).unwrap();
        column.add(OwnedWidget::new(second.clone())).unwrap();
        column.add(OwnedWidget::new(button.clone())).unwrap();
        outer.add(&OwnedWidget::new(column)).unwrap();
        Self {
            outer,
            first,
            second,
            button,
        }
    }

    fn first(&self) -> WidgetState {
        self.first.widget()
    }

    fn second(&self) -> WidgetState {
        self.second.widget()
    }

    fn outer(&self) -> WidgetState {
        self.outer.widget()
    }

    /// Shows the scene, gives the toplevel X focus and focuses the first box.
    fn open(&self) -> Scene {
        let scene = Scene::open(&OwnedWidget::new(self.outer.clone()));
        scene.focus_native();
        assert!(self.first().grab_focus().unwrap());
        assert!(scene.settle_until(|| self.first().has_focus()));
        scene
    }
}

fn focus_name(scene: &Scene) -> Option<String> {
    scene
        .window
        .get_focus()
        .map(|focus| focus.widget_state().get_name().to_string())
}

/// Records the keyvals of non-modifier key presses a widget's signal sees.
fn keyvals(widget: &WidgetState) -> Rc<RefCell<Vec<u32>>> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    widget
        .connect_specific_event(K::KeyPress, move |event| {
            if let GdkEventPayload::Key {
                keyval,
                is_modifier: false,
                ..
            } = event.event.payload()
            {
                sink.borrow_mut().push(*keyval);
            }
            false
        })
        .unwrap();
    seen
}

#[test]
fn key_press_reaches_the_window_then_the_focus_chain_then_window_after_handlers() {
    on_scenario_stack(|| {
        let keys = Keys::new();
        let scene = keys.open();
        let log = NameLog::default();
        trace_stages(&scene.toplevel(), "window", &[K::KeyPress], &log);
        trace_stages(&keys.first(), "first", &[K::KeyPress], &log);
        trace_stages(&keys.outer(), "outer", &[K::KeyPress], &log);
        trace_stages(&keys.second(), "second", &[K::KeyPress], &log);
        scene.key("a");
        assert!(
            scene.settle_until(|| log.names().contains(&"window:event-after".to_owned())),
            "{:?}",
            log.names()
        );
        scene.settle_for(QUIET_PERIOD);
        let mut want = vec![
            "window:event".to_owned(),
            "window:key-press-event".to_owned(),
        ];
        want.extend(stages("first", K::KeyPress));
        want.extend(stages("outer", K::KeyPress));
        want.push("window:key-press-event-after".to_owned());
        want.push("window:event-after".to_owned());
        assert_eq!(log.names(), want);
    });
}

#[test]
fn true_from_the_focus_widget_stops_its_parents_and_the_window_after_phase() {
    on_scenario_stack(|| {
        let keys = Keys::new();
        let scene = keys.open();
        let log = NameLog::default();
        trace_stages(&scene.toplevel(), "window", &[K::KeyPress], &log);
        keys.first()
            .connect_specific_event(K::KeyPress, |_| true)
            .unwrap();
        trace_stages(&keys.first(), "first", &[K::KeyPress], &log);
        trace_stages(&keys.outer(), "outer", &[K::KeyPress], &log);
        scene.key("a");
        assert!(
            scene.settle_until(|| log.names().contains(&"window:event-after".to_owned())),
            "{:?}",
            log.names()
        );
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(
            log.names(),
            [
                "window:event",
                "window:key-press-event",
                "first:event",
                "first:event-after",
                "window:event-after"
            ]
        );
    });
}

#[test]
fn true_from_a_window_key_handler_keeps_the_key_from_the_focus_widget() {
    on_scenario_stack(|| {
        let keys = Keys::new();
        let scene = keys.open();
        let seen = keyvals(&keys.first());
        let window_seen = Rc::new(Cell::new(0));
        let count = window_seen.clone();
        scene
            .toplevel()
            .connect_specific_event(K::KeyPress, move |_| {
                count.set(count.get() + 1);
                true
            })
            .unwrap();
        scene.key("a");
        assert!(scene.settle_until(|| window_seen.get() == 1));
        scene.settle_for(QUIET_PERIOD);
        assert!(seen.borrow().is_empty());
    });
}

#[test]
fn key_release_follows_the_same_window_then_focus_route() {
    on_scenario_stack(|| {
        let keys = Keys::new();
        let scene = keys.open();
        let log = NameLog::default();
        trace_stages(&scene.toplevel(), "window", &[K::KeyRelease], &log);
        trace_stages(&keys.first(), "first", &[K::KeyRelease], &log);
        scene.key("a");
        assert!(
            scene.settle_until(|| log.names().contains(&"window:event-after".to_owned())),
            "{:?}",
            log.names()
        );
        scene.settle_for(QUIET_PERIOD);
        let mut want = vec![
            "window:event".to_owned(),
            "window:key-release-event".to_owned(),
        ];
        want.extend(stages("first", K::KeyRelease));
        want.push("window:key-release-event-after".to_owned());
        want.push("window:event-after".to_owned());
        assert_eq!(log.names(), want);
    });
}

#[test]
fn a_window_mnemonic_activates_before_the_focus_widget_sees_the_key() {
    on_scenario_stack(|| {
        let keys = Keys::new();
        let scene = keys.open();
        let seen = keyvals(&keys.first());
        let activations = Rc::new(RefCell::new(Vec::new()));
        let sink = activations.clone();
        keys.second()
            .connect_mnemonic_activate(move |cycling| {
                sink.borrow_mut().push(*cycling);
                false
            })
            .unwrap();
        assert!(scene.window.add_mnemonic(KEY_M, &keys.second()).unwrap());
        scene.key("alt+m");
        assert!(scene.settle_until(|| activations.borrow().len() == 1));
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(
            *activations.borrow(),
            [false],
            "a single target does not cycle"
        );
        // The focusable target without an activate signal takes the focus.
        assert_eq!(focus_name(&scene).as_deref(), Some("second"));
        assert!(seen.borrow().is_empty(), "{:?}", seen.borrow());
        // Without the modifier the key is not a mnemonic and reaches the focus widget.
        let now_seen = keyvals(&keys.second());
        scene.key("m");
        assert!(scene.settle_until(|| now_seen.borrow().contains(&KEY_M)));
        assert_eq!(activations.borrow().len(), 1);
        // A removed mnemonic no longer activates.
        assert!(scene.window.remove_mnemonic(KEY_M, &keys.second()));
        scene.key("alt+m");
        assert!(scene.settle_until(|| now_seen.borrow().len() == 2));
        assert_eq!(activations.borrow().len(), 1);
    });
}

#[test]
fn a_mnemonic_on_a_button_activates_it_without_moving_focus() {
    on_scenario_stack(|| {
        let keys = Keys::new();
        let scene = keys.open();
        let clicks = Rc::new(Cell::new(0));
        let count = clicks.clone();
        keys.button
            .connect_clicked(move |_| count.set(count.get() + 1))
            .unwrap();
        assert!(
            scene
                .window
                .add_mnemonic(KEY_M, keys.button.widget())
                .unwrap()
        );
        scene.key("alt+m");
        assert!(scene.settle_until(|| clicks.get() == 1));
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(clicks.get(), 1);
        assert_eq!(
            focus_name(&scene).as_deref(),
            Some("first"),
            "gtk_widget_real_mnemonic_activate activates instead of focusing"
        );
    });
}

#[test]
fn a_window_accelerator_runs_before_the_focus_widget_and_consumes_the_key() {
    on_scenario_stack(|| {
        let keys = Keys::new();
        let scene = keys.open();
        let seen = keyvals(&keys.first());
        let policy = scene.window.accelerator_policy();
        let group = AcceleratorGroup::new(&policy);
        let fired = Rc::new(RefCell::new(Vec::new()));
        let sink = fired.clone();
        let closure = AcceleratorClosure::new(move |activation| {
            sink.borrow_mut().push(activation.key.keyval);
            true
        });
        let key = policy.parse("<Control>k").unwrap();
        assert_eq!(key.keyval, KEY_K);
        group
            .connect(key, AcceleratorFlags::VISIBLE, &closure)
            .unwrap();
        scene.window.add_accel_group(&group).unwrap();
        scene.key("ctrl+k");
        assert!(scene.settle_until(|| fired.borrow().len() == 1));
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(*fired.borrow(), [KEY_K]);
        assert!(seen.borrow().is_empty());
        // The plain key is no accelerator; a removed group no longer fires.
        scene.key("k");
        assert!(scene.settle_until(|| seen.borrow().contains(&KEY_K)));
        scene.window.remove_accel_group(&group).unwrap();
        scene.key("ctrl+k");
        assert!(scene.settle_until(|| seen.borrow().len() == 2));
        assert_eq!(fired.borrow().len(), 1);
    });
}

#[test]
fn a_key_snooper_sees_keys_first_and_true_consumes_them() {
    on_scenario_stack(|| {
        let keys = Keys::new();
        let scene = keys.open();
        let seen = keyvals(&keys.first());
        let snooped = NameLog::default();
        let sink = snooped.clone();
        let consume = Rc::new(Cell::new(true));
        let consuming = consume.clone();
        let id = scene.events().key_snooper_install(move |runtime_event| {
            let kind = runtime_event.event.get_event_type();
            sink.push(&format!("{:?}:{}", kind, runtime_event.target.get_name()));
            consuming.get() && kind == GdkEventType::KeyPress
        });
        scene.key("a");
        assert!(
            scene.settle_until(|| snooped.len() == 2),
            "{:?}",
            snooped.names()
        );
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(snooped.names(), ["KeyPress:window", "KeyRelease:window"]);
        assert!(seen.borrow().is_empty());
        consume.set(false);
        scene.key("a");
        assert!(scene.settle_until(|| seen.borrow().len() == 1 && snooped.len() == 4));
        assert!(scene.events().key_snooper_remove(id));
        assert!(
            !scene.events().key_snooper_remove(id),
            "a second removal fails"
        );
        scene.key("a");
        assert!(scene.settle_until(|| seen.borrow().len() == 2));
        assert_eq!(snooped.len(), 4);
    });
}

#[test]
fn key_controller_runs_after_user_handlers_and_true_stops_the_parents() {
    on_scenario_stack(|| {
        let keys = Keys::new();
        let scene = keys.open();
        let log = NameLog::default();
        let controller = EventControllerKey::new(&keys.first()).unwrap();
        let sink = log.clone();
        controller.connect_key_pressed(move |key| {
            sink.push(&format!("controller:{:x}", key.keyval));
            key.keyval == KEY_A
        });
        let sink = log.clone();
        keys.first()
            .connect_specific_event(K::KeyPress, move |_| {
                sink.push("first:key-press-event");
                false
            })
            .unwrap();
        crate::deep_d01_harness::trace_signal(&keys.outer(), "outer", &[K::KeyPress], &log);
        scene.key("a");
        assert!(scene.settle_until(|| log.len() >= 2), "{:?}", log.names());
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(log.names(), ["first:key-press-event", "controller:61"]);
        log.clear();
        scene.key("b");
        assert!(scene.settle_until(|| log.len() >= 3), "{:?}", log.names());
        assert_eq!(
            log.names(),
            [
                "first:key-press-event",
                "controller:62",
                "outer:key-press-event"
            ]
        );
    });
}

#[test]
fn the_current_event_is_the_key_while_handlers_run() {
    on_scenario_stack(|| {
        let keys = Keys::new();
        let scene = keys.open();
        let events = scene.events();
        let checked = Rc::new(Cell::new(false));
        let done = checked.clone();
        let runtime = events.clone();
        keys.first()
            .connect_specific_event(K::KeyPress, move |event| {
                if event.event.get_keyval() != Some(KEY_A) {
                    return false;
                }
                let current = runtime.get_current_event().expect("a current event");
                assert_eq!(current.get_event_type(), GdkEventType::KeyPress);
                assert_eq!(current.get_keyval(), Some(KEY_A));
                assert_eq!(runtime.get_current_event_time(), event.event.get_time());
                assert_eq!(runtime.get_current_event_state(), Some(0));
                assert!(runtime.get_current_event_device().is_some());
                // Key events belong to the toplevel's window.
                let owner = runtime.get_event_widget(&current).expect("event widget");
                assert_eq!(&*owner.get_name(), "window");
                done.set(true);
                false
            })
            .unwrap();
        assert!(
            events.get_current_event().is_none(),
            "no event outside dispatch"
        );
        assert_eq!(events.get_current_event_time(), 0);
        assert!(events.get_current_event_state().is_none());
        assert!(events.get_current_event_device().is_none());
        scene.key("a");
        assert!(scene.settle_until(|| checked.get()));
        assert!(events.get_current_event().is_none());
        // Modifier state is reported for a chord.
        let state = Rc::new(Cell::new(None));
        let sink = state.clone();
        keys.first()
            .connect_specific_event(K::KeyPress, move |event| {
                if event.event.get_keyval() == Some(KEY_M) {
                    sink.set(event.event.get_state());
                }
                false
            })
            .unwrap();
        scene.key("alt+m");
        assert!(scene.settle_until(|| state.get().is_some()));
        assert_eq!(state.get().unwrap() & ALT_MASK, ALT_MASK);
    });
}
