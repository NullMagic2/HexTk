//! Module: hex_toolkit.tests.verify_gtk.r09.ctllife
//! Purpose: Sweep the key, motion and scroll controllers through their life states, the key
//! controller's group, IM context, im-update and forward, re-entrant handlers of every key,
//! motion and scroll signal, Gesture.set_window edges and GtkPadController edges, properties and
//! pad-event actions, against GTK 3.24.
//! Created: 2026-11-29
//! Architecture: probes/ctllife.out (V/probes/gtk2-r09/ctllife.c). Controllers sit on
//! unrealized labels fed with synthetic events of the runner's Xvfb devices; forward, set_window
//! and the pad controller use toplevels mapped on the scene display. The IM context is a simple
//! context with an empty compose registry (no compose file of the user's home is read).

use crate::gtk_k12_support::d;
use crate::gtk_r09_support::{Input, Log, flag, push, take};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::action::WidgetActionGroup;
use hex_toolkit::event_controller::{
    ControllerProperty, ControllerScrollFlags, EventController, EventControllerKey,
    EventControllerMotion, EventControllerScroll, PadActionEntry, PadActionType, PadController,
    PadControllerProperty, PadControllerPropertyValue, PropagationPhase,
};
use hex_toolkit::gdk_device::GdkDeviceWindow;
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType, GdkScrollDirection};
use hex_toolkit::gesture::GestureDrag;
use hex_toolkit::im_context::{ImComposeKeyPolicy, ImComposeRegistry, ImContext, ImContextSimple};
use hex_toolkit::widget::{Label, WidgetEventKind, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/ctllife.out");
const KEY_FIELDS: usize = 2;
const CTL: [&str; 3] = ["key", "motion", "scroll"];
const KEY_A: u32 = 0x61;
const KEY_B: u32 = 0x62;
const KEY_LEFT: u32 = 0xff51;
const KEY_SHIFT_L: u32 = 0xffe1;
const KEYCODE_A: u16 = 38;
const KEYCODE_B: u16 = 56;
const KEYCODE_LEFT: u16 = 113;
const KEYCODE_SHIFT: u16 = 50;
const GDK_SHIFT_MASK: u32 = 1;
/// GTK's bubble phase number (GtkPropagationPhase).
const BUBBLE: i32 = 2;

fn table() -> ProbeTable {
    ProbeTable::parse(TABLE, KEY_FIELDS)
}

enum Ctl {
    Key(EventControllerKey),
    Motion(EventControllerMotion),
    Scroll(EventControllerScroll),
}

impl Ctl {
    fn make(kind: usize, widget: &WidgetState) -> Result<Self, ()> {
        Ok(match kind {
            0 => Ctl::Key(EventControllerKey::new(widget).map_err(|_| ())?),
            1 => Ctl::Motion(EventControllerMotion::new(widget).map_err(|_| ())?),
            _ => Ctl::Scroll(
                EventControllerScroll::new(
                    widget,
                    ControllerScrollFlags::BOTH_AXES.union(ControllerScrollFlags::KINETIC),
                )
                .map_err(|_| ())?,
            ),
        })
    }

    fn controller(&self) -> EventController {
        match self {
            Ctl::Key(c) => c.controller(),
            Ctl::Motion(c) => c.controller(),
            Ctl::Scroll(c) => c.controller(),
        }
    }

    /// The probe's connect_key / connect_motion / connect_scroll loggers.
    fn connect(&self, log: &Log) {
        match self {
            Ctl::Key(k) => {
                let sink = log.clone();
                k.connect_key_pressed(move |e| {
                    push(&sink, format!("key-pressed({})", e.keyval));
                    false
                });
                let sink = log.clone();
                k.connect_key_released(move |e| push(&sink, format!("key-released({})", e.keyval)));
                let sink = log.clone();
                k.connect_modifiers(move |s| {
                    push(&sink, format!("modifiers({s})"));
                    false
                });
                let sink = log.clone();
                k.connect_focus_in(move |_| push(&sink, "focus-in"));
                let sink = log.clone();
                k.connect_focus_out(move |_| push(&sink, "focus-out"));
                let sink = log.clone();
                k.connect_im_update(move |_| push(&sink, "im-update"));
            }
            Ctl::Motion(m) => {
                let sink = log.clone();
                m.connect_enter(move |p| push(&sink, format!("enter({},{})", d(p.x), d(p.y))));
                let sink = log.clone();
                m.connect_leave(move |_| push(&sink, "leave"));
                let sink = log.clone();
                m.connect_motion(move |p| push(&sink, format!("motion({},{})", d(p.x), d(p.y))));
            }
            Ctl::Scroll(s) => {
                let sink = log.clone();
                s.connect_scroll(move |p| push(&sink, format!("scroll({},{})", d(p.x), d(p.y))));
                let sink = log.clone();
                s.connect_scroll_begin(move |_| push(&sink, "scroll-begin"));
                let sink = log.clone();
                s.connect_scroll_end(move |_| push(&sink, "scroll-end"));
                let sink = log.clone();
                s.connect_decelerate(move |p| {
                    push(&sink, format!("decelerate({},{})", d(p.x), d(p.y)))
                });
            }
        }
    }
}

fn feed(controller: &EventController, event: GdkEvent) -> u8 {
    flag(controller.handle_event(&event).unwrap_or(false))
}

/// The probe's stream(): four events per kind (motion and scroll pad with 0), ret values first.
fn stream(input: &Input, kind: usize, c: &EventController, log: &Log) -> String {
    let mut r = [0u8; 4];
    match kind {
        0 => {
            r[0] = feed(
                c,
                input.key(GdkEventType::KeyPress, KEY_A, KEYCODE_A, 0, 0, false),
            );
            r[1] = feed(
                c,
                input.key(GdkEventType::KeyRelease, KEY_A, KEYCODE_A, 0, 0, false),
            );
            r[2] = feed(
                c,
                input.key(
                    GdkEventType::KeyPress,
                    KEY_SHIFT_L,
                    KEYCODE_SHIFT,
                    0,
                    0,
                    true,
                ),
            );
            r[3] = feed(c, input.focus(true));
        }
        1 => {
            r[0] = feed(c, input.crossing(GdkEventType::EnterNotify, 5.0, 6.0));
            r[1] = feed(c, input.pointer_motion(7.0, 8.0));
            r[2] = feed(c, input.crossing(GdkEventType::LeaveNotify, 50.0, 60.0));
        }
        _ => {
            r[0] = feed(
                c,
                input.scroll(GdkScrollDirection::Smooth, 0.5, 1.0, 100, false),
            );
            r[1] = feed(
                c,
                input.scroll(GdkScrollDirection::Smooth, 0.5, 1.0, 110, false),
            );
            r[2] = feed(
                c,
                input.scroll(GdkScrollDirection::Smooth, 0.0, 0.0, 120, true),
            );
            r[3] = feed(
                c,
                input.scroll(GdkScrollDirection::Down, 0.0, 0.0, 200, false),
            );
        }
    }
    format!("ret={},{},{},{}|{}", r[0], r[1], r[2], r[3], take(log))
}

fn set_or_null<T>(value: Option<T>) -> &'static str {
    if value.is_some() { "set" } else { "null" }
}

