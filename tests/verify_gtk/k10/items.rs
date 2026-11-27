//! Module: hex_toolkit.tests.verify_gtk.k10.items
//! Purpose: Sweep GtkMenuItem, GtkCheckMenuItem, GtkRadioMenuItem and GtkSeparatorMenuItem
//! members, notify names, constructors, guarded inputs and signals against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/menuitem.out (V/probes/gtk-k10/menuitem.c). Each row
//! builds a fresh item, places it alone in a toplevel in the phase, logs notify names of the
//! item properties and its own signals, runs one member and prints the item state. GTK's
//! disposed item has lost its label child and still takes writes; terminal destroy refuses
//! them, keeps the last state and emits nothing.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{Hook, Log, SignalCase, check_signal, destroyed_or};
use crate::gtk_k09_support::{b01, watch};
use crate::gtk_k10_support::{KEY_FIELDS, menus, note, text};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::menu::{CheckMenuItem, Menu, MenuItem, RadioMenuItem, SeparatorMenuItem};
use hex_toolkit::signal::HandlerId;
use hex_toolkit::widget::WidgetStateFlags;
use hex_toolkit::widget_object::OwnedWidget;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/menuitem.out");
const PROPS: [&str; 8] = [
    "label",
    "use-underline",
    "right-justified",
    "submenu",
    "accel-path",
    "active",
    "inconsistent",
    "draw-as-radio",
];
/// GTK's disposed item takes every write, emits, and get_label makes a new empty label; terminal
/// destroy refuses and emits nothing, and the destroyed item (label child gone) reads no label.
const DESTROYED_ROWS: [(&str, &str); 23] = [
    ("set_label", "null 0 0 0 nosub nopath|[]"),
    ("set_use_underline", "null 0 0 0 nosub nopath|[]"),
    ("set_right_justified", "null 0 0 0 nosub nopath|[]"),
    ("set_reserve_indicator", "null 0 0 0 nosub nopath|[]"),
    ("set_submenu", "null 0 0 0 nosub nopath|[]"),
    ("unset_submenu", "null 0 0 0 nosub nopath|[]"),
    ("set_accel_path", "null 0 0 0 nosub nopath|[]"),
    ("select", "null 0 0 0 nosub nopath prelight=0|[]"),
    ("deselect", "null 0 0 0 nosub nopath prelight=0|[]"),
    ("activate", "null 0 0 0 nosub nopath|[]"),
    ("activate_item", "null 0 0 0 nosub nopath|[]"),
    ("toggle_size_request", "0|[]"),
    ("toggle_size_allocate", "null 0 0 0 nosub nopath|[]"),
    ("getters", "null 0 0 0 nosub nopath|[]"),
    ("check set_active", "0 0 0|[]"),
    ("check set_inconsistent", "0 0 0|[]"),
    ("check set_draw_as_radio", "0 0 0|[]"),
    ("check toggled", "0 0 0|[]"),
    ("check activate", "0 0 0|[]"),
    ("check toggle_size_request", "0|[]"),
    ("check getters", "0 0 0 | null 0 0 0 nosub nopath|[]"),
    ("separator getters", " 0 0 0 nosub nopath|[]"),
    ("separator toggle_size_request", "0|[]"),
];
/// GTK's destroyed r1 still toggles and joins groups; terminal destroy leaves r1 out of every
/// group (as GTK's dispose does) and refuses the writes on it.
const DESTROYED_RADIO_ROWS: [(&str, &str); 4] = [
    ("r1 join null", "1 0 1 | r2 |[]"),
    ("r1 set_group null", "1 0 1 | r2 |[]"),
    ("r1 set_active", "1 0 1 | r2 |[]"),
    ("r1 activate", "1 0 1 | r2 |[]"),
];

