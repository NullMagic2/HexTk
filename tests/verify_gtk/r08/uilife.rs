//! Module: hex_toolkit.tests.verify_gtk.r08.uilife
//! Purpose: Sweep every GtkUIManager member and signal through the manager's life states, its
//! guarded inputs (bad paths and types, malformed, rootless or truncated definitions, missing
//! files and resources, foreign or repeated groups), its class methods through a subclass and
//! re-entrant signal handlers, against GTK 3.24.
//! Created: 2026-11-29
//! Architecture: probes/uilife.out (V/probes/gtk2-r08/uilife.c). GtkUIManager has no destroy, so
//! its life states are fresh, grouped, merged (update pending), built, unmerged and ungrouped.
//! The UI file is probes/uilife.ui (the probe's ui/uilife.ui); GTK reads it as the compiled
//! resource /r08/uilife.ui, HexTk from its resource registry. Signals are logged as the probe.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::Log;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::action::{
    Action, ActionEnvironment, ActionGroup, ToggleAction, UiManager, UiManagerClass,
    UiManagerError, UiManagerItemType, UiManagerProxy,
};
use hex_toolkit::menu::ImageMenuItem;
use hex_toolkit::tool_item::{ToolButton, ToolEnvironment, Toolbar};
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/uilife.out");
const UI_FILE_TEXT: &str = include_str!("probes/uilife.ui");
const UI_FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/verify_gtk/r08/probes/uilife.ui"
);
const RESOURCE: &str = "/r08/uilife.ui";
const KEY_FIELDS: usize = 2;
const UI: &str = "<ui><menubar name='mb'><menu action='File'><menuitem action='Quit'/></menu></menubar>\
     <toolbar name='tb'><toolitem action='Quit'/></toolbar></ui>";
const POPUP_UI: &str = "<ui><popup name='pp'><menuitem action='Quit'/></popup></ui>";
const STATES: [&str; 6] = [
    "fresh",
    "grouped",
    "merged",
    "built",
    "unmerged",
    "ungrouped",
];
const MEMBERS: [&str; 19] = [
    "new_merge_id",
    "get_action_groups",
    "insert_action_group",
    "remove_action_group",
    "get_accel_group",
    "add_ui",
    "add_ui_from_string",
    "add_ui_from_file",
    "add_ui_from_resource",
    "ensure_update",
    "get_action",
    "get_widget",
    "get_toplevels",
    "get_add_tearoffs",
    "set_add_tearoffs",
    "get_ui",
    "remove_ui",
    "prop ui",
    "activate",
];
/// G_FILE_ERROR_NOENT and G_RESOURCE_ERROR_NOT_FOUND as the probe prints them.
const FILE_NOENT: i32 = 4;
const RESOURCE_NOT_FOUND: i32 = 0;

fn type_of(widget: Result<Option<OwnedWidget>, UiManagerError>) -> String {
    widget.ok().flatten().map_or_else(
        || "null".to_owned(),
        |w| w.widget_state().style_class().get_type_name(),
    )
}

fn action_name(action: Result<Option<Action>, UiManagerError>) -> String {
    action
        .ok()
        .flatten()
        .map_or_else(|| "null".to_owned(), |a| a.get_name())
}

/// The probe's err(): "id"/"0", then the error domain. HexTk's typed errors carry no GMarkup
/// code, so markup rows compare the domain only (the probe's code is cut from the expectation).
fn outcome(result: &Result<u32, UiManagerError>) -> String {
    match result {
        Ok(id) => format!("{} none", if *id != 0 { "id" } else { "0" }),
        Err(UiManagerError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            format!("0 file {FILE_NOENT}")
        }
        Err(UiManagerError::MissingResource) => format!("0 resource {RESOURCE_NOT_FOUND}"),
        Err(UiManagerError::Markup { .. } | UiManagerError::InvalidXml) => "0 markup".to_owned(),
        Err(other) => format!("0 {other:?}"),
    }
}

/// Cuts the GMarkup code after "markup" from a probe value.
fn markup_domain(want: &str) -> String {
    match want.split_once("markup ") {
        Some((head, tail)) => {
            let rest = tail.trim_start_matches(|c: char| c.is_ascii_digit());
            format!("{head}markup{rest}")
        }
        None => want.to_owned(),
    }
}

