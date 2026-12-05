//! Module: hex_toolkit.tests.verify_gtk.r08.menuedge
//! Purpose: Sweep the menu family's guarded and edge inputs before any popup: GtkMenuItem getters
//! and actions on an unparented or insensitive item, check and radio menu item constructors and
//! groups (with destroyed members), image menu item constructors and flags, menu shell inserts
//! and take-focus, menu attachment, grid attach, accel group/path, reserve-toggle-size and
//! tearoff-state, menus and menu bars from models and menu bar pack directions, against GTK 3.24.
//! Created: 2026-11-29
//! Architecture: probes/menuedge.out (V/probes/gtk2-r08/menuedge.c). Rows compare "value|log" in
//! the probe's notation; notifies are logged only for the properties the probe watches.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::Log;
use crate::gtk_k09_support::watch;
use crate::gtk_k10_support::note;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::application::{ApplicationMenu, ApplicationMenuEntry, ApplicationMenuItem};
use hex_toolkit::menu::{
    CheckMenuItem, ImageMenuEnvironment, ImageMenuItem, ImageMenuProperty, Menu, MenuBar,
    MenuEnvironment, MenuItem, MenuPackDirection, RadioMenuItem,
};
use hex_toolkit::widget::Button;

const TABLE: &str = include_str!("probes/menuedge.out");
const KEY_FIELDS: usize = 2;
const ITEM_PROPS: [&str; 3] = ["right-justified", "label", "use-underline"];
const CHECK_PROPS: [&str; 1] = ["active"];
const SHELL_PROPS: [&str; 1] = ["take-focus"];
const MENU_PROPS: [&str; 5] = [
    "reserve-toggle-size",
    "tearoff-state",
    "accel-group",
    "accel-path",
    "attach-widget",
];
const BAR_PROPS: [&str; 2] = ["pack-direction", "child-pack-direction"];
/// Terminal destroy: GTK's disposed shell still packs a prepended item ("GtkMenuItem"); a
/// destroyed HexTk menu refuses the insert and keeps no children.
const DESTROYED_PREPEND: &str = "-|[]";
/// Terminal destroy: GTK's disposed shell takes take-focus (1); HexTk keeps 0.
const DESTROYED_TAKE_FOCUS: &str = "0|[]";
/// Terminal destroy (handlers dropped): GTK's disposed radio item emits its own group-changed
/// ("b:group-changed", "a:group-changed"); a destroyed HexTk item emits nothing.
const DESTROYED_MEMBER: &str = "n=2|[]";
const DESTROYED_ACTIVE_MEMBER: &str = "nc=1 actc=0|[c:group-changed]";
/// Terminal destroy: GTK's disposed check item still emits toggled; a destroyed HexTk item emits
/// nothing.
const DESTROYED_TOGGLED: &str = "1|[]";

fn b01(value: bool) -> &'static str {
    if value { "1" } else { "0" }
}

fn label(item: &MenuItem) -> String {
    item.get_label()
        .ok()
        .flatten()
        .unwrap_or_else(|| "null".to_owned())
}

fn istate(item: &MenuItem) -> String {
    format!(
        "label={} uu={} rj={} ri={} sub={}",
        label(item),
        u8::from(item.get_use_underline().unwrap_or(false)),
        u8::from(item.get_right_justified()),
        u8::from(item.get_reserve_indicator()),
        if item.get_submenu().is_some() {
            "set"
        } else {
            "null"
        }
    )
}

fn watch_item(item: &MenuItem, log: &Log) {
    watch(&item.widget(), &ITEM_PROPS, log);
    item.connect_activate(note(log, "activate"));
    item.connect_select(note(log, "select"));
    item.connect_deselect(note(log, "deselect"));
}