/// Adwaita (the probes' theme) gives menu check nodes margins HexTk's built-in stylesheet lacks
/// (GTK 29, HexTk 16); the pinned-stylesheet test proves the request is the check margin box.
const THEMED_CHECK_REQUEST: &str = "16|[toggle-size-request]";
const PINNED_CSS: [&str; 3] = [
    "check { min-width: 12px; min-height: 10px; margin: 0 3px; padding: 0; border-width: 0; }",
    "check { min-width: 12px; min-height: 10px; margin: 0; padding: 0 2px; border-width: 0; }",
    "check { min-width: 9px; margin: 0; padding: 0; border: 1px solid; }",
];

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Plain,
    Check,
    Separator,
}

struct Subject {
    item: MenuItem,
    check: Option<CheckMenuItem>,
    sub: Menu,
}

impl Subject {
    fn check(&self) -> &CheckMenuItem {
        self.check.as_ref().expect("a check item row")
    }
}

fn item_state(item: &MenuItem) -> String {
    let label = item.get_label().ok().flatten();
    format!(
        "{} {} {} {} {} {}",
        text(label.as_deref()),
        b01(item.get_use_underline().unwrap_or(false)),
        b01(item.get_right_justified()),
        b01(item.get_reserve_indicator()),
        if item.get_submenu().is_some() {
            "submenu"
        } else {
            "nosub"
        },
        item.get_accel_path().unwrap_or_else(|| "nopath".to_owned())
    )
}

fn check_state(check: &CheckMenuItem) -> String {
    format!(
        "{} {} {}",
        b01(check.get_active()),
        b01(check.get_inconsistent()),
        b01(check.get_draw_as_radio())
    )
}

fn prelight(item: &MenuItem) -> String {
    let flags = item.widget().get_state_flags();
    format!(
        "{} prelight={}",
        item_state(item),
        b01(flags.contains(WidgetStateFlags::PRELIGHT))
    )
}

type Member = fn(&Subject) -> String;

fn members() -> Vec<(&'static str, Kind, Member)> {
    use Kind::{Check, Plain, Separator};
    vec![
        ("set_label", Plain, |s| {
            let _ = s.item.set_label("b");
            let _ = s.item.set_label("b");
            item_state(&s.item)
        }),
        ("set_use_underline", Plain, |s| {
            let _ = s.item.set_use_underline(true);
            let _ = s.item.set_use_underline(true);
            item_state(&s.item)
        }),
        ("set_right_justified", Plain, |s| {
            let _ = s.item.set_right_justified(true);
            let _ = s.item.set_right_justified(true);
            item_state(&s.item)
        }),
        ("set_reserve_indicator", Plain, |s| {
            let _ = s.item.set_reserve_indicator(true);
            let _ = s.item.set_reserve_indicator(true);
            item_state(&s.item)
        }),
        ("set_submenu", Plain, |s| {
            let _ = s.item.set_submenu(Some(&s.sub));
            let _ = s.item.set_submenu(Some(&s.sub));
            item_state(&s.item)
        }),
        ("unset_submenu", Plain, |s| {
            let _ = s.item.set_submenu(None);
            item_state(&s.item)
        }),
        ("set_accel_path", Plain, |s| {
            let _ = s.item.set_accel_path(Some("<k10>/a"));
            let _ = s.item.set_accel_path(Some("<k10>/a"));
            item_state(&s.item)
        }),
        ("select", Plain, |s| {
            let _ = s.item.select();
            prelight(&s.item)
        }),
        ("deselect", Plain, |s| {
            let _ = s.item.select();
            let _ = s.item.deselect();
            prelight(&s.item)
        }),
        ("activate", Plain, |s| {
            let _ = s.item.activate();
            item_state(&s.item)
        }),
        ("activate_item", Plain, |s| {
            let _ = s.item.activate_item();
            item_state(&s.item)
        }),
        ("toggle_size_request", Plain, |s| {
            s.item.toggle_size_request(7).unwrap_or(0).to_string()
        }),
        ("toggle_size_allocate", Plain, |s| {
            let _ = s.item.toggle_size_allocate(9);
            item_state(&s.item)
        }),
        ("getters", Plain, |s| item_state(&s.item)),
        ("check set_active", Check, |s| {
            let check = s.check();
            let _ = check.set_active(true);
            let _ = check.set_active(true);
            check_state(s.check())
        }),
        ("check set_inconsistent", Check, |s| {
            let check = s.check();
            let _ = check.set_inconsistent(true);
            let _ = check.set_inconsistent(true);
            check_state(s.check())
        }),
        ("check set_draw_as_radio", Check, |s| {
            let check = s.check();
            let _ = check.set_draw_as_radio(true);
            let _ = check.set_draw_as_radio(true);
            check_state(s.check())
        }),
        ("check toggled", Check, |s| {
            s.check().toggled();
            check_state(s.check())
        }),
        ("check activate", Check, |s| {
            let _ = s.item.activate();
            check_state(s.check())
        }),
        ("check toggle_size_request", Check, |s| {
            s.item.toggle_size_request(7).unwrap_or(0).to_string()
        }),
        ("check getters", Check, |s| {
            format!("{} | {}", check_state(s.check()), item_state(&s.item))
        }),
        ("separator getters", Separator, |s| item_state(&s.item)),
        ("separator toggle_size_request", Separator, |s| {
            s.item.toggle_size_request(7).unwrap_or(0).to_string()
        }),
    ]
}

