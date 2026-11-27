//! Module: hex_toolkit.tests.verify_gtk.k10.menus
//! Purpose: Sweep GtkMenu and GtkMenuShell members, properties, shell signals, guarded inputs
//! and GtkMenuBar pack directions against GTK 3.24, popped up on the runner's Xvfb display.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/menu.out (V/probes/gtk-k10/menu.c). Each row builds a
//! fresh menu of items a, b, c in one of four states (new; popped up at a mapped button; popped
//! up then down; popped up, down and destroyed), logs notify names, shell signals and item
//! signals, runs one member and prints the menu state. Every popup is popped down and every
//! menu destroyed before the row ends, so no grab outlives it. GTK's disposed menu has no
//! children and takes writes; terminal destroy refuses them.

use crate::fixture::{bind_text_services, on_scenario_stack};
use crate::gtk_k08_support::{Hook, Log, SignalCase, check_signal};
use crate::gtk_k09_support::{b01, watch};
use crate::gtk_k10_support::{KEY_FIELDS, menus, note, text};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::accelerator::{AcceleratorGroup, AcceleratorPolicy};
use hex_toolkit::gdk_window::{GdkAnchorHints, GdkGravity, GdkWindowTypeHint};
use hex_toolkit::menu::{
    Menu, MenuBar, MenuDirection, MenuEnvironment, MenuItem, MenuPackDirection, MenuProperty,
    MenuPropertyValue, MenuShell,
};
use hex_toolkit::signal::HandlerId;
use hex_toolkit::widget::{Button, WidgetFocusDirection};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/menu.out");
const STATES: [&str; 4] = ["new", "popped", "down", "destroyed"];
const PROPS: [&str; 15] = [
    "active",
    "accel-group",
    "accel-path",
    "attach-widget",
    "monitor",
    "reserve-toggle-size",
    "tearoff-state",
    "tearoff-title",
    "anchor-hints",
    "rect-anchor-dx",
    "rect-anchor-dy",
    "menu-type-hint",
    "take-focus",
    "pack-direction",
    "child-pack-direction",
];
const ROWS: [&str; 33] = [
    "set_active 1",
    "set_active 9",
    "reorder_child c 0",
    "reorder_child a -1",
    "attach x",
    "set_accel_group",
    "set_accel_path",
    "set_monitor",
    "set_reserve_toggle_size",
    "set_title",
    "anchor-hints",
    "rect-anchor-dx",
    "rect-anchor-dy",
    "menu-type-hint",
    "attach_to_widget",
    "detach",
    "append d",
    "prepend d",
    "insert d 1",
    "insert d -1",
    "insert d 99",
    "remove b",
    "select_item b",
    "deselect",
    "select_first",
    "set_take_focus",
    "activate_item b",
    "cancel",
    "deactivate",
    "popdown",
    "get_parent_shell",
    "get_accel_group",
    "getters",
];
const DEAD: &str = "- act=null sel=null path=null mon=-1 res=1 title=null tear=0 focus=1 \
     attach=no vis=0";
/// GTK's disposed menu takes every write and notifies (and packs new items); terminal destroy
/// refuses the writes and keeps the defaults. Rows whose value field GTK filled are kept.
const DESTROYED_ROWS: [(&str, &str); 16] = [
    ("set_active 1", "|[]"),
    ("set_active 9", "|[]"),
    ("attach x", "|[]"),
    ("set_accel_group", "nogroup|[]"),
    ("set_accel_path", "|[]"),
    ("set_monitor", "|[]"),
    ("set_reserve_toggle_size", "|[]"),
    ("set_title", "|[]"),
    ("anchor-hints", "0x3f|[]"),
    ("rect-anchor-dx", "0|[]"),
    ("rect-anchor-dy", "0|[]"),
    ("menu-type-hint", "9|[]"),
    ("attach_to_widget", "0|[]"),
    ("detach", "0|[]"),
    ("set_take_focus", "|[]"),
    ("cancel", "|[]"),
];
const DESTROYED_INSERTS: [&str; 5] = [
    "append d",
    "prepend d",
    "insert d 1",
    "insert d -1",
    "insert d 99",
];

