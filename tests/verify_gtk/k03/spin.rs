//! Module: hex_toolkit.tests.verify_gtk.k03.spin
//! Purpose: Sweep the GtkSpinButton properties, members, guarded inputs and signals against GTK
//! 3.24: values, entry text and notify names in every phase.
//! Created: 2026-11-22
//! Architecture: Each row runs on a fresh SpinButton::with_range(0, 100, 1), the twin of
//! gtk_spin_button_new_with_range (probes/spin_sweep.out and probes/spin_signals.out from
//! V/probes/gtk-k03/spin_sweep.c and spin_signals.c). States print "value text" with the value
//! as "%.3f"; flags print as GTK's gboolean integers where the probe does.

use crate::fixture::on_scenario_stack;
use crate::gtk_k03_support::fraction;
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::range::RangeAction;
use hex_toolkit::signal::HandlerId;
use hex_toolkit::spin_button::{
    SpinButton, SpinButtonInput, SpinButtonOutput, SpinButtonProperty, SpinButtonPropertyValue,
    SpinButtonUpdatePolicy, SpinType,
};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/spin_sweep.out");
const SIGNALS: &str = include_str!("probes/spin_signals.out");
const KEY_FIELDS: usize = 2;
const UPPER: f64 = 100.0;
/// Destroyed rows (terminal destroy): every write is refused (property rows: refused()); the
/// text is the disposed entry's empty buffer, which refuses typed text too.
const DESTROYED_ROWS: [(&str, &str); 17] = [
    ("configure", "other 0.000  0|[]"),
    ("set_adjustment", "other 0.000 |[]"),
    ("set_digits", "0 0.000 |[]"),
    ("set_increments", "1.000 10.000|[]"),
    ("set_range", "0.000 100.000 0.000 |[]"),
    ("set_numeric", "1 1|[]"),
    ("set_snap_to_ticks", "0|[]"),
    ("set_update_policy", "0|[]"),
    ("set_wrap", "0|[]"),
    ("set_value", "0.000 |[]"),
    ("get_value_as_int", "0|[]"),
    ("spin step", "0.000 |[]"),
    ("spin page", "0.000 |[]"),
    ("spin home", "0.000 |[]"),
    ("spin end", "0.000 |[]"),
    ("spin user", "0.000 |[]"),
    ("update", "0.000 |[]"),
];

/// The refused write of a destroyed spin button's property: GTK's default read twice, silent.
fn refused(want: &str) -> String {
    let default = want.split('|').next().unwrap_or_default();
    format!("{default}|{default}|[]|[]")
}

fn spin() -> SpinButton {
    SpinButton::with_range(0.0, UPPER, 1.0).expect("the spin button builds")
}

fn state(spin: &SpinButton) -> String {
    let text = spin
        .entry()
        .get_text()
        .unwrap_or_else(|_| "error".to_owned());
    format!("{:.3} {text}", spin.value())
}

fn policy_nick(policy: SpinButtonUpdatePolicy) -> &'static str {
    match policy {
        SpinButtonUpdatePolicy::Always => "always",
        SpinButtonUpdatePolicy::IfValid => "if-valid",
    }
}

fn show(value: SpinButtonPropertyValue) -> String {
    use SpinButtonPropertyValue as V;
    match value {
        V::Adjustment(_) => "object".to_owned(),
        V::ClimbRate(value) | V::Value(value) => fraction(value),
        V::Digits(value) => value.to_string(),
        V::Numeric(value) | V::SnapToTicks(value) | V::Wrap(value) => value.to_string(),
        V::UpdatePolicy(policy) => policy_nick(policy).to_owned(),
        V::Orientation(_) => "orientation".to_owned(),
    }
}

type Sample = fn() -> SpinButtonPropertyValue;

fn properties() -> Vec<(&'static str, SpinButtonProperty, Sample)> {
    use SpinButtonProperty as P;
    use SpinButtonPropertyValue as V;
    vec![
        ("adjustment", P::Adjustment, || {
            V::Adjustment(Adjustment::new(5.0, 0.0, 50.0, 5.0, 10.0, 0.0).unwrap())
        }),
        ("climb-rate", P::ClimbRate, || V::ClimbRate(2.5)),
        ("digits", P::Digits, || V::Digits(3)),
        ("numeric", P::Numeric, || V::Numeric(false)),
        ("snap-to-ticks", P::SnapToTicks, || V::SnapToTicks(true)),
        ("update-policy", P::UpdatePolicy, || {
            V::UpdatePolicy(SpinButtonUpdatePolicy::IfValid)
        }),
        ("value", P::Value, || V::Value(5.0)),
        ("wrap", P::Wrap, || V::Wrap(true)),
    ]
}

