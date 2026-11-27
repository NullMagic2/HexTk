//! Module: hex_toolkit.tests.verify_gtk.k01.signals
//! Purpose: Sweep the GtkWidget signals through dispatch, reentrancy and destroy against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: Each Row names a signal, how HexTk connects and disconnects one of its handlers
//! and the public call that emits it. A fresh mapped widget (window, box, widget) gets: one plain
//! handler (live), a handler disconnecting itself over two emissions (self-off), a destroying
//! handler before a counting one (destroy) and one more emission after destroy (after). Rows
//! are compared with probes/widget_signals.out, printed by V/probes/gtk-k01/widget_signals.c.

use crate::fixture::on_scenario_stack;
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::signal::HandlerId;
use hex_toolkit::widget::{
    WeakWidgetState, WidgetEventKind, WidgetFocusDirection, WidgetHelpType, WidgetState,
    WidgetStateFlags,
};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/widget_signals.out");
const KEY_FIELDS: usize = 2;
const CHILD_PROPERTY: &str = "padding";

/// What a handler does when it runs; the signal-specific closure returns false (not handled).
type Action = Rc<dyn Fn()>;
type Connect = fn(&WidgetState, Action) -> HandlerId;
type Disconnect = fn(&WidgetState, HandlerId) -> bool;
type Trigger = fn(&WidgetState);

struct Row {
    name: &'static str,
    connect: Connect,
    disconnect: Disconnect,
    trigger: Trigger,
}

fn event_of(widget: &WidgetState, kind: GdkEventType) {
    send(widget, kind, true);
}

/// Sends one synthesized event; a focus change goes in or out as asked.
fn send(widget: &WidgetState, kind: GdkEventType, focus_in: bool) {
    let mut event = GdkEvent::new(kind);
    if kind == GdkEventType::FocusChange {
        event
            .set_payload(GdkEventPayload::Focus { in_: focus_in })
            .unwrap();
    }
    widget.event(&event);
}

macro_rules! event_row {
    ($name:literal, $kind:ident) => {
        Row {
            name: $name,
            connect: |widget, action| {
                widget
                    .connect_specific_event(WidgetEventKind::$kind, move |_| {
                        action();
                        false
                    })
                    .unwrap()
            },
            disconnect: |widget, id| widget.disconnect_event(id),
            trigger: |widget| {
                let kind = WidgetEventKind::$kind;
                send(widget, event_type(kind), kind != WidgetEventKind::FocusOut);
            },
        }
    };
}

/// The GdkEventType that reaches each specific event signal, as the probe sends it.
fn event_type(kind: WidgetEventKind) -> GdkEventType {
    use GdkEventType as T;
    use WidgetEventKind as K;
    match kind {
        K::ButtonPress => T::ButtonPress,
        K::ButtonRelease => T::ButtonRelease,
        K::Motion => T::MotionNotify,
        K::Scroll => T::Scroll,
        K::Touch => T::TouchBegin,
        K::Delete => T::Delete,
        K::Destroy => T::Destroy,
        K::KeyPress => T::KeyPress,
        K::KeyRelease => T::KeyRelease,
        K::Enter => T::EnterNotify,
        K::Leave => T::LeaveNotify,
        K::FocusIn | K::FocusOut => T::FocusChange,
        K::Configure => T::Configure,
        K::Map => T::Map,
        K::Unmap => T::Unmap,
        K::WindowState => T::WindowState,
        K::Property => T::PropertyNotify,
        K::SelectionClear => T::SelectionClear,
        K::SelectionRequest => T::SelectionRequest,
        K::SelectionNotify => T::SelectionNotify,
        K::ProximityIn => T::ProximityIn,
        K::ProximityOut => T::ProximityOut,
        K::Visibility => T::VisibilityNotify,
        K::GrabBroken => T::GrabBroken,
        K::Damage => T::Damage,
    }
}

fn toggle_direction(widget: &WidgetState) {
    let next = match widget.direction() {
        WidgetLayoutDirection::RightToLeft => WidgetLayoutDirection::LeftToRight,
        WidgetLayoutDirection::LeftToRight => WidgetLayoutDirection::RightToLeft,
    };
    let _ = widget.set_direction(Some(next));
}

fn toggle_prelight(widget: &WidgetState) {
    let prelight = WidgetStateFlags::PRELIGHT;
    if widget.get_state_flags().contains(prelight) {
        let _ = widget.unset_state_flags(prelight);
    } else {
        let _ = widget.set_state_flags(prelight, false);
    }
}

fn press(widget: &WidgetState) {
    event_of(widget, GdkEventType::ButtonPress);
}