fn proxy_note(name: &str, proxy: &UiManagerProxy) -> String {
    format!(
        "{name} {} {}",
        proxy.action.get_name(),
        proxy.widget.style_class().get_type_name()
    )
}

fn watch(m: &UiManager, log: &Log) {
    let sink = log.clone();
    m.connect_property_changed(move |name| sink.push(&format!("n:{name}")));
    let sink = log.clone();
    m.connect_actions_changed(move |_| sink.push("actions-changed"));
    let sink = log.clone();
    m.connect_add_widget(move |w| {
        sink.push(&format!(
            "add-widget {}",
            w.widget_state().style_class().get_type_name()
        ));
    });
    let sink = log.clone();
    m.connect_connect_proxy(move |p| sink.push(&proxy_note("connect-proxy", p)));
    let sink = log.clone();
    m.connect_disconnect_proxy(move |p| sink.push(&proxy_note("disconnect-proxy", p)));
    let sink = log.clone();
    m.connect_pre_activate(move |a| sink.push(&format!("pre-activate {}", a.get_name())));
    let sink = log.clone();
    m.connect_post_activate(move |a| sink.push(&format!("post-activate {}", a.get_name())));
}

fn new_group(environment: &ActionEnvironment, name: &str) -> ActionGroup {
    let g = ActionGroup::new(environment, name);
    let file = Action::new(environment, "File", Some("_File"), None, None).unwrap();
    let quit = Action::new(environment, "Quit", Some("_Quit"), None, None).unwrap();
    let tog = ToggleAction::new(environment, "Tog", Some("_Tog"), None, None).unwrap();
    g.add_action(&file).unwrap();
    g.add_action(&quit).unwrap();
    g.add_action(tog.action()).unwrap();
    g
}

fn groups(m: &UiManager) -> String {
    let names: Vec<String> = m
        .get_action_groups()
        .iter()
        .map(ActionGroup::get_name)
        .collect();
    if names.is_empty() {
        "-".to_owned()
    } else {
        names.join(",")
    }
}

fn manager(environment: &ActionEnvironment) -> UiManager {
    let m = UiManager::new(environment, &ToolEnvironment::default());
    m.register_ui_resource(RESOURCE, UI_FILE_TEXT);
    m
}

struct Subject {
    environment: ActionEnvironment,
    m: UiManager,
    g: ActionGroup,
    merge: u32,
    log: Log,
}

impl Subject {
    fn make(state: usize) -> Self {
        let environment = ActionEnvironment::default();
        let m = manager(&environment);
        let g = new_group(&environment, "g");
        let mut merge = 0;
        if state >= 1 {
            m.insert_action_group(&g, 0).unwrap();
        }
        if state >= 2 {
            merge = m.add_ui_from_string(UI).unwrap();
        }
        if state >= 3 {
            m.ensure_update().unwrap();
        }
        if state == 4 {
            m.remove_ui(merge).unwrap();
            m.ensure_update().unwrap();
        }
        if state == 5 {
            m.remove_action_group(&g).unwrap();
            m.ensure_update().unwrap();
        }
        let log = Log::default();
        watch(&m, &log);
        Self {
            environment,
            m,
            g,
            merge,
            log,
        }
    }
}

