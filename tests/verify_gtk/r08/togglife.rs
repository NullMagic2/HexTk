//! Module: hex_toolkit.tests.verify_gtk.r08.togglife
//! Purpose: Sweep GtkToggleAction members, generic writes and the toggled signal through the
//! action life states, GtkRadioAction members through the radio group states, their guarded
//! inputs, the toggled/changed class methods and re-entrant handlers against GTK 3.24.
//! Created: 2026-11-29
//! Architecture: probes/togglife.out (V/probes/gtk2-r08/togglife.c). Toggle states: fresh,
//! grouped, proxied (check menu item proxy), unproxied, dropped (its ActionGroup dropped). Radio
//! states: alone, grouped (r1 r2 r3), left (r3 left the group), peer-dropped (r2 dropped while
//! grouped). GTK's set_group takes the group list; HexTk's takes one member of it. The radio
//! "value" and write-only "group" generic writes have no HexTk twin and are left out.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::Log;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::action::{
    Action, ActionClass, ActionEnvironment, ActionGroup, ActionProperty, ActionPropertyValue,
    RadioAction, ToggleAction,
};
use hex_toolkit::menu::CheckMenuItem;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/togglife.out");
const KEY_FIELDS: usize = 2;
const TSTATES: [&str; 5] = ["fresh", "grouped", "proxied", "unproxied", "dropped"];
const TMEMBERS: [&str; 9] = [
    "get_active",
    "get_draw_as_radio",
    "set_active",
    "set_active same",
    "set_draw_as_radio",
    "toggled",
    "activate",
    "prop active",
    "prop draw-as-radio",
];
const RSTATES: [&str; 4] = ["alone", "grouped", "left", "peer-dropped"];
const RMEMBERS: [&str; 13] = [
    "get_current_value",
    "get_group",
    "get_group r3",
    "join_group",
    "join_group null",
    "set_group null",
    "set_group",
    "set_current_value",
    "set_current_value absent",
    "activate r3",
    "set_active r1 false",
    "prop current-value",
    "prop group",
];

fn b01(value: bool) -> &'static str {
    if value { "1" } else { "0" }
}

fn text(value: Option<String>) -> String {
    value.unwrap_or_else(|| "null".to_owned())
}

/// The probe's watch(): "<name>:n:<prop>", "<name>:activate", "<name>:toggled" and, for radio
/// actions, "<name>:changed <current>".
fn watch(action: &Action, log: &Log) {
    let name = action.get_name();
    let (sink, n) = (log.clone(), name.clone());
    action.connect_notify(None, move |event| {
        sink.push(&format!("{n}:n:{}", event.name))
    });
    let (sink, n) = (log.clone(), name.clone());
    action.connect_activate(move |_| sink.push(&format!("{n}:activate")));
    if let Some(toggle) = ToggleAction::from_action(action) {
        let (sink, n) = (log.clone(), name.clone());
        toggle.connect_toggled(move |_| sink.push(&format!("{n}:toggled")));
    }
    if let Some(radio) = RadioAction::from_action(action) {
        let sink = log.clone();
        radio.connect_changed(move |event| {
            sink.push(&format!(
                "{name}:changed {}",
                event.current.action().get_name()
            ));
        });
    }
}

