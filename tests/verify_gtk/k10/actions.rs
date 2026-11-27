//! Module: hex_toolkit.tests.verify_gtk.k10.actions
//! Purpose: Sweep GtkAction properties (defaults, equal writes, notify), effective sensitivity
//! and visibility through GtkActionGroup, activation with pre/post-activate, group membership
//! and GtkToggleAction/GtkRadioAction state against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/action.out (V/probes/gtk-k10/action.c): one row per
//! step with the value and the notify names ("n:<property>") and signals logged during it, in
//! emission order. Property writes go through set_property, GTK's g_object_set twin.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::Log;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::action::{
    Action, ActionEnvironment, ActionGroup, ActionProperty, ActionPropertyValue, RadioAction,
    ToggleAction,
};

const TABLE: &str = include_str!("probes/action.out");
const KEY_FIELDS: usize = 2;
const PROPS: [(ActionProperty, &str); 13] = [
    (ActionProperty::Label, "L"),
    (ActionProperty::ShortLabel, "S"),
    (ActionProperty::Tooltip, "T"),
    (ActionProperty::StockId, "gtk-ok"),
    (ActionProperty::IconName, "edit-copy"),
    (ActionProperty::Sensitive, "0"),
    (ActionProperty::Visible, "0"),
    (ActionProperty::VisibleHorizontal, "0"),
    (ActionProperty::VisibleVertical, "0"),
    (ActionProperty::VisibleOverflown, "0"),
    (ActionProperty::IsImportant, "1"),
    (ActionProperty::HideIfEmpty, "0"),
    (ActionProperty::AlwaysShowImage, "1"),
];

fn watched(action: &Action, log: &Log) {
    let sink = log.clone();
    action.connect_notify(None, move |event| sink.push(&format!("n:{}", event.name)));
    let sink = log.clone();
    action.connect_activate(move |_| sink.push("activate"));
}

fn shown(action: &Action, property: ActionProperty) -> String {
    match action.property(property) {
        Ok(ActionPropertyValue::Text(text)) => text.unwrap_or_else(|| "null".to_owned()),
        Ok(ActionPropertyValue::Boolean(value)) => value.to_string(),
        _ => "?".to_owned(),
    }
}

fn b01(value: bool) -> u32 {
    u32::from(value)
}

#[test]
fn action_flag_properties_default_round_trip_and_notify_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let environment = ActionEnvironment::default();
        let mut sweep = Sweep::new("action flag properties");
        property_rows(&table, &environment, &mut sweep, |value| {
            matches!(value, "0" | "1")
        });
        sweep.finish();
    });
}

fn property_rows(
    table: &ProbeTable,
    environment: &ActionEnvironment,
    sweep: &mut Sweep,
    select: fn(&str) -> bool,
) {
    for (property, value) in PROPS {
        if !select(value) {
            continue;
        }
        let log = Log::default();
        let action = Action::new(environment, "p", None, None, None).unwrap();
        watched(&action, &log);
        let default = shown(&action, property);
        log.take();
        let written = if matches!(value, "0" | "1") {
            ActionPropertyValue::Boolean(value == "1")
        } else {
            ActionPropertyValue::Text(Some(value.to_owned()))
        };
        for _ in 0..2 {
            let _ = action.set_property(property, written.clone());
        }
        let got = format!("{default}|{}|{}", shown(&action, property), log.take());
        let want = table.want(&format!("prop|{}", property.name()));
        sweep.check(property.name(), "write twice", got.as_str(), want);
    }
}

#[test]
fn action_text_properties_and_labels_round_trip_and_notify_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let environment = ActionEnvironment::default();
        let mut sweep = Sweep::new("action text properties");
        property_rows(&table, &environment, &mut sweep, |value| {
            !matches!(value, "0" | "1")
        });
        let log = Log::default();
        let a = Action::new(&environment, "q", Some("Lab"), None, None).unwrap();
        watched(&a, &log);
        let labels = |a: &Action| {
            format!(
                "{} {}",
                a.get_label().unwrap_or_else(|| "null".into()),
                a.get_short_label().unwrap_or_else(|| "null".into())
            )
        };
        let mut row = |step: &str, got: String| {
            let want = table.want(&format!("act|{step}"));
            sweep.check(step, "live", format!("{got}|{}", log.take()).as_str(), want);
        };
        let _ = a.set_label(Some("New"));
        row("set_label follows short", labels(&a));
        let _ = a.set_short_label(Some("Sh"));
        let _ = a.set_label(Some("Next"));
        row("set_label keeps short", labels(&a));
        let _ = a.set_label(None);
        row("set_label null", labels(&a));
        row("name", a.get_name());
        sweep.finish();
    });
}