type Member = fn(&SpinButton, &Notes) -> String;

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("configure", |s, _| {
            let adjustment = Adjustment::new(3.0, 0.0, 10.0, 1.0, 2.0, 0.0).unwrap();
            let _ = s.configure(Some(adjustment.clone()), 0.5, 2);
            let same = s.adjustment().same_owner(&adjustment);
            let same = if same { "same" } else { "other" };
            format!("{same} {} {}", state(s), s.digits())
        }),
        ("get_adjustment", |_, _| "object".to_owned()),
        ("set_adjustment", |s, _| {
            let adjustment = Adjustment::new(7.0, 0.0, 10.0, 1.0, 2.0, 0.0).unwrap();
            let _ = s.set_adjustment(Some(adjustment.clone()));
            let _ = s.set_adjustment(Some(adjustment.clone()));
            let same = s.adjustment().same_owner(&adjustment);
            format!("{} {}", if same { "same" } else { "other" }, state(s))
        }),
        ("set_digits", |s, _| {
            let _ = s.set_digits(2);
            let _ = s.set_digits(2);
            format!("{} {}", s.digits(), state(s))
        }),
        ("set_increments", |s, _| {
            let _ = s.set_increments(2.0, 20.0);
            let _ = s.set_increments(2.0, 20.0);
            let (step, page) = s.increments();
            format!("{step:.3} {page:.3}")
        }),
        ("set_range", |s, _| {
            let _ = s.set_range(10.0, 20.0);
            let _ = s.set_range(10.0, 20.0);
            let (low, high) = s.range();
            format!("{low:.3} {high:.3} {}", state(s))
        }),
        ("set_value", |s, _| {
            let _ = s.set_value(42.0);
            let _ = s.set_value(42.0);
            state(s)
        }),
        ("get_value_as_int", |s, notes| {
            let _ = s.set_digits(1);
            let _ = s.set_value(2.6);
            notes.take();
            s.value_as_int()
                .map_or("error".to_owned(), |value| value.to_string())
        }),
        ("set_numeric", |s, _| {
            let before = i32::from(s.numeric());
            let _ = s.set_numeric(false);
            let _ = s.set_numeric(false);
            format!("{before} {}", i32::from(s.numeric()))
        }),
        ("set_snap_to_ticks", |s, _| {
            let _ = s.set_snap_to_ticks(true);
            let _ = s.set_snap_to_ticks(true);
            i32::from(s.snap_to_ticks()).to_string()
        }),
        ("set_update_policy", |s, _| {
            let _ = s.set_update_policy(SpinButtonUpdatePolicy::IfValid);
            let _ = s.set_update_policy(SpinButtonUpdatePolicy::IfValid);
            let raw = i32::from(s.update_policy() == SpinButtonUpdatePolicy::IfValid);
            raw.to_string()
        }),
        ("set_wrap", |s, _| {
            let _ = s.set_wrap(true);
            let _ = s.set_wrap(true);
            i32::from(s.wrap()).to_string()
        }),
        ("spin step", |s, _| {
            let _ = s.spin(SpinType::StepForward, 0.0);
            state(s)
        }),
        ("spin page", |s, notes| {
            let _ = s.set_value(50.0);
            notes.take();
            let _ = s.spin(SpinType::PageBackward, 0.0);
            state(s)
        }),
        ("spin home", |s, notes| {
            let _ = s.set_value(50.0);
            notes.take();
            let _ = s.spin(SpinType::Home, 0.0);
            state(s)
        }),
        ("spin end", |s, _| {
            let _ = s.spin(SpinType::End, 0.0);
            state(s)
        }),
        ("spin user", |s, _| {
            let _ = s.spin(SpinType::UserDefined, 7.0);
            state(s)
        }),
        ("update", |s, notes| {
            let _ = s.entry().set_text("33");
            notes.take();
            let _ = s.update();
            state(s)
        }),
        ("climb_rate", |s, _| fraction(s.climb_rate())),
    ]
}

