//! Module: hex_toolkit.tests.verify_gtk.r08.actlife
//! Purpose: Sweep every GtkAction getter, setter, generic property write and the activate signal
//! through the action's life states, the guarded and edge inputs of its setters, and its class
//! methods (activate, connect/disconnect proxy, create menu item/tool item/menu) against GTK 3.24.
//! Created: 2026-11-29
//! Architecture: probes/actlife.out (V/probes/gtk2-r08/actlife.c). GtkAction has no destroy, so
//! its life states are fresh, grouped, proxied (menu and tool item proxies), unproxied (both
//! proxy widgets destroyed), removed from its group and group dropped; the handler-release rows
//! drop the action itself. Rows compare "value|log" with the proxies' view in the proxied state.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::Log;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::accelerator::{
    ACCEL_CONTROL, AcceleratorGroup, AcceleratorKey, AcceleratorPolicy,
};
use hex_toolkit::action::{
    Action, ActionClass, ActionEnvironment, ActionError, ActionGroup, ActionProperty,
    ActionPropertyValue, ActionWidgetProxy,
};
use hex_toolkit::gdk_desktop::GdkLaunchIcon;
use hex_toolkit::image::ImageStorageType;
use hex_toolkit::menu::{ImageMenuItem, Menu, MenuEnvironment};
use hex_toolkit::tool_item::ToolButton;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/actlife.out");
const KEY_FIELDS: usize = 2;
const STATES: [&str; 6] = [
    "fresh",
    "grouped",
    "proxied",
    "unproxied",
    "removed",
    "dropped",
];
const ACCEL_PATH: &str = "<r08>/a";
/// GTK_IMAGE_ICON_NAME, the storage type of an icon-name image.
const STORAGE_ICON_NAME: u32 = 5;
const MEMBERS: [&str; 42] = [
    "get_name",
    "get_label",
    "get_short_label",
    "get_tooltip",
    "get_stock_id",
    "get_icon_name",
    "get_gicon",
    "get_sensitive",
    "is_sensitive",
    "get_visible",
    "is_visible",
    "get_visible_horizontal",
    "get_visible_vertical",
    "get_is_important",
    "get_always_show_image",
    "get_accel_path",
    "get_accel_closure",
    "get_proxies",
    "get_action_group",
    "set_label",
    "set_short_label",
    "set_tooltip",
    "set_stock_id",
    "set_icon_name",
    "set_gicon",
    "set_sensitive",
    "set_visible",
    "set_visible_horizontal",
    "set_visible_vertical",
    "set_is_important",
    "set_always_show_image",
    "set_accel_path",
    "set_accel_group",
    "activate",
    "block_activate",
    "unblock_activate",
    "create_icon",
    "create_menu_item",
    "create_tool_item",
    "create_menu",
    "connect_accelerator",
    "disconnect_accelerator",
];
/// Generic writes; "action-group" is left out: HexTk has no generic action-group write (group
/// membership changes only through ActionGroup add/remove, which the group sweeps cover).
const PROPS: [(ActionProperty, &str); 15] = [
    (ActionProperty::Label, "PL"),
    (ActionProperty::ShortLabel, "PS"),
    (ActionProperty::Tooltip, "PT"),
    (ActionProperty::StockId, "gtk-ok"),
    (ActionProperty::IconName, "edit-copy"),
    (ActionProperty::Gicon, "edit-cut"),
    (ActionProperty::Sensitive, "0"),
    (ActionProperty::Visible, "0"),
    (ActionProperty::VisibleHorizontal, "0"),
    (ActionProperty::VisibleVertical, "0"),
    (ActionProperty::VisibleOverflown, "0"),
    (ActionProperty::IsImportant, "1"),
    (ActionProperty::HideIfEmpty, "0"),
    (ActionProperty::AlwaysShowImage, "1"),
    (ActionProperty::Name, "renamed"),
];

fn b01(value: bool) -> &'static str {
    if value { "1" } else { "0" }
}