#[test]
fn action_group_membership_sensitivity_and_activation_follow_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let environment = ActionEnvironment::default();
        let mut sweep = Sweep::new("action group");
        let log = Log::default();
        let g = ActionGroup::new(&environment, "grp");
        let sink = log.clone();
        g.connect_notify(None, move |event| sink.push(&format!("n:{}", event.name)));
        let sink = log.clone();
        g.connect_pre_activate(move |a| sink.push(&format!("pre-activate {}", a.get_name())));
        let sink = log.clone();
        g.connect_post_activate(move |a| sink.push(&format!("post-activate {}", a.get_name())));
        let a = Action::new(&environment, "a", Some("A"), None, None).unwrap();
        let b = Action::new(&environment, "b", Some("B"), None, None).unwrap();
        watched(&a, &log);
        watched(&b, &log);
        let mut row = |key: &str, got: String| {
            let want = table.want(key);
            sweep.check(key, "live", format!("{got}|{}", log.take()).as_str(), want);
        };
        let _ = a.activate();
        row("act|activate ungrouped", "0".to_owned());
        let _ = g.add_action(&a);
        row("group|add a", format!("{} -", g.list_actions().len()));
        let _ = g.add_action(&b);
        row("group|add b", g.list_actions().len().to_string());
        let found = g.get_action("a").is_some_and(|found| found.same_action(&a));
        row(
            "group|get_action a",
            (if found { "a" } else { "other" }).to_owned(),
        );
        let missing = g.get_action("zz").is_some();
        row(
            "group|get_action missing",
            (if missing { "found" } else { "null" }).to_owned(),
        );
        let _ = a.activate();
        row("act|activate grouped", "0".to_owned());
        let _ = a.set_sensitive(false);
        row(
            "act|insensitive",
            format!("{} {}", b01(a.get_sensitive()), b01(a.is_sensitive())),
        );
        let _ = a.activate();
        row("act|activate insensitive", "0".to_owned());
        let _ = a.set_sensitive(true);
        log.take();
        g.set_sensitive(false);
        row(
            "group|set_sensitive false",
            format!(
                "{} {} {}",
                b01(g.get_sensitive()),
                b01(a.get_sensitive()),
                b01(a.is_sensitive())
            ),
        );
        g.set_sensitive(false);
        row(
            "group|set_sensitive same",
            b01(g.get_sensitive()).to_string(),
        );
        let _ = a.activate();
        row("act|activate group insensitive", "0".to_owned());
        g.set_sensitive(true);
        log.take();
        g.set_visible(false);
        row(
            "group|set_visible false",
            format!(
                "{} {} {}",
                b01(g.get_visible()),
                b01(a.get_visible()),
                b01(a.is_visible())
            ),
        );
        g.set_visible(true);
        log.take();
        a.block_activate();
        let _ = a.activate();
        row("act|activate blocked", "0".to_owned());
        a.unblock_activate();
        let _ = a.activate();
        row("act|activate unblocked", "0".to_owned());
        g.remove_action(&a);
        let gone = g.get_action("a").is_some();
        row(
            "group|remove a",
            format!(
                "{} {}",
                g.list_actions().len(),
                if gone { "found" } else { "null" }
            ),
        );
        g.remove_action(&a);
        row("group|remove a again", g.list_actions().len().to_string());
        let dup = Action::new(&environment, "b", Some("B2"), None, None).unwrap();
        watched(&dup, &log);
        let _ = g.add_action(&dup);
        let label = g
            .get_action("b")
            .and_then(|found| found.get_label())
            .unwrap_or_default();
        row(
            "group|add duplicate name",
            format!("{} {label}", g.list_actions().len()),
        );
        row("group|name", g.get_name());
        row(
            "group|translate",
            g.translate_string(Some("word"))
                .ok()
                .flatten()
                .unwrap_or_default(),
        );
        sweep.finish();
    });
}

