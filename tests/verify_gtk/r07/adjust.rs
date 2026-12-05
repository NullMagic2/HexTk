//! Module: hex_toolkit.tests.verify_gtk.r07.adjust
//! Purpose: Sweep GtkAdjustment against GTK 3.24 through its owner lifecycle (alone, owned by a
//! mapped Scale, after the scale is destroyed and after its toplevel is gone) for every member,
//! property write, class handler and the changed signal, and at its limits (negative, zero, huge
//! and infinite increments, upper below lower, emissions while frozen and inside handlers).
//! Created: 2026-11-28
//! Architecture: probes/adjust2.out (V/probes/gtk2-r07/adjust2.c, a ProbeAdjustment subclass
//! logging its class handlers). A Rust AdjustmentClass logs "vf:..."; the property notify,
//! changed and value-changed observers log as the probe's handlers do.

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::adjustment::{Adjustment, AdjustmentClass, AdjustmentProperty};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::scale::Scale;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/adjust2.out");
const KEY_FIELDS: usize = 2;
const MEMBERS: [&str; 22] = [
    "get_lower",
    "get_upper",
    "get_step_increment",
    "get_page_increment",
    "get_page_size",
    "get_minimum_increment",
    "set_lower",
    "set_upper",
    "set_step_increment",
    "set_page_increment",
    "set_page_size",
    "configure",
    "clamp_page",
    "changed",
    "value_changed",
    "set_value",
    "prop value",
    "prop lower",
    "prop upper",
    "prop step-increment",
    "prop page-increment",
    "prop page-size",
];
const STATES: [&str; 4] = ["alone", "owned", "owner-destroyed", "owner-dropped"];
/// GTK's typed setters with an infinite increment or bound: the property write fails with a
/// critical, yet GTK notifies and emits changed; HexTk refuses the non-finite value silently.
const REFUSED_INFINITE: [&str; 3] = [
    "set_step_increment inf",
    "set_page_increment -inf",
    "set_upper inf",
];

#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    fn push(&self, entry: impl Into<String>) {
        self.0.borrow_mut().push(entry.into());
    }

    fn take(&self) -> String {
        format!("[{}]", std::mem::take(&mut *self.0.borrow_mut()).join(","))
    }
}

struct Recorder(Log);

impl AdjustmentClass for Recorder {
    fn changed(&self, _adjustment: &Adjustment) {
        self.0.push("vf:changed");
    }

    fn value_changed(&self, _adjustment: &Adjustment) {
        self.0.push("vf:value-changed");
    }
}

fn state(a: &Adjustment) -> String {
    let s = a.snapshot();
    format!(
        "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3}",
        s.value, s.lower, s.upper, s.step_increment, s.page_increment, s.page_size
    )
}

fn made(log: &Log) -> Adjustment {
    let a = Adjustment::new(5.0, 0.0, 100.0, 1.0, 10.0, 0.0).unwrap();
    a.set_class(Some(Rc::new(Recorder(log.clone()))));
    let sink = log.clone();
    a.connect_property_notify(move |event| sink.push(format!("n:{}", event.property.name())));
    let sink = log.clone();
    a.connect_changed(move |_| sink.push("changed"));
    let sink = log.clone();
    a.connect_value_changed(move |_| sink.push("value-changed"));
    a
}

fn property(name: &str) -> AdjustmentProperty {
    match name {
        "value" => AdjustmentProperty::Value,
        "lower" => AdjustmentProperty::Lower,
        "upper" => AdjustmentProperty::Upper,
        "step-increment" => AdjustmentProperty::StepIncrement,
        "page-increment" => AdjustmentProperty::PageIncrement,
        _ => AdjustmentProperty::PageSize,
    }
}

fn member(a: &Adjustment, log: &Log, name: &str) {
    let read = |value: f64| log.push(format!("{value:.3}"));
    let _ = match name {
        "get_lower" => Ok(read(a.get_lower())),
        "get_upper" => Ok(read(a.get_upper())),
        "get_step_increment" => Ok(read(a.get_step_increment())),
        "get_page_increment" => Ok(read(a.get_page_increment())),
        "get_page_size" => Ok(read(a.get_page_size())),
        "get_minimum_increment" => Ok(read(a.get_minimum_increment())),
        "set_lower" => a.set_lower(2.0),
        "set_upper" => a.set_upper(50.0),
        "set_step_increment" => a.set_step_increment(2.0),
        "set_page_increment" => a.set_page_increment(20.0),
        "set_page_size" => a.set_page_size(5.0),
        "configure" => a.configure(30.0, 10.0, 60.0, 3.0, 6.0, 6.0),
        "clamp_page" => {
            let _ = a.set_page_size(10.0);
            log.take();
            a.clamp_page(40.0, 45.0)
        }
        "changed" => Ok(a.changed()),
        "value_changed" => Ok(a.value_changed()),
        "set_value" => a.set_value(42.0),
        other => {
            let name = other.strip_prefix("prop ").expect("a property row");
            a.set_numeric_property(property(name), 7.0)
        }
    };
}