fn text(value: Option<String>) -> String {
    value.unwrap_or_else(|| "null".to_owned())
}

fn themed(name: &str) -> Rc<GdkLaunchIcon> {
    Rc::new(GdkLaunchIcon::Themed(vec![name.to_owned()]))
}

fn ctrl_a() -> AcceleratorKey {
    AcceleratorKey {
        keyval: u32::from('a'),
        modifiers: ACCEL_CONTROL,
    }
}

fn environment() -> ActionEnvironment {
    let environment = ActionEnvironment::default();
    environment
        .set_accelerator(ACCEL_PATH, Some(ctrl_a()))
        .unwrap();
    environment
}

struct Subject {
    _group: Option<ActionGroup>,
    action: Action,
    mi: Option<OwnedWidget>,
    ti: Option<OwnedWidget>,
    state: usize,
    log: Log,
}

impl Subject {
    fn make(environment: &ActionEnvironment, state: usize) -> Self {
        let log = Log::default();
        let group = ActionGroup::new(environment, "g");
        let sink = log.clone();
        group.connect_pre_activate(move |_| sink.push("pre"));
        let sink = log.clone();
        group.connect_post_activate(move |_| sink.push("post"));
        let action = Action::new(environment, "a", Some("A"), Some("Tip"), None).unwrap();
        let sink = log.clone();
        action.connect_activate(move |_| sink.push("activate"));
        if state != 0 {
            group.add_action(&action).unwrap();
        }
        let (mut mi, mut ti) = (None, None);
        if state == 2 || state == 3 {
            mi = Some(action.create_menu_item().unwrap());
            ti = Some(action.create_tool_item().unwrap());
        }
        if state == 3 {
            for proxy in mi.iter().chain(ti.iter()) {
                proxy.widget_state().destroy();
            }
        }
        if state == 4 {
            group.remove_action(&action);
        }
        let group = (state != 5).then_some(group);
        let sink = log.clone();
        action.connect_notify(None, move |event| sink.push(&format!("n:{}", event.name)));
        log.take();
        Self {
            _group: group,
            action,
            mi,
            ti,
            state,
            log,
        }
    }

    /// "value|log" plus, in the proxied state, both proxies' label, sensitivity and visibility.
    fn finish(&self, value: &str) -> String {
        let log = self.log.take();
        let mut row = format!("{value}|{log}");
        if self.state == 2 {
            let (mi, ti) = (self.mi.as_ref().unwrap(), self.ti.as_ref().unwrap());
            let ml = mi
                .downcast_ref::<ImageMenuItem>()
                .and_then(|item| item.item().get_label().ok().flatten());
            let tl = ti
                .downcast_ref::<ToolButton>()
                .and_then(ToolButton::get_label);
            let (mw, tw) = (mi.widget_state(), ti.widget_state());
            row.push_str(&format!(
                " m:{} {}{} t:{} {}{}",
                text(ml),
                b01(mw.is_sensitive()),
                b01(mw.is_visible()),
                text(tl),
                b01(tw.is_sensitive()),
                b01(tw.is_visible())
            ));
        }
        row
    }
}

fn group_name(action: &Action) -> String {
    action
        .get_action_group()
        .map_or_else(|| "null".to_owned(), |group| group.get_name())
}

fn storage_code(kind: ImageStorageType) -> u32 {
    match kind {
        ImageStorageType::Empty => 0,
        ImageStorageType::Pixels => 1,
        ImageStorageType::Stock => 2,
        ImageStorageType::IconSet => 3,
        ImageStorageType::Animation => 4,
        ImageStorageType::IconName => STORAGE_ICON_NAME,
        ImageStorageType::Gicon => 6,
        ImageStorageType::Surface => 7,
    }
}

fn proxy_count(action: &Action) -> usize {
    action.get_proxy_widgets().len()
}