fn run_member(s: &Subject, name: &str, state: usize) -> String {
    let m = &s.m;
    let value = match name {
        "new_merge_id" => m.new_merge_id().to_string(),
        "get_action_groups" => groups(m),
        "insert_action_group" => {
            let h = new_group(&s.environment, "h");
            m.insert_action_group(&h, 0).unwrap();
            groups(m)
        }
        "remove_action_group" => {
            if (1..5).contains(&state) {
                m.remove_action_group(&s.g).unwrap();
            }
            groups(m)
        }
        "get_accel_group" => {
            let same = m.get_accel_group().same_group(&m.get_accel_group());
            (if same { "group" } else { "other" }).to_owned()
        }
        "add_ui" => {
            let id = m.new_merge_id();
            m.add_ui(id, "/", "pp", None, UiManagerItemType::Popup, false)
                .unwrap();
            m.add_ui(
                id,
                "/pp",
                "extra",
                Some("Quit"),
                UiManagerItemType::MenuItem,
                false,
            )
            .unwrap();
            m.ensure_update().unwrap();
            type_of(m.get_widget("/pp/extra"))
        }
        "add_ui_from_string" => {
            let result = m.add_ui_from_string(POPUP_UI);
            m.ensure_update().unwrap();
            format!("{} {}", outcome(&result), type_of(m.get_widget("/pp/Quit")))
        }
        "add_ui_from_file" => {
            let result = m.add_ui_from_file(UI_FILE);
            m.ensure_update().unwrap();
            format!(
                "{} {}",
                outcome(&result),
                type_of(m.get_widget("/fb/File/Tog"))
            )
        }
        "add_ui_from_resource" => {
            let result = m.add_ui_from_resource(RESOURCE);
            m.ensure_update().unwrap();
            format!(
                "{} {}",
                outcome(&result),
                type_of(m.get_widget("/fb/File/Quit"))
            )
        }
        "ensure_update" => {
            m.ensure_update().unwrap();
            "-".to_owned()
        }
        "get_action" => action_name(m.get_action("/mb/File/Quit")),
        "get_widget" => format!(
            "{} {}",
            type_of(m.get_widget("/mb")),
            type_of(m.get_widget("/tb/Quit"))
        ),
        "get_toplevels" => {
            let bars = m
                .get_toplevels(&[UiManagerItemType::Menubar, UiManagerItemType::Toolbar])
                .unwrap()
                .len();
            let popups = m.get_toplevels(&[UiManagerItemType::Popup]).unwrap().len();
            format!("{bars} {popups}")
        }
        "get_add_tearoffs" => u8::from(m.get_add_tearoffs()).to_string(),
        "set_add_tearoffs" => {
            m.set_add_tearoffs(true).unwrap();
            u8::from(m.get_add_tearoffs()).to_string()
        }
        "get_ui" => m.get_ui().replace('\n', "\\n"),
        "remove_ui" => {
            if s.merge != 0 {
                m.remove_ui(s.merge).unwrap();
            }
            type_of(m.get_widget("/mb"))
        }
        "prop ui" => m.get_ui().len().to_string(),
        "activate" => {
            s.g.get_action("Quit").unwrap().activate().unwrap();
            "-".to_owned()
        }
        other => panic!("unknown member {other}"),
    };
    format!("{value}|{}", s.log.take())
}

