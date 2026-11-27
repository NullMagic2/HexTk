//! Module: hex_toolkit.tests.verify_gtk.k10.toolbar
//! Purpose: Sweep GtkToolbar members and every tool item kind (ToolItem, ToolButton,
//! ToggleToolButton, RadioToolButton, SeparatorToolItem, MenuToolButton) against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/toolbar.out (V/probes/gtk-k10/toolbar.c). Each row builds
//! a toolbar holding tool item a and tool button b (plus the row's own item x, y), places it in
//! the phase, logs notify names, child-notify names ("c:<item>:<property>") and signals, runs one
//! member and prints the toolbar or item state. GTK's disposed toolbar and items take writes;
//! terminal destroy refuses them and keeps the last state.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{Hook, Log, SignalCase, check_signal};
use crate::gtk_k09_support::{b01, watch};
use crate::gtk_k10_support::KEY_FIELDS;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::icon_set::IconSize;
use hex_toolkit::menu::Menu;
use hex_toolkit::signal::HandlerId;
use hex_toolkit::tool_item::{
    MenuToolButton, RadioToolButton, SeparatorToolItem, ToggleToolButton, ToolButton,
    ToolEnvironment, ToolItem, Toolbar, ToolbarStyle,
};
use hex_toolkit::widget::{ButtonRelief, Label};
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/toolbar.out");
const PROPS: [&str; 18] = [
    "toolbar-style",
    "icon-size",
    "icon-size-set",
    "show-arrow",
    "orientation",
    "is-important",
    "visible-horizontal",
    "visible-vertical",
    "label",
    "use-underline",
    "stock-id",
    "icon-name",
    "icon-widget",
    "label-widget",
    "active",
    "draw",
    "menu",
    "tooltip-text",
];
const BAR_ROWS: [&str; 14] = [
    "set_style",
    "unset_style",
    "set_icon_size",
    "unset_icon_size",
    "set_show_arrow",
    "set_orientation",
    "insert c 0",
    "insert c -1",
    "insert c 99",
    "remove a",
    "get_nth_item 1",
    "get_nth_item 5",
    "get_item_index b",
    "getters",
];
const ITEM_ROWS: [&str; 22] = [
    "set_expand",
    "set_homogeneous",
    "set_is_important",
    "set_visible_horizontal",
    "set_visible_vertical",
    "set_use_drag_window",
    "set_tooltip_text",
    "toolbar_reconfigured",
    "button set_label",
    "button set_use_underline",
    "button set_stock_id",
    "button set_icon_name",
    "button set_icon_widget",
    "button set_label_widget",
    "button clicked",
    "toggle set_active",
    "toggle toggled",
    "radio set_active",
    "separator set_draw",
    "menu set_menu",
    "getters",
    "button getters",
];
/// GTK's disposed toolbar takes the policy writes, emits and packs c; terminal destroy refuses.
const DEAD_BAR: &str = "n=0 style=3 size=3 arrow=1 relief=2 kids=- ";
const DESTROYED_BAR_ROWS: [&str; 9] = [
    "set_style",
    "unset_style",
    "set_icon_size",
    "unset_icon_size",
    "set_show_arrow",
    "set_orientation",
    "insert c 0",
    "insert c -1",
    "insert c 99",
];
const DEAD_ITEM: &str = "exp=0 hom=0 imp=0 vh=1 vv=1 drag=0 orient=0 style=0 size=3 relief=2 \
     torient=0 align=0.50 ell=0 tip=null";
const DEAD_BUTTON: &str = "label=b uu=0 stock=null icon=null iw=null lw=null";
/// GTK's disposed items take every write and emit; terminal destroy keeps the last state.
const DESTROYED_ITEM_ROWS: [(&str, &str); 20] = [
    ("set_expand", "item"),
    ("set_homogeneous", "item"),
    ("set_is_important", "item"),
    ("set_visible_horizontal", "item"),
    ("set_visible_vertical", "item"),
    ("set_use_drag_window", "item"),
    ("set_tooltip_text", "item"),
    ("toolbar_reconfigured", "item"),
    ("button set_label", "button"),
    ("button set_use_underline", "button"),
    ("button set_stock_id", "button"),
    ("button set_icon_name", "button"),
    ("button set_icon_widget", "button"),
    ("button set_label_widget", "button"),
    ("button clicked", "button"),
    ("toggle set_active", "0"),
    ("toggle toggled", "0"),
    ("separator set_draw", "1"),
    ("menu set_menu", "null"),
    ("radio set_active", "1 0 0"),
];