fn make(kind: Kind) -> (MenuItem, Option<CheckMenuItem>) {
    match kind {
        Kind::Plain => (MenuItem::new_with_label("a").unwrap(), None),
        Kind::Check => {
            let check = CheckMenuItem::new_with_label("c").unwrap();
            (check.item().clone(), Some(check))
        }
        Kind::Separator => (SeparatorMenuItem::new().unwrap().menu_item(), None),
    }
}

/// Logs the item's notify names and its own signals, as the probe's watch_item.
fn watch_item(item: &MenuItem, check: Option<&CheckMenuItem>, log: &Log) {
    watch(&item.widget(), &PROPS, log);
    item.connect_activate(note(log, "activate"));
    item.connect_activate_item(note(log, "activate-item"));
    item.connect_select(note(log, "select"));
    item.connect_deselect(note(log, "deselect"));
    item.connect_toggle_size_request(note(log, "toggle-size-request"));
    let sink = log.clone();
    item.connect_toggle_size_allocate(move |event| {
        sink.push(&format!("toggle-size-allocate {}", event.allocation));
    });
    if let Some(check) = check {
        check.connect_toggled(note(log, "toggled"));
    }
}

fn run_rows(filter: fn(Kind, &str) -> bool, title: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let environment = menus(&scene);
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (name, kind, run) in members() {
                if !filter(kind, name) {
                    continue;
                }
                let log = Log::default();
                let (item, check) = make(kind);
                let s = Subject {
                    item,
                    check,
                    sub: Menu::new(&environment).unwrap(),
                };
                if name == "unset_submenu" {
                    s.item.set_submenu(Some(&s.sub)).unwrap();
                }
                let _placed = scene.place(&OwnedWidget::new(s.item.clone()), phase);
                watch_item(&s.item, s.check.as_ref(), &log);
                log.take();
                let got = format!("{}|{}", run(&s), log.take());
                let gtk = table.want(&format!("item.{}|{name}", phase.label()));
                let want = if phase == Phase::Destroyed {
                    destroyed_or(&DESTROYED_ROWS, name, gtk)
                } else if name == "check toggle_size_request" {
                    THEMED_CHECK_REQUEST
                } else {
                    gtk
                };
                sweep.check(name, phase.label(), got.as_str(), want);
                s.sub.widget().destroy();
            }
        }
        sweep.finish();
    });
}

/// Rows that drive selection, activation and the toggle-size signals.
const SIGNALLING_ROWS: [&str; 6] = [
    "select",
    "deselect",
    "activate",
    "activate_item",
    "toggle_size_request",
    "toggle_size_allocate",
];

#[test]
fn menu_item_setters_round_trip_and_notify_like_gtk_in_every_phase() {
    run_rows(
        |kind, name| kind == Kind::Plain && !SIGNALLING_ROWS.contains(&name),
        "menu item setters",
    );
}