#[test]
fn toggle_and_radio_actions_toggle_switch_and_notify_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let environment = ActionEnvironment::default();
        let mut sweep = Sweep::new("toggle and radio actions");
        let log = Log::default();
        let t = ToggleAction::new(&environment, "t", Some("T"), None, None).unwrap();
        watched(t.action(), &log);
        let sink = log.clone();
        t.connect_toggled(move |_| sink.push("t:toggled"));
        let mut row = |key: &str, got: String| {
            let want = table.want(key);
            sweep.check(key, "live", format!("{got}|{}", log.take()).as_str(), want);
        };
        row(
            "toggle|default",
            format!("{} {}", b01(t.get_active()), b01(t.get_draw_as_radio())),
        );
        let _ = t.set_active(true);
        row("toggle|set_active", b01(t.get_active()).to_string());
        let _ = t.set_active(true);
        row("toggle|set_active same", b01(t.get_active()).to_string());
        let _ = t.action().activate();
        row("toggle|activate", b01(t.get_active()).to_string());
        t.toggled();
        row("toggle|toggled", b01(t.get_active()).to_string());
        let _ = t.set_draw_as_radio(true);
        let _ = t.set_draw_as_radio(true);
        row(
            "toggle|set_draw_as_radio",
            b01(t.get_draw_as_radio()).to_string(),
        );
        let radio = |name: &str, value| {
            RadioAction::new(&environment, name, Some(name), None, None, value).unwrap()
        };
        let rs = [radio("r1", 1), radio("r2", 2), radio("r3", 3)];
        for r in &rs {
            let name = r.action().get_name();
            watched(r.action(), &log);
            let (sink, label) = (log.clone(), name.clone());
            r.toggle()
                .connect_toggled(move |_| sink.push(&format!("{label}:toggled")));
            let sink = log.clone();
            r.connect_changed(move |event| {
                let current = event.current.action().get_name();
                sink.push(&format!("{name}:changed {current}"));
            });
        }
        let active = |r: &RadioAction| b01(r.toggle().get_active());
        row(
            "radio|new",
            format!(
                "{} {} {}",
                active(&rs[0]),
                rs[0].get_group().len(),
                rs[0].get_current_value()
            ),
        );
        let _ = rs[1].join_group(Some(&rs[0]));
        row(
            "radio|r2 join r1",
            format!(
                "{} {} {}",
                active(&rs[1]),
                rs[0].get_group().len(),
                rs[0].get_current_value()
            ),
        );
        let _ = rs[2].join_group(Some(&rs[0]));
        log.take();
        let _ = rs[1].toggle().set_active(true);
        let states = |value: i32| {
            format!(
                "{} {} {} {value}",
                active(&rs[0]),
                active(&rs[1]),
                active(&rs[2])
            )
        };
        row("radio|r2 set_active", states(rs[2].get_current_value()));
        let _ = rs[0].set_current_value(3);
        row(
            "radio|set_current_value 3",
            states(rs[0].get_current_value()),
        );
        let _ = rs[0].set_current_value(9);
        row(
            "radio|set_current_value 9",
            rs[0].get_current_value().to_string(),
        );
        let _ = rs[2].action().activate();
        row("radio|activate current", active(&rs[2]).to_string());
        let _ = rs[2].join_group(None);
        row(
            "radio|r3 leave",
            format!("{} {}", rs[0].get_group().len(), rs[2].get_group().len()),
        );
        sweep.finish();
    });
}

const PROXIES: &str = include_str!("probes/proxies.out");

fn type_name(object: &hex_toolkit::widget_object::OwnedWidget) -> String {
    object.widget_state().style_class().get_type_name()
}