fn run_member(s: &Subject, name: &str) -> String {
    let a = &s.action;
    let value = match name {
        "get_name" => a.get_name(),
        "get_label" => text(a.get_label()),
        "get_short_label" => text(a.get_short_label()),
        "get_tooltip" => text(a.get_tooltip()),
        "get_stock_id" => text(a.get_stock_id()),
        "get_icon_name" => text(a.get_icon_name()),
        "get_gicon" => (if a.get_gicon().is_some() {
            "icon"
        } else {
            "null"
        })
        .to_owned(),
        "get_sensitive" => b01(a.get_sensitive()).to_owned(),
        "is_sensitive" => b01(a.is_sensitive()).to_owned(),
        "get_visible" => b01(a.get_visible()).to_owned(),
        "is_visible" => b01(a.is_visible()).to_owned(),
        "get_visible_horizontal" => b01(a.get_visible_horizontal()).to_owned(),
        "get_visible_vertical" => b01(a.get_visible_vertical()).to_owned(),
        "get_is_important" => b01(a.get_is_important()).to_owned(),
        "get_always_show_image" => b01(a.get_always_show_image()).to_owned(),
        "get_accel_path" => text(a.get_accel_path()),
        "get_accel_closure" => {
            let _closure = a.get_accel_closure();
            "closure".to_owned()
        }
        "get_proxies" => proxy_count(a).to_string(),
        "get_action_group" => group_name(a),
        _ => return run_writer(s, name),
    };
    s.finish(&value)
}

fn run_writer(s: &Subject, name: &str) -> String {
    let a = &s.action;
    let value = match name {
        "set_label" => {
            a.set_label(Some("X")).unwrap();
            text(a.get_label())
        }
        "set_short_label" => {
            a.set_short_label(Some("Y")).unwrap();
            text(a.get_short_label())
        }
        "set_tooltip" => {
            a.set_tooltip(Some("T2")).unwrap();
            text(a.get_tooltip())
        }
        "set_stock_id" => {
            a.set_stock_id(Some("gtk-ok")).unwrap();
            format!("{} {}", text(a.get_stock_id()), text(a.get_label()))
        }
        "set_icon_name" => {
            a.set_icon_name(Some("edit-copy")).unwrap();
            text(a.get_icon_name())
        }
        "set_gicon" => {
            a.set_gicon(Some(themed("edit-cut"))).unwrap();
            (if a.get_gicon().is_some() {
                "icon"
            } else {
                "null"
            })
            .to_owned()
        }
        "set_sensitive" => {
            a.set_sensitive(false).unwrap();
            format!("{} {}", b01(a.get_sensitive()), b01(a.is_sensitive()))
        }
        "set_visible" => {
            a.set_visible(false).unwrap();
            format!("{} {}", b01(a.get_visible()), b01(a.is_visible()))
        }
        "set_visible_horizontal" => {
            a.set_visible_horizontal(false).unwrap();
            b01(a.get_visible_horizontal()).to_owned()
        }
        "set_visible_vertical" => {
            a.set_visible_vertical(false).unwrap();
            b01(a.get_visible_vertical()).to_owned()
        }
        "set_is_important" => {
            a.set_is_important(true).unwrap();
            b01(a.get_is_important()).to_owned()
        }
        "set_always_show_image" => {
            a.set_always_show_image(true).unwrap();
            b01(a.get_always_show_image()).to_owned()
        }
        "set_accel_path" => {
            a.set_accel_path(Some(ACCEL_PATH)).unwrap();
            text(a.get_accel_path())
        }
        "set_accel_group" => {
            let group = AcceleratorGroup::new(&AcceleratorPolicy::default());
            a.set_accel_group(Some(group)).unwrap();
            "-".to_owned()
        }
        "activate" => {
            a.activate().unwrap();
            "-".to_owned()
        }
        "block_activate" => {
            a.block_activate();
            a.activate().unwrap();
            "-".to_owned()
        }
        "unblock_activate" => {
            a.block_activate();
            a.unblock_activate();
            a.activate().unwrap();
            "-".to_owned()
        }
        _ => return run_factory(s, name),
    };
    s.finish(&value)
}