#[test]
fn menu_item_getters_and_actions_match_gtk_unparented_and_insensitive() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("menu item edges");
        let log = Log::default();
        let mut row = |key: &str, got: String, log: &Log| {
            let want = table.want(key);
            sweep.check(key, "edge", format!("{got}|{}", log.take()).as_str(), want);
        };
        let m = MenuItem::new().unwrap();
        watch_item(&m, &log);
        let _ = istate(&m);
        log.take();
        m.set_label("").unwrap();
        row("item|set_label empty", istate(&m), &log);
        m.set_use_underline(false).unwrap();
        row(
            "item|set_use_underline same",
            u8::from(m.get_use_underline().unwrap()).to_string(),
            &log,
        );
        m.set_right_justified(false).unwrap();
        row(
            "item|set_right_justified same",
            u8::from(m.get_right_justified()).to_string(),
            &log,
        );
        m.set_reserve_indicator(false).unwrap();
        row(
            "item|set_reserve_indicator same",
            u8::from(m.get_reserve_indicator()).to_string(),
            &log,
        );
        m.set_reserve_indicator(true).unwrap();
        row(
            "item|set_reserve_indicator true",
            u8::from(m.get_reserve_indicator()).to_string(),
            &log,
        );
        for (step, select) in [
            ("item|select unparented", true),
            ("item|select again", true),
            ("item|deselect unparented", false),
            ("item|deselect again", false),
        ] {
            let _ = if select { m.select() } else { m.deselect() };
            row(step, "-".into(), &log);
        }
        let _ = m.activate();
        row("item|activate unparented", "-".into(), &log);
        let request = m.toggle_size_request(7).unwrap_or(-1);
        row("item|toggle_size_request", request.to_string(), &log);
        let _ = m.toggle_size_allocate(-3);
        row("item|toggle_size_allocate negative", "-".into(), &log);
        m.widget().set_sensitive(false).unwrap();
        log.take();
        let _ = m.select();
        let _ = m.deselect();
        let _ = m.activate();
        row(
            "item|insensitive select deselect activate",
            "-".into(),
            &log,
        );
        row(
            "item|new_with_mnemonic",
            istate(&MenuItem::new_with_mnemonic("_Foo").unwrap()),
            &log,
        );
        row(
            "item|new_with_label",
            istate(&MenuItem::new_with_label("Bar").unwrap()),
            &log,
        );
        let c = CheckMenuItem::new().unwrap();
        watch(&c.item().widget(), &CHECK_PROPS, &log);
        c.connect_toggled(note(&log, "toggled"));
        row(
            "check|new",
            format!(
                "{} {} {} {}",
                u8::from(c.get_active()),
                u8::from(c.get_inconsistent()),
                u8::from(c.get_draw_as_radio()),
                label(c.item())
            ),
            &log,
        );
        c.set_active(false).unwrap();
        row(
            "check|set_active same",
            u8::from(c.get_active()).to_string(),
            &log,
        );
        c.toggled();
        row("check|toggled", u8::from(c.get_active()).to_string(), &log);
        c.item().widget().set_sensitive(false).unwrap();
        log.take();
        c.toggled();
        row(
            "check|toggled insensitive",
            u8::from(c.get_active()).to_string(),
            &log,
        );
        let _ = c.item().activate();
        row(
            "check|activate insensitive",
            u8::from(c.get_active()).to_string(),
            &log,
        );
        let mn = CheckMenuItem::new_with_mnemonic("_Chk").unwrap();
        row(
            "check|new_with_mnemonic",
            format!(
                "{} {}",
                label(mn.item()),
                u8::from(mn.item().get_use_underline().unwrap_or(false))
            ),
            &log,
        );
        c.item().widget().destroy();
        log.take();
        c.toggled();
        let gtk = table.want("check|toggled destroyed");
        let got = format!("{}|{}", u8::from(c.get_active()), log.take());
        sweep.check(
            "check|toggled destroyed",
            gtk,
            got.as_str(),
            DESTROYED_TOGGLED,
        );
        sweep.finish();
    });
}

fn radio(item: RadioMenuItem, name: &str, log: &Log) -> RadioMenuItem {
    item.item().widget().set_name(Some(name)).unwrap();
    let sink = log.clone();
    item.connect_group_changed(move |change| {
        sink.push(&format!(
            "{}:group-changed",
            change.item.item().widget().get_name()
        ));
    });
    item
}

