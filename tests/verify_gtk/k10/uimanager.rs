//! Module: hex_toolkit.tests.verify_gtk.k10.uimanager
//! Purpose: Walk GtkUIManager through defaults, action groups, merge ids, a UI definition and
//! a malformed one, ensure_update, lookups by path, toplevels, remove_ui and the pre/post-activate
//! forwarding, against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/uimanager.out (V/probes/gtk-k10/uimanager.c), one step per
//! row with the value and the signals (and "n:<property>" notifies) logged during it. Built
//! widgets are compared by their GTK type name.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::Log;
use crate::gtk_k10_support::KEY_FIELDS;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::action::{Action, ActionEnvironment, ActionGroup, UiManager, UiManagerItemType};
use hex_toolkit::tool_item::ToolEnvironment;
use hex_toolkit::widget_object::OwnedWidget;

const TABLE: &str = include_str!("probes/uimanager.out");
const UI: &str = "<ui><menubar name='mb'><menu action='File'><menuitem action='Quit'/></menu>\
     </menubar><toolbar name='tb'><toolitem action='Quit'/></toolbar></ui>";

fn type_of(widget: Option<OwnedWidget>) -> String {
    widget.map_or_else(
        || "null".to_owned(),
        |w| w.widget_state().style_class().get_type_name(),
    )
}

fn recorded(environment: &ActionEnvironment, log: &Log) -> UiManager {
    let m = UiManager::new(environment, &ToolEnvironment::default());
    {
        let sink = log.clone();
        m.connect_actions_changed(move |_| sink.push("actions-changed"));
        let sink = log.clone();
        m.connect_add_widget(move |w| {
            let name = w.widget_state().style_class().get_type_name();
            sink.push(&format!("add-widget {name}"));
        });
        let sink = log.clone();
        m.connect_pre_activate(move |a| sink.push(&format!("pre-activate {}", a.get_name())));
        let sink = log.clone();
        m.connect_post_activate(move |a| sink.push(&format!("post-activate {}", a.get_name())));
        let sink = log.clone();
        m.connect_property_changed(move |name| sink.push(&format!("n:{name}")));
    }
    m
}

fn group_of(environment: &ActionEnvironment) -> (ActionGroup, Action) {
    let g = ActionGroup::new(environment, "g");
    let file = Action::new(environment, "File", Some("_File"), None, None).unwrap();
    let quit = Action::new(environment, "Quit", Some("_Quit"), None, None).unwrap();
    g.add_action(&file).unwrap();
    g.add_action(&quit).unwrap();
    (g, quit)
}

#[test]
fn ui_manager_defaults_merge_ids_and_action_groups_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("ui manager groups");
        let environment = ActionEnvironment::default();
        let log = Log::default();
        let m = recorded(&environment, &log);
        let mut row = |step: &str, got: String| {
            let want = table.want(&format!("ui|{step}"));
            sweep.check(step, "live", format!("{got}|{}", log.take()).as_str(), want);
        };
        row(
            "defaults",
            format!(
                "tearoffs={} groups={}",
                u32::from(m.get_add_tearoffs()),
                m.get_action_groups().len()
            ),
        );
        let _ = m.set_add_tearoffs(true);
        let _ = m.set_add_tearoffs(true);
        row(
            "set_add_tearoffs",
            u32::from(m.get_add_tearoffs()).to_string(),
        );
        let _ = m.set_add_tearoffs(false);
        log.take();
        let (first, second) = (m.new_merge_id(), m.new_merge_id());
        row("new_merge_id", format!("{first} {second}"));
        let (g, _) = group_of(&environment);
        let _ = m.insert_action_group(&g, 0);
        row(
            "insert_action_group",
            m.get_action_groups().len().to_string(),
        );
        let _ = m.remove_action_group(&g);
        row(
            "remove_action_group",
            m.get_action_groups().len().to_string(),
        );
        sweep.finish();
    });
}

#[test]
fn ui_manager_merges_looks_up_and_forwards_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("ui manager definitions");
        let environment = ActionEnvironment::default();
        let log = Log::default();
        let m = recorded(&environment, &log);
        let (g, quit) = group_of(&environment);
        let _ = m.insert_action_group(&g, 0);
        log.take();
        let mut row = |step: &str, got: String| {
            let want = table.want(&format!("ui|{step}"));
            sweep.check(step, "live", format!("{got}|{}", log.take()).as_str(), want);
        };
        let id = m.add_ui_from_string(UI).unwrap_or(0);
        row(
            "add_ui_from_string",
            (if id != 0 { "id" } else { "0" }).to_owned(),
        );
        let _ = m.ensure_update();
        row("ensure_update", "-".to_owned());
        let widget = |path: &str| type_of(m.get_widget(path).ok().flatten());
        row("get_widget menubar", widget("/mb"));
        row("get_widget quit item", widget("/mb/File/Quit"));
        row("get_widget toolbar", widget("/tb"));
        row("get_widget tool item", widget("/tb/Quit"));
        row("get_widget missing", widget("/nosuch"));
        let action = m.get_action("/mb/File/Quit").ok().flatten();
        row(
            "get_action",
            action.map_or_else(|| "null".to_owned(), |a| a.get_name()),
        );
        let tops = m
            .get_toplevels(&[UiManagerItemType::Menubar, UiManagerItemType::Toolbar])
            .map_or(0, |tops| tops.len());
        row("get_toplevels", tops.to_string());
        let _ = quit.activate();
        row("activate forwards", "-".to_owned());
        let _ = m.remove_ui(id);
        let _ = m.ensure_update();
        row("remove_ui", widget("/mb/File/Quit"));
        let bad = m.add_ui_from_string("<ui><menubar name='x'>");
        let (value, error) = match bad {
            Ok(id) => (id, "noerror"),
            Err(_) => (0, "error"),
        };
        row("malformed", format!("{value} {error}"));
        sweep.finish();
    });
}