fn ellipsize_code(item: &ToolItem) -> i32 {
    match format!("{:?}", item.get_ellipsize_mode()).as_str() {
        "None" => 0,
        "Start" => 1,
        "Middle" => 2,
        _ => 3,
    }
}

fn relief_code(relief: ButtonRelief) -> i32 {
    match relief {
        ButtonRelief::Normal => 0,
        ButtonRelief::Half => 1,
        ButtonRelief::None => 2,
    }
}

fn names(bar: &Toolbar) -> String {
    let names: Vec<String> = bar
        .items()
        .iter()
        .map(|item| item.widget().get_name().to_string())
        .collect();
    if names.is_empty() {
        "-".to_owned()
    } else {
        names.join(",")
    }
}

fn bar_state(bar: &Toolbar) -> String {
    format!(
        "n={} style={} size={} arrow={} relief={} kids={}",
        bar.get_n_items(),
        bar.get_style() as i32,
        bar.get_icon_size().0,
        b01(bar.get_show_arrow()),
        relief_code(bar.get_relief_style()),
        names(bar)
    )
}

fn item_state(item: &ToolItem) -> String {
    format!(
        "exp={} hom={} imp={} vh={} vv={} drag={} orient={} style={} size={} relief={} \
         torient={} align={:.2} ell={} tip={}",
        b01(item.get_expand()),
        b01(item.get_homogeneous()),
        b01(item.get_is_important()),
        b01(item.get_visible_horizontal()),
        b01(item.get_visible_vertical()),
        b01(item.get_use_drag_window()),
        item.get_orientation() as i32,
        item.get_toolbar_style() as i32,
        item.get_icon_size().0,
        relief_code(item.get_relief_style()),
        item.get_text_orientation() as i32,
        item.get_text_alignment(),
        ellipsize_code(item),
        item.widget()
            .get_tooltip_text()
            .unwrap_or_else(|| "null".to_owned())
    )
}

fn button_state(button: &ToolButton) -> String {
    let set = |present: bool| if present { "set" } else { "null" };
    format!(
        "label={} uu={} stock={} icon={} iw={} lw={}",
        button.get_label().unwrap_or_else(|| "null".into()),
        b01(button.get_use_underline()),
        button.get_stock_id().unwrap_or_else(|| "null".into()),
        button.get_icon_name().unwrap_or_else(|| "null".into()),
        set(button.get_icon_widget().is_some()),
        set(button.get_label_widget().is_some())
    )
}

/// The row's extra items, as the probe's x and y.
enum Extra {
    None,
    Toggle(ToggleToolButton),
    Radio(RadioToolButton, RadioToolButton),
    Separator(SeparatorToolItem),
    Menu(MenuToolButton),
}

struct Subject {
    bar: Toolbar,
    a: ToolItem,
    b: ToolButton,
    extra: Extra,
    environment: ToolEnvironment,
    log: Log,
}

fn named(item: &ToolItem, name: &'static str, log: &Log) {
    item.widget().set_name(Some(name)).unwrap();
    item.widget().show().unwrap();
    let sink = log.clone();
    item.widget()
        .connect_child_notify(move |event| sink.push(&format!("c:{name}:{}", event.property)))
        .unwrap();
}