#[test]
fn adjustment_members_properties_and_class_handlers_follow_gtk_in_every_owner_state() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("adjustment owner lifecycle");
        for state_name in STATES {
            for name in MEMBERS {
                let log = Log::default();
                let a = made(&log);
                let mut owner = None;
                if state_name != "alone" {
                    let scale = Scale::new(BoxOrientation::Horizontal, Some(a.clone())).unwrap();
                    let phase = match state_name {
                        "owner-dropped" => Phase::OwnerDropped,
                        _ => Phase::Mapped,
                    };
                    let placed = scene.place(&OwnedWidget::new(scale.clone()), phase);
                    if state_name == "owner-destroyed" {
                        scale.widget().destroy();
                    }
                    if state_name == "owner-dropped" {
                        drop(scale);
                        drop(placed);
                    } else {
                        owner = Some((scale, placed));
                    }
                }
                log.take();
                member(&a, &log, name);
                let got = format!("{}|{}", log.take(), state(&a));
                let key = format!("life|{state_name} {name}");
                sweep.check(&key, "life", got.as_str(), table.want(&key));
                drop(owner);
            }
        }
        sweep.finish();
    });
}

type Step = fn(&Adjustment, &Log);

fn bounds() -> Vec<(&'static str, Step)> {
    vec![
        ("set_step_increment negative", |a, log| {
            let _ = a.set_step_increment(-3.0);
            log.push(format!("{:.3}", a.get_step_increment()));
        }),
        ("set_step_increment zero", |a, log| {
            let _ = a.set_step_increment(0.0);
            log.push(format!("min={:.3}", a.get_minimum_increment()));
        }),
        ("set_step_increment huge", |a, log| {
            let _ = a.set_step_increment(1e300);
            log.push(format!("min={:.3}", a.get_minimum_increment()));
        }),
        ("set_step_increment inf", |a, _| {
            let _ = a.set_step_increment(f64::INFINITY);
        }),
        ("set_page_increment negative", |a, log| {
            let _ = a.set_page_increment(-5.0);
            log.push(format!("min={:.3}", a.get_minimum_increment()));
        }),
        ("set_page_increment zero", |a, log| {
            let _ = a.set_page_increment(0.0);
            log.push(format!("min={:.3}", a.get_minimum_increment()));
        }),
        ("set_page_increment -inf", |a, _| {
            let _ = a.set_page_increment(f64::NEG_INFINITY);
        }),
        ("set_upper below lower", |a, _| {
            let _ = a.set_upper(-10.0);
            let _ = a.set_value(3.0);
        }),
        ("set_upper inf", |a, _| {
            let _ = a.set_upper(f64::INFINITY);
        }),
        ("set_upper same", |a, _| {
            let _ = a.set_upper(100.0);
        }),
        ("changed frozen", |a, log| {
            a.freeze_notify();
            a.changed();
            log.push("thaw");
            a.thaw_notify();
        }),
        ("value_changed frozen", |a, log| {
            a.freeze_notify();
            a.value_changed();
            a.value_changed();
            log.push("thaw");
            a.thaw_notify();
        }),
        ("changed reentrant", |a, log| {
            let (weak, sink, step) = (a.downgrade(), log.clone(), Rc::new(Cell::new(0)));
            a.connect_changed(move |_| {
                sink.push("reenter");
                if step.replace(step.get() + 1) == 0 {
                    if let Some(a) = weak.upgrade() {
                        a.changed();
                    }
                }
            });
            a.changed();
        }),
        ("value_changed reentrant", |a, log| {
            let (weak, sink, step) = (a.downgrade(), log.clone(), Rc::new(Cell::new(0)));
            a.connect_value_changed(move |_| {
                sink.push("reenter");
                if step.replace(step.get() + 1) == 0 {
                    if let Some(a) = weak.upgrade() {
                        a.value_changed();
                    }
                }
            });
            a.value_changed();
        }),
    ]
}

#[test]
fn adjustment_increments_bounds_and_emissions_at_their_limits_follow_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("adjustment at its limits");
        for (name, step) in bounds() {
            let log = Log::default();
            let a = made(&log);
            log.take();
            step(&a, &log);
            let got = format!("{}|{}", log.take(), state(&a));
            let want = if REFUSED_INFINITE.contains(&name) {
                format!("[]|{}", state(&made(&Log::default())))
            } else {
                table.want(&format!("bound|{name}")).to_owned()
            };
            sweep.check(name, "bound", got, want);
        }
        sweep.finish();
    });
}