/// Terminal destroy of the owner: HexTk refuses a controller for a destroyed widget and events
/// after the widget is destroyed or dropped (GTK attaches and keeps handling them).
const DESTROYED_EVENTS: &str = "ret=0,0,0,0|-";

#[test]
fn controller_constructors_widget_property_reset_and_events_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("controller life");
    let input = Input::open();
    for (kind, name) in CTL.iter().enumerate() {
        let label = Label::new("target");
        let widget = label.widget().clone();
        let ctl = Ctl::make(kind, &widget).unwrap();
        let c = ctl.controller();
        let log: Log = Rc::default();
        ctl.connect(&log);
        let sink = log.clone();
        c.connect_phase_changed(move |_| push(&sink, "notify:propagation-phase"));
        let phase = match c.get_propagation_phase() {
            PropagationPhase::Bubble => BUBBLE,
            _ => -1,
        };
        sweep.check(
            name,
            "ctor live",
            format!("widget={}|phase={phase}", flag(c.get_widget().is_some())),
            table.want(&format!("ctor|{name}.live")).to_owned(),
        );
        let refused = c
            .set_property("widget", ControllerProperty::Widget(None))
            .is_err();
        sweep.check(
            name,
            "widget write",
            format!(
                "same={}|{}",
                flag(c.get_widget().is_some() && refused),
                take(&log)
            ),
            table.want(&format!("widget|{name}.write")).to_owned(),
        );
        c.reset().unwrap();
        c.reset().unwrap();
        sweep.check(
            name,
            "reset idle",
            take(&log),
            table.want(&format!("reset|{name}.idle")).to_owned(),
        );
        sweep.check(
            name,
            "events live",
            stream(&input, kind, &c, &log),
            table.want(&format!("events|{name}.live")).to_owned(),
        );
        c.reset().unwrap();
        sweep.check(
            name,
            "reset after stream",
            take(&log),
            table.want(&format!("reset|{name}.after_stream")).to_owned(),
        );
        widget.destroy();
        sweep.check(
            name,
            "widget destroy",
            format!("{}|widget={}", take(&log), set_or_null(c.get_widget())),
            table.want(&format!("widget|{name}.destroy")).to_owned(),
        );
        c.reset().unwrap();
        sweep.check(
            name,
            "reset destroyed",
            take(&log),
            table.want(&format!("reset|{name}.destroyed")).to_owned(),
        );
        sweep.check(
            name,
            "events destroyed",
            stream(&input, kind, &c, &log),
            DESTROYED_EVENTS.to_owned(),
        );
        assert_ne!(
            table.want(&format!("events|{name}.destroyed")),
            DESTROYED_EVENTS
        );
        sweep.check(
            name,
            "ctor destroyed widget",
            Ctl::make(kind, &widget).is_err(),
            true,
        );
        assert!(
            table
                .want(&format!("ctor|{name}.destroyed"))
                .starts_with("widget=set")
        );
        drop(widget);
        drop(label);
        sweep.check(
            name,
            "widget finalize",
            format!("{}|widget={}", take(&log), set_or_null(c.get_widget())),
            table.want(&format!("widget|{name}.finalize")).to_owned(),
        );
        sweep.check(
            name,
            "events finalized",
            stream(&input, kind, &c, &log),
            DESTROYED_EVENTS.to_owned(),
        );
    }

    // Reset mid-stream: a scroll begun, a key held, a modifier state.
    let label = Label::new("target");
    let widget = label.widget().clone();
    let scroll = Ctl::make(2, &widget).unwrap();
    let log: Log = Rc::default();
    scroll.connect(&log);
    let s = scroll.controller();
    feed(
        &s,
        input.scroll(GdkScrollDirection::Smooth, 0.5, 1.0, 100, false),
    );
    take(&log);
    s.reset().unwrap();
    sweep.check(
        "scroll",
        "reset mid",
        take(&log),
        table.want("reset|scroll.mid").to_owned(),
    );
    let r = feed(
        &s,
        input.scroll(GdkScrollDirection::Smooth, 0.0, 0.0, 120, true),
    );
    sweep.check(
        "scroll",
        "stop after reset",
        format!("ret={r}|{}", take(&log)),
        table.want("reset|scroll.stop_after").to_owned(),
    );
    let key = EventControllerKey::new(&widget).unwrap();
    let sink = log.clone();
    key.connect_key_released(move |e| push(&sink, format!("key-released({})", e.keyval)));
    let sink = log.clone();
    key.connect_modifiers(move |s| {
        push(&sink, format!("modifiers({s})"));
        false
    });
    key.connect_key_pressed(|_| true);
    let k = key.controller();
    let press = feed(
        &k,
        input.key(GdkEventType::KeyPress, KEY_A, KEYCODE_A, 0, 0, false),
    );
    take(&log);
    k.reset().unwrap();
    let release = feed(
        &k,
        input.key(GdkEventType::KeyRelease, KEY_A, KEYCODE_A, 0, 0, false),
    );
    sweep.check(
        "key",
        "reset with a key held",
        format!("press={press}|release={release}|{}", take(&log)),
        table.want("reset|key.held").to_owned(),
    );
    feed(
        &k,
        input.key(
            GdkEventType::KeyPress,
            KEY_SHIFT_L,
            KEYCODE_SHIFT,
            0,
            0,
            true,
        ),
    );
    feed(
        &k,
        input.key(
            GdkEventType::KeyRelease,
            KEY_SHIFT_L,
            KEYCODE_SHIFT,
            GDK_SHIFT_MASK,
            0,
            true,
        ),
    );
    take(&log);
    k.reset().unwrap();
    let r = feed(
        &k,
        input.key(
            GdkEventType::KeyRelease,
            KEY_SHIFT_L,
            KEYCODE_SHIFT,
            GDK_SHIFT_MASK,
            0,
            true,
        ),
    );
    sweep.check(
        "key",
        "reset keeps modifiers",
        format!("ret={r}|{}", take(&log)),
        table.want("reset|key.modifiers").to_owned(),
    );
    sweep.finish();
}