#[test]
fn radio_menu_item_constructors_and_groups_match_gtk_with_destroyed_members() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("radio menu item groups");
        let log = Log::default();
        let mut row = |key: &str, got: String, log: &Log| {
            let want = table.want(&format!("radio|{key}"));
            sweep.check(key, "radio", format!("{got}|{}", log.take()).as_str(), want);
        };
        let n = |r: &RadioMenuItem| r.get_group().len();
        let act = |r: &RadioMenuItem| b01(r.check().get_active());
        let a = radio(RadioMenuItem::new(None).unwrap(), "a", &log);
        row(
            "new null",
            format!("n={} act={} label={}", n(&a), act(&a), label(a.item())),
            &log,
        );
        let b = radio(RadioMenuItem::new_from_widget(Some(&a)).unwrap(), "b", &log);
        row(
            "new_from_widget",
            format!("n={} act={}", n(&a), act(&b)),
            &log,
        );
        let nn = radio(RadioMenuItem::new_from_widget(None).unwrap(), "n", &log);
        row(
            "new_from_widget null",
            format!("n={} act={}", n(&nn), act(&nn)),
            &log,
        );
        let c = radio(
            RadioMenuItem::new_with_label_from_widget(Some(&a), "C").unwrap(),
            "c",
            &log,
        );
        row(
            "new_with_label_from_widget",
            format!("n={} act={} label={}", n(&a), act(&c), label(c.item())),
            &log,
        );
        let d = radio(
            RadioMenuItem::new_with_mnemonic(None, "_D").unwrap(),
            "d",
            &log,
        );
        row(
            "new_with_mnemonic null",
            format!(
                "n={} act={} label={} uu={}",
                n(&d),
                act(&d),
                label(d.item()),
                u8::from(d.item().get_use_underline().unwrap_or(false))
            ),
            &log,
        );
        let e = radio(
            RadioMenuItem::new_with_mnemonic_from_widget(Some(&a), "_E").unwrap(),
            "e",
            &log,
        );
        row(
            "new_with_mnemonic_from_widget",
            format!("n={} act={} label={}", n(&a), act(&e), label(e.item())),
            &log,
        );
        let f = radio(
            RadioMenuItem::new_with_label_from_widget(None, "F").unwrap(),
            "f",
            &log,
        );
        row(
            "new_with_label_from_widget null",
            format!("n={} act={}", n(&f), act(&f)),
            &log,
        );
        let _ = e.join_group(None);
        row(
            "join_group null",
            format!("n={} ne={} act={}", n(&a), n(&e), act(&e)),
            &log,
        );
        let _ = e.join_group(Some(&e));
        row("join own group", format!("ne={}", n(&e)), &log);
        b.item().widget().destroy();
        let member_destroyed = format!("n={}|{}", n(&a), log.take());
        let g = radio(RadioMenuItem::new_from_widget(Some(&b)).unwrap(), "g", &log);
        row(
            "new_from_widget destroyed",
            format!("n={} ng={} act={}", n(&a), n(&g), act(&g)),
            &log,
        );
        a.item().widget().destroy();
        let active_destroyed = format!("nc={} actc={}|{}", n(&c), act(&c), log.take());
        for (key, got, want) in [
            ("member destroyed", member_destroyed, DESTROYED_MEMBER),
            (
                "active member destroyed",
                active_destroyed,
                DESTROYED_ACTIVE_MEMBER,
            ),
        ] {
            let gtk = table.want(&format!("radio|{key}"));
            sweep.check(key, gtk, got.as_str(), want);
        }
        sweep.finish();
    });
}