struct Stage {
    environment: MenuEnvironment,
    anchor: Button,
    window: Window,
    group: AcceleratorGroup,
    popups: std::cell::Cell<usize>,
    scene: Scene,
}

impl Stage {
    fn open() -> Self {
        let scene = Scene::open();
        let environment = menus(&scene);
        let window = scene.window();
        let anchor = Button::new("anchor");
        anchor.widget().show().unwrap();
        window
            .set_child(Some(&OwnedWidget::new(anchor.clone())))
            .unwrap();
        window.widget().show().unwrap();
        assert!(scene.settle_until(|| anchor.widget().get_mapped()));
        Self {
            environment,
            anchor,
            window,
            group: AcceleratorGroup::new(&AcceleratorPolicy::default()),
            popups: std::cell::Cell::new(0),
            scene,
        }
    }

    fn item(&self, label: &str, log: &Log) -> MenuItem {
        let item = MenuItem::new_with_label(label).unwrap();
        item.widget().show().unwrap();
        let name = label.to_owned();
        let (a, s, d) = (log.clone(), log.clone(), log.clone());
        let (na, ns, nd) = (name.clone(), name.clone(), name);
        item.connect_activate(move |_| a.push(&format!("{na}:activate")));
        item.connect_select(move |_| s.push(&format!("{ns}:select")));
        item.connect_deselect(move |_| d.push(&format!("{nd}:deselect")));
        item
    }

    /// Items a, b, c in a menu brought to the state (0 new .. 3 destroyed).
    fn menu(&self, state: usize, log: &Log) -> Menu {
        let menu = Menu::new(&self.environment).unwrap();
        for label in ["a", "b", "c"] {
            menu.shell().append(&self.item(label, log)).unwrap();
        }
        if let Some(toplevel) = menu.toplevel() {
            bind_text_services(&toplevel.widget());
        }
        if state > 0 {
            self.popups.set(self.popups.get() + 1);
            menu.popup_at_widget(
                &self.anchor.widget(),
                GdkGravity::SouthWest,
                GdkGravity::NorthWest,
            )
            .unwrap();
            assert!(
                self.scene.settle_until(|| menu.widget().get_mapped()),
                "popup {} of state {state} maps: {:?}",
                self.popups.get(),
                menu.shell().take_class_error()
            );
        }
        if state >= 2 {
            menu.popdown().unwrap();
        }
        if state == 3 {
            menu.widget().destroy();
        }
        log.take();
        menu
    }
}

/// Popdown releases the popup grab through the display worker; the settle lets that ungrab
/// reach the server before the display closes, so no grab outlives the test.
const UNGRAB_SETTLE: std::time::Duration = std::time::Duration::from_millis(300);

impl Drop for Stage {
    fn drop(&mut self) {
        self.window.widget().destroy();
        self.scene.settle_for(UNGRAB_SETTLE);
    }
}

fn labels(shell: &MenuShell) -> String {
    let names: Vec<String> = shell
        .items()
        .iter()
        .map(|item| item.get_label().ok().flatten().unwrap_or_default())
        .collect();
    if names.is_empty() {
        "-".to_owned()
    } else {
        names.join(",")
    }
}

fn ilabel(item: Option<MenuItem>) -> String {
    item.map_or_else(
        || "null".to_owned(),
        |item| item.get_label().ok().flatten().unwrap_or_default(),
    )
}

fn menu_state(menu: &Menu) -> String {
    let shell = menu.shell();
    format!(
        "{} act={} sel={} path={} mon={} res={} title={} tear={} focus={} attach={} vis={}",
        labels(&shell),
        ilabel(menu.get_active()),
        ilabel(shell.get_selected_item()),
        text(menu.get_accel_path().as_deref()),
        menu.get_monitor(),
        b01(menu.get_reserve_toggle_size()),
        text(menu.get_title().as_deref()),
        b01(menu.get_tearoff_state()),
        b01(shell.get_take_focus()),
        if menu.get_attach_widget().is_some() {
            "yes"
        } else {
            "no"
        },
        b01(menu.widget().is_visible())
    )
}

