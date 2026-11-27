//! Module: hex_toolkit.tests.verify_gtk.k09.paned
//! Purpose: Sweep GtkPaned members, child properties, properties, keybinding signals,
//! guarded inputs and the Paned/HPaned/VPaned constructors against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/paned.out (V/probes/gtk-k09/paned.c). Each row builds a
//! fresh horizontal pane holding a in the first slot, places it in the phase and logs notify
//! names and child-notify names. GTK's disposed pane takes property writes and packs b;
//! terminal destroy refuses them. GTK aborts in cycle-handle-focus on a destroyed pane, so
//! terminal destroy alone defines those two steps.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{Hook, Log, SignalCase, check_signal, destroyed_or, refused};
use crate::gtk_k09_support::{KEY_FIELDS, b01, kid, watch, wname};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::paned::{Paned, PanedChildId, PanedError, PanedSlot};
use hex_toolkit::range::RangeAction;
use hex_toolkit::widget_layout::WidgetLayoutAxis;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::{PanedFocusAction, PanedProperty, PanedPropertyValue};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/paned.out");
const PROPS: [&str; 3] = ["position", "position-set", "wide-handle"];
/// GTK's disposed pane takes the writes and packs b; terminal destroy refuses them.
const DESTROYED_ROWS: [(&str, &str); 6] = [
    ("set_position", "0 0 0 | null null ||[]"),
    ("set_position unset", "0 0 0 | null null ||[]"),
    ("set_wide_handle", "0 0 0 | null null ||[]"),
    ("add2", "0 0 0 | null null ||[]"),
    ("pack2", "0 0 0 | null null ||[]"),
    ("pack1 occupied", "0 0 0 | null null ||[]"),
];
/// GTK aborts (gtk_paned_find_neighbours) when cycle-handle-focus runs on its destroyed pane:
/// the destroying handler ran once and nothing runs afterwards.
const CRASHED_STEPS: [(&str, &str); 2] = [
    ("signal|cycle-handle-focus destroy", "1,0|"),
    ("signal|cycle-handle-focus after", "0,0|"),
];
/// GTK sets a second pane pointer to a child that already has a parent (after warning
/// "Can't set a parent on widget which has a parent"); HexTk refuses the double admission.
const MISUSE_ROWS: [(&str, &str); 2] = [
    ("pack2 own child", "0 0 0 | a null | a:0,1|[]"),
    ("position property -3", "0 0 0 | a null | a:0,1|[]"),
];

struct Subject {
    paned: Paned,
    a: PanedChildId,
    b: OwnedWidget,
    owned: OwnedWidget,
}

impl Subject {
    fn make(log: &Log) -> Self {
        let paned = Paned::new(WidgetLayoutAxis::Horizontal);
        let a = paned.add_first(kid("a", log)).unwrap();
        let owned = OwnedWidget::new(paned.clone());
        Self {
            paned,
            a,
            b: kid("b", log),
            owned,
        }
    }
}

fn policy(paned: &Paned, slot: PanedSlot) -> String {
    paned.child(slot).map_or_else(String::new, |child| {
        format!(
            " {}:{},{}",
            child.widget.get_name(),
            b01(child.policy.resize),
            b01(child.policy.shrink)
        )
    })
}

fn state(paned: &Paned) -> String {
    let snapshot = paned.snapshot();
    let name = |slot| wname(paned.child(slot).map(|c| c.widget).as_ref());
    // The probe prints a's policy then b's; a sits first unless it was removed.
    let mut policies = [
        policy(paned, PanedSlot::First),
        policy(paned, PanedSlot::Second),
    ];
    if policies[0].starts_with(" b") {
        policies.swap(0, 1);
    }
    format!(
        "{} {} {} | {} {} |{}{}",
        snapshot.history.position,
        b01(snapshot.history.explicitly_set),
        b01(snapshot.wide_handle),
        name(PanedSlot::First),
        name(PanedSlot::Second),
        policies[0],
        policies[1]
    )
}