#[test]
fn menu_item_selection_activation_and_toggle_size_act_like_gtk_in_every_phase() {
    run_rows(
        |kind, name| kind == Kind::Plain && SIGNALLING_ROWS.contains(&name),
        "menu item selection and activation",
    );
}

#[test]
fn check_menu_item_state_toggles_and_notifies_like_gtk_in_every_phase() {
    run_rows(
        |kind, name| kind == Kind::Check && !name.ends_with("toggle_size_request"),
        "check item state",
    );
}

#[test]
fn check_and_separator_toggle_requests_and_separator_getters_match_gtk_in_every_phase() {
    run_rows(
        |kind, name| kind == Kind::Separator || name == "check toggle_size_request",
        "check and separator requests",
    );
}

fn group_names(item: &RadioMenuItem) -> String {
    let names: Vec<String> = item
        .get_group()
        .iter()
        .map(|member| member.item().get_label().ok().flatten().unwrap_or_default())
        .collect();
    if names.is_empty() {
        "-".to_owned()
    } else {
        names.join(",")
    }
}

fn radio_state(r: &[RadioMenuItem; 3]) -> String {
    format!(
        "{} {} {} | {}",
        b01(r[0].check().get_active()),
        b01(r[1].check().get_active()),
        b01(r[2].check().get_active()),
        group_names(&r[1])
    )
}

const RADIO_ROWS: [&str; 7] = [
    "r2 set_active",
    "r1 set_active",
    "r1 join null",
    "r3 join r1",
    "r1 set_group null",
    "r2 group",
    "r1 activate",
];

#[test]
fn radio_menu_item_groups_toggle_and_notify_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("radio menu items");
        for phase in Phase::ALL {
            for name in RADIO_ROWS {
                let r1 = RadioMenuItem::new_with_label(None, "r1").unwrap();
                let r2 = RadioMenuItem::new_with_label_from_widget(Some(&r1), "r2").unwrap();
                let r3 = RadioMenuItem::new_with_label(None, "r3").unwrap();
                let r = [r1, r2, r3];
                let _placed = scene.place(&OwnedWidget::new(r[0].clone()), phase);
                let log = Log::default();
                for (item, label) in r.iter().zip(["r1", "r2", "r3"]) {
                    let sink = log.clone();
                    item.check()
                        .connect_toggled(move |_| sink.push(&format!("{label}:toggled")));
                    let sink = log.clone();
                    item.connect_group_changed(move |_| {
                        sink.push(&format!("{label}:group-changed"));
                    });
                }
                let mut out = String::new();
                match name {
                    "r2 set_active" => drop(r[1].check().set_active(true)),
                    "r1 set_active" => drop(r[0].check().set_active(true)),
                    "r1 join null" => drop(r[0].join_group(None)),
                    "r3 join r1" => drop(r[2].join_group(Some(&r[0]))),
                    "r1 set_group null" => drop(r[0].set_group(None)),
                    "r2 group" => out = r[1].get_group().len().to_string(),
                    _ => drop(r[0].item().activate()),
                }
                let got = format!("{} {out}|{}", radio_state(&r), log.take());
                let gtk = table.want(&format!("radio.{}|{name}", phase.label()));
                let want = if phase == Phase::Destroyed {
                    destroyed_or(&DESTROYED_RADIO_ROWS, name, gtk)
                } else {
                    gtk
                };
                sweep.check(name, phase.label(), got.as_str(), want);
                for item in &r {
                    item.item().widget().destroy();
                }
            }
        }
        sweep.finish();
    });
}