fn hint_bits(hints: GdkAnchorHints) -> u8 {
    let flags = [
        GdkAnchorHints::FLIP_X,
        GdkAnchorHints::FLIP_Y,
        GdkAnchorHints::SLIDE_X,
        GdkAnchorHints::SLIDE_Y,
        GdkAnchorHints::RESIZE_X,
        GdkAnchorHints::RESIZE_Y,
    ];
    flags
        .iter()
        .enumerate()
        .filter(|(_, flag)| hints.contains(**flag))
        .map(|(bit, _)| 1u8 << bit)
        .sum()
}

fn watch_menu(menu: &Menu, log: &Log) {
    watch(&menu.widget(), &PROPS, log);
    let shell = menu.shell();
    shell.connect_deactivate(note(log, "deactivate"));
    shell.connect_selection_done(note(log, "selection-done"));
    shell.connect_cancel(note(log, "cancel"));
    let sink = log.clone();
    shell.connect_insert(move |event| {
        let label = event.item.get_label().ok().flatten().unwrap_or_default();
        sink.push(&format!("insert {label} {}", event.position));
    });
}

fn nth(menu: &Menu, index: usize) -> Option<MenuItem> {
    menu.shell().items().get(index).cloned()
}

fn run_row(stage: &Stage, menu: &Menu, name: &str, log: &Log) -> String {
    let shell = menu.shell();
    let set = |property, value| drop(menu.set_property(property, value));
    match name {
        "set_active 1" => drop(menu.set_active(1)),
        "set_active 9" => drop(menu.set_active(9)),
        "reorder_child c 0" => {
            if let Some(c) = nth(menu, 2) {
                let _ = menu.reorder_child(&c, 0);
            }
        }
        "reorder_child a -1" => {
            if let Some(a) = nth(menu, 0) {
                let _ = menu.reorder_child(&a, -1);
            }
        }
        "attach x" => drop(menu.attach(&stage.item("x", log), 0, 1, 3, 4)),
        "set_accel_group" => {
            let _ = menu.set_accel_group(Some(stage.group.clone()));
            let _ = menu.set_accel_group(Some(stage.group.clone()));
            let same = menu
                .get_accel_group()
                .is_some_and(|group| group.same_group(&stage.group));
            return (if same { "group" } else { "nogroup" }).to_owned();
        }
        "set_accel_path" => {
            let _ = menu.set_accel_path(Some("<k10>/m"));
            let _ = menu.set_accel_path(Some("<k10>/m"));
        }
        "set_monitor" => {
            let _ = menu.set_monitor(0);
            let _ = menu.set_monitor(0);
        }
        "set_reserve_toggle_size" => {
            let _ = menu.set_reserve_toggle_size(false);
            let _ = menu.set_reserve_toggle_size(false);
        }
        "set_title" => {
            let _ = menu.set_title(Some("t"));
            let _ = menu.set_title(Some("t"));
        }
        "anchor-hints" => {
            let value = MenuPropertyValue::AnchorHints(GdkAnchorHints::FLIP);
            set(MenuProperty::AnchorHints, value.clone());
            set(MenuProperty::AnchorHints, value);
            return format!("0x{:x}", hint_bits(menu.popup_policy().anchor_hints));
        }
        "rect-anchor-dx" => {
            set(MenuProperty::RectAnchorDx, MenuPropertyValue::Integer(5));
            set(MenuProperty::RectAnchorDx, MenuPropertyValue::Integer(5));
            return menu.popup_policy().rect_anchor_dx.to_string();
        }
        "rect-anchor-dy" => {
            set(MenuProperty::RectAnchorDy, MenuPropertyValue::Integer(-4));
            set(MenuProperty::RectAnchorDy, MenuPropertyValue::Integer(-4));
            return menu.popup_policy().rect_anchor_dy.to_string();
        }
        "menu-type-hint" => {
            let value = MenuPropertyValue::TypeHint(GdkWindowTypeHint::DropdownMenu);
            set(MenuProperty::MenuTypeHint, value.clone());
            set(MenuProperty::MenuTypeHint, value);
            return (menu.popup_policy().menu_type_hint as i32).to_string();
        }
        "attach_to_widget" => {
            let _ = menu.attach_to_widget(&stage.anchor.widget(), None);
            return attached(stage);
        }
        "detach" => {
            let _ = menu.attach_to_widget(&stage.anchor.widget(), None);
            log.take();
            let _ = menu.detach();
            return attached(stage);
        }
        "append d" => drop(shell.append(&stage.item("d", log))),
        "prepend d" => drop(shell.prepend(&stage.item("d", log))),
        "insert d 1" => drop(shell.insert(&stage.item("d", log), 1)),
        "insert d -1" => drop(shell.insert(&stage.item("d", log), -1)),
        "insert d 99" => drop(shell.insert(&stage.item("d", log), 99)),
        "remove b" => {
            if let Some(b) = nth(menu, 1) {
                let _ = shell.remove(&b);
            }
        }
        "select_item b" => {
            if let Some(b) = nth(menu, 1) {
                let _ = shell.select_item(&b);
            }
        }
        "deselect" => {
            if let Some(b) = nth(menu, 1) {
                let _ = shell.select_item(&b);
            }
            log.take();
            let _ = shell.deselect();
        }
        "select_first" => drop(shell.select_first(true)),
        "set_take_focus" => {
            let _ = shell.set_take_focus(false);
            let _ = shell.set_take_focus(false);
        }
        "activate_item b" => {
            if let Some(b) = nth(menu, 1) {
                let _ = shell.activate_item(&b, true);
            }
        }
        "cancel" => drop(shell.cancel()),
        "deactivate" => drop(shell.deactivate()),
        "popdown" => drop(menu.popdown()),
        "get_parent_shell" => {
            return (if shell.get_parent_shell().is_some() {
                "shell"
            } else {
                "null"
            })
            .to_owned();
        }
        "get_accel_group" => {
            return (if menu.get_accel_group().is_some() {
                "group"
            } else {
                "nogroup"
            })
            .to_owned();
        }
        _ => {}
    }
    String::new()
}