fn run_toggle(environment: &ActionEnvironment, name: &str, state: usize) -> String {
    let log = Log::default();
    let g = ActionGroup::new(environment, "g");
    let sink = log.clone();
    g.connect_pre_activate(move |a| sink.push(&format!("pre {}", a.get_name())));
    let sink = log.clone();
    g.connect_post_activate(move |a| sink.push(&format!("post {}", a.get_name())));
    let t = ToggleAction::new(environment, "t", Some("T"), None, None).unwrap();
    let a = t.action();
    if state != 0 {
        g.add_action(a).unwrap();
    }
    let mi = (state == 2 || state == 3).then(|| a.create_menu_item().unwrap());
    if state == 3 {
        mi.as_ref().unwrap().widget_state().destroy();
    }
    let g = (state != 4).then_some(g);
    watch(a, &log);
    log.take();
    let generic = |property: ActionProperty| {
        for _ in 0..2 {
            a.set_property(property, ActionPropertyValue::Boolean(true))
                .unwrap();
        }
        match a.property(property) {
            Ok(ActionPropertyValue::Boolean(value)) => value.to_string(),
            _ => "?".to_owned(),
        }
    };
    let value = match name {
        "get_active" => b01(t.get_active()).to_owned(),
        "get_draw_as_radio" => b01(t.get_draw_as_radio()).to_owned(),
        "set_active" => {
            t.set_active(true).unwrap();
            b01(t.get_active()).to_owned()
        }
        "set_active same" => {
            t.set_active(false).unwrap();
            b01(t.get_active()).to_owned()
        }
        "set_draw_as_radio" => {
            t.set_draw_as_radio(true).unwrap();
            b01(t.get_draw_as_radio()).to_owned()
        }
        "toggled" => {
            t.toggled();
            b01(t.get_active()).to_owned()
        }
        "activate" => {
            a.activate().unwrap();
            b01(t.get_active()).to_owned()
        }
        "prop active" => generic(ActionProperty::Active),
        "prop draw-as-radio" => generic(ActionProperty::DrawAsRadio),
        other => panic!("unknown member {other}"),
    };
    let mut row = format!("{value}|{}", log.take());
    if state == 2 {
        let check = mi
            .as_ref()
            .unwrap()
            .downcast_ref::<CheckMenuItem>()
            .unwrap();
        row.push_str(&format!(
            " m:{}{}",
            b01(check.get_active()),
            b01(check.get_draw_as_radio())
        ));
    }
    drop(g);
    row
}