fn simple_context(log: &Log) -> ImContext {
    let context =
        ImContextSimple::with_registry(ImComposeRegistry::new(), ImComposeKeyPolicy::default())
            .context();
    let sink = log.clone();
    context.connect_commit(move |text| push(&sink, format!("commit({text})")));
    context
}

fn same_context(key: &EventControllerKey, context: &ImContext) -> u8 {
    flag(
        key.get_im_context_object()
            .is_some_and(|current| current.shares_context_with(context)),
    )
}

#[test]
fn key_controller_group_im_context_and_im_update_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("key controller group and IM");
    let input = Input::open();
    let label = Label::new("target");
    let widget = label.widget().clone();
    let key = EventControllerKey::new(&widget).unwrap();
    let c = key.controller();
    let log: Log = Rc::default();
    sweep.check(
        "get_group",
        "idle",
        key.get_group().to_string(),
        table.want("key|group.idle").to_owned(),
    );
    let sink = log.clone();
    let weak = key.clone();
    key.connect_key_pressed(move |_| {
        push(&sink, format!("group={}", weak.get_group()));
        false
    });
    feed(
        &c,
        input.key(GdkEventType::KeyPress, KEY_A, KEYCODE_A, 0, 1, false),
    );
    sweep.check(
        "get_group",
        "in handler",
        take(&log),
        table.want("key|group.in_handler").to_owned(),
    );
    sweep.check(
        "get_group",
        "after event",
        key.get_group().to_string(),
        table.want("key|group.after_event").to_owned(),
    );
    sweep.check(
        "get_im_context",
        "default",
        set_or_null(key.get_im_context()).to_owned(),
        table.want("key|im.default").to_owned(),
    );
    let simple = simple_context(&log);
    key.set_im_context_object(Some(&simple)).unwrap();
    sweep.check(
        "set_im_context",
        "set",
        format!("same={}|{}", same_context(&key, &simple), take(&log)),
        table.want("key|im.set").to_owned(),
    );
    key.set_im_context_object(Some(&simple)).unwrap();
    sweep.check(
        "set_im_context",
        "set same",
        format!("same={}|{}", same_context(&key, &simple), take(&log)),
        table.want("key|im.set_same").to_owned(),
    );
    let sink = log.clone();
    key.connect_im_update(move |_| push(&sink, "im-update"));
    let sink = log.clone();
    key.connect_key_released(move |e| push(&sink, format!("key-released({})", e.keyval)));
    let r1 = feed(
        &c,
        input.key(GdkEventType::KeyPress, KEY_B, KEYCODE_B, 0, 0, false),
    );
    let r2 = feed(
        &c,
        input.key(GdkEventType::KeyRelease, KEY_B, KEYCODE_B, 0, 0, false),
    );
    let r3 = feed(
        &c,
        input.key(GdkEventType::KeyPress, KEY_LEFT, KEYCODE_LEFT, 0, 0, false),
    );
    sweep.check(
        "im-update",
        "stream",
        format!("ret={r1},{r2},{r3}|{}", take(&log)),
        table.want("key|im_update.stream").to_owned(),
    );
    key.set_im_context_object(None).unwrap();
    sweep.check(
        "set_im_context",
        "unset",
        format!("{}|{}", set_or_null(key.get_im_context()), take(&log)),
        table.want("key|im.unset").to_owned(),
    );
    let r4 = feed(
        &c,
        input.key(GdkEventType::KeyPress, KEY_B, KEYCODE_B, 0, 0, false),
    );
    sweep.check(
        "im-update",
        "unset",
        format!("ret={r4}|{}", take(&log)),
        table.want("key|im_update.unset").to_owned(),
    );
    key.set_im_context_object(Some(&simple)).unwrap();
    widget.destroy();
    sweep.check(
        "get_im_context",
        "destroyed",
        if same_context(&key, &simple) == 1 {
            "same"
        } else {
            "other"
        }
        .to_owned(),
        table.want("key|im.destroyed").to_owned(),
    );
    key.set_im_context_object(None).unwrap();
    sweep.check(
        "set_im_context",
        "destroyed unset",
        format!("{}|{}", set_or_null(key.get_im_context()), take(&log)),
        table.want("key|im.destroyed_unset").to_owned(),
    );
    sweep.check(
        "get_group",
        "destroyed",
        key.get_group().to_string(),
        table.want("key|group.destroyed").to_owned(),
    );
    sweep.finish();
}