fn attached(stage: &Stage) -> String {
    Menu::get_for_attach_widget(&stage.environment, &stage.anchor.widget())
        .len()
        .to_string()
}

fn destroyed_row(name: &str, gtk: &str) -> String {
    if DESTROYED_INSERTS.contains(&name) {
        return format!("{DEAD} |[]");
    }
    match DESTROYED_ROWS.iter().find(|(row, _)| *row == name) {
        Some((_, tail)) => format!("{DEAD} {tail}"),
        None => gtk.to_owned(),
    }
}

fn menu_rows(states: std::ops::Range<usize>, shell_rows: bool, title: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let stage = Stage::open();
        let mut sweep = Sweep::new(title);
        for state in states.clone() {
            for name in ROWS {
                let index = ROWS.iter().position(|row| *row == name).unwrap_or(0);
                if (index >= FIRST_SHELL_ROW) != shell_rows {
                    continue;
                }
                let log = Log::default();
                let menu = stage.menu(state, &log);
                watch_menu(&menu, &log);
                log.take();
                let extra = run_row(&stage, &menu, name, &log);
                let got = format!("{} {extra}|{}", menu_state(&menu), log.take());
                let gtk = table.want(&format!("menu.{}|{name}", STATES[state]));
                let want = if state == 3 {
                    destroyed_row(name, gtk)
                } else {
                    gtk.to_owned()
                };
                sweep.check(name, STATES[state], got.as_str(), want.as_str());
                let _ = menu.detach();
                let _ = menu.popdown();
                menu.widget().destroy();
            }
        }
        sweep.finish();
    });
}

/// ROWS up to here are GtkMenu members and properties; from here on GtkMenuShell members.
const FIRST_SHELL_ROW: usize = 16;

#[test]
fn menu_properties_act_and_notify_like_gtk_before_popup() {
    menu_rows(0..1, false, "menu properties, new");
}