#[test]
fn menu_item_constructors_and_guarded_inputs_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("menu item boundary");
        let log = Log::default();
        let m = MenuItem::new_with_label("a").unwrap();
        watch(&m.widget(), &PROPS, &log);
        let mut row = |key: &str, got: String| {
            let want = table.want(&format!("bound|{key}"));
            sweep.check(key, "live", format!("{got}|{}", log.take()).as_str(), want);
        };
        let _ = m.set_label("");
        row("set_label empty", item_state(&m));
        let _ = m.set_accel_path(None);
        row("set_accel_path null", item_state(&m));
        let _ = m.set_accel_path(Some("<k10>/b"));
        let _ = m.set_accel_path(None);
        row("set_accel_path reset", item_state(&m));
        let _ = m.set_submenu(None);
        row("set_submenu null", item_state(&m));
        row(
            "toggle_size_request -5",
            m.toggle_size_request(-5).unwrap_or(-1).to_string(),
        );
        let _ = m.toggle_size_allocate(-3);
        row("toggle_size_allocate -3", item_state(&m));
        row("new label", item_state(&MenuItem::new().unwrap()));
        row(
            "new_with_mnemonic",
            item_state(&MenuItem::new_with_mnemonic("_Mn").unwrap()),
        );
        let cm = CheckMenuItem::new_with_mnemonic("_Ck").unwrap();
        row(
            "check new_with_mnemonic",
            format!("{} {}", check_state(&cm), item_state(cm.item())),
        );
        let cn = CheckMenuItem::new().unwrap();
        row(
            "check new",
            format!("{} {}", check_state(&cn), item_state(cn.item())),
        );
        let rn = RadioMenuItem::new(None).unwrap();
        row(
            "radio new",
            format!("{} {}", check_state(&rn.check()), rn.get_group().len()),
        );
        let rm = RadioMenuItem::new_with_mnemonic_from_widget(Some(&rn), "_R").unwrap();
        row(
            "radio new_with_mnemonic_from_widget",
            format!(
                "{} {} {}",
                check_state(&rm.check()),
                item_state(rm.item()),
                rn.get_group().len()
            ),
        );
        let rf = RadioMenuItem::new_from_widget(None).unwrap();
        row(
            "radio new_from_widget null",
            format!("{} {}", check_state(&rf.check()), rf.get_group().len()),
        );
        let rw = RadioMenuItem::new_with_label_from_widget(None, "solo").unwrap();
        row(
            "radio new_with_label_from_widget null",
            format!(
                "{} {} {}",
                check_state(&rw.check()),
                item_state(rw.item()),
                rw.get_group().len()
            ),
        );
        let rmn = RadioMenuItem::new_with_mnemonic(None, "_Z").unwrap();
        row(
            "radio new_with_mnemonic",
            format!("{} {}", check_state(&rmn.check()), item_state(rmn.item())),
        );
        let _ = rn.join_group(Some(&rn));
        row("radio join self", rn.get_group().len().to_string());
        let sep = SeparatorMenuItem::new().unwrap();
        row("separator new", item_state(&sep.menu_item()));
        sweep.finish();
    });
}