fn native_window(widget: &WidgetState) -> GdkDeviceWindow {
    let native = widget.get_window().expect("a realized widget");
    GdkDeviceWindow::new(
        &native.get_display(),
        u64::from(native.native_window().id()),
    )
    .unwrap()
}

#[test]
fn key_controller_forward_matches_gtk() {
    let table = table();
    let mut sweep = Sweep::new("key controller forward");
    let input = Input::open();
    let scene = Scene::open();
    let target = Label::new("forward target");
    let target_widget = target.widget().clone();
    let _placed = scene.place(&OwnedWidget::new(target_widget.clone()), Phase::Mapped);
    let log: Log = Rc::default();
    let mode = Rc::new(std::cell::Cell::new(0));
    let sink = log.clone();
    let handles = mode.clone();
    target_widget
        .connect_specific_event(WidgetEventKind::KeyPress, move |event| {
            let keyval = match event.event.payload() {
                GdkEventPayload::Key { keyval, .. } => *keyval,
                _ => 0,
            };
            push(&sink, format!("target-key-press({keyval})"));
            handles.get() == 1
        })
        .unwrap();
    let label = Label::new("source");
    let source = label.widget().clone();
    let key = EventControllerKey::new(&source).unwrap();
    // GTK answers FALSE with a critical outside a key event; HexTk refuses with a typed error.
    let outside = key.forward(&target_widget);
    let outside_refused = outside.is_err();
    sweep.check(
        "forward",
        "outside an event",
        flag(outside.unwrap_or(false)).to_string(),
        table.want("key|forward.outside").to_owned(),
    );
    sweep.check("forward", "outside refused", outside_refused, true);
    let sink = log.clone();
    let forwarder = key.clone();
    let to = target_widget.clone();
    key.connect_key_pressed(move |_| {
        let result = forwarder.forward(&to);
        push(&sink, format!("forward={}", flag(result.unwrap_or(false))));
        false
    });
    let c = key.controller();
    for (step, case) in [(1, "handled"), (2, "unhandled")] {
        mode.set(step);
        let r = feed(
            &c,
            input.key(GdkEventType::KeyPress, KEY_A, KEYCODE_A, 0, 0, false),
        );
        sweep.check(
            "forward",
            case,
            format!("ret={r}|{}", take(&log)),
            table.want(&format!("key|forward.{case}")).to_owned(),
        );
    }
    // Terminal destroy: GTK's forward to a destroyed widget runs its captured-event path and
    // reports TRUE (probe "forward=1"); HexTk refuses the destroyed target (forward=0).
    mode.set(3);
    target_widget.destroy();
    let r = feed(
        &c,
        input.key(GdkEventType::KeyPress, KEY_A, KEYCODE_A, 0, 0, false),
    );
    sweep.check(
        "forward",
        "destroyed target",
        format!("ret={r}|{}", take(&log)),
        "ret=0|forward=0".to_owned(),
    );
    assert_eq!(
        table.want("key|forward.destroyed_target"),
        "ret=0|forward=1"
    );
    source.destroy();
    sweep.check(
        "forward",
        "destroyed source",
        flag(key.forward(&target_widget).unwrap_or(false)).to_string(),
        table.want("key|forward.destroyed_source").to_owned(),
    );
    sweep.finish();
}