#[test]
fn menu_shell_members_act_like_gtk_before_popup() {
    menu_rows(0..1, true, "menu shell members, new");
}

#[test]
fn menu_properties_act_and_notify_like_gtk_while_popped_up() {
    menu_rows(1..2, false, "menu properties, popped up");
}

#[test]
fn menu_shell_members_act_like_gtk_while_popped_up() {
    menu_rows(1..2, true, "menu shell members, popped up");
}

#[test]
fn menu_properties_act_like_gtk_after_popdown_and_destroy() {
    menu_rows(2..4, false, "menu properties, popped down and destroyed");
}

#[test]
fn menu_shell_members_act_like_gtk_after_popdown_and_destroy() {
    menu_rows(2..4, true, "menu shell members, popped down and destroyed");
}

fn bar_state(bar: &MenuBar) -> String {
    format!(
        "{} {} {}",
        bar.get_pack_direction() as i32,
        bar.get_child_pack_direction() as i32,
        labels(&bar.shell())
    )
}

#[test]
fn menu_bar_pack_directions_round_trip_and_notify_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let stage = Stage::open();
        let mut sweep = Sweep::new("menu bar");
        for phase in Phase::ALL {
            for name in [
                "set_pack_direction",
                "set_child_pack_direction",
                "append a",
                "getters",
            ] {
                let log = Log::default();
                let bar = MenuBar::new(&stage.environment);
                bar.shell().append(&stage.item("m", &log)).unwrap();
                let _placed = stage.scene.place(&OwnedWidget::new(bar.clone()), phase);
                watch(&bar.widget(), &PROPS, &log);
                log.take();
                match name {
                    "set_pack_direction" => {
                        let _ = bar.set_pack_direction(MenuPackDirection::RightToLeft);
                        let _ = bar.set_pack_direction(MenuPackDirection::RightToLeft);
                    }
                    "set_child_pack_direction" => {
                        let _ = bar.set_child_pack_direction(MenuPackDirection::TopToBottom);
                        let _ = bar.set_child_pack_direction(MenuPackDirection::TopToBottom);
                    }
                    "append a" => drop(bar.shell().append(&stage.item("a", &log))),
                    _ => {}
                }
                let got = format!("{}|{}", bar_state(&bar), log.take());
                let gtk = table.want(&format!("bar.{}|{name}", phase.label()));
                let want = match (phase, name) {
                    // GTK's disposed bar takes the writes and packs a; terminal destroy refuses.
                    (Phase::Destroyed, "getters") => gtk.to_owned(),
                    (Phase::Destroyed, _) => "0 0 -|[]".to_owned(),
                    _ => gtk.to_owned(),
                };
                sweep.check(name, phase.label(), got.as_str(), want.as_str());
            }
        }
        sweep.finish();
    });
}

#[test]
fn menu_guarded_inputs_and_empty_menus_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let stage = Stage::open();
        let mut sweep = Sweep::new("menu boundary");
        let log = Log::default();
        let m = stage.menu(0, &log);
        watch_menu(&m, &log);
        let stranger = stage.item("s", &log);
        let mut row = |key: &str, got: String| {
            let want = table.want(&format!("bound|{key}"));
            sweep.check(key, "live", format!("{got}|{}", log.take()).as_str(), want);
        };
        let _ = m.reorder_child(&stranger, 0);
        row("reorder stranger", menu_state(&m));
        let _ = m.set_monitor(-1);
        row("set_monitor -1", menu_state(&m));
        let _ = m.set_monitor(3);
        row("set_monitor 3", menu_state(&m));
        let _ = m.set_title(None);
        row("set_title null", menu_state(&m));
        let _ = m.set_accel_path(None);
        row("set_accel_path null", menu_state(&m));
        let _ = m.set_active(u32::MAX as usize);
        row("set_active max", menu_state(&m));
        let e = Menu::new(&stage.environment).unwrap();
        watch(&e.widget(), &PROPS, &log);
        row("empty getters", menu_state(&e));
        let _ = e.shell().select_first(true);
        row("empty select_first", menu_state(&e));
        let _ = e.set_active(0);
        row("empty set_active 0", menu_state(&e));
        let _ = e.shell().deactivate();
        row("empty deactivate", menu_state(&e));
        let f = Menu::new(&stage.environment).unwrap();
        let separator = hex_toolkit::menu::SeparatorMenuItem::new().unwrap();
        separator.widget().show().unwrap();
        f.shell().append(&separator).unwrap();
        f.shell().append(&stage.item("z", &log)).unwrap();
        let _ = f.shell().select_first(true);
        row(
            "select_first skips separator",
            ilabel(f.shell().get_selected_item()),
        );
        row("active skips separator", ilabel(f.get_active()));
        for menu in [&m, &e, &f] {
            menu.widget().destroy();
        }
        sweep.finish();
    });
}