#[test]
fn menu_item_signals_retire_with_the_item_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("menu item signals");
        type Connect = fn(&MenuItem, Hook) -> HandlerId;
        type Trigger = fn(&MenuItem);
        let cases: [(&str, Connect, Trigger); 6] = [
            (
                "activate",
                |i, h| i.connect_activate(move |_| h()),
                |i| drop(i.activate()),
            ),
            (
                "activate-item",
                |i, h| i.connect_activate_item(move |_| h()),
                |i| drop(i.activate_item()),
            ),
            (
                "select",
                |i, h| i.connect_select(move |_| h()),
                |i| drop(i.select()),
            ),
            (
                "deselect",
                |i, h| i.connect_deselect(move |_| h()),
                |i| drop(i.deselect()),
            ),
            (
                "toggle-size-request",
                |i, h| i.connect_toggle_size_request(move |_| h()),
                |i| drop(i.toggle_size_request(0)),
            ),
            (
                "toggle-size-allocate",
                |i, h| i.connect_toggle_size_allocate(move |_| h()),
                |i| drop(i.toggle_size_allocate(4)),
            ),
        ];
        for (name, connect, trigger) in cases {
            let item = MenuItem::new_with_label("a").unwrap();
            let _placed = scene.place(&OwnedWidget::new(item.clone()), Phase::Mapped);
            let weak = item.downgrade();
            let case = SignalCase {
                widget: item.widget(),
                connect: Box::new({
                    let weak = weak.clone();
                    move |hook| weak.upgrade().map(|item| connect(&item, hook))
                }),
                disconnect: Rc::new({
                    let weak = weak.clone();
                    move |id| weak.upgrade().is_some_and(|item| item.disconnect(id))
                }),
                trigger: Box::new(move || {
                    if let Some(item) = weak.upgrade() {
                        trigger(&item);
                    }
                }),
            };
            check_signal(&mut sweep, &table, name, &case);
        }
        // toggled: the closures keep only a weak item and rebuild the typed handle from a
        // strong check held by the case owner below.
        let check = CheckMenuItem::new_with_label("c").unwrap();
        let _placed = scene.place(&OwnedWidget::new(check.clone()), Phase::Mapped);
        let weak = check.item().downgrade();
        let typed = Rc::new(std::cell::RefCell::new(Some(check)));
        let case = SignalCase {
            widget: typed.borrow().as_ref().unwrap().item().widget(),
            connect: Box::new({
                let typed = typed.clone();
                move |hook| {
                    typed
                        .borrow()
                        .as_ref()
                        .map(|check| check.connect_toggled(move |_| hook()))
                }
            }),
            disconnect: Rc::new({
                let weak = weak.clone();
                move |id| weak.upgrade().is_some_and(|item| item.disconnect(id))
            }),
            trigger: Box::new({
                let typed = typed.clone();
                move || {
                    if let Some(check) = typed.borrow().as_ref() {
                        check.toggled();
                    }
                }
            }),
        };
        check_signal(&mut sweep, &table, "toggled", &case);
        typed.borrow_mut().take();
        // group-changed: the trigger leaves the other's group and joins it again.
        let other = RadioMenuItem::new_with_label(None, "o").unwrap();
        let radio = RadioMenuItem::new_with_label(None, "g").unwrap();
        let _placed = scene.place(&OwnedWidget::new(radio.clone()), Phase::Mapped);
        let weak = radio.item().downgrade();
        let typed = Rc::new(std::cell::RefCell::new(Some(radio)));
        let case = SignalCase {
            widget: typed.borrow().as_ref().unwrap().item().widget(),
            connect: Box::new({
                let typed = typed.clone();
                move |hook| {
                    typed
                        .borrow()
                        .as_ref()
                        .map(|radio| radio.connect_group_changed(move |_| hook()))
                }
            }),
            disconnect: Rc::new({
                let weak = weak.clone();
                move |id| weak.upgrade().is_some_and(|item| item.disconnect(id))
            }),
            trigger: Box::new({
                let typed = typed.clone();
                move || {
                    if let Some(radio) = typed.borrow().as_ref() {
                        let _ = radio.join_group(None);
                        let _ = radio.join_group(Some(&other));
                    }
                }
            }),
        };
        check_signal(&mut sweep, &table, "group-changed", &case);
        typed.borrow_mut().take();
        sweep.finish();
    });
}

#[test]
fn check_menu_item_toggle_request_is_the_check_margin_box_like_gtk() {
    on_scenario_stack(|| {
        use hex_toolkit::css::CssStylesheet;
        use hex_toolkit::style_context::STYLE_PROVIDER_PRIORITY_APPLICATION;
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("pinned check request");
        for (index, css) in PINNED_CSS.iter().enumerate() {
            let check = CheckMenuItem::new_with_label("c").unwrap();
            let sheet = CssStylesheet::parse(css, STYLE_PROVIDER_PRIORITY_APPLICATION).unwrap();
            check
                .item()
                .widget()
                .get_style_context()
                .unwrap()
                .add_provider(std::sync::Arc::new(sheet));
            let _placed = scene.place(&OwnedWidget::new(check.clone()), Phase::Mapped);
            let got = format!("{}|[]", check.item().toggle_size_request(0).unwrap_or(-1));
            let key = format!("css {index}");
            sweep.check(
                &key,
                "mapped",
                got.as_str(),
                table.want(&format!("pinned|{key}")),
            );
        }
        sweep.finish();
    });
}