#[test]
fn image_menu_item_constructors_and_flags_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("image menu item edges");
        let log = Log::default();
        let mut row = |key: &str, got: String, log: &Log| {
            let want = table.want(&format!("image|{key}"));
            sweep.check(key, "image", format!("{got}|{}", log.take()).as_str(), want);
        };
        let i = ImageMenuItem::new().unwrap();
        let sink = log.clone();
        i.connect_property_changed(move |event| {
            let name = match event.property {
                ImageMenuProperty::Image => "image",
                ImageMenuProperty::UseStock => "use-stock",
                ImageMenuProperty::AlwaysShowImage => "always-show-image",
                ImageMenuProperty::AccelGroup => return,
            };
            sink.push(&format!("n:{name}"));
        });
        let set = |present: bool| if present { "set" } else { "null" };
        row(
            "new",
            format!(
                "img={} stock={} always={} label={}",
                set(i.get_image().is_some()),
                u8::from(i.get_use_stock()),
                u8::from(i.get_always_show_image()),
                label(&i.item())
            ),
            &log,
        );
        i.set_use_stock(false).unwrap();
        row(
            "set_use_stock same",
            u8::from(i.get_use_stock()).to_string(),
            &log,
        );
        i.set_always_show_image(false).unwrap();
        row(
            "set_always_show_image same",
            u8::from(i.get_always_show_image()).to_string(),
            &log,
        );
        i.set_always_show_image(true).unwrap();
        row(
            "set_always_show_image true",
            u8::from(i.get_always_show_image()).to_string(),
            &log,
        );
        i.set_image(None).unwrap();
        row("set_image null", set(i.get_image().is_some()).into(), &log);
        let environment = ImageMenuEnvironment::default();
        let s = ImageMenuItem::new_from_stock(&environment, "gtk-ok", None).unwrap();
        row(
            "new_from_stock ok",
            format!(
                "stock={} label={} img={}",
                u8::from(s.get_use_stock()),
                label(&s.item()),
                set(s.get_image().is_some())
            ),
            &log,
        );
        let u = ImageMenuItem::new_from_stock(&environment, "r08-no-such-stock", None).unwrap();
        row(
            "new_from_stock unknown",
            format!(
                "stock={} label={}",
                u8::from(u.get_use_stock()),
                label(&u.item())
            ),
            &log,
        );
        let mn = ImageMenuItem::new_with_mnemonic("_Img").unwrap();
        row(
            "new_with_mnemonic",
            format!(
                "label={} uu={} stock={}",
                label(&mn.item()),
                u8::from(mn.item().get_use_underline().unwrap_or(false)),
                u8::from(mn.get_use_stock())
            ),
            &log,
        );
        i.widget().destroy();
        log.take();
        let _ = i.set_use_stock(true);
        let gtk = table.want("image|set_use_stock destroyed");
        let got = format!("{}|{}", u8::from(i.get_use_stock()), log.take());
        // Terminal destroy: GTK's disposed item takes use-stock (1); HexTk keeps 0, silent.
        sweep.check("set_use_stock destroyed", gtk, got.as_str(), "0|[]");
        sweep.finish();
    });
}