impl Subject {
    fn make(scene: &Scene, phase: Phase, row: &str) -> (Self, crate::sweep::Placed) {
        let log = Log::default();
        let environment = ToolEnvironment::default();
        let bar = Toolbar::new(&environment);
        let a = ToolItem::new(&environment).unwrap();
        let b = ToolButton::new(&environment, None, Some("b")).unwrap();
        named(&a, "a", &log);
        named(b.item(), "b", &log);
        bar.insert(&a, -1).unwrap();
        bar.insert(b.item(), -1).unwrap();
        let extra = if row.starts_with("toggle") {
            Extra::Toggle(ToggleToolButton::new(&environment).unwrap())
        } else if row.starts_with("radio") {
            let x = RadioToolButton::new(&environment, None).unwrap();
            let y = RadioToolButton::new_from_widget(&x).unwrap();
            Extra::Radio(x, y)
        } else if row.starts_with("separator") {
            Extra::Separator(SeparatorToolItem::new(&environment).unwrap())
        } else if row.starts_with("menu") {
            Extra::Menu(MenuToolButton::new(&environment, None, Some("m")).unwrap())
        } else {
            Extra::None
        };
        let s = Self {
            bar,
            a,
            b,
            extra,
            environment,
            log,
        };
        let extras = s.extra_items();
        for (item, name) in extras.iter().zip(["x", "y"]) {
            named(item, name, &s.log);
            s.bar.insert(item, -1).unwrap();
        }
        let placed = scene.place(&OwnedWidget::new(s.bar.clone()), phase);
        for widget in [s.bar.widget(), s.a.widget(), s.b.item().widget()] {
            watch(&widget, &PROPS, &s.log);
        }
        for item in &extras {
            watch(&item.widget(), &PROPS, &s.log);
        }
        let sink = s.log.clone();
        s.b.connect_clicked(move |_| sink.push("clicked"));
        let sink = s.log.clone();
        s.bar
            .connect_style_changed(move |_| sink.push("style-changed"));
        let sink = s.log.clone();
        s.bar
            .connect_orientation_changed(move |_| sink.push("orientation-changed"));
        let sink = s.log.clone();
        s.a.connect_toolbar_reconfigured(move |_| sink.push("a:toolbar-reconfigured"));
        match &s.extra {
            Extra::Toggle(x) => {
                let sink = s.log.clone();
                x.connect_toggled(move |_| sink.push("x:toggled"));
            }
            Extra::Radio(x, y) => {
                let sink = s.log.clone();
                x.toggle().connect_toggled(move |_| sink.push("x:toggled"));
                let sink = s.log.clone();
                y.toggle().connect_toggled(move |_| sink.push("y:toggled"));
            }
            _ => {}
        }
        s.log.take();
        (s, placed)
    }

    fn extra_items(&self) -> Vec<ToolItem> {
        match &self.extra {
            Extra::None => Vec::new(),
            Extra::Toggle(x) => vec![x.item().clone()],
            Extra::Radio(x, y) => vec![x.item().clone(), y.item().clone()],
            Extra::Separator(x) => vec![x.item().clone()],
            Extra::Menu(x) => vec![x.item().clone()],
        }
    }

    fn named_item(&self, name: &'static str) -> ToolItem {
        let item = ToolItem::new(&self.environment).unwrap();
        named(&item, name, &self.log);
        item
    }
}

fn bar_row(s: &Subject, name: &str) -> String {
    let bar = &s.bar;
    match name {
        "set_style" => {
            let _ = bar.set_style(ToolbarStyle::Text);
            let _ = bar.set_style(ToolbarStyle::Text);
        }
        "unset_style" => {
            let _ = bar.set_style(ToolbarStyle::Text);
            s.log.take();
            let _ = bar.unset_style();
        }
        "set_icon_size" => {
            let _ = bar.set_icon_size(IconSize::DIALOG);
            let _ = bar.set_icon_size(IconSize::DIALOG);
        }
        "unset_icon_size" => {
            let _ = bar.set_icon_size(IconSize::DIALOG);
            s.log.take();
            let _ = bar.unset_icon_size();
        }
        "set_show_arrow" => {
            let _ = bar.set_show_arrow(false);
            let _ = bar.set_show_arrow(false);
        }
        "set_orientation" => {
            let _ = bar.set_orientation(BoxOrientation::Vertical);
            let _ = bar.set_orientation(BoxOrientation::Vertical);
            return format!("aorient={}", s.a.get_orientation() as i32);
        }
        "insert c 0" => drop(bar.insert(&s.named_item("c"), 0)),
        "insert c -1" => drop(bar.insert(&s.named_item("c"), -1)),
        "insert c 99" => drop(bar.insert(&s.named_item("c"), 99)),
        "remove a" => drop(bar.remove(&s.a)),
        "get_nth_item 1" | "get_nth_item 5" => {
            let index = if name.ends_with('1') { 1 } else { 5 };
            return bar.get_nth_item(index).map_or_else(
                || "null".to_owned(),
                |item| item.widget().get_name().to_string(),
            );
        }
        "get_item_index b" => {
            return bar
                .get_item_index(s.b.item())
                .map_or_else(|| "orphan".to_owned(), |index| index.to_string());
        }
        _ => {}
    }
    String::new()
}