type Member = fn(&Subject) -> String;

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("set_position", |s| {
            let _ = s.paned.set_position(30);
            let _ = s.paned.set_position(30);
            state(&s.paned)
        }),
        ("set_position unset", |s| {
            let _ = s.paned.set_position(30);
            String::new()
        }),
        ("set_wide_handle", |s| {
            let _ = s.paned.set_wide_handle(true);
            let _ = s.paned.set_wide_handle(true);
            state(&s.paned)
        }),
        ("add2", |s| {
            let _ = s.paned.add_second(s.b.clone());
            state(&s.paned)
        }),
        ("pack2", |s| {
            let _ = s.paned.pack_second(s.b.clone(), false, false);
            state(&s.paned)
        }),
        ("pack1 occupied", |s| {
            let _ = s.paned.pack_first(s.b.clone(), true, false);
            state(&s.paned)
        }),
        ("remove", |s| {
            let _ = s.paned.remove(s.a);
            state(&s.paned)
        }),
        ("get_handle_window", |s| {
            let window = s.paned.get_handle_window();
            (if window.is_some() { "window" } else { "null" }).to_owned()
        }),
        ("getters", |s| state(&s.paned)),
    ]
}

#[test]
fn paned_members_and_packing_act_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("paned members");
        for phase in Phase::ALL {
            for (name, run) in members() {
                let log = Log::default();
                let s = Subject::make(&log);
                let _placed = scene.place(&s.owned, phase);
                watch(&s.paned.widget(), &PROPS, &log);
                let mut result = run(&s);
                if name == "set_position unset" {
                    log.take();
                    let _ = s.paned.set_position(-1);
                    result = state(&s.paned);
                }
                let got = format!("{result}|{}", log.take());
                let gtk = table.want(&format!("paned.{}|{name}", phase.label()));
                let want = if phase == Phase::Destroyed {
                    destroyed_or(&DESTROYED_ROWS, name, gtk)
                } else {
                    gtk
                };
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

fn show_prop(paned: &Paned, name: &str) -> String {
    let snapshot = paned.snapshot();
    match name {
        "position" => snapshot.history.position.to_string(),
        "position-set" => snapshot.history.explicitly_set.to_string(),
        _ => snapshot.wide_handle.to_string(),
    }
}

fn write_prop(paned: &Paned, name: &str) {
    let (property, value) = match name {
        "position" => (PanedProperty::Position, PanedPropertyValue::Position(25)),
        "position-set" => (PanedProperty::PositionSet, PanedPropertyValue::Bool(true)),
        _ => (PanedProperty::WideHandle, PanedPropertyValue::Bool(true)),
    };
    let _ = paned.set_property(property, value);
}

#[test]
fn paned_properties_and_child_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("paned properties");
        for phase in Phase::ALL {
            for name in PROPS {
                let log = Log::default();
                let s = Subject::make(&log);
                let _placed = scene.place(&s.owned, phase);
                watch(&s.paned.widget(), &PROPS, &log);
                log.take();
                let default = show_prop(&s.paned, name);
                write_prop(&s.paned, name);
                let first = log.take();
                write_prop(&s.paned, name);
                let after = show_prop(&s.paned, name);
                let got = format!("{default}|{after}|{first}|{}", log.take());
                let gtk = table.want(&format!("paned.{}|prop:{name}", phase.label()));
                let refused = refused(gtk);
                let want = if phase == Phase::Destroyed {
                    refused.as_str()
                } else {
                    gtk
                };
                sweep.check(name, phase.label(), got.as_str(), want);
            }
            for (name, value) in [("resize", true), ("shrink", false)] {
                let log = Log::default();
                let s = Subject::make(&log);
                let _placed = scene.place(&s.owned, phase);
                log.take();
                let key = format!("paned.{}|child:{name}", phase.label());
                let Ok(default) = s.paned.child_property(s.a, name) else {
                    sweep.check(name, phase.label(), "unparented", table.want(&key));
                    continue;
                };
                let _ = s.paned.set_child_property(s.a, name, value);
                let first = log.take();
                let _ = s.paned.set_child_property(s.a, name, value);
                let after = s.paned.child_property(s.a, name).unwrap();
                let got = format!(
                    "{}|{}|{first}|{}",
                    i32::from(default),
                    i32::from(after),
                    log.take()
                );
                sweep.check(name, phase.label(), got.as_str(), table.want(&key));
            }
        }
        sweep.finish();
    });
}

fn focus_case(paned: &Paned, action: PanedFocusAction) -> SignalCase {
    let (p, q, r) = (paned.clone(), paned.clone(), paned.clone());
    SignalCase {
        widget: paned.widget(),
        connect: Box::new(move |hook: Hook| {
            Some(p.connect_focus_action(action, false, move |_| {
                hook();
                false
            }))
        }),
        disconnect: Rc::new(move |id| q.disconnect_focus_action(action, false, id)),
        trigger: Box::new(move || {
            let _ = r.focus_action(action);
        }),
    }
}