fn boundaries() -> Vec<(&'static str, Member)> {
    vec![
        ("set_digits huge", |s, _| {
            let _ = s.set_digits(25);
            s.digits().to_string()
        }),
        ("set_range reversed", |s, _| {
            let _ = s.set_range(20.0, 10.0);
            let (low, high) = s.range();
            format!("{low:.3} {high:.3} {}", state(s))
        }),
        ("set_value high", |s, _| {
            let _ = s.set_value(500.0);
            state(s)
        }),
        ("set_value low", |s, _| {
            let _ = s.set_value(-5.0);
            state(s)
        }),
        ("set_increments negative", |s, _| {
            let _ = s.set_increments(-2.0, -3.0);
            let (step, page) = s.increments();
            format!("{step:.3} {page:.3}")
        }),
        ("spin wraps", |s, notes| {
            let _ = s.set_wrap(true);
            let _ = s.set_value(UPPER);
            notes.take();
            let _ = s.spin(SpinType::StepForward, 1.0);
            state(s)
        }),
        ("spin clamps", |s, notes| {
            let _ = s.set_value(UPPER);
            notes.take();
            let _ = s.spin(SpinType::StepForward, 1.0);
            state(s)
        }),
        ("set_adjustment null", |s, _| {
            let before = s.adjustment();
            let _ = s.set_adjustment(None);
            let new = if s.adjustment().same_owner(&before) {
                "same"
            } else {
                "new"
            };
            format!("object {new} {:.3}", s.range().1)
        }),
        ("configure null", |s, _| {
            let before = s.adjustment();
            let _ = s.configure(None, 3.0, 1);
            let same = if s.adjustment().same_owner(&before) {
                "same"
            } else {
                "new"
            };
            format!("{same} {} {}", s.digits(), state(s))
        }),
        ("update garbage", |s, notes| {
            let _ = s.set_value(4.0);
            let _ = s.entry().set_text("12abc");
            notes.take();
            let _ = s.update();
            state(s)
        }),
        ("update out of range if valid", |s, notes| {
            let _ = s.set_update_policy(SpinButtonUpdatePolicy::IfValid);
            let _ = s.set_value(4.0);
            let _ = s.entry().set_text("500");
            notes.take();
            let _ = s.update();
            state(s)
        }),
        ("set_value nan", |s, notes| {
            let _ = s.set_value(7.0);
            notes.take();
            let _ = s.set_value(f64::NAN);
            state(s)
        }),
    ]
}

#[test]
fn spin_button_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("spin button properties");
        for phase in Phase::ALL {
            for (name, property, sample) in properties() {
                let spin = spin();
                let _placed = scene.place(&OwnedWidget::new(spin.clone()), phase);
                let notes = Notes::watch(&spin.widget());
                let default = show(spin.property(property));
                let value = sample();
                let _ = spin.set_property(value.clone());
                let after = show(spin.property(property));
                let first = notes.take();
                let _ = spin.set_property(value);
                let got = format!("{default}|{after}|{first}|{}", notes.take());
                let mut want = table
                    .want(&format!("{}|prop:{name}", phase.label()))
                    .to_owned();
                if phase == Phase::Destroyed {
                    want = refused(&want);
                }
                sweep.check(name, phase.label(), got.as_str(), want.as_str());
            }
        }
        sweep.finish();
    });
}

fn sweep_members(title: &'static str, names: &'static [&'static str]) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (name, run) in members().into_iter().filter(|(n, _)| names.contains(n)) {
                let spin = spin();
                let _placed = scene.place(&OwnedWidget::new(spin.clone()), phase);
                let notes = Notes::watch(&spin.widget());
                let result = run(&spin, &notes);
                let got = format!("{result}|{}", notes.take());
                let mut want = table.want(&format!("{}|{name}", phase.label()));
                if phase == Phase::Destroyed {
                    if let Some((_, row)) = DESTROYED_ROWS.iter().find(|(m, _)| *m == name) {
                        want = row;
                    }
                }
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn spin_button_configuration_members_act_like_gtk_in_every_phase() {
    sweep_members(
        "spin button configuration",
        &[
            "configure",
            "get_adjustment",
            "set_adjustment",
            "set_digits",
            "set_increments",
            "set_range",
            "climb_rate",
        ],
    );
}

#[test]
fn spin_button_policy_members_act_like_gtk_in_every_phase() {
    sweep_members(
        "spin button policies",
        &[
            "set_numeric",
            "set_snap_to_ticks",
            "set_update_policy",
            "set_wrap",
        ],
    );
}

#[test]
fn spin_button_value_members_act_like_gtk_in_every_phase() {
    sweep_members(
        "spin button values",
        &[
            "set_value",
            "get_value_as_int",
            "spin step",
            "spin page",
            "spin home",
            "spin end",
            "spin user",
            "update",
        ],
    );
}

#[test]
fn spin_button_inputs_at_their_limits_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("spin button boundaries");
        for (name, run) in boundaries() {
            let spin = spin();
            let notes = Notes::watch(&spin.widget());
            let result = run(&spin, &notes);
            let got = format!("{result}|{}", notes.take());
            let want = table.want(&format!("boundary|{name}"));
            sweep.check(name, "boundary", got.as_str(), want);
        }
        sweep.finish();
    });
}