fn item_row(s: &Subject, name: &str) -> String {
    let (a, b) = (&s.a, &s.b);
    match (name, &s.extra) {
        ("set_expand", _) => {
            let _ = a.set_expand(true);
            let _ = a.set_expand(true);
        }
        ("set_homogeneous", _) => {
            let _ = a.set_homogeneous(true);
            let _ = a.set_homogeneous(true);
        }
        ("set_is_important", _) => {
            let _ = a.set_is_important(true);
            let _ = a.set_is_important(true);
        }
        ("set_visible_horizontal", _) => {
            let _ = a.set_visible_horizontal(false);
            let _ = a.set_visible_horizontal(false);
        }
        ("set_visible_vertical", _) => {
            let _ = a.set_visible_vertical(false);
            let _ = a.set_visible_vertical(false);
        }
        ("set_use_drag_window", _) => {
            let _ = a.set_use_drag_window(true);
            let _ = a.set_use_drag_window(true);
        }
        ("set_tooltip_text", _) => {
            let _ = a.set_tooltip_text(Some("tip"));
            let _ = a.set_tooltip_text(Some("tip"));
        }
        ("toolbar_reconfigured", _) => drop(a.toolbar_reconfigured()),
        ("button set_label", _) => {
            let _ = b.set_label(Some("L"));
            let _ = b.set_label(Some("L"));
            return button_state(b);
        }
        ("button set_use_underline", _) => {
            let _ = b.set_use_underline(true);
            let _ = b.set_use_underline(true);
            return button_state(b);
        }
        ("button set_stock_id", _) => {
            let _ = b.set_stock_id(Some("gtk-ok"));
            let _ = b.set_stock_id(Some("gtk-ok"));
            return button_state(b);
        }
        ("button set_icon_name", _) => {
            let _ = b.set_icon_name(Some("edit-copy"));
            let _ = b.set_icon_name(Some("edit-copy"));
            return button_state(b);
        }
        ("button set_icon_widget", _) => {
            let icon = OwnedWidget::new(Label::new("i"));
            let _ = b.set_icon_widget(Some(icon.clone()));
            let _ = b.set_icon_widget(Some(icon));
            return button_state(b);
        }
        ("button set_label_widget", _) => {
            let label = OwnedWidget::new(Label::new("w"));
            let _ = b.set_label_widget(Some(label.clone()));
            let _ = b.set_label_widget(Some(label));
            return button_state(b);
        }
        ("button clicked", _) => {
            let _ = b.clicked();
            return button_state(b);
        }
        ("toggle set_active", Extra::Toggle(x)) => {
            let _ = x.set_active(true);
            let _ = x.set_active(true);
            return b01(x.get_active()).to_owned();
        }
        ("toggle toggled", Extra::Toggle(x)) => {
            let _ = x.toggled();
            return b01(x.get_active()).to_owned();
        }
        ("radio set_active", Extra::Radio(x, y)) => {
            let _ = y.toggle().set_active(true);
            let group = x.get_group().map_or(0, |group| group.len());
            return format!(
                "{} {} {group}",
                b01(x.toggle().get_active()),
                b01(y.toggle().get_active())
            );
        }
        ("separator set_draw", Extra::Separator(x)) => {
            let _ = x.set_draw(false);
            let _ = x.set_draw(false);
            return b01(x.get_draw()).to_owned();
        }
        ("menu set_menu", Extra::Menu(x)) => {
            let menu = Menu::new(s.environment.menus()).unwrap();
            let _ = x.set_menu(Some(&menu));
            let _ = x.set_menu(Some(&menu));
            return (if x.get_menu().is_some() {
                "menu"
            } else {
                "null"
            })
            .to_owned();
        }
        ("button getters", _) => {
            return format!("{} {}", button_state(b), item_state(b.item()));
        }
        _ => {}
    }
    item_state(a)
}

fn destroyed_item(name: &str, gtk: &str) -> String {
    match DESTROYED_ITEM_ROWS.iter().find(|(row, _)| *row == name) {
        Some((_, "item")) => format!("{DEAD_ITEM}|[]"),
        Some((_, "button")) => format!("{DEAD_BUTTON}|[]"),
        Some((_, value)) => format!("{value}|[]"),
        None => gtk.to_owned(),
    }
}

const POLICY_ROWS: [&str; 6] = [
    "set_style",
    "unset_style",
    "set_icon_size",
    "unset_icon_size",
    "set_show_arrow",
    "set_orientation",
];

#[test]
fn toolbar_policies_act_and_notify_like_gtk_in_every_phase() {
    toolbar_rows(|name| POLICY_ROWS.contains(&name), "toolbar policies");
}