fn move_case(paned: &Paned) -> SignalCase {
    let (p, q, r) = (paned.clone(), paned.clone(), paned.clone());
    SignalCase {
        widget: paned.widget(),
        connect: Box::new(move |hook: Hook| {
            Some(p.connect_move_handle(move |_| {
                hook();
                false
            }))
        }),
        disconnect: Rc::new(move |id| q.disconnect_move_handle(id)),
        trigger: Box::new(move || {
            let _ = r.move_handle(RangeAction::StepRight);
        }),
    }
}

#[test]
fn paned_keybinding_signals_return_dispatch_and_die_with_the_pane_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("paned signals");
        let log = Log::default();
        // Unfocused, mapped: every default refuses and the divider stays.
        let s = Subject::make(&log);
        let _ = s.paned.add_second(s.b.clone());
        let _placed = scene.place(&s.owned, Phase::Mapped);
        let _ = s.paned.set_position(20);
        let emits: [(&str, Box<dyn Fn() -> bool>); 4] = [
            (
                "accept-position",
                Box::new(|| s.paned.accept_position().unwrap()),
            ),
            (
                "cancel-position",
                Box::new(|| s.paned.cancel_position().unwrap()),
            ),
            (
                "toggle-handle-focus",
                Box::new(|| s.paned.toggle_handle_focus().unwrap()),
            ),
            (
                "move-handle",
                Box::new(|| s.paned.move_handle(RangeAction::StepRight).unwrap()),
            ),
        ];
        for (name, emit) in emits {
            let got = format!("{}|{}", i32::from(emit()), s.paned.position());
            sweep.check(
                name,
                "emit",
                got.as_str(),
                table.want(&format!("emit|{name}")),
            );
        }
        let actions = [
            ("accept-position", Some(PanedFocusAction::AcceptPosition)),
            ("cancel-position", Some(PanedFocusAction::CancelPosition)),
            (
                "cycle-child-focus",
                Some(PanedFocusAction::CycleChildFocus { reversed: false }),
            ),
            (
                "cycle-handle-focus",
                Some(PanedFocusAction::CycleHandleFocus { reversed: false }),
            ),
            (
                "toggle-handle-focus",
                Some(PanedFocusAction::ToggleHandleFocus),
            ),
            ("move-handle", None),
        ];
        for (name, action) in actions {
            let s = Subject::make(&log);
            let _ = s.paned.add_second(s.b.clone());
            let _placed = scene.place(&s.owned, Phase::Mapped);
            let case = match action {
                Some(action) => focus_case(&s.paned, action),
                None => move_case(&s.paned),
            };
            if name == "cycle-handle-focus" {
                assert_eq!(table.want("signal|cycle-handle-focus"), "crash");
                let steps = crate::gtk_k08_support::signal_steps(&case);
                for (step, got) in steps {
                    let key = format!("signal|{name} {step}");
                    let want = destroyed_or(
                        &CRASHED_STEPS,
                        &key,
                        table.values(&key).first().copied().unwrap_or("?"),
                    );
                    sweep.check(name, step, format!("{got}|").as_str(), want);
                }
                continue;
            }
            check_signal(&mut sweep, &table, name, &case);
        }
        sweep.finish();
    });
}

#[test]
fn paned_inputs_at_their_limits_and_constructors_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("paned limits and constructors");
        let log = Log::default();
        let s = Subject::make(&log);
        watch(&s.paned.widget(), &PROPS, &log);
        log.take();
        let mut row = |name: &str, got: String| {
            let gtk = table.want(&format!("boundary|{name}"));
            let want = destroyed_or(&MISUSE_ROWS, name, gtk);
            sweep.check(name, "boundary", got.as_str(), want);
        };
        let _ = s.paned.set_position(-7);
        row(
            "set_position -7",
            format!("{}|{}", state(&s.paned), log.take()),
        );
        let _ = s.paned.add_first(s.b.clone());
        row(
            "add1 occupied",
            format!("{}|{}", state(&s.paned), log.take()),
        );
        let a = s.paned.child(PanedSlot::First).unwrap().object;
        assert!(s.paned.pack_second(a, true, true).is_err());
        row(
            "pack2 own child",
            format!("{}|{}", state(&s.paned), log.take()),
        );
        let refused = s
            .paned
            .set_property(PanedProperty::Position, PanedPropertyValue::Position(-3))
            .is_err();
        assert!(refused, "a negative position property is out of range");
        row(
            "position property -3",
            format!("{}|{}", state(&s.paned), log.take()),
        );
        let empty = Paned::new(WidgetLayoutAxis::Vertical);
        let name = |slot| wname(empty.child(slot).map(|c| c.widget).as_ref());
        row(
            "empty getters",
            format!(
                "{} {}|{}",
                name(PanedSlot::First),
                name(PanedSlot::Second),
                log.take()
            ),
        );
        for (name, paned) in [
            (
                "paned new horizontal",
                Paned::new(WidgetLayoutAxis::Horizontal),
            ),
            ("paned new vertical", Paned::new(WidgetLayoutAxis::Vertical)),
            ("hpaned new", Paned::horizontal()),
            ("vpaned new", Paned::vertical()),
        ] {
            let snapshot = paned.snapshot();
            let got = format!(
                "{} {} {} {} {}",
                i32::from(paned.orientation() == WidgetLayoutAxis::Vertical),
                paned.position(),
                snapshot.minimum_position,
                snapshot.maximum_position,
                b01(paned.wide_handle())
            );
            sweep.check(
                name,
                "ctor",
                got.as_str(),
                table.want(&format!("ctor|{name}")),
            );
        }
        sweep.finish();
    });
}