/// Action proxies follow label, sensitivity, visibility and toggle state and activate the action;
/// a closure bound by path follows the map entry (V/probes/gtk-k10/proxies.c).
#[test]
fn action_proxies_follow_the_action_and_path_accels_follow_the_map_like_gtk() {
    on_scenario_stack(|| {
        use hex_toolkit::accelerator::{
            AcceleratorClosure, AcceleratorGroup, AcceleratorKey, AcceleratorMap,
            AcceleratorPolicy, AcceleratorTarget,
        };
        use hex_toolkit::menu::{CheckMenuItem, ImageMenuItem};
        use hex_toolkit::tool_item::ToolButton;
        use std::cell::Cell;
        use std::rc::Rc;
        let table = ProbeTable::parse(PROXIES, KEY_FIELDS);
        let mut sweep = Sweep::new("action proxies");
        let mut row = |step: &str, got: String| {
            let want = table.want(&format!("proxy|{step}"));
            sweep.check(step, "live", got.as_str(), want);
        };
        let environment = ActionEnvironment::default();
        let a = Action::new(&environment, "a", Some("Label"), Some("Tip"), None).unwrap();
        let count = Rc::new(Cell::new(0));
        let sink = count.clone();
        a.connect_activate(move |_| sink.set(sink.get() + 1));
        let mi = a.create_menu_item().unwrap();
        let ti = a.create_tool_item().unwrap();
        row("menu item type", type_name(&mi));
        row("tool item type", type_name(&ti));
        let menu_label = |mi: &hex_toolkit::widget_object::OwnedWidget| {
            mi.downcast_ref::<ImageMenuItem>()
                .and_then(|item| item.item().get_label().ok().flatten())
                .unwrap_or_else(|| "null".into())
        };
        let tool_label = |ti: &hex_toolkit::widget_object::OwnedWidget| {
            ti.downcast_ref::<ToolButton>()
                .and_then(ToolButton::get_label)
                .unwrap_or_else(|| "null".into())
        };
        row("menu item label", menu_label(&mi));
        row("tool item label", tool_label(&ti));
        row("proxies", a.get_proxy_widgets().len().to_string());
        let _ = a.set_label(Some("New"));
        row(
            "label synced",
            format!("{} {}", menu_label(&mi), tool_label(&ti)),
        );
        let both = |f: fn(&hex_toolkit::widget::WidgetState) -> bool| {
            format!(
                "{} {}",
                b01(f(&mi.widget_state())),
                b01(f(&ti.widget_state()))
            )
        };
        let _ = a.set_sensitive(false);
        row("sensitive synced", both(|w| w.is_sensitive()));
        let _ = a.set_sensitive(true);
        let _ = a.set_visible(false);
        row("visible synced", both(|w| w.is_visible()));
        let _ = a.set_visible(true);
        row("visible restored", both(|w| w.is_visible()));
        count.set(0);
        if let Some(item) = mi.downcast_ref::<ImageMenuItem>() {
            let _ = item.item().activate();
        }
        row("menu item activates", count.get().to_string());
        count.set(0);
        if let Some(button) = ti.downcast_ref::<ToolButton>() {
            let _ = button.clicked();
        }
        row("tool item activates", count.get().to_string());
        let t = ToggleAction::new(&environment, "t", Some("T"), None, None).unwrap();
        let tmi = t.action().create_menu_item().unwrap();
        row("toggle menu item type", type_name(&tmi));
        let _ = t.set_active(true);
        let check_active = tmi
            .downcast_ref::<CheckMenuItem>()
            .is_some_and(CheckMenuItem::get_active);
        row("toggle active synced", b01(check_active).to_string());
        if let Some(check) = tmi.downcast_ref::<CheckMenuItem>() {
            let _ = check.item().activate();
        }
        row("toggle item flips action", b01(t.get_active()).to_string());
        mi.widget_state().destroy();
        row(
            "proxies after destroy",
            a.get_proxy_widgets().len().to_string(),
        );
        let map = AcceleratorMap::new(AcceleratorPolicy::default());
        let group = AcceleratorGroup::new(&AcceleratorPolicy::default());
        let key = |c: char| AcceleratorKey {
            keyval: c as u32,
            modifiers: 1 << 2,
        };
        map.add_entry("<k10>/path", key('p')).unwrap();
        let sink = count.clone();
        let closure = AcceleratorClosure::new(move |_| {
            sink.set(sink.get() + 1);
            true
        });
        let _ = group.connect_by_path(&map, "<k10>/path", &closure);
        row(
            "connect_by_path entries",
            group.query(key('p')).len().to_string(),
        );
        let _ = map.change_entry("<k10>/path", key('q'), true);
        row(
            "path change moves accel",
            format!(
                "{} {}",
                group.query(key('p')).len(),
                group.query(key('q')).len()
            ),
        );
        count.set(0);
        let handled = group.activate(&AcceleratorTarget::new(()), key('q'));
        row(
            "path accel activates",
            format!("{} {}", b01(handled), count.get()),
        );
        sweep.finish();
    });
}