#[test]
fn toolbar_item_list_members_act_like_gtk_in_every_phase() {
    toolbar_rows(|name| !POLICY_ROWS.contains(&name), "toolbar item list");
}

fn toolbar_rows(select: fn(&str) -> bool, title: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for name in BAR_ROWS {
                if !select(name) {
                    continue;
                }
                let (s, _placed) = Subject::make(&scene, phase, name);
                let extra = bar_row(&s, name);
                let got = format!("{} {extra}|{}", bar_state(&s.bar), s.log.take());
                let gtk = table.want(&format!("bar.{}|{name}", phase.label()));
                let want = if phase == Phase::Destroyed && DESTROYED_BAR_ROWS.contains(&name) {
                    let extra = if name == "set_orientation" {
                        "aorient=0"
                    } else {
                        ""
                    };
                    format!("{DEAD_BAR}{extra}|[]")
                } else {
                    gtk.to_owned()
                };
                sweep.check(name, phase.label(), got.as_str(), want.as_str());
            }
        }
        sweep.finish();
    });
}

#[test]
fn plain_tool_item_flags_act_and_notify_like_gtk_in_every_phase() {
    item_rows(
        |name| !name.starts_with("button") && !is_kind_row(name),
        "plain tool items",
    );
}

#[test]
fn tool_button_members_act_and_notify_like_gtk_in_every_phase() {
    item_rows(|name| name.starts_with("button"), "tool buttons");
}

#[test]
fn toggle_radio_separator_and_menu_tool_items_act_like_gtk_in_every_phase() {
    item_rows(is_kind_row, "toggle, radio, separator and menu tool items");
}

fn is_kind_row(name: &str) -> bool {
    ["toggle", "radio", "separator", "menu"]
        .iter()
        .any(|kind| name.starts_with(kind))
}

fn item_rows(select: fn(&str) -> bool, title: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for name in ITEM_ROWS {
                if !select(name) {
                    continue;
                }
                let (s, _placed) = Subject::make(&scene, phase, name);
                let got = format!("{}|{}", item_row(&s, name), s.log.take());
                let gtk = table.want(&format!("item.{}|{name}", phase.label()));
                let want = if phase == Phase::Destroyed {
                    destroyed_item(name, gtk)
                } else {
                    gtk.to_owned()
                };
                sweep.check(name, phase.label(), got.as_str(), want.as_str());
            }
        }
        sweep.finish();
    });
}

#[test]
fn toolbar_guarded_inputs_and_fresh_items_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("toolbar boundary");
        let (s, _placed) = Subject::make(&scene, Phase::Unrealized, "bound");
        let log = s.log.clone();
        let mut row = |key: &str, got: String| {
            let want = table.want(&format!("bound|{key}"));
            sweep.check(key, "live", format!("{got}|{}", log.take()).as_str(), want);
        };
        let stranger = ToolItem::new(&s.environment).unwrap();
        row(
            "get_item_index stranger",
            s.bar
                .get_item_index(&stranger)
                .map_or(-1, |index| index as i32)
                .to_string(),
        );
        // get_nth_item takes an unsigned index; GTK's -1 is the same out-of-range lookup.
        row(
            "get_nth_item -1",
            (if s.bar.get_nth_item(usize::MAX).is_some() {
                "item"
            } else {
                "null"
            })
            .to_owned(),
        );
        row(
            "get_drop_index 0 0",
            s.bar
                .get_drop_index(0, 0)
                .map_or(-1, |index| index as i32)
                .to_string(),
        );
        let _ = s.bar.set_icon_size(IconSize::INVALID);
        row("set_icon_size invalid", bar_state(&s.bar));
        let _ = s.b.set_label(None);
        row("button set_label null", button_state(&s.b));
        let _ = s.b.set_stock_id(None);
        row("button set_stock_id null", button_state(&s.b));
        let _ = s.b.set_icon_name(None);
        row("button set_icon_name null", button_state(&s.b));
        let _ = s.a.set_tooltip_text(None);
        row("set_tooltip_text null", item_state(&s.a));
        row("free item getters", item_state(&stranger));
        let fresh = ToolButton::new(&s.environment, None, None).unwrap();
        row("button new null", button_state(&fresh));
        let radio = RadioToolButton::new(&s.environment, None).unwrap();
        let group = radio.get_group().map_or(0, |group| group.len());
        row(
            "radio new",
            format!("{} {group}", b01(radio.toggle().get_active())),
        );
        let separator = SeparatorToolItem::new(&s.environment).unwrap();
        row("separator new", b01(separator.get_draw()).to_owned());
        let menu = MenuToolButton::new(&s.environment, None, None).unwrap();
        row(
            "menu new",
            (if menu.get_menu().is_some() {
                "menu"
            } else {
                "null"
            })
            .to_owned(),
        );
        s.bar.widget().destroy();
        sweep.finish();
    });
}

