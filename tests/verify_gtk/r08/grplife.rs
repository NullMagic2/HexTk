//! Module: hex_toolkit.tests.verify_gtk.r08.grplife
//! Purpose: Sweep every GtkActionGroup member, generic property write and signal through the
//! group's life states, its guarded and edge inputs (duplicate and foreign actions, accelerator
//! strings, translation functions, entry batches), shared entry data release, the get_action class
//! method and re-entrant connect-proxy/disconnect-proxy handlers against GTK 3.24.
//! Created: 2026-11-29
//! Architecture: probes/grplife.out (V/probes/gtk2-r08/grplife.c). GtkActionGroup has no destroy,
//! so its life states are fresh, populated, managed (inserted in a UI manager), unmanaged and
//! orphaned (manager dropped while inserted). Destroy notifies are Drop guards that log
//! "destroy <tag>" when the library releases the data.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::Log;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::accelerator::{AcceleratorGroup, AcceleratorPolicy};
use hex_toolkit::action::{
    Action, ActionCallbackData, ActionEntry, ActionEnvironment, ActionError, ActionGroup,
    ActionGroupClass, ActionGroupProperty, ActionGroupPropertyValue, ActionProxyEvent,
    RadioActionCallback, RadioActionEntry, ToggleAction, ToggleActionEntry, UiManager,
};
use hex_toolkit::tool_item::ToolEnvironment;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/grplife.out");
const KEY_FIELDS: usize = 2;
const STATES: [&str; 5] = ["fresh", "populated", "managed", "unmanaged", "orphaned"];
const MEMBERS: [&str; 23] = [
    "get_name",
    "get_sensitive",
    "get_visible",
    "get_accel_group",
    "list_actions",
    "get_action",
    "add_action",
    "add_action_with_accel",
    "remove_action",
    "set_sensitive",
    "set_visible",
    "set_accel_group",
    "set_translate_func",
    "set_translation_domain",
    "translate_string",
    "add_actions",
    "add_actions_full",
    "add_toggle_actions",
    "add_toggle_actions_full",
    "add_radio_actions",
    "add_radio_actions_full",
    "activate",
    "proxy",
];
/// GDK_CONTROL_MASK and GDK_MOD1_MASK as the probe prints accel map entries.
const CONTROL: u32 = 0x4;

fn b01(value: bool) -> &'static str {
    if value { "1" } else { "0" }
}

fn text(value: Option<String>) -> String {
    value.unwrap_or_else(|| "null".to_owned())
}