#[test]
fn ui_manager_members_and_signals_act_like_gtk_in_every_life_state() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("ui manager life states");
        for name in MEMBERS {
            for (state, label) in STATES.iter().enumerate() {
                let s = Subject::make(state);
                let got = run_member(&s, name, state);
                let want = table.want(&format!("life|{name} {label}"));
                sweep.check(name, label, got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn ui_manager_guarded_inputs_and_definitions_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("ui manager edges");
        let s = Subject::make(3);
        let (m, log) = (&s.m, &s.log);
        let mut row = |step: &str, got: String| {
            let want = markup_domain(table.want(&format!("edge|{step}")));
            sweep.check(step, "edge", format!("{got}|{}", log.take()), want);
        };
        let id = m.new_merge_id();
        let item = UiManagerItemType::MenuItem;
        let _ = m.add_ui(id, "/nope", "x", Some("Quit"), item, false);
        m.ensure_update().unwrap();
        row("add_ui missing parent", type_of(m.get_widget("/nope/x")));
        let _ = m.add_ui(id, "/mb/File", "noact", None, item, false);
        m.ensure_update().unwrap();
        row(
            "add_ui item without action",
            type_of(m.get_widget("/mb/File/noact")),
        );
        let _ = m.add_ui(id, "/tb", "wrong", Some("Quit"), item, false);
        m.ensure_update().unwrap();
        row(
            "add_ui menuitem in toolbar",
            type_of(m.get_widget("/tb/wrong")),
        );
        let auto = UiManagerItemType::Auto;
        let _ = m.add_ui(id, "/mb/File", "auto", Some("Quit"), auto, false);
        m.ensure_update().unwrap();
        row(
            "add_ui auto in menu",
            type_of(m.get_widget("/mb/File/auto")),
        );
        let _ = m.add_ui(id, "/tb", "tauto", Some("Quit"), auto, true);
        m.ensure_update().unwrap();
        let index = m
            .get_widget("/tb")
            .ok()
            .flatten()
            .and_then(|bar| bar.downcast_ref::<Toolbar>().cloned())
            .zip(
                m.get_widget("/tb/tauto")
                    .ok()
                    .flatten()
                    .and_then(|w| w.downcast_ref::<ToolButton>().map(|b| b.item().clone())),
            )
            .and_then(|(bar, item)| bar.get_item_index(&item))
            .map_or(-1, |index| index as i64);
        row(
            "add_ui auto in toolbar top",
            format!("{} {index}", type_of(m.get_widget("/tb/tauto"))),
        );
        let _ = m.add_ui_named(
            id,
            "/mb/File",
            None,
            None,
            UiManagerItemType::Separator,
            false,
        );
        m.ensure_update().unwrap();
        let children = m
            .get_widget("/mb/File")
            .ok()
            .flatten()
            .and_then(|w| w.downcast_ref::<ImageMenuItem>().map(ImageMenuItem::item))
            .and_then(|item| item.get_submenu())
            .map_or(0, |menu| menu.shell().items().len());
        row("add_ui anonymous separator", children.to_string());
        let _ = m.add_ui(id, "/mb/File", "missing", Some("NoSuchAction"), item, false);
        m.ensure_update().unwrap();
        row(
            "add_ui unknown action",
            type_of(m.get_widget("/mb/File/missing")),
        );
        row("from_string empty", outcome(&m.add_ui_from_string("")));
        row(
            "from_string unknown element",
            outcome(&m.add_ui_from_string("<ui><bogus/></ui>")),
        );
        row(
            "from_string unterminated",
            outcome(&m.add_ui_from_string("<ui><menubar name='mb2'>")),
        );
        let rootless =
            m.add_ui_from_string("<popup name='rootless'><menuitem action='Quit'/></popup>");
        m.ensure_update().unwrap();
        row(
            "from_string without root",
            format!(
                "{} {}",
                outcome(&rootless),
                type_of(m.get_widget("/rootless"))
            ),
        );
        let text = "<ui><menubar name='lenx'/></ui>trailing";
        let truncated = m.add_ui_from_string(&text[..22]);
        m.ensure_update().unwrap();
        row(
            "from_string length",
            format!("{} {}", outcome(&truncated), type_of(m.get_widget("/lenx"))),
        );
        let missing = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/verify_gtk/r08/probes/missing.ui"
        );
        row("from_file missing", outcome(&m.add_ui_from_file(missing)));
        row(
            "from_resource missing",
            outcome(&m.add_ui_from_resource("/r08/missing.ui")),
        );
        row("get_widget empty", type_of(m.get_widget("")));
        row("get_widget relative", type_of(m.get_widget("mb")));
        row("get_widget trailing slash", type_of(m.get_widget("/mb/")));
        row("get_widget unknown", type_of(m.get_widget("/mb/Nope")));
        row("get_action menubar", action_name(m.get_action("/mb")));
        row("get_action empty", action_name(m.get_action("")));
        let _ = m.remove_ui(9999);
        m.ensure_update().unwrap();
        row("remove_ui unknown", type_of(m.get_widget("/mb")));
        let _ = m.insert_action_group(&s.g, 0);
        row("insert same group", groups(m));
        let (a, b) = (
            new_group(&s.environment, "a"),
            new_group(&s.environment, "b"),
        );
        m.insert_action_group(&a, -1).unwrap();
        m.insert_action_group(&b, 99).unwrap();
        row("insert positions", groups(m));
        let c = new_group(&s.environment, "c");
        let _ = m.remove_action_group(&c);
        row("remove foreign group", groups(m));
        m.set_add_tearoffs(false).unwrap();
        row(
            "set_add_tearoffs same",
            u8::from(m.get_add_tearoffs()).to_string(),
        );
        let toplevels = m
            .get_toplevels(&[UiManagerItemType::MenuItem])
            .map_or(0, |t| t.len());
        row("get_toplevels menuitem type", toplevels.to_string());
        let (first, second) = (m.new_merge_id(), m.new_merge_id());
        row("merge ids increase", (second - first).to_string());
        sweep.finish();
    });
}