const REENT: [(&str, usize); 13] = [
    ("key-pressed", 0),
    ("key-released", 0),
    ("modifiers", 0),
    ("focus-in", 0),
    ("focus-out", 0),
    ("im-update", 0),
    ("enter", 1),
    ("leave", 1),
    ("motion", 1),
    ("scroll", 2),
    ("scroll-begin", 2),
    ("scroll-end", 2),
    ("decelerate", 2),
];

fn reent_row(input: &Input, signal: &'static str, kind: usize, destroy: bool) -> String {
    let label = Label::new("target");
    let widget = label.widget().clone();
    let ctl = Ctl::make(kind, &widget).unwrap();
    let c = ctl.controller();
    let log: Log = Rc::default();
    let fired = Rc::new(std::cell::Cell::new(false));
    let id: Rc<std::cell::Cell<Option<hex_toolkit::signal::HandlerId>>> = Rc::default();
    let react = {
        let log = log.clone();
        let widget = widget.clone();
        let fired = fired.clone();
        let id = id.clone();
        let ctl_weak = match &ctl {
            Ctl::Key(k) => Some(k.clone()),
            _ => None,
        };
        let motion = match &ctl {
            Ctl::Motion(m) => Some(m.clone()),
            _ => None,
        };
        let scroll = match &ctl {
            Ctl::Scroll(s) => Some(s.clone()),
            _ => None,
        };
        move |name: String| {
            push(&log, name);
            if fired.replace(true) {
                return;
            }
            if destroy {
                widget.destroy();
                return;
            }
            let handler = id.get().unwrap();
            if let Some(k) = &ctl_weak {
                k.disconnect(handler);
            }
            if let Some(m) = &motion {
                m.disconnect(handler);
            }
            if let Some(s) = &scroll {
                s.disconnect(handler);
            }
        }
    };
    let sink = log.clone();
    let second = move || push(&sink, "second");
    let first = match &ctl {
        Ctl::Key(k) => match signal {
            "key-pressed" => {
                let id = k.connect_key_pressed(move |_| {
                    react("key-pressed!".into());
                    false
                });
                k.connect_key_pressed(move |_| {
                    second();
                    false
                });
                id
            }
            "key-released" => {
                let id = k.connect_key_released(move |_| react("key-released!".into()));
                k.connect_key_released(move |_| second());
                id
            }
            "modifiers" => {
                let id = k.connect_modifiers(move |s| {
                    react(format!("modifiers!({s})"));
                    false
                });
                k.connect_modifiers(move |_| {
                    second();
                    false
                });
                id
            }
            "focus-in" => {
                let id = k.connect_focus_in(move |_| react("focus-in!".into()));
                k.connect_focus_in(move |_| second());
                id
            }
            "focus-out" => {
                let id = k.connect_focus_out(move |_| react("focus-out!".into()));
                k.connect_focus_out(move |_| second());
                id
            }
            _ => {
                let context = simple_context(&Log::default());
                k.set_im_context_object(Some(&context)).unwrap();
                let id = k.connect_im_update(move |_| react("im-update!".into()));
                k.connect_im_update(move |_| second());
                id
            }
        },
        Ctl::Motion(m) => match signal {
            "enter" => {
                let id = m.connect_enter(move |_| react("enter!".into()));
                m.connect_enter(move |_| second());
                id
            }
            "leave" => {
                let id = m.connect_leave(move |_| react("leave!".into()));
                m.connect_leave(move |_| second());
                id
            }
            _ => {
                let id = m.connect_motion(move |_| react("motion!".into()));
                m.connect_motion(move |_| second());
                id
            }
        },
        Ctl::Scroll(s) => match signal {
            "scroll" => {
                let id = s.connect_scroll(move |_| react("scroll!".into()));
                s.connect_scroll(move |_| second());
                id
            }
            "scroll-begin" => {
                let id = s.connect_scroll_begin(move |_| react("scroll-begin!".into()));
                s.connect_scroll_begin(move |_| second());
                id
            }
            "scroll-end" => {
                let id = s.connect_scroll_end(move |_| react("scroll-end!".into()));
                s.connect_scroll_end(move |_| second());
                id
            }
            _ => {
                let id = s.connect_decelerate(move |_| react("decelerate!".into()));
                s.connect_decelerate(move |_| second());
                id
            }
        },
    };
    id.set(Some(first));
    let mut r = [0u8; 8];
    for pass in 0..2 {
        let rr = &mut r[4 * pass..4 * pass + 4];
        let t = 1000 * pass as u32;
        match kind {
            0 => {
                rr[0] = feed(
                    &c,
                    input.key(GdkEventType::KeyPress, KEY_B, KEYCODE_B, 0, 0, false),
                );
                rr[1] = feed(
                    &c,
                    input.key(
                        GdkEventType::KeyRelease,
                        KEY_B,
                        KEYCODE_B,
                        GDK_SHIFT_MASK,
                        0,
                        false,
                    ),
                );
                rr[2] = feed(&c, input.focus(true));
                rr[3] = feed(&c, input.focus(false));
            }
            1 => {
                rr[0] = feed(&c, input.crossing(GdkEventType::EnterNotify, 5.0, 6.0));
                rr[1] = feed(&c, input.pointer_motion(7.0, 8.0));
                rr[2] = feed(&c, input.crossing(GdkEventType::LeaveNotify, 50.0, 60.0));
            }
            _ => {
                rr[0] = feed(
                    &c,
                    input.scroll(GdkScrollDirection::Smooth, 0.5, 1.0, 100 + t, false),
                );
                rr[1] = feed(
                    &c,
                    input.scroll(GdkScrollDirection::Smooth, 0.5, 1.0, 110 + t, false),
                );
                rr[2] = feed(
                    &c,
                    input.scroll(GdkScrollDirection::Smooth, 0.0, 0.0, 120 + t, true),
                );
            }
        }
    }
    format!(
        "ret={},{},{},{};{},{},{},{}|{}|widget={}",
        r[0],
        r[1],
        r[2],
        r[3],
        r[4],
        r[5],
        r[6],
        r[7],
        take(&log),
        set_or_null(c.get_widget())
    )
}