fn run_factory(s: &Subject, name: &str) -> String {
    let a = &s.action;
    let value = match name {
        "create_icon" => {
            a.set_icon_name(Some("edit-copy")).unwrap();
            s.log.take();
            match a.create_icon().unwrap() {
                Some(image) => format!(
                    "{} {}",
                    storage_code(image.storage_type()),
                    image
                        .get_icon_name()
                        .0
                        .map_or_else(|| "null".to_owned(), |name| name.to_string())
                ),
                None => "null".to_owned(),
            }
        }
        "create_menu_item" => {
            let item = a.create_menu_item().unwrap();
            let label = item
                .downcast_ref::<ImageMenuItem>()
                .and_then(|item| item.item().get_label().ok().flatten());
            let row = format!(
                "{} {} {}",
                item.widget_state().style_class().get_type_name(),
                proxy_count(a),
                text(label)
            );
            item.widget_state().destroy();
            row
        }
        "create_tool_item" => {
            let item = a.create_tool_item().unwrap();
            let label = item
                .downcast_ref::<ToolButton>()
                .and_then(ToolButton::get_label);
            let row = format!(
                "{} {} {}",
                item.widget_state().style_class().get_type_name(),
                proxy_count(a),
                text(label)
            );
            item.widget_state().destroy();
            row
        }
        "create_menu" => (if a.create_menu().unwrap().is_some() {
            "menu"
        } else {
            "null"
        })
        .to_owned(),
        "connect_accelerator" | "disconnect_accelerator" => accelerator_row(s, name),
        other => panic!("unknown member {other}"),
    };
    s.finish(&value)
}

fn accelerator_row(s: &Subject, name: &str) -> String {
    let a = &s.action;
    let group = AcceleratorGroup::new(&AcceleratorPolicy::default());
    a.set_accel_group(Some(group.clone())).unwrap();
    a.set_accel_path(Some(ACCEL_PATH)).unwrap();
    let entries = || group.query(ctrl_a()).len();
    if name == "connect_accelerator" {
        s.log.take();
        a.connect_accelerator().unwrap();
        let one = entries();
        a.connect_accelerator().unwrap();
        let row = format!("{one} {}", entries());
        a.disconnect_accelerator().unwrap();
        a.disconnect_accelerator().unwrap();
        return row;
    }
    a.connect_accelerator().unwrap();
    a.connect_accelerator().unwrap();
    s.log.take();
    a.disconnect_accelerator().unwrap();
    let one = entries();
    a.disconnect_accelerator().unwrap();
    format!("{one} {}", entries())
}

#[test]
fn action_getters_act_like_gtk_in_every_life_state() {
    member_rows(
        |name| name.starts_with("get_") || name.starts_with("is_"),
        "getters",
    );
}

#[test]
fn action_setters_and_activation_act_and_notify_like_gtk_in_every_life_state() {
    member_rows(
        |name| name.starts_with("set_") || name.contains("activate"),
        "setters",
    );
}

#[test]
fn action_factories_and_accelerators_act_like_gtk_in_every_life_state() {
    member_rows(
        |name| name.starts_with("create_") || name.ends_with("accelerator"),
        "factories",
    );
}