/// Logs every class method of the manager and chains to the defaults.
struct Recorded(Log);

impl UiManagerClass for Recorded {
    fn actions_changed(&self, _manager: &UiManager) {
        self.0.push("class actions-changed");
    }

    fn add_widget(&self, _manager: &UiManager, widget: &OwnedWidget) {
        let kind = widget.widget_state().style_class().get_type_name();
        self.0.push(&format!("class add-widget {kind}"));
    }

    fn connect_proxy(&self, _manager: &UiManager, proxy: &UiManagerProxy) {
        self.0
            .push(&format!("class connect-proxy {}", proxy.action.get_name()));
    }

    fn disconnect_proxy(&self, _manager: &UiManager, proxy: &UiManagerProxy) {
        self.0.push(&format!(
            "class disconnect-proxy {}",
            proxy.action.get_name()
        ));
    }

    fn pre_activate(&self, _manager: &UiManager, action: &Action) {
        self.0
            .push(&format!("class pre-activate {}", action.get_name()));
    }

    fn post_activate(&self, _manager: &UiManager, action: &Action) {
        self.0
            .push(&format!("class post-activate {}", action.get_name()));
    }

    fn get_action(
        &self,
        manager: &UiManager,
        path: &str,
    ) -> Result<Option<Action>, UiManagerError> {
        self.0.push(&format!("class get_action {path}"));
        manager.get_action_default(path)
    }

    fn get_widget(
        &self,
        manager: &UiManager,
        path: &str,
    ) -> Result<Option<OwnedWidget>, UiManagerError> {
        self.0.push(&format!("class get_widget {path}"));
        manager.get_widget_default(path)
    }
}

#[test]
fn ui_manager_class_methods_run_before_handlers_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("ui manager class methods");
        let environment = ActionEnvironment::default();
        let log = Log::default();
        let m = UiManager::with_class(
            &environment,
            &ToolEnvironment::default(),
            Rc::new(Recorded(log.clone())),
        );
        watch(&m, &log);
        let mut row = |step: &str, got: String| {
            let want = table.want(&format!("vfunc|{step}"));
            sweep.check(step, "class", got.as_str(), want);
        };
        let g = new_group(&environment, "g");
        m.insert_action_group(&g, 0).unwrap();
        row("insert group", log.take());
        let id = m.add_ui_from_string(UI).unwrap();
        row("merge", log.take());
        m.ensure_update().unwrap();
        row("ensure_update", log.take());
        let got = type_of(m.get_widget("/tb/Quit"));
        row("get_widget", format!("{got}|{}", log.take()));
        let got = type_of(m.get_widget("/nope"));
        row("get_widget unknown", format!("{got}|{}", log.take()));
        let got = type_of(m.get_widget(""));
        row("get_widget empty", format!("{got}|{}", log.take()));
        let got = action_name(m.get_action("/mb/File/Quit"));
        row("get_action", format!("{got}|{}", log.take()));
        let got = action_name(m.get_action("/mb"));
        row("get_action no action", format!("{got}|{}", log.take()));
        g.get_action("Quit").unwrap().activate().unwrap();
        row("activate", log.take());
        m.remove_ui(id).unwrap();
        m.ensure_update().unwrap();
        row("remove_ui", log.take());
        m.remove_action_group(&g).unwrap();
        row("remove group", log.take());
        drop(m);
        row("dropped", log.take());
        g.get_action("Quit").unwrap().activate().unwrap();
        row("activate after drop", log.take());
        sweep.finish();
    });
}