#[test]
fn toggle_action_members_and_toggled_act_like_gtk_in_every_life_state() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let environment = ActionEnvironment::default();
        let mut sweep = Sweep::new("toggle action life states");
        for name in TMEMBERS {
            for (state, label) in TSTATES.iter().enumerate() {
                let got = run_toggle(&environment, name, state);
                let want = table.want(&format!("tlife|{name} {label}"));
                sweep.check(name, label, got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

fn group_names(radio: &RadioAction) -> String {
    let mut names: Vec<String> = radio
        .get_group()
        .iter()
        .map(|member| member.action().get_name())
        .collect();
    names.sort();
    names.join(",")
}

fn actives(r: &[Option<RadioAction>; 3]) -> String {
    r.iter()
        .map(|member| {
            member
                .as_ref()
                .map_or("x", |radio| b01(radio.toggle().get_active()))
        })
        .collect()
}

fn run_radio(environment: &ActionEnvironment, name: &str, state: usize) -> String {
    let log = Log::default();
    let new = |name: &str, value| {
        RadioAction::new(environment, name, Some("R"), None, None, value).unwrap()
    };
    let mut r = [Some(new("r1", 1)), Some(new("r2", 2)), Some(new("r3", 3))];
    let x = r[0].clone().unwrap();
    if state != 0 {
        r[1].as_ref().unwrap().join_group(Some(&x)).unwrap();
        r[2].as_ref().unwrap().join_group(Some(&x)).unwrap();
    }
    if state == 2 {
        r[2].as_ref().unwrap().join_group(None).unwrap();
    }
    if state == 3 {
        r[1] = None;
    }
    for radio in r.iter().flatten() {
        watch(radio.action(), &log);
    }
    log.take();
    let r3 = r[2].clone().unwrap();
    let value = match name {
        "get_current_value" => x.get_current_value().to_string(),
        "get_group" => group_names(&x),
        "get_group r3" => group_names(&r3),
        "join_group" | "set_group" => {
            let n = new("rn", 7);
            if name == "join_group" {
                n.join_group(Some(&x)).unwrap();
            } else {
                n.set_group(Some(&x)).unwrap();
            }
            format!("{} {}", group_names(&x), b01(n.toggle().get_active()))
        }
        "join_group null" => {
            let _ = x.join_group(None);
            format!("{}|{}", group_names(&x), group_names(&r3))
        }
        "set_group null" => {
            let _ = r3.set_group(None);
            format!("{}|{}", group_names(&x), group_names(&r3))
        }
        "set_current_value" | "set_current_value absent" => {
            let target = if name == "set_current_value" { 3 } else { 9 };
            let _ = x.set_current_value(target);
            format!("{} {}", x.get_current_value(), actives(&r))
        }
        "activate r3" => {
            r3.action().activate().unwrap();
            format!("{} {}", x.get_current_value(), actives(&r))
        }
        "set_active r1 false" => {
            x.toggle().set_active(false).unwrap();
            actives(&r)
        }
        "prop current-value" => {
            for _ in 0..2 {
                x.action()
                    .set_property(
                        ActionProperty::CurrentValue,
                        ActionPropertyValue::Integer(3),
                    )
                    .unwrap();
            }
            let shown = match x.action().property(ActionProperty::CurrentValue) {
                Ok(ActionPropertyValue::Integer(value)) => value.to_string(),
                _ => "?".to_owned(),
            };
            format!("{shown} {}", actives(&r))
        }
        "prop group" => {
            let n = new("rn", 7);
            n.set_group(Some(&x)).unwrap();
            format!("{} {}", group_names(&x), log.take())
        }
        other => panic!("unknown member {other}"),
    };
    format!("{value}|{}", log.take())
}

#[test]
fn radio_action_members_act_like_gtk_in_every_radio_group_state() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let environment = ActionEnvironment::default();
        let mut sweep = Sweep::new("radio action group states");
        for name in RMEMBERS {
            for (state, label) in RSTATES.iter().enumerate() {
                let got = run_radio(&environment, name, state);
                let want = table.want(&format!("rlife|{name} {label}"));
                sweep.check(name, label, got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn toggle_and_radio_guarded_inputs_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let environment = ActionEnvironment::default();
        let mut sweep = Sweep::new("toggle and radio edges");
        let log = Log::default();
        let mut row = |step: &str, got: String, log: &Log| {
            let want = table.want(&format!("edge|{step}"));
            sweep.check(step, "edge", format!("{got}|{}", log.take()).as_str(), want);
        };
        let t = ToggleAction::new(&environment, "t", None, None, None).unwrap();
        watch(t.action(), &log);
        row(
            "toggle null label",
            format!("{} {}", text(t.action().get_label()), b01(t.get_active())),
            &log,
        );
        t.action().set_sensitive(false).unwrap();
        log.take();
        t.set_active(true).unwrap();
        row("set_active insensitive", b01(t.get_active()).into(), &log);
        t.action().activate().unwrap();
        row("activate insensitive", b01(t.get_active()).into(), &log);
        t.toggled();
        row("toggled insensitive", b01(t.get_active()).into(), &log);
        t.action().set_sensitive(true).unwrap();
        t.action().block_activate();
        log.take();
        t.set_active(true).unwrap();
        row("set_active blocked", b01(t.get_active()).into(), &log);
        t.action().unblock_activate();
        t.set_draw_as_radio(false).unwrap();
        row(
            "set_draw_as_radio same",
            b01(t.get_draw_as_radio()).into(),
            &log,
        );
        let e = ToggleAction::new(&environment, "", Some("E"), None, None).unwrap();
        row(
            "toggle empty name",
            format!("'{}'", e.action().get_name()),
            &log,
        );
        let n = RadioAction::new(&environment, "n", None, None, None, -4).unwrap();
        watch(n.action(), &log);
        let state =
            |r: &RadioAction| format!("{} {}", r.get_current_value(), b01(r.toggle().get_active()));
        row(
            "radio negative value",
            format!("{} {}", state(&n), group_names(&n)),
            &log,
        );
        let _ = n.join_group(Some(&n));
        row("join own group", group_names(&n), &log);
        let _ = n.set_current_value(-4);
        row("set_current_value own", state(&n), &log);
        let m = RadioAction::new(&environment, "m", None, None, None, 2).unwrap();
        watch(m.action(), &log);
        m.join_group(Some(&n)).unwrap();
        log.take();
        let _ = m.join_group(Some(&n));
        row("join same group again", group_names(&n), &log);
        let _ = m.set_group(Some(&n));
        row("set_group containing self", group_names(&n), &log);
        let _ = m.set_current_value(2);
        row(
            "set_current_value through peer",
            format!("{} {}", n.get_current_value(), b01(m.toggle().get_active())),
            &log,
        );
        m.toggle().set_active(false).unwrap();
        row(
            "deactivate active radio",
            format!(
                "{} {}",
                b01(m.toggle().get_active()),
                b01(n.toggle().get_active())
            ),
            &log,
        );
        drop(m);
        row(
            "active peer dropped",
            format!("{} {}", state(&n), group_names(&n)),
            &log,
        );
        sweep.finish();
    });
}

/// Logs the toggled class method (the probe's GtkToggleAction subclass).
struct ToggleClass(Log);

impl ActionClass for ToggleClass {
    fn toggled(&self, action: &ToggleAction) {
        self.0
            .push(&format!("class toggled {}", b01(action.get_active())));
    }
}

/// Logs the changed class method (the probe's GtkRadioAction subclass).
struct RadioClass(Log);

impl ActionClass for RadioClass {
    fn changed(&self, action: &RadioAction, current: &RadioAction) {
        self.0.push(&format!(
            "class changed {} {}",
            action.action().get_name(),
            current.action().get_name()
        ));
    }
}

#[test]
fn toggled_and_changed_class_methods_run_in_gtk_order() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let environment = ActionEnvironment::default();
        let mut sweep = Sweep::new("toggle and radio class methods");
        let log = Log::default();
        let toggle_class = Rc::new(ToggleClass(log.clone()));
        let radio_class = Rc::new(RadioClass(log.clone()));
        let mut row = |step: &str, got: String| {
            let want = table.want(&format!("vfunc|{step}"));
            sweep.check(step, "class", got.as_str(), want);
        };
        let t =
            ToggleAction::with_class(&environment, "vt", None, None, None, toggle_class).unwrap();
        let sink = log.clone();
        t.connect_toggled(move |_| sink.push("vt:toggled"));
        t.set_active(true).unwrap();
        row("toggle set_active", log.take());
        t.toggled();
        row("toggle toggled", log.take());
        t.action().set_sensitive(false).unwrap();
        t.set_active(false).unwrap();
        row("toggle set_active insensitive", log.take());
        drop(t);
        row("toggle dropped", log.take());
        let radio = |name: &str, value| {
            RadioAction::with_class(
                &environment,
                name,
                None,
                None,
                None,
                value,
                radio_class.clone(),
            )
            .unwrap()
        };
        let (a, b) = (radio("va", 1), radio("vb", 2));
        b.join_group(Some(&a)).unwrap();
        for r in [&a, &b] {
            let (sink, name) = (log.clone(), r.action().get_name());
            r.connect_changed(move |event| {
                sink.push(&format!(
                    "{name}:changed {}",
                    event.current.action().get_name()
                ));
            });
            let (sink, name) = (log.clone(), r.action().get_name());
            r.toggle()
                .connect_toggled(move |_| sink.push(&format!("{name}:toggled")));
        }
        log.take();
        a.set_current_value(2).unwrap();
        row("radio set_current_value", log.take());
        a.set_current_value(2).unwrap();
        row("radio set_current_value same", log.take());
        a.action().activate().unwrap();
        row("radio activate other", log.take());
        a.action().activate().unwrap();
        row("radio activate current", log.take());
        b.join_group(None).unwrap();
        row("radio leave", log.take());
        b.toggle().set_active(true).unwrap();
        row("radio alone activate", log.take());
        sweep.finish();
    });
}