/// A PanedClass subclass whose six action handlers log "class" and chain to the defaults.
struct LoggingPaned(Log);

impl hex_toolkit::PanedClass for LoggingPaned {
    fn cycle_child_focus(&self, paned: &Paned, reversed: bool) -> Result<bool, PanedError> {
        self.0.push("class");
        paned.cycle_child_focus_default(reversed)
    }

    fn toggle_handle_focus(&self, paned: &Paned) -> Result<bool, PanedError> {
        self.0.push("class");
        paned.toggle_handle_focus_default()
    }

    fn move_handle(&self, paned: &Paned, action: RangeAction) -> Result<bool, PanedError> {
        self.0.push("class");
        paned.move_handle_default(action)
    }

    fn cycle_handle_focus(&self, paned: &Paned, reversed: bool) -> Result<bool, PanedError> {
        self.0.push("class");
        paned.cycle_handle_focus_default(reversed)
    }

    fn accept_position(&self, paned: &Paned) -> Result<bool, PanedError> {
        self.0.push("class");
        paned.accept_position_default()
    }

    fn cancel_position(&self, paned: &Paned) -> Result<bool, PanedError> {
        self.0.push("class");
        paned.cancel_position_default()
    }
}

#[test]
fn paned_action_vfuncs_run_between_handlers_and_after_handlers_and_stop_at_destroy() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("paned vfuncs");
        let actions = [
            ("accept-position", Some(PanedFocusAction::AcceptPosition)),
            ("cancel-position", Some(PanedFocusAction::CancelPosition)),
            (
                "cycle-child-focus",
                Some(PanedFocusAction::CycleChildFocus { reversed: false }),
            ),
            (
                "cycle-handle-focus",
                Some(PanedFocusAction::CycleHandleFocus { reversed: false }),
            ),
            (
                "toggle-handle-focus",
                Some(PanedFocusAction::ToggleHandleFocus),
            ),
            ("move-handle", None),
        ];
        for (name, action) in actions {
            let log = Log::default();
            let paned = Paned::with_class(
                WidgetLayoutAxis::Horizontal,
                Rc::new(LoggingPaned(log.clone())),
            );
            let kids = Log::default();
            paned.add_first(kid("a", &kids)).unwrap();
            paned.add_second(kid("b", &kids)).unwrap();
            let owned = OwnedWidget::new(paned.clone());
            let placed = scene.place(&owned, Phase::Mapped);
            let (normal, after) = (log.hook("handler"), log.hook("after"));
            let emit = || match action {
                Some(action) => {
                    let _ = paned.focus_action(action);
                }
                None => {
                    let _ = paned.move_handle(RangeAction::StepRight);
                }
            };
            match action {
                Some(action) => {
                    paned.connect_focus_action(action, false, move |_| {
                        normal();
                        false
                    });
                    paned.connect_focus_action(action, true, move |_| {
                        after();
                        false
                    });
                }
                None => {
                    paned.connect_move_handle(move |_| {
                        normal();
                        false
                    });
                    paned.connect_move_handle_after(move |_| {
                        after();
                        false
                    });
                }
            }
            emit();
            let got = log.take();
            sweep.check(
                name,
                "mapped",
                got.as_str(),
                table.want(&format!("vfunc|{name}")),
            );
            // Terminal destroy: neither handlers nor the class run on a destroyed pane.
            paned.widget().destroy();
            emit();
            sweep.check(name, "destroyed", log.take().as_str(), "[]");
            drop(placed);
        }
        sweep.finish();
    });
}