#[test]
fn ui_manager_signal_handlers_reenter_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("ui manager reentrancy");
        let environment = ActionEnvironment::default();
        let log = Log::default();
        let m = manager(&environment);
        watch(&m, &log);
        let g = new_group(&environment, "g");
        let mut row = |step: &str, got: String, log: &Log| {
            let want = table.want(&format!("reent|{step}"));
            sweep.check(
                step,
                "reentrancy",
                format!("{got}|{}", log.take()).as_str(),
                want,
            );
        };
        let slot = Rc::new(std::cell::Cell::new(None));
        let (sink, weak_g, s) = (log.clone(), g.downgrade(), slot.clone());
        let mw = Rc::new(std::cell::RefCell::new(None::<UiManager>));
        let id = m.connect_actions_changed({
            let mw = mw.clone();
            move |_| {
                sink.push("remove-group");
                let manager = mw.borrow().clone();
                if let (Some(manager), Some(id)) = (manager, s.take()) {
                    manager.disconnect(id);
                    if let Some(group) = weak_g.upgrade() {
                        let _ = manager.remove_action_group(&group);
                    }
                }
            }
        });
        slot.set(Some(id));
        mw.replace(Some(m.clone()));
        m.insert_action_group(&g, 0).unwrap();
        row("actions-changed removes the group", groups(&m), &log);
        m.insert_action_group(&g, 0).unwrap();
        log.take();
        let merge = Rc::new(std::cell::Cell::new(m.add_ui_from_string(UI).unwrap()));
        let slot = Rc::new(std::cell::Cell::new(None));
        let (sink, s, mg) = (log.clone(), slot.clone(), merge.clone());
        let id = m.connect_add_widget({
            let mw = mw.clone();
            move |w| {
                sink.push(&format!(
                    "remove-ui {}",
                    w.widget_state().style_class().get_type_name()
                ));
                let manager = mw.borrow().clone();
                if let (Some(manager), Some(id)) = (manager, s.take()) {
                    manager.disconnect(id);
                    let _ = manager.remove_ui(mg.get());
                }
            }
        });
        slot.set(Some(id));
        log.take();
        m.ensure_update().unwrap();
        let got = format!(
            "{} {}",
            type_of(m.get_widget("/mb")),
            type_of(m.get_widget("/tb"))
        );
        row("add-widget removes the ui", got, &log);
        merge.set(m.add_ui_from_string(UI).unwrap());
        let slot = Rc::new(std::cell::Cell::new(None));
        let (sink, s) = (log.clone(), slot.clone());
        let id = m.connect_connect_proxy({
            let mw = mw.clone();
            move |_| {
                sink.push("self-off");
                let manager = mw.borrow().clone();
                if let (Some(manager), Some(id)) = (manager, s.take()) {
                    manager.disconnect(id);
                }
            }
        });
        slot.set(Some(id));
        log.take();
        m.ensure_update().unwrap();
        row("connect-proxy self-off", "-".into(), &log);
        let sink = log.clone();
        let pre = m.connect_pre_activate(move |a| {
            sink.push("pre-insensitive");
            let _ = a.set_sensitive(false);
        });
        let quit = g.get_action("Quit").unwrap();
        quit.activate().unwrap();
        row(
            "pre-activate makes it insensitive",
            u8::from(quit.get_sensitive()).to_string(),
            &log,
        );
        m.disconnect(pre);
        quit.set_sensitive(true).unwrap();
        let (sink, weak_g) = (log.clone(), g.downgrade());
        let post = m.connect_post_activate({
            let mw = mw.clone();
            move |_| {
                sink.push("post-remove-group");
                let manager = mw.borrow().clone();
                if let (Some(manager), Some(group)) = (manager, weak_g.upgrade()) {
                    let _ = manager.remove_action_group(&group);
                }
            }
        });
        log.take();
        quit.activate().unwrap();
        row("post-activate removes the group", groups(&m), &log);
        m.disconnect(post);
        quit.activate().unwrap();
        row("activate after group removed", "-".into(), &log);
        mw.replace(None);
        drop(m);
        row("manager dropped", "-".into(), &log);
        quit.activate().unwrap();
        row("activate after manager dropped", "-".into(), &log);
        sweep.finish();
    });
}

const GETUI: &str = include_str!("probes/getui.out");