/// Terminal destroy of the owner: after a handler destroyed the widget the rest of the stream is
/// refused (GTK keeps handling it); the emission that destroyed it still finishes, as in GTK.
fn destroyed_want(want: &str) -> String {
    let (rets, rest) = want.split_once('|').unwrap();
    let (log, widget) = rest.rsplit_once('|').unwrap();
    let first_second = log
        .find("second")
        .map_or(log.len(), |at| at + "second".len());
    let log = &log[..first_second];
    let rets: Vec<&str> = rets.trim_start_matches("ret=").split([',', ';']).collect();
    let _ = rets;
    format!("{log}|{widget}")
}

#[test]
fn reentrant_controller_handlers_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("re-entrant controller handlers");
    let input = Input::open();
    for (signal, kind) in REENT {
        for (destroy, name) in [(true, "destroy"), (false, "disconnect")] {
            let got = reent_row(&input, signal, kind, destroy);
            let want = table.want(&format!("reenter|{signal}.{name}"));
            if destroy && want.contains('!') {
                let (_, rest) = got.split_once('|').unwrap();
                sweep.check(signal, name, rest.to_owned(), destroyed_want(want));
            } else {
                sweep.check(signal, name, got, want.to_owned());
            }
        }
    }
    sweep.finish();
}

#[test]
fn gesture_set_window_edges_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("Gesture set_window");
    let scene = Scene::open();
    let window = scene.window();
    let child = Label::new("child");
    window
        .set_child(Some(&OwnedWidget::new(child.widget().clone())))
        .unwrap();
    child.widget().show().unwrap();
    window.widget().show().unwrap();
    let other = scene.window();
    other.widget().show().unwrap();
    assert!(scene.settle_until(|| window.widget().get_mapped() && other.widget().get_mapped()));
    let owner = window.widget();
    let gesture = GestureDrag::new(&owner).unwrap();
    let log: Log = Rc::default();
    let sink = log.clone();
    gesture.connect_property_changed(move |n| push(&sink, format!("notify:{n}")));
    let own = native_window(&owner);
    let row = |g: &GestureDrag, log: &Log| {
        let current = match g.get_window() {
            None => "null",
            Some(w) if w == own => "own",
            Some(_) => "set",
        };
        format!("{current}|{}", take(log))
    };
    let foreign = gesture.set_window(Some(&native_window(&other.widget())));
    sweep.check(
        "set_window",
        "foreign",
        row(&gesture, &log),
        table.want("set_window|foreign").to_owned(),
    );
    sweep.check("set_window", "foreign refused", foreign.is_err(), true);
    // GTK's "parent" row: a window whose user data is an ancestor of the gesture widget.
    let child_gesture = GestureDrag::new(child.widget()).unwrap();
    let parent = child_gesture.set_window(Some(&own));
    sweep.check(
        "set_window",
        "parent",
        format!("{}|-", set_or_null(child_gesture.get_window())),
        table.want("set_window|parent").to_owned(),
    );
    sweep.check("set_window", "parent refused", parent.is_err(), true);
    gesture.set_window(Some(&own)).unwrap();
    sweep.check(
        "set_window",
        "own",
        row(&gesture, &log),
        table.want("set_window|own").to_owned(),
    );
    gesture.set_window(Some(&own)).unwrap();
    sweep.check(
        "set_window",
        "own again",
        row(&gesture, &log),
        table.want("set_window|own_again").to_owned(),
    );
    gesture.set_window(None).unwrap();
    sweep.check(
        "set_window",
        "unset",
        row(&gesture, &log),
        table.want("set_window|unset").to_owned(),
    );
    gesture.set_window(Some(&own)).unwrap();
    take(&log);
    owner.destroy();
    let kept = match gesture.get_window() {
        Some(_) => "set",
        None => "null",
    };
    sweep.check(
        "set_window",
        "destroyed keeps",
        format!("{kept}|{}", take(&log)),
        table.want("set_window|destroyed_keeps").to_owned(),
    );
    // Terminal destroy of the owner: GTK unsets the window of a widget-less gesture (notify);
    // HexTk refuses (Expired) and keeps it.
    let unset = gesture.set_window(None);
    sweep.check(
        "set_window",
        "destroyed unset refused",
        unset.is_err(),
        true,
    );
    sweep.check(
        "set_window",
        "destroyed unset silent",
        take(&log),
        "-".to_owned(),
    );
    assert_eq!(
        table.want("set_window|destroyed_unset"),
        "null|notify:window"
    );
    other.widget().destroy();
    sweep.finish();
}