fn rows() -> Vec<Row> {
    vec![
        event_row!("button-press-event", ButtonPress),
        event_row!("button-release-event", ButtonRelease),
        event_row!("motion-notify-event", Motion),
        event_row!("scroll-event", Scroll),
        event_row!("key-press-event", KeyPress),
        event_row!("key-release-event", KeyRelease),
        event_row!("enter-notify-event", Enter),
        event_row!("leave-notify-event", Leave),
        event_row!("focus-in-event", FocusIn),
        event_row!("focus-out-event", FocusOut),
        event_row!("configure-event", Configure),
        event_row!("delete-event", Delete),
        event_row!("destroy-event", Destroy),
        event_row!("property-notify-event", Property),
        event_row!("proximity-in-event", ProximityIn),
        event_row!("proximity-out-event", ProximityOut),
        event_row!("window-state-event", WindowState),
        event_row!("grab-broken-event", GrabBroken),
        event_row!("damage-event", Damage),
        event_row!("touch-event", Touch),
        event_row!("visibility-notify-event", Visibility),
        event_row!("selection-clear-event", SelectionClear),
        event_row!("selection-request-event", SelectionRequest),
        event_row!("selection-notify-event", SelectionNotify),
        event_row!("map-event", Map),
        event_row!("unmap-event", Unmap),
        Row {
            name: "event",
            connect: |widget, action| {
                widget
                    .connect_event(move |_| {
                        action();
                        false
                    })
                    .unwrap()
            },
            disconnect: |widget, id| widget.disconnect_event(id),
            trigger: press,
        },
        Row {
            name: "event-after",
            connect: |widget, action| widget.connect_event_after(move |_| action()).unwrap(),
            disconnect: |widget, id| widget.disconnect_event(id),
            trigger: press,
        },
        Row {
            name: "grab-focus",
            connect: |widget, action| widget.connect_grab_focus(false, move |_| action()).unwrap(),
            disconnect: |widget, id| widget.disconnect_grab_focus(id),
            trigger: |widget| {
                let _ = widget.grab_focus();
            },
        },
        Row {
            name: "mnemonic-activate",
            connect: |widget, action| {
                widget
                    .connect_mnemonic_activate(move |_| {
                        action();
                        false
                    })
                    .unwrap()
            },
            disconnect: |widget, id| widget.disconnect_mnemonic_activate(id),
            trigger: |widget| {
                let _ = widget.mnemonic_activate(false);
            },
        },
        Row {
            name: "keynav-failed",
            connect: |widget, action| {
                widget.connect_keynav_failed(move |_| {
                    action();
                    false
                })
            },
            disconnect: |widget, id| widget.disconnect_navigation(id),
            trigger: |widget| {
                let _ = widget.keynav_failed(WidgetFocusDirection::Down);
            },
        },
        Row {
            name: "focus",
            connect: |widget, action| {
                widget
                    .connect_focus(move |_| {
                        action();
                        false
                    })
                    .unwrap()
            },
            disconnect: |widget, id| widget.disconnect_navigation(id),
            trigger: |widget| {
                let _ = widget.child_focus(WidgetFocusDirection::TabForward);
            },
        },
        Row {
            name: "move-focus",
            connect: |widget, action| widget.connect_move_focus(move |_| action()).unwrap(),
            disconnect: |widget, id| widget.disconnect_navigation(id),
            trigger: |widget| {
                let _ = widget.move_focus(WidgetFocusDirection::TabForward);
            },
        },
        Row {
            name: "popup-menu",
            connect: |widget, action| {
                widget
                    .connect_popup_menu(move |_| {
                        action();
                        false
                    })
                    .unwrap()
            },
            disconnect: |widget, id| widget.disconnect_navigation(id),
            trigger: |widget| {
                let _ = widget.popup_menu();
            },
        },
        Row {
            name: "show-help",
            connect: |widget, action| {
                widget
                    .connect_show_help(move |_| {
                        action();
                        false
                    })
                    .unwrap()
            },
            disconnect: |widget, id| widget.disconnect_show_help(id),
            trigger: |widget| {
                let _ = widget.show_help(WidgetHelpType::Tooltip);
            },
        },
        Row {
            name: "can-activate-accel",
            connect: |widget, action| {
                widget
                    .connect_can_activate_accel(move |_| {
                        action();
                        false
                    })
                    .unwrap()
            },
            disconnect: |widget, id| widget.disconnect_navigation(id),
            trigger: |widget| {
                let _ = widget.can_activate_accel("show");
            },
        },
        Row {
            name: "composited-changed",
            connect: |widget, action| {
                widget
                    .connect_composited_changed(false, move |_| action())
                    .unwrap()
            },
            disconnect: |widget, id| widget.disconnect_composited_changed(id),
            trigger: |widget| {
                let _ = widget.emit_composited_changed();
            },
        },
        Row {
            name: "direction-changed",
            connect: |widget, action| widget.connect_direction_changed(move |_| action()).unwrap(),
            disconnect: |widget, id| widget.disconnect_direction_changed(id),
            trigger: toggle_direction,
        },
        Row {
            name: "state-flags-changed",
            connect: |widget, action| {
                widget
                    .connect_state_flags_changed(move |_| action())
                    .unwrap()
            },
            disconnect: |widget, id| widget.disconnect_frame_handler(id),
            trigger: toggle_prelight,
        },
        Row {
            name: "state-changed",
            connect: |widget, action| widget.connect_state_changed(move |_| action()).unwrap(),
            disconnect: |widget, id| widget.disconnect_frame_handler(id),
            trigger: toggle_prelight,
        },
        Row {
            name: "grab-notify",
            connect: |widget, action| {
                widget
                    .connect_grab_notify(false, move |_| action())
                    .unwrap()
            },
            disconnect: |widget, id| widget.disconnect_grab_notify(id),
            trigger: |widget| {
                let _ = widget.emit_grab_notify(false);
            },
        },
        Row {
            name: "child-notify",
            connect: |widget, action| widget.connect_child_notify(move |_| action()).unwrap(),
            disconnect: |widget, id| widget.disconnect_child_notify(id),
            trigger: |widget| {
                let _ = widget.child_notify(CHILD_PROPERTY);
            },
        },
    ]
}