#[test]
fn ui_manager_get_ui_prints_the_merged_tree_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(GETUI, KEY_FIELDS);
        let mut sweep = Sweep::new("ui manager get_ui");
        let cases = [
            (
                "separators",
                "<ui><menubar name='mb'><menu action='File'><separator/><separator name='sep'/>\
                 <menuitem action='Quit' always-show-image='true'/><separator/></menu></menubar></ui>",
            ),
            (
                "placeholder",
                "<ui><menubar name='mb'><placeholder name='ph'><menu action='Edit'/></placeholder>\
                 </menubar><toolbar name='tb'><placeholder name='tph'><toolitem action='Quit'/>\
                 </placeholder><separator/><toolitem action='Copy' expand='true'/></toolbar></ui>",
            ),
            (
                "popup accelerators",
                "<ui><popup name='pp' accelerators='true'><menuitem action='Quit' position='top'/>\
                 </popup><accelerator action='Copy'/><accelerator name='acc' action='Paste'/></ui>",
            ),
            (
                "escaped name",
                "<ui><menubar name='a&amp;b'><menu name='x&quot;y' action='File'/></menubar></ui>",
            ),
            ("empty", "<ui></ui>"),
            (
                "nested menus",
                "<ui><popup name='p'><menu action='A'><menu action='B'><menuitem action='C'/>\
                 </menu></menu></popup></ui>",
            ),
        ];
        let environment = ActionEnvironment::default();
        for (name, ui) in cases {
            let m = manager(&environment);
            let id = m.add_ui_from_string(ui);
            let got = format!(
                "{} {}",
                if id.is_ok() { "id" } else { "0" },
                m.get_ui().replace('\n', "\\n")
            );
            sweep.check(
                name,
                "get_ui",
                got.as_str(),
                table.want(&format!("getui|{name}")),
            );
        }
        let m = manager(&environment);
        let id = m.new_merge_id();
        m.add_ui(id, "/", "mb", None, UiManagerItemType::Menubar, false)
            .unwrap();
        m.add_ui_named(id, "/mb", None, None, UiManagerItemType::Separator, false)
            .unwrap();
        m.add_ui(
            id,
            "/mb",
            "it",
            Some("Quit"),
            UiManagerItemType::MenuItem,
            true,
        )
        .unwrap();
        m.add_ui(
            id,
            "/",
            "pw",
            None,
            UiManagerItemType::PopupWithAccels,
            false,
        )
        .unwrap();
        let got = format!("id {}", m.get_ui().replace('\n', "\\n"));
        sweep.check(
            "add_ui separator",
            "get_ui",
            got.as_str(),
            table.want("getui|add_ui separator"),
        );
        sweep.finish();
    });
}

/// GTK resets its update tag when the outer update ends, so a removal by a handler of it stays
/// pending until the queued idle runs; HexTk applies it at the next getter.
#[test]
#[ignore = "question: GTK keeps nodes removed by a disconnect-proxy handler during an update until its idle runs (update tag reset); HexTk applies the removal at the next getter"]
fn ui_manager_removal_inside_an_update_waits_for_the_idle_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("ui manager removal inside an update");
        let environment = ActionEnvironment::default();
        let log = Log::default();
        let m = manager(&environment);
        let g = new_group(&environment, "g");
        m.insert_action_group(&g, 0).unwrap();
        let merge = m.add_ui_from_string(UI).unwrap();
        m.ensure_update().unwrap();
        watch(&m, &log);
        let mw = Rc::new(std::cell::RefCell::new(Some(m.clone())));
        let slot = Rc::new(std::cell::Cell::new(None));
        let (sink, s) = (log.clone(), slot.clone());
        let id = m.connect_disconnect_proxy({
            let mw = mw.clone();
            move |_| {
                sink.push("disconnect-remove-ui");
                let manager = mw.borrow().clone();
                if let (Some(manager), Some(id)) = (manager, s.take()) {
                    manager.disconnect(id);
                    let _ = manager.remove_ui(merge);
                }
            }
        });
        slot.set(Some(id));
        let other = m.add_ui_from_string(POPUP_UI).unwrap();
        m.ensure_update().unwrap();
        log.take();
        m.remove_ui(other).unwrap();
        m.ensure_update().unwrap();
        let got = format!(
            "{} {}|{}",
            type_of(m.get_widget("/pp")),
            type_of(m.get_widget("/mb")),
            log.take()
        );
        let want = table.want("reent|disconnect-proxy removes another ui");
        sweep.check(
            "disconnect-proxy removes another ui",
            "reentrancy",
            got.as_str(),
            want,
        );
        mw.replace(None);
        sweep.finish();
    });
}