fn pad_event(button: u32, mode: u32) -> GdkEvent {
    let mut event = GdkEvent::new(GdkEventType::PadButtonPress);
    event
        .set_payload(GdkEventPayload::PadButton {
            time: 500,
            group: 0,
            button,
            mode,
        })
        .unwrap();
    event
}

fn pad_axis(kind: GdkEventType, index: u32, mode: u32, value: f64) -> GdkEvent {
    let mut event = GdkEvent::new(kind);
    event
        .set_payload(GdkEventPayload::PadAxis {
            time: 500,
            group: 0,
            index,
            mode,
            value,
        })
        .unwrap();
    event
}

fn pad_group(log: &Log) -> WidgetActionGroup {
    let group = WidgetActionGroup::new();
    for name in ["undo", "redo", "zoom", "any"] {
        let sink = log.clone();
        group
            .add_action(
                name,
                true,
                Rc::new(move |parameter| {
                    let value = parameter
                        .and_then(|p| p.downcast_ref::<f64>())
                        .map_or(String::new(), |v| format!(":{}", d(*v)));
                    push(&sink, format!("activate({name}{value})"));
                    Ok(())
                }),
            )
            .unwrap();
    }
    group
}

#[test]
fn pad_controller_constructor_properties_and_actions_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("PadController");
    let input = Input::open();
    let scene = Scene::open();
    let window: Window = scene.window();
    let log: Log = Rc::default();
    let group = pad_group(&log);
    let pad = PadController::new(&window, group.clone(), None).unwrap();
    let c = pad.controller();
    let same_group = |p: &PadController| match p.get_property(PadControllerProperty::ActionGroup) {
        PadControllerPropertyValue::ActionGroup(current) if current.same_group(&group) => "same",
        _ => "other",
    };
    let pad_value = |p: &PadController| match p.get_property(PadControllerProperty::Pad) {
        PadControllerPropertyValue::Pad(Some(_)) => "set",
        _ => "null",
    };
    let phase = match c.get_propagation_phase() {
        PropagationPhase::Capture => 1,
        _ => -1,
    };
    sweep.check(
        "properties",
        "read",
        format!(
            "group={}|pad={}|phase={phase}|widget={}",
            same_group(&pad),
            pad_value(&pad),
            flag(c.get_widget().is_some())
        ),
        table.want("pad|props").to_owned(),
    );
    let writes = [
        pad.set_property(
            PadControllerProperty::ActionGroup,
            PadControllerPropertyValue::ActionGroup(WidgetActionGroup::new()),
        ),
        pad.set_property(
            PadControllerProperty::Pad,
            PadControllerPropertyValue::Pad(None),
        ),
    ];
    sweep.check(
        "properties",
        "construct-only writes",
        format!("group={}|{}", same_group(&pad), take(&log)),
        table.want("pad|props_write").to_owned(),
    );
    sweep.check(
        "properties",
        "writes refused",
        writes.iter().all(Result::is_err),
        true,
    );
    sweep.check(
        "events",
        "no action",
        format!("button0={}", feed(&c, pad_event(0, 0))),
        table.want("pad|unset").to_owned(),
    );
    pad.set_action(PadActionType::Button, 0, -1, "Undo", "undo")
        .unwrap();
    let step = |sweep: &mut Sweep, key: &str, event: GdkEvent| {
        let r = feed(&c, event);
        sweep.check(
            "events",
            key,
            format!("ret={r}|{}", take(&log)),
            table.want(&format!("pad|{key}")).to_owned(),
        );
    };
    step(&mut sweep, "set_action.match", pad_event(0, 3));
    step(&mut sweep, "set_action.other_button", pad_event(1, 0));
    let entry = |action_type, index, mode, label: &str, name: &str| PadActionEntry {
        action_type,
        index,
        mode,
        label: label.to_owned(),
        action_name: name.to_owned(),
    };
    pad.set_action_entries(&[
        entry(PadActionType::Button, 1, 2, "Redo", "redo"),
        entry(PadActionType::Ring, -1, -1, "Zoom", "zoom"),
        entry(PadActionType::Button, -1, -1, "Any", "any"),
    ])
    .unwrap();
    step(&mut sweep, "entries.button1_mode2", pad_event(1, 2));
    step(&mut sweep, "entries.button1_mode0", pad_event(1, 0));
    step(&mut sweep, "entries.button0", pad_event(0, 0));
    step(
        &mut sweep,
        "entries.ring",
        pad_axis(GdkEventType::PadRing, 0, 0, 0.25),
    );
    step(
        &mut sweep,
        "entries.strip",
        pad_axis(GdkEventType::PadStrip, 0, 0, 0.25),
    );
    pad.set_action_entries(&[]).unwrap();
    step(&mut sweep, "entries.empty_list", pad_event(5, 0));
    pad.set_action(PadActionType::Button, 7, 0, "Missing", "missing")
        .unwrap();
    step(&mut sweep, "set_action.missing_action", pad_event(7, 0));
    window.widget().destroy();
    sweep.check(
        "life",
        "window destroyed",
        format!("widget={}|{}", set_or_null(c.get_widget()), take(&log)),
        table.want("pad|destroyed").to_owned(),
    );
    pad.set_action(PadActionType::Strip, 0, 0, "Strip", "zoom")
        .unwrap();
    sweep.check(
        "life",
        "destroyed properties",
        format!(
            "group={}|pad={}|{}",
            same_group(&pad),
            pad_value(&pad),
            take(&log)
        ),
        table.want("pad|destroyed_props").to_owned(),
    );
    // Terminal destroy of the owner: GTK's pad controller still activates actions for events
    // fed after its window is destroyed; HexTk refuses them (Expired) and activates nothing.
    let refused = c.handle_event(&pad_event(0, 0)).is_err();
    sweep.check(
        "life",
        "destroyed event refused",
        format!("{refused}|{}", take(&log)),
        "true|-".to_owned(),
    );
    assert_eq!(table.want("pad|destroyed_event"), "ret=1|activate(undo)");
    // Constructor edges: a non-pad device is refused (GTK returns NULL with a critical); a
    // destroyed window is refused by the owner rule (GTK attaches, probe "object|widget=set").
    let window = scene.window();
    let not_pad = PadController::new(
        &window,
        WidgetActionGroup::new(),
        Some(input.pointer.clone()),
    );
    sweep.check(
        "constructor",
        "not a pad",
        if not_pad.is_err() { "null" } else { "object" }.to_owned(),
        table.want("pad|ctor.not_pad").to_owned(),
    );
    window.widget().destroy();
    let destroyed = PadController::new(&window, WidgetActionGroup::new(), None);
    sweep.check(
        "constructor",
        "destroyed window refused",
        destroyed.is_err(),
        true,
    );
    assert_eq!(table.want("pad|ctor.destroyed_window"), "object|widget=set");
    sweep.finish();
}