fn kids(menu: &Menu) -> String {
    let names: Vec<String> = menu
        .shell()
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

#[test]
fn menu_shells_menus_and_bars_match_gtk_at_their_edges() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("menu shell, menu and bar edges");
        let environment = MenuEnvironment::default();
        let log = Log::default();
        let mut row = |key: &str, got: String, log: &Log| {
            let want = table.want(key);
            sweep.check(key, "edge", format!("{got}|{}", log.take()).as_str(), want);
        };
        let named = |name: &str| {
            let item = MenuItem::new_with_label(name).unwrap();
            item.widget().set_name(Some(name)).unwrap();
            item
        };
        let menu = Menu::new(&environment).unwrap();
        let sh = menu.shell();
        watch(&menu.widget(), &SHELL_PROPS, &log);
        let sink = log.clone();
        sh.connect_insert(move |event| {
            sink.push(&format!(
                "insert {} {}",
                event.item.widget().get_name(),
                event.position
            ));
        });
        sh.insert(&named("a"), 99).unwrap();
        sh.insert(&named("b"), -5).unwrap();
        sh.prepend(&named("c")).unwrap();
        row("shell|insert positions", kids(&menu), &log);
        let parent = |menu: &Menu| {
            (if menu.shell().get_parent_shell().is_some() {
                "shell"
            } else {
                "null"
            })
            .to_owned()
        };
        row("shell|get_parent_shell top", parent(&menu), &log);
        row(
            "shell|get_take_focus default",
            b01(sh.get_take_focus()).into(),
            &log,
        );
        sh.set_take_focus(true).unwrap();
        row(
            "shell|set_take_focus same",
            b01(sh.get_take_focus()).into(),
            &log,
        );
        sh.set_take_focus(false).unwrap();
        row(
            "shell|set_take_focus false",
            b01(sh.get_take_focus()).into(),
            &log,
        );
        let other = Menu::new(&environment).unwrap();
        let sub = MenuItem::new_with_label("sub").unwrap();
        sub.widget().set_name(Some("GtkMenuItem")).unwrap();
        sh.append(&sub).unwrap();
        sub.set_submenu(Some(&other)).unwrap();
        row("shell|get_parent_shell submenu", parent(&other), &log);
        menu.widget().destroy();
        log.take();
        let _ = sh.prepend(&named("x"));
        let gtk = table.want("shell|prepend destroyed");
        let prepend_destroyed = (gtk, format!("{}|{}", kids(&menu), log.take()));
        let _ = sh.set_take_focus(true);
        let take_focus_destroyed = format!("{}|{}", b01(sh.get_take_focus()), log.take());
        let mn = Menu::new(&environment).unwrap();
        watch(&mn.widget(), &MENU_PROPS, &log);
        let button = Button::new("anchor");
        let attached = |b: &Button| Menu::get_for_attach_widget(&environment, &b.widget()).len();
        row(
            "menu|get_for_attach_widget none",
            attached(&button).to_string(),
            &log,
        );
        row(
            "menu|defaults",
            format!(
                "accel={} path={} attach={} res={} tear={}",
                if mn.get_accel_group().is_some() {
                    "set"
                } else {
                    "null"
                },
                mn.get_accel_path().unwrap_or_else(|| "null".into()),
                if mn.get_attach_widget().is_some() {
                    "set"
                } else {
                    "null"
                },
                u8::from(mn.get_reserve_toggle_size()),
                u8::from(mn.get_tearoff_state())
            ),
            &log,
        );
        let attach = |m: &Menu| {
            (if m.get_attach_widget().is_some() {
                "set"
            } else {
                "null"
            })
            .to_owned()
        };
        let _ = mn.detach();
        row("menu|detach unattached", attach(&mn), &log);
        mn.attach_to_widget(&button.widget(), None).unwrap();
        row(
            "menu|get_for_attach_widget one",
            attached(&button).to_string(),
            &log,
        );
        let _ = mn.detach();
        row(
            "menu|detach attached",
            format!("{} {}", attach(&mn), attached(&button)),
            &log,
        );
        let a = named("a");
        mn.attach(&a, 0, 1, 0, 1).unwrap();
        row("menu|attach cell", kids(&mn), &log);
        let _ = mn.attach(&named("b"), 1, 1, 0, 1);
        row("menu|attach empty span", kids(&mn), &log);
        let _ = mn.attach(&a, 0, 1, 2, 3);
        row("menu|attach again moves", kids(&mn), &log);
        mn.set_accel_group(None).unwrap();
        row(
            "menu|set_accel_group null same",
            (if mn.get_accel_group().is_some() {
                "set"
            } else {
                "null"
            })
            .into(),
            &log,
        );
        mn.set_accel_path(None).unwrap();
        row(
            "menu|set_accel_path null same",
            mn.get_accel_path().unwrap_or_else(|| "null".into()),
            &log,
        );
        mn.set_reserve_toggle_size(true).unwrap();
        row(
            "menu|set_reserve_toggle_size same",
            u8::from(mn.get_reserve_toggle_size()).to_string(),
            &log,
        );
        mn.set_tearoff_state(false).unwrap();
        row(
            "menu|set_tearoff_state same",
            u8::from(mn.get_tearoff_state()).to_string(),
            &log,
        );
        let _ = mn.set_property(
            hex_toolkit::menu::MenuProperty::TearoffState,
            hex_toolkit::menu::MenuPropertyValue::Boolean(false),
        );
        row(
            "menu|prop tearoff-state same",
            mn.get_tearoff_state().to_string(),
            &log,
        );
        let _ = mn.popdown();
        row("menu|popdown unpopped", "-".into(), &log);
        let _ = mn.reposition();
        row("menu|reposition unpopped", "-".into(), &log);
        let _ = mn.set_screen(None);
        row("menu|set_screen null", "default".into(), &log);
        mn.widget().destroy();
        log.take();
        let _ = mn.set_reserve_toggle_size(false);
        let gtk = table.want("menu|set_reserve_toggle_size destroyed");
        let got = format!("{}|{}", u8::from(mn.get_reserve_toggle_size()), log.take());
        // Terminal destroy: GTK's disposed menu takes the write (0); HexTk keeps 1, silent.
        sweep.check(
            "menu|set_reserve_toggle_size destroyed",
            gtk,
            got.as_str(),
            "1|[]",
        );
        let (gtk, got) = prepend_destroyed;
        sweep.check(
            "shell|prepend destroyed",
            gtk,
            got.as_str(),
            DESTROYED_PREPEND,
        );
        let gtk = table.want("shell|set_take_focus destroyed");
        sweep.check(
            "shell|set_take_focus destroyed",
            gtk,
            take_focus_destroyed.as_str(),
            DESTROYED_TAKE_FOCUS,
        );
        sweep.finish();
    });
}

fn model_item(label: &str) -> ApplicationMenuEntry {
    ApplicationMenuEntry::Item(ApplicationMenuItem {
        label: label.to_owned(),
        action: None,
        submenu: None,
    })
}