/// Question: GTK selects an item that is not the shell's child, silently; HexTk refuses it
/// (ForeignChild). Kept failing until the intended behaviour is decided.
#[test]
#[ignore = "question: GTK silently selects a foreign item; HexTk refuses with ForeignChild"]
fn menu_shell_selects_a_foreign_item_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let stage = Stage::open();
        let log = Log::default();
        let m = stage.menu(0, &log);
        let stranger = stage.item("s", &log);
        watch_menu(&m, &log);
        log.take();
        let _ = m.shell().select_item(&stranger);
        let got = format!("{}|{}", menu_state(&m), log.take());
        assert_eq!(got.as_str(), table.want("foreign|select stranger"));
        m.widget().destroy();
    });
}

#[test]
fn menu_shell_signals_retire_with_the_menu_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let stage = Stage::open();
        let mut sweep = Sweep::new("menu shell signals");
        type Connect = fn(&MenuShell, Hook) -> HandlerId;
        type Trigger = fn(&Stage, &MenuShell);
        let cases: [(&str, Connect, Trigger); 8] = [
            (
                "deactivate",
                |s, h| s.connect_deactivate(move |_| h()),
                |_, s| drop(s.deactivate()),
            ),
            (
                "cancel",
                |s, h| s.connect_cancel(move |_| h()),
                |_, s| drop(s.cancel()),
            ),
            (
                "selection-done",
                |s, h| s.connect_selection_done(move |_| h()),
                |_, s| s.selection_done(),
            ),
            (
                "insert",
                |s, h| s.connect_insert(move |_| h()),
                |stage, s| drop(s.append(&stage.item("i", &Log::default()))),
            ),
            (
                "move-selected",
                |s, h| {
                    s.connect_move_selected(move |_| {
                        h();
                        false
                    })
                },
                |_, s| drop(s.move_selected(1)),
            ),
            (
                "move-current",
                |s, h| s.connect_move_current(move |_| h()),
                |_, s| drop(s.move_current(MenuDirection::Next)),
            ),
            (
                "activate-current",
                |s, h| s.connect_activate_current(move |_| h()),
                |_, s| drop(s.activate_current(false)),
            ),
            (
                "cycle-focus",
                |s, h| s.connect_cycle_focus(move |_| h()),
                |_, s| drop(s.cycle_focus(WidgetFocusDirection::TabForward)),
            ),
        ];
        let stage = Rc::new(stage);
        for (name, connect, trigger) in cases {
            let menu = stage.menu(1, &Log::default());
            let weak = menu.shell().downgrade();
            let case = SignalCase {
                widget: menu.widget(),
                connect: Box::new({
                    let weak = weak.clone();
                    move |hook| weak.upgrade().map(|shell| connect(&shell, hook))
                }),
                disconnect: Rc::new({
                    let weak = weak.clone();
                    move |id| weak.upgrade().is_some_and(|shell| shell.disconnect(id))
                }),
                trigger: Box::new({
                    let stage = stage.clone();
                    move || {
                        if let Some(shell) = weak.upgrade() {
                            trigger(&stage, &shell);
                        }
                    }
                }),
            };
            check_signal(&mut sweep, &table, name, &case);
            let _ = menu.popdown();
            menu.widget().destroy();
        }
        sweep.finish();
    });
}