/// A focusable widget shown in a box in a mapped toplevel (the probe's fresh()).
fn fresh(scene: &Scene) -> (Window, WidgetState) {
    let window = scene.window();
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    let widget = WidgetState::new();
    widget.set_can_focus(true).unwrap();
    OwnedWidget::new(column.clone())
        .add_child(&OwnedWidget::new(widget.clone()))
        .unwrap();
    window
        .set_child(Some(&OwnedWidget::new(column.clone())))
        .unwrap();
    window.widget().show_all().unwrap();
    assert!(scene.settle_until(|| widget.get_mapped()), "widget maps");
    (window, widget)
}

fn counter(runs: &Rc<Cell<usize>>) -> Action {
    let runs = runs.clone();
    Rc::new(move || runs.set(runs.get() + 1))
}

/// live, self-off, destroy and after rows of one signal, in the probe's format.
fn drive(scene: &Scene, row: &Row) -> Vec<(String, String)> {
    let (window, widget) = fresh(scene);
    let key = |step: &str| format!("{}|{step}", row.name);
    let mut out = Vec::new();
    let runs = Rc::new(Cell::new(0));
    let id = (row.connect)(&widget, counter(&runs));
    (row.trigger)(&widget);
    out.push((key("live"), runs.replace(0).to_string()));
    (row.disconnect)(&widget, id);
    let own: Rc<RefCell<Option<HandlerId>>> = Rc::default();
    let (weak, slot, disconnect, count) = (
        widget.downgrade(),
        own.clone(),
        row.disconnect,
        runs.clone(),
    );
    let id = (row.connect)(
        &widget,
        Rc::new(move || {
            count.set(count.get() + 1);
            let target = WeakWidgetState::upgrade(&weak);
            if let (Some(widget), Some(id)) = (target, slot.borrow_mut().take()) {
                disconnect(&widget, id);
            }
        }),
    );
    own.replace(Some(id));
    (row.trigger)(&widget);
    (row.trigger)(&widget);
    out.push((key("self-off"), runs.replace(0).to_string()));
    let second = Rc::new(Cell::new(0));
    let (weak, count) = (widget.downgrade(), runs.clone());
    (row.connect)(
        &widget,
        Rc::new(move || {
            count.set(count.get() + 1);
            if let Some(widget) = weak.upgrade() {
                widget.destroy();
            }
        }),
    );
    if !widget.is_destroyed() {
        (row.connect)(&widget, counter(&second));
    }
    (row.trigger)(&widget);
    out.push((
        key("destroy"),
        format!("{},{}", runs.replace(0), second.replace(0)),
    ));
    (row.trigger)(&widget);
    out.push((key("after"), format!("{},{}", runs.get(), second.get())));
    window.widget().destroy();
    out
}

/// Drives the rows whose signal the group selects and compares them with the table.
fn sweep_signals(title: &str, select: fn(&str) -> bool) {
    let title = title.to_owned();
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(&title);
        for row in rows().into_iter().filter(|row| select(row.name)) {
            for (key, got) in drive(&scene, &row) {
                sweep.check(&key, "signal", got.as_str(), table.want(&key));
            }
        }
        sweep.finish();
    });
}

fn is_event_signal(name: &str) -> bool {
    name.ends_with("-event") || name == "event-after"
}

const NAVIGATION_SIGNALS: [&str; 9] = [
    "grab-focus",
    "mnemonic-activate",
    "keynav-failed",
    "focus",
    "move-focus",
    "popup-menu",
    "show-help",
    "can-activate-accel",
    "grab-notify",
];

#[test]
fn event_signals_dispatch_once_honor_self_disconnect_and_die_with_their_widget() {
    sweep_signals("event signals", is_event_signal);
}

#[test]
fn focus_and_navigation_signals_dispatch_once_honor_self_disconnect_and_die_with_their_widget() {
    sweep_signals("navigation signals", |name| {
        NAVIGATION_SIGNALS.contains(&name)
    });
}

#[test]
fn state_direction_composited_and_child_notify_signals_die_with_their_widget() {
    sweep_signals("state signals", |name| {
        !is_event_signal(name) && !NAVIGATION_SIGNALS.contains(&name)
    });
}