#[test]
fn toggled_and_changed_handlers_reenter_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let environment = ActionEnvironment::default();
        let mut sweep = Sweep::new("toggle and radio reentrancy");
        let log = Log::default();
        let mut row = |step: &str, got: String, log: &Log| {
            let want = table.want(&format!("reent|{step}"));
            sweep.check(
                step,
                "reentrancy",
                format!("{got}|{}", log.take()).as_str(),
                want,
            );
        };
        let t = ToggleAction::new(&environment, "t", Some("T"), None, None).unwrap();
        watch(t.action(), &log);
        let depth = Rc::new(Cell::new(0));
        let (sink, d) = (log.clone(), depth.clone());
        let id = t.connect_toggled(move |t| {
            sink.push(&format!("back {}", b01(t.get_active())));
            d.set(d.get() + 1);
            if d.get() == 1 {
                let _ = t.set_active(!t.get_active());
            }
        });
        log.take();
        t.set_active(true).unwrap();
        row("toggled sets back", b01(t.get_active()).into(), &log);
        t.action().disconnect(id);
        let slot = Rc::new(Cell::new(None));
        let (sink, s) = (log.clone(), slot.clone());
        let id = t.connect_toggled(move |t| {
            sink.push("self-off");
            if let Some(id) = s.take() {
                t.action().disconnect(id);
            }
        });
        slot.set(Some(id));
        t.set_active(true).unwrap();
        t.set_active(false).unwrap();
        row("toggled self-off", b01(t.get_active()).into(), &log);
        let reg = ActionGroup::new(&environment, "reg");
        let sink = log.clone();
        reg.connect_pre_activate(move |a| sink.push(&format!("pre {}", a.get_name())));
        let sink = log.clone();
        reg.connect_post_activate(move |a| sink.push(&format!("post {}", a.get_name())));
        reg.add_action(t.action()).unwrap();
        let (sink, weak) = (log.clone(), reg.downgrade());
        t.connect_toggled(move |t| {
            sink.push("remove");
            if let Some(group) = weak.upgrade() {
                group.remove_action(t.action());
            }
        });
        log.take();
        t.set_active(true).unwrap();
        let grouped = t.action().get_action_group().is_some();
        row(
            "toggled removes from group",
            format!(
                "{} {}",
                b01(t.get_active()),
                if grouped { "g" } else { "null" }
            ),
            &log,
        );
        drop(reg);
        let new = |name: &str, value| {
            RadioAction::new(&environment, name, Some(name), None, None, value).unwrap()
        };
        let (a, b) = (new("a", 1), new("b", 2));
        b.join_group(Some(&a)).unwrap();
        watch(a.action(), &log);
        watch(b.action(), &log);
        depth.set(0);
        let (sink, d) = (log.clone(), depth.clone());
        let id = a.connect_changed(move |event| {
            sink.push(&format!("switch {}", event.current.action().get_name()));
            d.set(d.get() + 1);
            if d.get() == 1 {
                let _ = event.action.set_current_value(1);
            }
        });
        log.take();
        a.set_current_value(2).unwrap();
        let both = |a: &RadioAction, b: &RadioAction| {
            format!(
                "{}{}",
                b01(a.toggle().get_active()),
                b01(b.toggle().get_active())
            )
        };
        row(
            "changed switches back",
            format!("{} {}", a.get_current_value(), both(&a, &b)),
            &log,
        );
        a.action().disconnect(id);
        let slot = Rc::new(Cell::new(None));
        let (sink, s) = (log.clone(), slot.clone());
        let id = a.connect_changed(move |event| {
            sink.push("self-off");
            if let Some(id) = s.take() {
                event.action.action().disconnect(id);
            }
        });
        slot.set(Some(id));
        a.set_current_value(2).unwrap();
        a.set_current_value(1).unwrap();
        row("changed self-off", a.get_current_value().to_string(), &log);
        let sink = log.clone();
        a.connect_changed(move |event| {
            sink.push("leave");
            let _ = event.current.join_group(None);
        });
        a.set_current_value(2).unwrap();
        row(
            "changed leaves group",
            format!(
                "{} {}|{}",
                a.get_current_value(),
                group_names(&a),
                group_names(&b)
            ),
            &log,
        );
        sweep.finish();
    });
}