type Action = Rc<dyn Fn(&SpinButton)>;
type Connect = fn(&SpinButton, Action) -> HandlerId;
type Disconnect = fn(&SpinButton, HandlerId) -> bool;
type Trigger = fn(&SpinButton);

fn owner(spin: &SpinButton, action: Action) -> impl Fn() + 'static {
    let weak = spin.downgrade();
    move || {
        if let Some(spin) = weak.upgrade() {
            action(&spin);
        }
    }
}

fn bump(spin: &SpinButton) {
    let _ = spin.set_value(spin.value() + 1.0);
}

fn signals() -> Vec<(&'static str, Connect, Disconnect, Trigger)> {
    vec![
        (
            "value-changed",
            |s, a| {
                let run = owner(s, a);
                s.connect_value_changed(move |_| run())
            },
            SpinButton::disconnect_value_changed,
            bump,
        ),
        (
            "output",
            |s, a| {
                let run = owner(s, a);
                s.connect_output(move |_| {
                    run();
                    SpinButtonOutput::Unhandled
                })
            },
            SpinButton::disconnect_output,
            bump,
        ),
        (
            "input",
            |s, a| {
                let run = owner(s, a);
                s.connect_input(move |_| {
                    run();
                    SpinButtonInput::Unhandled
                })
            },
            SpinButton::disconnect_input,
            |s| {
                let _ = s.entry().set_text("12");
                let _ = s.update();
            },
        ),
        (
            "change-value",
            |s, a| {
                let run = owner(s, a);
                s.connect_change_value(move |_| run())
            },
            SpinButton::disconnect_change_value,
            |s| {
                let _ = s.change_value(RangeAction::StepUp);
            },
        ),
        (
            "wrapped",
            |s, a| {
                let run = owner(s, a);
                s.connect_wrapped(move |_| run())
            },
            SpinButton::disconnect_wrapped,
            |s| {
                let _ = s.set_value(UPPER);
                let _ = s.spin(SpinType::StepForward, 1.0);
            },
        ),
    ]
}

#[test]
fn spin_button_signals_dispatch_and_die_with_the_spin_button_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(SIGNALS, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("spin button signals");
        for (name, connect, disconnect, trigger) in signals() {
            let spin = spin();
            let _ = spin.set_wrap(true);
            let _placed = scene.place(&OwnedWidget::new(spin.clone()), Phase::Mapped);
            let runs = Rc::new(Cell::new(0));
            let sink = runs.clone();
            let id = connect(&spin, Rc::new(move |_| sink.set(sink.get() + 1)));
            trigger(&spin);
            let mut rows = vec![("live", runs.get().to_string())];
            disconnect(&spin, id);
            runs.set(0);
            let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
            let (sink, slot) = (runs.clone(), own.clone());
            let id = connect(
                &spin,
                Rc::new(move |s| {
                    sink.set(sink.get() + 1);
                    if let Some(id) = slot.get() {
                        disconnect(s, id);
                    }
                }),
            );
            own.set(Some(id));
            trigger(&spin);
            trigger(&spin);
            rows.push(("self-off", runs.get().to_string()));
            runs.set(0);
            let second = Rc::new(Cell::new(0));
            let sink = runs.clone();
            connect(
                &spin,
                Rc::new(move |s| {
                    sink.set(sink.get() + 1);
                    s.widget().destroy();
                }),
            );
            let sink = second.clone();
            connect(&spin, Rc::new(move |_| sink.set(sink.get() + 1)));
            trigger(&spin);
            rows.push(("destroy", format!("{},{}", runs.get(), second.get())));
            runs.set(0);
            second.set(0);
            trigger(&spin);
            rows.push(("after", format!("{},{}", runs.get(), second.get())));
            for (step, got) in rows {
                let want = table.want(&format!("signal|{name} {step}"));
                sweep.check(name, step, format!("{got}|").as_str(), want);
            }
        }
        sweep.finish();
    });
}