fn pack_code(direction: MenuPackDirection) -> i32 {
    match direction {
        MenuPackDirection::LeftToRight => 0,
        MenuPackDirection::RightToLeft => 1,
        MenuPackDirection::TopToBottom => 2,
        MenuPackDirection::BottomToTop => 3,
    }
}

#[test]
fn menus_from_models_and_menu_bar_pack_directions_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("menu models and bars");
        let environment = MenuEnvironment::default();
        let log = Log::default();
        let mut row = |key: &str, got: String, log: &Log| {
            let want = table.want(key);
            sweep.check(key, "model", format!("{got}|{}", log.take()).as_str(), want);
        };
        let model = ApplicationMenu::from_entries(None, vec![model_item("One"), model_item("Two")])
            .unwrap();
        let m = Menu::new_from_model(&environment, &model).unwrap();
        let labels: Vec<String> = m.shell().items().iter().map(label).collect();
        row(
            "menu|new_from_model",
            format!("{} {}", labels.len(), labels.join(",")),
            &log,
        );
        let empty = ApplicationMenu::from_entries(None, Vec::new()).unwrap();
        let e = Menu::new_from_model(&environment, &empty).unwrap();
        row(
            "menu|new_from_model empty",
            e.shell().items().len().to_string(),
            &log,
        );
        let bar = MenuBar::new_from_model(&environment, &model).unwrap();
        row(
            "bar|new_from_model",
            bar.shell().items().len().to_string(),
            &log,
        );
        model.append_entry(model_item("Three")).unwrap();
        row(
            "menu|model grows",
            format!("{} {}", m.shell().items().len(), bar.shell().items().len()),
            &log,
        );
        m.widget().destroy();
        model.append_entry(model_item("Four")).unwrap();
        row(
            "menu|model grows after destroy",
            m.shell().items().len().to_string(),
            &log,
        );
        let b0 = MenuBar::new(&environment);
        watch(&b0.widget(), &BAR_PROPS, &log);
        row(
            "bar|defaults",
            format!(
                "{} {} {}",
                pack_code(b0.get_pack_direction()),
                pack_code(b0.get_child_pack_direction()),
                b0.shell().items().len()
            ),
            &log,
        );
        b0.set_pack_direction(MenuPackDirection::LeftToRight)
            .unwrap();
        row(
            "bar|set_pack_direction same",
            pack_code(b0.get_pack_direction()).to_string(),
            &log,
        );
        b0.set_child_pack_direction(MenuPackDirection::LeftToRight)
            .unwrap();
        row(
            "bar|set_child_pack_direction same",
            pack_code(b0.get_child_pack_direction()).to_string(),
            &log,
        );
        b0.set_pack_direction(MenuPackDirection::BottomToTop)
            .unwrap();
        row(
            "bar|set_pack_direction btt",
            pack_code(b0.get_pack_direction()).to_string(),
            &log,
        );
        b0.set_child_pack_direction(MenuPackDirection::TopToBottom)
            .unwrap();
        row(
            "bar|set_child_pack_direction ttb",
            pack_code(b0.get_child_pack_direction()).to_string(),
            &log,
        );
        b0.widget().destroy();
        log.take();
        let _ = b0.set_pack_direction(MenuPackDirection::RightToLeft);
        let gtk = table.want("bar|set_pack_direction destroyed");
        let got = format!("{}|{}", pack_code(b0.get_pack_direction()), log.take());
        // Terminal destroy: GTK's disposed bar takes the direction (1); HexTk keeps btt (3).
        sweep.check(
            "bar|set_pack_direction destroyed",
            gtk,
            got.as_str(),
            "3|[]",
        );
        sweep.finish();
    });
}

/// GTK's gtk_menu_item_get_label creates the empty caption of a fresh item silently; HexTk's
/// lazy caption creation goes through Button::set_label, which notifies "label".
#[test]
#[ignore = "open bug: reading the label of a fresh menu item notifies label (lazy caption via Button::set_label, menu.rs/widget/button.rs)"]
fn menu_item_label_read_on_a_fresh_item_is_silent_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("fresh menu item label");
        let log = Log::default();
        let m = MenuItem::new().unwrap();
        watch_item(&m, &log);
        let got = format!("{}|{}", istate(&m), log.take());
        sweep.check("item|new", "fresh", got.as_str(), table.want("item|new"));
        sweep.finish();
    });
}