const NAVIGATION: &str = include_str!("probes/navigate.out");

/// Keyboard navigation of a popped-up menu (V/probes/gtk-k10/navigate.c): a, b (insensitive),
/// a separator, c and d (hidden).
#[test]
fn popped_menu_keyboard_navigation_skips_and_wraps_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(NAVIGATION, KEY_FIELDS);
        let stage = Stage::open();
        let mut sweep = Sweep::new("menu navigation");
        let log = Log::default();
        let menu = Menu::new(&stage.environment).unwrap();
        // The probe logs only item activation, not select/deselect.
        let item_of = |name: &'static str| {
            let item = MenuItem::new_with_label(name).unwrap();
            item.connect_activate(note(
                &log,
                Box::leak(format!("{name}:activate").into_boxed_str()),
            ));
            item
        };
        for (name, sensitive, visible) in [("a", true, true), ("b", false, true)] {
            let item = item_of(name);
            item.widget().set_name(Some(name)).unwrap();
            item.widget().set_sensitive(sensitive).unwrap();
            item.widget().set_visible(visible).unwrap();
            menu.shell().append(&item).unwrap();
        }
        let separator = hex_toolkit::menu::SeparatorMenuItem::new().unwrap();
        separator.widget().set_name(Some("sep")).unwrap();
        separator.widget().show().unwrap();
        menu.shell().append(&separator).unwrap();
        for (name, visible) in [("c", true), ("d", false)] {
            let item = item_of(name);
            item.widget().set_name(Some(name)).unwrap();
            item.widget().set_visible(visible).unwrap();
            menu.shell().append(&item).unwrap();
        }
        if let Some(toplevel) = menu.toplevel() {
            bind_text_services(&toplevel.widget());
        }
        let shell = menu.shell();
        shell.connect_deactivate(note(&log, "deactivate"));
        shell.connect_selection_done(note(&log, "selection-done"));
        shell.connect_cancel(note(&log, "cancel"));
        menu.popup_at_widget(
            &stage.anchor.widget(),
            GdkGravity::SouthWest,
            GdkGravity::NorthWest,
        )
        .unwrap();
        assert!(stage.scene.settle_until(|| menu.widget().get_mapped()));
        log.take();
        let selected = |shell: &MenuShell| {
            shell.get_selected_item().map_or_else(
                || "null".to_owned(),
                |item| item.widget().get_name().to_string(),
            )
        };
        let mut row = |step: &str, value: String| {
            let want = table.want(&format!("nav|{step}"));
            sweep.check(
                step,
                "popped",
                format!("{value}|{}", log.take()).as_str(),
                want,
            );
        };
        let _ = shell.select_first(true);
        row("select_first sensitive", selected(&shell));
        let _ = shell.move_current(MenuDirection::Next);
        row("next", selected(&shell));
        let _ = shell.move_current(MenuDirection::Next);
        row("next wraps", selected(&shell));
        let _ = shell.move_current(MenuDirection::Previous);
        row("prev wraps", selected(&shell));
        let _ = shell.move_current(MenuDirection::Previous);
        row("prev", selected(&shell));
        let moved = shell.move_selected(1).unwrap_or(false);
        row(
            "move-selected +1",
            format!("{} {}", selected(&shell), u32::from(moved)),
        );
        let moved = shell.move_selected(-1).unwrap_or(false);
        row(
            "move-selected -1",
            format!("{} {}", selected(&shell), u32::from(moved)),
        );
        let _ = shell.deselect();
        row("deselect", selected(&shell));
        let _ = shell.select_first(false);
        row("select_first any", selected(&shell));
        let _ = shell.move_current(MenuDirection::Next);
        row("next from first", selected(&shell));
        let _ = shell.activate_current(false);
        row(
            "activate-current",
            format!(
                "{} vis={}",
                selected(&shell),
                b01(menu.widget().is_visible())
            ),
        );
        let _ = menu.popdown();
        menu.widget().destroy();
        sweep.finish();
    });
}