/// Logs "destroy <tag>" when dropped: the C probe's GDestroyNotify.
struct Notice(Log, &'static str);

impl Drop for Notice {
    fn drop(&mut self) {
        self.0.push(&format!("destroy {}", self.1));
    }
}

fn data(log: &Log, tag: &'static str) -> ActionCallbackData {
    let sink = log.clone();
    ActionCallbackData::with_destroy(tag, move |tag| sink.push(&format!("destroy {tag}")))
}

fn plain_data(tag: &'static str) -> ActionCallbackData {
    ActionCallbackData::new(tag)
}

fn callback(log: &Log) -> Option<hex_toolkit::action::ActionCallback> {
    let sink = log.clone();
    Some(Rc::new(
        move |action: &Action, data: &ActionCallbackData| {
            let tag = data.downcast_ref::<&str>().copied().unwrap_or("null");
            sink.push(&format!("cb {} {tag}", action.get_name()));
        },
    ))
}

fn radio_callback(log: &Log) -> RadioActionCallback {
    let sink = log.clone();
    Rc::new(move |event, data: &ActionCallbackData| {
        let tag = data.downcast_ref::<&str>().copied().unwrap_or("null");
        sink.push(&format!(
            "changed {} {} {tag}",
            event.action.action().get_name(),
            event.current.action().get_name()
        ));
    })
}

fn entry(
    name: &str,
    label: &str,
    accel: Option<&str>,
    tip: Option<&str>,
    log: &Log,
) -> ActionEntry {
    ActionEntry {
        name: name.to_owned(),
        label: Some(label.to_owned()),
        tooltip: tip.map(str::to_owned),
        stock_id: None,
        accelerator: accel.map(str::to_owned),
        callback: callback(log),
    }
}

fn e1(log: &Log) -> ActionEntry {
    entry("e1", "E1", Some("<Control>e"), Some("Tip1"), log)
}

fn t1(log: &Log) -> ToggleActionEntry {
    ToggleActionEntry {
        entry: entry("t1", "T1", None, None, log),
        active: true,
    }
}

fn radios(log: &Log) -> [RadioActionEntry; 2] {
    let mut r1 = entry("r1", "R1", None, None, log);
    let mut r2 = entry("r2", "R2", None, None, log);
    r1.callback = None;
    r2.callback = None;
    [
        RadioActionEntry {
            entry: r1,
            value: 1,
        },
        RadioActionEntry {
            entry: r2,
            value: 2,
        },
    ]
}

fn watch(group: &ActionGroup, log: &Log) {
    let sink = log.clone();
    group.connect_notify(None, move |event| sink.push(&format!("n:{}", event.name)));
    let sink = log.clone();
    group.connect_pre_activate(move |a| sink.push(&format!("pre {}", a.get_name())));
    let sink = log.clone();
    group.connect_post_activate(move |a| sink.push(&format!("post {}", a.get_name())));
    let sink = log.clone();
    group.connect_proxy_connected(move |e| sink.push(&proxy_note("connect-proxy", e)));
    let sink = log.clone();
    group.connect_proxy_disconnected(move |e| sink.push(&proxy_note("disconnect-proxy", e)));
}

fn proxy_note(name: &str, event: &ActionProxyEvent) -> String {
    format!(
        "{name} {} {}",
        event.action.get_name(),
        event.widget.style_class().get_type_name()
    )
}

fn names(group: &ActionGroup) -> String {
    let mut names: Vec<String> = group.list_actions().iter().map(Action::get_name).collect();
    names.sort();
    if names.is_empty() {
        "-".to_owned()
    } else {
        names.join(",")
    }
}

fn group_of(action: &Action) -> String {
    action
        .get_action_group()
        .map_or_else(|| "null".to_owned(), |group| group.get_name())
}

fn accel_of(environment: &ActionEnvironment, path: &str) -> String {
    environment.accelerator(path).map_or_else(
        || "none".to_owned(),
        |key| format!("{}/0x{:x}", key.keyval, key.modifiers),
    )
}

struct Subject {
    environment: ActionEnvironment,
    g: ActionGroup,
    a: Action,
    _m: Option<UiManager>,
    log: Log,
}

impl Subject {
    fn make(state: usize) -> Self {
        let environment = ActionEnvironment::default();
        let log = Log::default();
        let g = ActionGroup::new(&environment, "g");
        let a = Action::new(&environment, "a", Some("A"), None, None).unwrap();
        if state != 0 {
            g.add_action(&a).unwrap();
        }
        let mut m = None;
        if state >= 2 {
            let manager = UiManager::new(&environment, &ToolEnvironment::default());
            manager.insert_action_group(&g, 0).unwrap();
            m = Some(manager);
        }
        if state == 3 {
            m.as_ref().unwrap().remove_action_group(&g).unwrap();
        }
        if state == 4 {
            m = None;
        }
        watch(&g, &log);
        log.take();
        Self {
            environment,
            g,
            a,
            _m: m,
            log,
        }
    }
}

fn run_member(s: &Subject, name: &str, state: usize) -> String {
    let (g, log) = (&s.g, &s.log);
    let value = match name {
        "get_name" => g.get_name(),
        "get_sensitive" => b01(g.get_sensitive()).to_owned(),
        "get_visible" => b01(g.get_visible()).to_owned(),
        "get_accel_group" => (if g.get_accel_group().is_some() {
            "group"
        } else {
            "null"
        })
        .into(),
        "list_actions" => names(g),
        "get_action" => (if g.get_action("a").is_some() {
            "a"
        } else {
            "null"
        })
        .into(),
        "add_action" => {
            let b = Action::new(&s.environment, "b", Some("B"), None, None).unwrap();
            g.add_action(&b).unwrap();
            format!("{} {}", names(g), group_of(&b))
        }
        "add_action_with_accel" => {
            let b = Action::new(&s.environment, "b", Some("B"), None, None).unwrap();
            g.add_action_with_accel(&b, Some("<Control>b")).unwrap();
            format!(
                "{} {} {} {}",
                names(g),
                group_of(&b),
                text(b.get_accel_path()),
                accel_of(&s.environment, "<Actions>/g/b")
            )
        }
        "remove_action" => {
            g.remove_action(&s.a);
            format!("{} {}", names(g), group_of(&s.a))
        }
        "set_sensitive" => {
            g.set_sensitive(false);
            format!("{} {}", b01(g.get_sensitive()), b01(s.a.is_sensitive()))
        }
        "set_visible" => {
            g.set_visible(false);
            format!("{} {}", b01(g.get_visible()), b01(s.a.is_visible()))
        }
        "set_accel_group" => {
            let ag = AcceleratorGroup::new(&AcceleratorPolicy::default());
            g.set_accel_group(Some(ag.clone())).unwrap();
            let same = g.get_accel_group().is_some_and(|got| got.same_group(&ag));
            g.set_accel_group(None).unwrap();
            log.take();
            (if same { "group" } else { "other" }).into()
        }
        "set_translate_func" => {
            let notice = Notice(log.clone(), "tf");
            g.set_translate_func(Some(Rc::new(move |text: &str| {
                let _ = &notice;
                Some(text.to_ascii_uppercase())
            })));
            text(g.translate_string(Some("word")).unwrap())
        }
        "set_translation_domain" => {
            g.set_translation_domain(Some("r08-domain"));
            text(g.translate_string(Some("word")).unwrap())
        }
        "translate_string" => text(g.translate_string(Some("word")).unwrap()),
        _ => return run_batch(s, name, state),
    };
    format!("{value}|{}", log.take())
}

fn run_batch(s: &Subject, name: &str, state: usize) -> String {
    let (g, log) = (&s.g, &s.log);
    let value = match name {
        "add_actions" => {
            g.add_actions(&[e1(log)], plain_data("data")).unwrap();
            let e = g.get_action("e1").unwrap();
            let row = format!(
                "{} {} {} {}",
                names(g),
                text(e.get_label()),
                text(e.get_tooltip()),
                accel_of(&s.environment, "<Actions>/g/e1")
            );
            e.activate().unwrap();
            row
        }
        "add_actions_full" => {
            g.add_actions_full(&[e1(log)], data(log, "data")).unwrap();
            names(g)
        }
        "add_toggle_actions" => {
            g.add_toggle_actions(&[t1(log)], plain_data("data"))
                .unwrap();
            let t = g.get_action("t1").unwrap();
            let active = t.snapshot().active.unwrap_or(false);
            let row = format!("{} {}", names(g), b01(active));
            t.activate().unwrap();
            row
        }
        "add_toggle_actions_full" => {
            g.add_toggle_actions_full(&[t1(log)], data(log, "data"))
                .unwrap();
            names(g)
        }
        "add_radio_actions" => {
            g.add_radio_actions(
                &radios(log),
                2,
                Some(radio_callback(log)),
                plain_data("data"),
            )
            .unwrap();
            let r1 = g.get_action("r1").unwrap();
            let current = hex_toolkit::action::RadioAction::from_action(&r1)
                .map_or(-1, |radio| radio.get_current_value());
            let row = format!("{} {current}", names(g));
            r1.activate().unwrap();
            row
        }
        "add_radio_actions_full" => {
            g.add_radio_actions_full(
                &radios(log),
                1,
                Some(radio_callback(log)),
                data(log, "data"),
            )
            .unwrap();
            names(g)
        }
        "activate" => {
            if state != 0 {
                s.a.activate().unwrap();
            }
            "-".to_owned()
        }
        "proxy" => {
            if state != 0 {
                let w = s.a.create_menu_item().unwrap();
                w.widget_state().destroy();
            }
            "-".to_owned()
        }
        other => panic!("unknown member {other}"),
    };
    format!("{value}|{}", log.take())
}

#[test]
fn action_group_members_and_signals_act_like_gtk_in_every_life_state() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("action group members");
        for name in MEMBERS {
            for (state, label) in STATES.iter().enumerate() {
                let s = Subject::make(state);
                let got = run_member(&s, name, state);
                let want = table.want(&format!("life|{name} {label}"));
                sweep.check(name, label, got.as_str(), want);
                let log = s.log.clone();
                drop(s);
                let late = log.take();
                let key = format!("late|{name} {label}");
                let want = table.values(&key).first().copied().unwrap_or("[]");
                sweep.check(&key, label, late.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn action_group_generic_property_writes_notify_like_gtk_in_every_life_state() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("action group generic writes");
        for (state, label) in STATES.iter().enumerate() {
            for property in [
                ActionGroupProperty::Sensitive,
                ActionGroupProperty::Visible,
                ActionGroupProperty::AccelGroup,
                ActionGroupProperty::Name,
            ] {
                let s = Subject::make(state);
                let ag = AcceleratorGroup::new(&AcceleratorPolicy::default());
                let value = match property {
                    ActionGroupProperty::AccelGroup => {
                        ActionGroupPropertyValue::AccelGroup(Some(ag.clone()))
                    }
                    ActionGroupProperty::Name => {
                        ActionGroupPropertyValue::Text(Some("renamed".to_owned()))
                    }
                    _ => ActionGroupPropertyValue::Boolean(false),
                };
                let writes = if property == ActionGroupProperty::Name {
                    1
                } else {
                    2
                };
                for _ in 0..writes {
                    let result = s.g.set_property(property, value.clone());
                    if property == ActionGroupProperty::Name {
                        sweep.check(
                            "name",
                            label,
                            result.err(),
                            Some(ActionError::InvalidTarget),
                        );
                    }
                }
                let shown = match s.g.property(property) {
                    Ok(ActionGroupPropertyValue::Boolean(v)) => v.to_string(),
                    Ok(ActionGroupPropertyValue::Text(v)) => text(v),
                    Ok(ActionGroupPropertyValue::AccelGroup(v)) => {
                        (if v.is_some() { "object" } else { "null" }).to_owned()
                    }
                    Err(error) => format!("{error:?}"),
                };
                let name = property.name().unwrap();
                let got = format!("{shown}|{}", s.log.take());
                let want = table.want(&format!("prop|{name} {label}"));
                sweep.check(name, label, got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn action_group_edge_inputs_and_accelerator_strings_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("action group edges");
        let environment = ActionEnvironment::default();
        let log = Log::default();
        let g = ActionGroup::new(&environment, "g");
        watch(&g, &log);
        let new = |name: &str, label: Option<&str>, stock: Option<&str>| {
            Action::new(&environment, name, label, None, stock).unwrap()
        };
        let a = new("a", Some("A"), None);
        g.add_action(&a).unwrap();
        log.take();
        let mut row = |step: &str, got: String| {
            let want = table.want(&format!("edge|{step}"));
            sweep.check(step, "edge", format!("{got}|{}", log.take()).as_str(), want);
        };
        let dup = new("a", Some("Dup"), None);
        let refused = g.add_action(&dup);
        let stored = g.get_action("a").and_then(|found| found.get_label());
        row(
            "add duplicate",
            format!("{} {} {}", names(&g), group_of(&dup), text(stored)),
        );
        assert_eq!(
            refused,
            Err(ActionError::DuplicateName),
            "duplicate refused"
        );
        g.remove_action(&dup);
        row(
            "remove foreign same name",
            format!("{} {} {}", names(&g), group_of(&a), group_of(&dup)),
        );
        let other = new("zz", Some("Z"), None);
        g.remove_action(&other);
        row("remove absent", names(&g));
        let found = g.get_action("").is_some();
        row(
            "get_action empty name",
            (if found { "found" } else { "null" }).into(),
        );
        g.set_sensitive(true);
        row("set_sensitive same", b01(g.get_sensitive()).into());
        g.set_visible(true);
        row("set_visible same", b01(g.get_visible()).into());
        let ag = AcceleratorGroup::new(&AcceleratorPolicy::default());
        let shown = |g: &ActionGroup| {
            (if g.get_accel_group().is_some() {
                "group"
            } else {
                "null"
            })
            .to_owned()
        };
        g.set_accel_group(Some(ag.clone())).unwrap();
        row("set_accel_group", shown(&g));
        g.set_accel_group(Some(ag)).unwrap();
        row("set_accel_group same", shown(&g));
        g.set_accel_group(None).unwrap();
        row("set_accel_group null", shown(&g));
        g.set_accel_group(None).unwrap();
        row("set_accel_group null again", shown(&g));
        row("translate null", text(g.translate_string(None).unwrap()));
        row(
            "translate empty",
            format!("'{}'", text(g.translate_string(Some("")).unwrap())),
        );
        let upper = |tag: &'static str, log: &Log| {
            let notice = Notice(log.clone(), tag);
            let translator: hex_toolkit::action::ActionTranslator = Rc::new(move |text: &str| {
                let _ = &notice;
                Some(text.to_ascii_uppercase())
            });
            translator
        };
        g.set_translate_func(Some(upper("f1", &log)));
        let got = text(g.translate_string(Some("ab")).unwrap());
        row("translate func", got);
        g.set_translate_func(Some(upper("f2", &log)));
        let got = text(g.translate_string(Some("cd")).unwrap());
        row("translate func replaced", got);
        g.set_translate_func(None);
        let got = text(g.translate_string(Some("ef")).unwrap());
        row("translate func null", got);
        g.set_translation_domain(None);
        let got = text(g.translate_string(Some("gh")).unwrap());
        row("translation domain null", got);
        let got = text(g.translate_string(Some("")).unwrap());
        row("translation domain empty text", format!("'{got}'"));
        let q = new("q", None, Some("gtk-quit"));
        g.add_action_with_accel(&q, None).unwrap();
        row(
            "with_accel null stock",
            format!(
                "{} {}",
                text(q.get_accel_path()),
                accel_of(&environment, "<Actions>/g/q")
            ),
        );
        let e = new("e", Some("E"), None);
        g.add_action_with_accel(&e, Some("")).unwrap();
        row(
            "with_accel empty",
            format!(
                "{} {}",
                text(e.get_accel_path()),
                accel_of(&environment, "<Actions>/g/e")
            ),
        );
        let bad = new("bad", Some("B"), None);
        g.add_action_with_accel(&bad, Some("<Bogus")).unwrap();
        row(
            "with_accel unparsable",
            format!(
                "{} {} {}",
                text(bad.get_accel_path()),
                accel_of(&environment, "<Actions>/g/bad"),
                names(&g)
            ),
        );
        let n = new("n", Some("N"), None);
        g.add_action_with_accel(&n, None).unwrap();
        row(
            "with_accel null plain",
            format!(
                "{} {}",
                text(n.get_accel_path()),
                accel_of(&environment, "<Actions>/g/n")
            ),
        );
        let alt_p = hex_toolkit::accelerator::AcceleratorKey {
            keyval: u32::from('p'),
            modifiers: CONTROL << 1,
        };
        environment
            .set_accelerator("<Actions>/g/pre", Some(alt_p))
            .unwrap();
        let pre = new("pre", Some("P"), None);
        g.add_action_with_accel(&pre, Some("<Control>p")).unwrap();
        row(
            "with_accel existing entry",
            accel_of(&environment, "<Actions>/g/pre"),
        );
        let dup2 = new("e", Some("E2"), None);
        let refused = g.add_action_with_accel(&dup2, Some("<Control>d"));
        row(
            "with_accel duplicate",
            format!("{} {}", text(dup2.get_accel_path()), group_of(&dup2)),
        );
        assert_eq!(
            refused,
            Err(ActionError::DuplicateName),
            "duplicate refused"
        );
        g.add_actions_full(&[], data(&log, "empty")).unwrap();
        row("add_actions_full none", names(&g));
        g.add_radio_actions(&radios(&log), 9, None, plain_data("none"))
            .unwrap();
        let active = |name: &str| {
            g.get_action(name)
                .and_then(|a| a.snapshot().active)
                .unwrap_or(false)
        };
        let r1 = g.get_action("r1").unwrap();
        let current = hex_toolkit::action::RadioAction::from_action(&r1)
            .map_or(-1, |radio| radio.get_current_value());
        row(
            "radio value none matches",
            format!("{current} {} {}", b01(active("r1")), b01(active("r2"))),
        );
        let _ = g.set_property(
            ActionGroupProperty::Name,
            ActionGroupPropertyValue::Text(Some("renamed".to_owned())),
        );
        row("name write", g.get_name());
        drop(g);
        row(
            "group dropped",
            format!("{} {}", group_of(&a), group_of(&q)),
        );
        sweep.finish();
    });
}

#[test]
fn action_group_entry_data_and_translators_are_released_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("action group entry data");
        let environment = ActionEnvironment::default();
        let log = Log::default();
        let mut row = |step: &str, got: String, log: &Log| {
            let want = table.want(&format!("entry|{step}"));
            sweep.check(
                step,
                "entry",
                format!("{got}|{}", log.take()).as_str(),
                want,
            );
        };
        let g = ActionGroup::new(&environment, "g");
        let two = [
            entry("x1", "X1", None, None, &log),
            entry("x2", "X2", None, None, &log),
        ];
        g.add_actions_full(&two, data(&log, "shared")).unwrap();
        row("added", names(&g), &log);
        let x1 = g.get_action("x1").unwrap();
        x1.activate().unwrap();
        row("activate x1", "-".into(), &log);
        let x2 = g.get_action("x2").unwrap();
        g.remove_action(&x2);
        drop(x2);
        row("remove x2", names(&g), &log);
        drop(g);
        row("group dropped", "-".into(), &log);
        x1.activate().unwrap();
        row("activate held x1", "-".into(), &log);
        drop(x1);
        row("x1 dropped", "-".into(), &log);
        let h = ActionGroup::new(&environment, "h");
        h.add_radio_actions_full(
            &radios(&log),
            1,
            Some(radio_callback(&log)),
            data(&log, "rd"),
        )
        .unwrap();
        let r2 = h.get_action("r2").unwrap();
        ToggleAction::from_action(&r2)
            .unwrap()
            .set_active(true)
            .unwrap();
        let current = hex_toolkit::action::RadioAction::from_action(&r2)
            .map_or(-1, |radio| radio.get_current_value());
        row("radio switch", current.to_string(), &log);
        drop(r2);
        drop(h);
        row("radio group dropped", "-".into(), &log);
        let t = ActionGroup::new(&environment, "t");
        let toggle = ToggleActionEntry {
            entry: entry("t1", "T1", None, None, &log),
            active: true,
        };
        t.add_toggle_actions_full(&[toggle], data(&log, "td"))
            .unwrap();
        t.get_action("t1").unwrap().activate().unwrap();
        let active = t
            .get_action("t1")
            .unwrap()
            .snapshot()
            .active
            .unwrap_or(false);
        row("toggle activate", b01(active).into(), &log);
        drop(t);
        row("toggle group dropped", "-".into(), &log);
        let tr = ActionGroup::new(&environment, "tr");
        let notice = Notice(log.clone(), "tr");
        tr.set_translate_func(Some(Rc::new(move |text: &str| {
            let _ = &notice;
            Some(text.to_ascii_uppercase())
        })));
        tr.add_actions(&[e1(&log)], plain_data("null")).unwrap();
        let e = tr.get_action("e1").unwrap();
        row(
            "translated label",
            format!("{} {}", text(e.get_label()), text(e.get_tooltip())),
            &log,
        );
        drop(e);
        drop(tr);
        row("translator group dropped", "-".into(), &log);
        sweep.finish();
    });
}