fn member_rows(select: fn(&str) -> bool, title: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let environment = environment();
        let mut sweep = Sweep::new(&format!("action {title}"));
        for name in MEMBERS.iter().copied().filter(|name| select(name)) {
            for (state, label) in STATES.iter().enumerate() {
                let subject = Subject::make(&environment, state);
                let got = run_member(&subject, name);
                let want = table.want(&format!("life|{name} {label}"));
                sweep.check(name, label, got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

fn shown(action: &Action, property: ActionProperty) -> String {
    match action.property(property) {
        Ok(ActionPropertyValue::Text(text)) => text.unwrap_or_else(|| "null".to_owned()),
        Ok(ActionPropertyValue::Boolean(value)) => value.to_string(),
        Ok(ActionPropertyValue::Icon(icon)) => {
            (if icon.is_some() { "object" } else { "null" }).to_owned()
        }
        Ok(ActionPropertyValue::Integer(value)) => value.to_string(),
        Err(_) => "?".to_owned(),
    }
}

#[test]
fn action_generic_property_writes_act_and_notify_like_gtk_in_every_life_state() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let environment = environment();
        let mut sweep = Sweep::new("action generic property writes");
        for (property, value) in PROPS {
            for (state, label) in STATES.iter().enumerate() {
                let s = Subject::make(&environment, state);
                let written = match value {
                    "0" | "1" => ActionPropertyValue::Boolean(value == "1"),
                    "edit-cut" => ActionPropertyValue::Icon(Some(themed(value))),
                    _ => ActionPropertyValue::Text(Some(value.to_owned())),
                };
                let result = s.action.set_property(property, written);
                if property == ActionProperty::Name {
                    sweep.check(
                        "name write",
                        label,
                        result.err(),
                        Some(ActionError::InvalidTarget),
                    );
                }
                let got = s.finish(&shown(&s.action, property));
                let want = table.want(&format!("prop|{} {label}", property.name()));
                sweep.check(property.name(), label, got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn action_edge_inputs_equal_writes_and_handler_release_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let environment = environment();
        let mut sweep = Sweep::new("action edge inputs");
        let log = Log::default();
        let mut row = |step: &str, got: String, log: &Log| {
            let want = table.want(&format!("edge|{step}"));
            sweep.check(step, "edge", format!("{got}|{}", log.take()).as_str(), want);
        };
        let notes = |action: &Action, log: &Log| {
            let sink = log.clone();
            action.connect_notify(None, move |event| sink.push(&format!("n:{}", event.name)));
            let sink = log.clone();
            action.connect_activate(move |_| sink.push("activate"));
        };
        let icon_of = |a: &Action| {
            (if a.get_gicon().is_some() {
                "icon"
            } else {
                "null"
            })
            .to_owned()
        };
        let a = Action::new(&environment, "a", Some("A"), None, None).unwrap();
        notes(&a, &log);
        let icon = themed("edit-cut");
        a.set_gicon(Some(icon.clone())).unwrap();
        row("gicon set", icon_of(&a), &log);
        a.set_gicon(Some(icon.clone())).unwrap();
        row("gicon same", icon_of(&a), &log);
        let _ = a.set_property(ActionProperty::Gicon, ActionPropertyValue::Icon(Some(icon)));
        row("gicon same generic", icon_of(&a), &log);
        a.set_gicon(None).unwrap();
        row("gicon null", icon_of(&a), &log);
        let _ = a.set_property(
            ActionProperty::Name,
            ActionPropertyValue::Text(Some("b".to_owned())),
        );
        row("name write", a.get_name(), &log);
        let s = Action::new(&environment, "a", None, None, Some("gtk-ok")).unwrap();
        notes(&s, &log);
        let labels = |a: &Action| format!("{} {}", text(a.get_label()), text(a.get_short_label()));
        row("stock label", labels(&s), &log);
        s.set_label(Some("")).unwrap();
        row("set_label empty", labels(&s), &log);
        s.set_label(None).unwrap();
        row("set_label null", labels(&s), &log);
        s.set_short_label(Some("")).unwrap();
        row("set_short_label empty", text(s.get_short_label()), &log);
        s.set_short_label(None).unwrap();
        row("set_short_label null", text(s.get_short_label()), &log);
        let stock = |a: &Action| format!("{} {}", text(a.get_stock_id()), text(a.get_label()));
        s.set_stock_id(Some("r08-no-such-stock")).unwrap();
        row("set_stock_id unknown", stock(&s), &log);
        s.set_stock_id(None).unwrap();
        row("set_stock_id null", stock(&s), &log);
        s.set_stock_id(None).unwrap();
        row("set_stock_id null again", text(s.get_stock_id()), &log);
        s.set_icon_name(Some("")).unwrap();
        row("set_icon_name empty", text(s.get_icon_name()), &log);
        s.set_icon_name(None).unwrap();
        row("set_icon_name null", text(s.get_icon_name()), &log);
        s.set_tooltip(Some("")).unwrap();
        row("set_tooltip empty", text(s.get_tooltip()), &log);
        s.set_tooltip(None).unwrap();
        row("set_tooltip null", text(s.get_tooltip()), &log);
        s.set_sensitive(true).unwrap();
        row("set_sensitive same", b01(s.get_sensitive()).into(), &log);
        s.set_visible(true).unwrap();
        row("set_visible same", b01(s.get_visible()).into(), &log);
        s.set_visible_horizontal(true).unwrap();
        row(
            "set_visible_horizontal same",
            b01(s.get_visible_horizontal()).into(),
            &log,
        );
        s.set_visible_vertical(true).unwrap();
        row(
            "set_visible_vertical same",
            b01(s.get_visible_vertical()).into(),
            &log,
        );
        s.set_is_important(false).unwrap();
        row(
            "set_is_important same",
            b01(s.get_is_important()).into(),
            &log,
        );
        s.set_always_show_image(false).unwrap();
        row(
            "set_always_show_image same",
            b01(s.get_always_show_image()).into(),
            &log,
        );
        s.set_accel_path(Some("<r08>/x")).unwrap();
        s.set_accel_path(Some("<r08>/x")).unwrap();
        row("set_accel_path twice", text(s.get_accel_path()), &log);
        s.set_accel_group(None).unwrap();
        row("set_accel_group null", "-".into(), &log);
        let _ = s.connect_accelerator();
        let bound = s.get_accel_closure().group().is_some();
        row(
            "connect_accelerator no group",
            (if bound { "group" } else { "null" }).into(),
            &log,
        );
        let _ = s.disconnect_accelerator();
        row("disconnect_accelerator unconnected", "-".into(), &log);
        let b = Action::new(&environment, "b", Some("B"), None, None).unwrap();
        notes(&b, &log);
        let image = b.create_icon().unwrap().is_some();
        row(
            "create_icon none",
            (if image { "image" } else { "null" }).into(),
            &log,
        );
        let menu = b.create_menu().unwrap().is_some();
        row(
            "create_menu plain",
            (if menu { "menu" } else { "null" }).into(),
            &log,
        );
        s.block_activate();
        s.block_activate();
        s.unblock_activate();
        s.activate().unwrap();
        row("block twice unblock once", "-".into(), &log);
        b.set_accel_group(Some(AcceleratorGroup::new(&AcceleratorPolicy::default())))
            .unwrap();
        let _ = b.disconnect_accelerator();
        row("disconnect_accelerator no path", "-".into(), &log);
        b.set_accel_path(None).unwrap();
        row("set_accel_path null", text(b.get_accel_path()), &log);
        let empty = Action::new(&environment, "", None, None, None)
            .map(|e| format!("'{}' {}", e.get_name(), text(e.get_label())))
            .unwrap_or_else(|_| "null".to_owned());
        row("empty name", empty, &log);
        let released = Rc::new(Cell::new(0));
        let held = Rc::new(());
        let h = Action::new(&environment, "a", Some("A"), None, None).unwrap();
        let (sink, token) = (log.clone(), held.clone());
        h.connect_activate(move |_| {
            let _ = &token;
            sink.push("activate");
        });
        h.activate().unwrap();
        released.set(u32::from(Rc::strong_count(&held) == 1));
        row("activate live", released.get().to_string(), &log);
        drop(h);
        released.set(u32::from(Rc::strong_count(&held) == 1));
        row("activate after drop", released.get().to_string(), &log);
        sweep.finish();
    });
}

/// An action class logging each class method and chaining to the default.
struct Recorded(Log);

impl ActionClass for Recorded {
    fn activate(&self, action: &Action) -> Result<(), ActionError> {
        self.0.push("class activate");
        action.activate_default()
    }

    fn connect_widget_proxy(
        &self,
        action: &Action,
        proxy: &ActionWidgetProxy,
    ) -> Result<(), ActionError> {
        let kind = proxy
            .widget()
            .map_or_else(String::new, |w| w.style_class().get_type_name());
        self.0.push(&format!("class connect {kind}"));
        action.connect_widget_proxy_default(proxy)
    }

    fn disconnect_widget_proxy(
        &self,
        action: &Action,
        proxy: &ActionWidgetProxy,
    ) -> Result<(), ActionError> {
        let kind = proxy
            .widget()
            .map_or_else(String::new, |w| w.style_class().get_type_name());
        self.0.push(&format!("class disconnect {kind}"));
        action.disconnect_widget_proxy_default(proxy)
    }

    fn create_menu_item(&self, action: &Action) -> Result<OwnedWidget, ActionError> {
        self.0.push("class create_menu_item");
        action.create_menu_item_default()
    }

    fn create_tool_item(&self, action: &Action) -> Result<OwnedWidget, ActionError> {
        self.0.push("class create_tool_item");
        action.create_tool_item_default()
    }

    fn create_menu(&self, _action: &Action) -> Result<Option<OwnedWidget>, ActionError> {
        self.0.push("class create_menu");
        let menus = MenuEnvironment::default();
        Ok(Some(OwnedWidget::new(Menu::new(&menus).unwrap())))
    }
}

#[test]
fn action_class_methods_run_and_chain_like_gtk_through_the_life_states() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let environment = environment();
        let mut sweep = Sweep::new("action class methods");
        let log = Log::default();
        let a = Action::with_class(
            &environment,
            "v",
            Some("V"),
            None,
            None,
            Rc::new(Recorded(log.clone())),
        )
        .unwrap();
        let g = ActionGroup::new(&environment, "vg");
        g.add_action(&a).unwrap();
        let sink = log.clone();
        g.connect_pre_activate(move |_| sink.push("pre"));
        let sink = log.clone();
        g.connect_post_activate(move |_| sink.push("post"));
        let sink = log.clone();
        a.connect_activate(move |_| sink.push("activate"));
        log.take();
        let mut row = |step: &str, got: String| {
            let want = table.want(&format!("vfunc|{step}"));
            sweep.check(step, "class", got.as_str(), want);
        };
        a.activate().unwrap();
        row("activate", log.take());
        a.set_sensitive(false).unwrap();
        log.take();
        a.activate().unwrap();
        row("activate insensitive", log.take());
        a.set_sensitive(true).unwrap();
        log.take();
        let mi = a.create_menu_item().unwrap();
        row(
            "create_menu_item",
            format!("{}|{}", log.take(), proxy_count(&a)),
        );
        let ti = a.create_tool_item().unwrap();
        row(
            "create_tool_item",
            format!("{}|{}", log.take(), proxy_count(&a)),
        );
        let menu = a.create_menu().unwrap();
        row(
            "create_menu",
            format!(
                "{}|{}",
                log.take(),
                if menu.is_some() { "menu" } else { "null" }
            ),
        );
        mi.with_activatable(|interface| interface.set_related_action(None))
            .unwrap()
            .unwrap();
        row(
            "unset related",
            format!("{}|{}", log.take(), proxy_count(&a)),
        );
        mi.with_activatable(|interface| interface.set_related_action(Some(&a)))
            .unwrap()
            .unwrap();
        row(
            "set related again",
            format!("{}|{}", log.take(), proxy_count(&a)),
        );
        ti.widget_state().destroy();
        row(
            "destroy proxy",
            format!("{}|{}", log.take(), proxy_count(&a)),
        );
        mi.widget_state().destroy();
        row(
            "destroy other proxy",
            format!("{}|{}", log.take(), proxy_count(&a)),
        );
        drop(g);
        log.take();
        a.activate().unwrap();
        row("activate after group dropped", log.take());
        sweep.finish();
    });
}