#[test]
fn toolbar_and_tool_item_signals_retire_with_their_widgets_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("toolbar signals");
        type Connect = fn(&Subject, Hook) -> HandlerId;
        type Disconnect = fn(&Subject, HandlerId) -> bool;
        type Trigger = fn(&Subject);
        let item_off: Disconnect = |s, id| s.a.disconnect(id);
        let bar_off: Disconnect = |s, id| s.bar.disconnect(id);
        let cases: [(&str, &str, Connect, Disconnect, Trigger); 8] = [
            (
                "clicked",
                "",
                |s, h| s.b.connect_clicked(move |_| h()),
                |s, id| s.b.item().disconnect(id),
                |s| drop(s.b.clicked()),
            ),
            (
                "toggled",
                "toggle",
                |s, h| match &s.extra {
                    Extra::Toggle(x) => x.connect_toggled(move |_| h()),
                    _ => unreachable!("toggle row"),
                },
                |s, id| s.extra_items()[0].disconnect(id),
                |s| {
                    if let Extra::Toggle(x) = &s.extra {
                        let _ = x.set_active(!x.get_active());
                    }
                },
            ),
            (
                "toolbar-reconfigured",
                "",
                |s, h| s.a.connect_toolbar_reconfigured(move |_| h()),
                item_off,
                |s| drop(s.a.toolbar_reconfigured()),
            ),
            (
                "create-menu-proxy",
                "",
                |s, h| {
                    s.a.connect_create_menu_proxy(move |_| {
                        h();
                        false
                    })
                },
                item_off,
                |s| {
                    let _ = s.a.rebuild_menu();
                    let _ = s.a.retrieve_proxy_menu_item();
                },
            ),
            (
                "style-changed",
                "",
                |s, h| s.bar.connect_style_changed(move |_| h()),
                bar_off,
                |s| {
                    let next = if s.bar.get_style() == ToolbarStyle::Text {
                        ToolbarStyle::Icons
                    } else {
                        ToolbarStyle::Text
                    };
                    let _ = s.bar.set_style(next);
                },
            ),
            (
                "orientation-changed",
                "",
                |s, h| s.bar.connect_orientation_changed(move |_| h()),
                bar_off,
                |s| {
                    let next = match s.bar.orientation() {
                        BoxOrientation::Horizontal => BoxOrientation::Vertical,
                        BoxOrientation::Vertical => BoxOrientation::Horizontal,
                    };
                    let _ = s.bar.set_orientation(next);
                },
            ),
            (
                "popup-context-menu",
                "",
                |s, h| {
                    s.bar.connect_popup_context_menu(move |_| {
                        h();
                        false
                    })
                },
                bar_off,
                |s| {
                    let _ = s.bar.popup_context_menu(1, 1, 3);
                },
            ),
            (
                "focus-home-or-end",
                "",
                |s, h| {
                    s.bar.connect_focus_home_or_end(move |_| {
                        h();
                        false
                    })
                },
                bar_off,
                |s| drop(s.bar.focus_home_or_end(true)),
            ),
        ];
        for (name, row, connect, disconnect, trigger) in cases {
            let (s, _placed) = Subject::make(&scene, Phase::Mapped, row);
            let widget = match name {
                "clicked" => s.b.item().widget(),
                "toggled" => s.extra_items()[0].widget(),
                "toolbar-reconfigured" | "create-menu-proxy" => s.a.widget(),
                _ => s.bar.widget(),
            };
            let s = Rc::new(s);
            let case = SignalCase {
                widget,
                connect: Box::new({
                    let s = s.clone();
                    move |hook| Some(connect(&s, hook))
                }),
                disconnect: Rc::new({
                    let s = s.clone();
                    move |id| disconnect(&s, id)
                }),
                trigger: Box::new({
                    let s = s.clone();
                    move || trigger(&s)
                }),
            };
            check_signal(&mut sweep, &table, name, &case);
        }
        sweep.finish();
    });
}