/// A group class logging its get_action class method and chaining to the stored lookup.
struct Lookup(Log);

impl ActionGroupClass for Lookup {
    fn get_action(&self, group: &ActionGroup, name: &str) -> Option<Action> {
        self.0.push(&format!("class get_action {name}"));
        group.stored_action(name)
    }
}

#[test]
fn action_group_get_action_class_method_and_proxy_signals_reenter_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("action group class method and proxy signals");
        let environment = ActionEnvironment::default();
        let log = Log::default();
        let g = ActionGroup::with_class(&environment, "rg", Rc::new(Lookup(log.clone())));
        let a = Action::new(&environment, "a", Some("A"), None, None).unwrap();
        g.add_action(&a).unwrap();
        log.take();
        let mut row = |key: &str, got: String| {
            let want = table.want(key);
            sweep.check(key, "class", got.as_str(), want);
        };
        let got = if g.get_action("a").is_some() {
            "a"
        } else {
            "null"
        };
        row("vfunc|get_action a", format!("{got}|{}", log.take()));
        let got = if g.get_action("zz").is_some() {
            "found"
        } else {
            "null"
        };
        row("vfunc|get_action missing", format!("{got}|{}", log.take()));
        let got = if g.get_action("").is_some() {
            "found"
        } else {
            "null"
        };
        row("vfunc|get_action empty", format!("{got}|{}", log.take()));
        let dup = Action::new(&environment, "a", Some("D"), None, None).unwrap();
        let _ = g.add_action(&dup);
        let got = names(&g);
        row("vfunc|add duplicate", format!("{got}|{}", log.take()));
        g.remove_action(&a);
        log.take();
        let got = if g.get_action("a").is_some() {
            "a"
        } else {
            "null"
        };
        row("vfunc|after remove", format!("{got}|{}", log.take()));
        let s = ActionGroup::new(&environment, "s");
        let new = |name: &str| Action::new(&environment, name, Some(name), None, None).unwrap();
        let (b, c) = (new("b"), new("c"));
        s.add_action(&b).unwrap();
        s.add_action(&c).unwrap();
        let sink = log.clone();
        s.connect_proxy_connected(move |e| sink.push(&proxy_note("connect-proxy", e)));
        let sink = log.clone();
        s.connect_proxy_disconnected(move |e| sink.push(&proxy_note("disconnect-proxy", e)));
        let off = Rc::new(std::cell::Cell::new(None));
        let (sink, weak, slot) = (log.clone(), s.downgrade(), off.clone());
        let id = s.connect_proxy_connected(move |_| {
            sink.push("self-off");
            if let (Some(group), Some(id)) = (weak.upgrade(), slot.take()) {
                group.disconnect(id);
            }
        });
        off.set(Some(id));
        let w1 = b.create_tool_item().unwrap();
        row("sig|connect self-off first", log.take());
        let w2 = b.create_tool_item().unwrap();
        row("sig|connect self-off second", log.take());
        let remover = |log: &Log, weak: hex_toolkit::action::WeakActionGroup| {
            let sink = log.clone();
            move |event: &ActionProxyEvent| {
                sink.push(&format!("remover {}", event.action.get_name()));
                if let Some(group) = weak.upgrade() {
                    group.remove_action(&event.action);
                }
            }
        };
        let rm = s.connect_proxy_disconnected(remover(&log, s.downgrade()));
        w1.widget_state().destroy();
        row(
            "sig|disconnect remover",
            format!("{} {}|{}", names(&s), group_of(&b), log.take()),
        );
        s.disconnect(rm);
        w2.widget_state().destroy();
        row("sig|disconnect after removal", log.take());
        let rc = s.connect_proxy_connected(remover(&log, s.downgrade()));
        let w3 = c.create_menu_item().unwrap();
        row(
            "sig|connect remover",
            format!(
                "{} {} {}|{}",
                names(&s),
                group_of(&c),
                c.get_proxy_widgets().len(),
                log.take()
            ),
        );
        s.disconnect(rc);
        w3.widget_state().destroy();
        row("sig|destroy ungrouped proxy", log.take());
        let d = new("d");
        s.add_action(&d).unwrap();
        let w4 = d.create_menu_item().unwrap();
        log.take();
        drop(s);
        row("sig|group dropped", log.take());
        w4.widget_state().destroy();
        row("sig|destroy proxy after group dropped", log.take());
        sweep.finish();
    });
}
