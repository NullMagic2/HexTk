//! Module: hex_toolkit.tests.verify_gtk.s05.menus
//! Purpose: Sweep the menu item constructors, get_label and draw_indicator class methods, the
//! MenuShell class methods behind the public shell calls, the Menu placement and popup members,
//! move-scroll, popped-up and gtk_menu_shell_bind_model through the menu states, against GTK 3.24.
//! Created: 2026-12-01
//! Architecture: Rows come from probes/menus5.out (V/probes/gtk3-s05/menus5.c; the popped tearoff
//! row from find/probes/menusync.out, as menus5 ran it without a popped-up handler). Menu states:
//! new, popped (at a mapped "anchor" button), down, destroyed. Shell class methods are logged on
//! a standalone shell (GTK twin: a GtkMenu subclass, as in k10). Crash and terminal destroy rows
//! are named. Every popup is popped down and settled (k10 grab release).

use crate::fixture::{bind_text_services, on_scenario_stack};
use crate::gtk_k02_support::wait;
use crate::gtk_k10_support::menus;
use crate::gtk_s04_support::{Closer, KEY_FIELDS, Log, Rows};
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::application::{ApplicationMenu, ApplicationMenuEntry, ApplicationMenuHideWhen};
use hex_toolkit::gdk_window::GdkGravity;
use hex_toolkit::geometry::GdkRectangle;
use hex_toolkit::menu::{
    CheckMenuItem, ImageMenuEnvironment, ImageMenuItem, Menu, MenuDirection, MenuEnvironment,
    MenuError, MenuItem, MenuItemClass, MenuNativePopupAnchor, MenuProperty, MenuPropertyValue,
    MenuShell, MenuShellClass,
};
use hex_toolkit::range::RangeAction;
use hex_toolkit::widget::Button;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/menus5.out");
const SYNC_TABLE: &str = include_str!("../find/probes/menusync.out");
const STATES: [&str; 4] = ["new", "popped", "down", "destroyed"];
/// The probe's spin after a popdown; the grab release goes through the worker (k10).
const UNGRAB_SETTLE: Duration = Duration::from_millis(300);
const DRAW_SETTLE: Duration = Duration::from_millis(150);

struct Stage {
    scene: Scene,
    env: MenuEnvironment,
    anchor: Button,
    window: Window,
}

impl Stage {
    fn open() -> (Self, Closer) {
        let scene = Scene::open();
        let closer = Closer::new(&scene);
        let env = menus(&scene);
        let window = scene.window();
        let anchor = Button::new("anchor");
        anchor.widget().show().unwrap();
        window
            .set_child(Some(&OwnedWidget::new(anchor.clone())))
            .unwrap();
        window.widget().show().unwrap();
        assert!(scene.settle_until(|| anchor.widget().get_mapped()));
        (
            Self {
                scene,
                env,
                anchor,
                window,
            },
            closer,
        )
    }

    fn menu(&self) -> Menu {
        let menu = Menu::new(&self.env).unwrap();
        if let Some(toplevel) = menu.toplevel() {
            bind_text_services(&toplevel.widget());
        }
        menu
    }

    fn item(&self, label: &str) -> MenuItem {
        let item = MenuItem::new_with_label(label).unwrap();
        item.widget().set_name(Some(label)).unwrap();
        item.widget().show().unwrap();
        item
    }

    fn menu_of(&self, labels: &[&str]) -> Menu {
        let menu = self.menu();
        for label in labels {
            menu.shell().append(&self.item(label)).unwrap();
        }
        menu
    }

    fn popup(&self, menu: &Menu) {
        menu.popup_at_widget(
            &self.anchor.widget(),
            GdkGravity::SouthWest,
            GdkGravity::NorthWest,
        )
        .unwrap();
        assert!(
            self.scene.settle_until(|| menu.widget().get_mapped()),
            "the menu maps: {:?}",
            menu.shell().take_class_error()
        );
    }

    fn popdown(&self, menu: &Menu) {
        let _ = menu.popdown();
        self.scene.settle_for(UNGRAB_SETTLE);
    }

    fn to_state(&self, menu: &Menu, state: usize) {
        if state >= 1 {
            self.popup(menu);
        }
        if state >= 2 {
            self.popdown(menu);
        }
        if state == 3 {
            menu.widget().destroy();
        }
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        self.window.widget().destroy();
        self.scene.settle_for(UNGRAB_SETTLE);
    }
}

fn selected(shell: &MenuShell) -> String {
    shell.get_selected_item().map_or_else(
        || "null".to_owned(),
        |item| item.widget().get_name().to_string(),
    )
}

fn label_of(item: &MenuItem) -> String {
    item.get_label()
        .ok()
        .flatten()
        .unwrap_or_else(|| "null".to_owned())
}

#[test]
fn menu_item_constructors_keep_their_state_through_every_menu_state_like_gtk() {
    on_scenario_stack(|| {
        let (stage, _closer) = Stage::open();
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("menu item constructors");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let images = ImageMenuEnvironment::default();
        for (state, name) in STATES.iter().enumerate() {
            for ctor in [
                "item new",
                "item new_with_mnemonic",
                "check new_with_mnemonic",
                "image new_from_stock",
                "image new_with_mnemonic",
            ] {
                let (item, check, image) = match ctor {
                    "item new" => (MenuItem::new().unwrap(), None, None),
                    "item new_with_mnemonic" => {
                        (MenuItem::new_with_mnemonic("_Mn").unwrap(), None, None)
                    }
                    "check new_with_mnemonic" => {
                        let check = CheckMenuItem::new_with_mnemonic("_Ck").unwrap();
                        (check.item().clone(), Some(check), None)
                    }
                    "image new_from_stock" => {
                        let image = ImageMenuItem::new_from_stock(&images, "gtk-ok", None).unwrap();
                        (image.item().clone(), None, Some(image))
                    }
                    _ => {
                        let image = ImageMenuItem::new_with_mnemonic("_Im").unwrap();
                        (image.item().clone(), None, Some(image))
                    }
                };
                item.widget().show().unwrap();
                let menu = stage.menu();
                menu.shell().append(&item).unwrap();
                if state >= 1 {
                    stage.popup(&menu);
                }
                if state >= 2 {
                    stage.popdown(&menu);
                }
                if state == 3 {
                    item.widget().destroy();
                }
                let got = format!(
                    "label={} uu={} active={} image={}",
                    label_of(&item).replace("null", ""),
                    u8::from(item.get_use_underline().unwrap_or(false)),
                    check.map_or(-1, |c| i32::from(c.get_active())),
                    image.map_or("-".to_owned(), |i| format!(
                        "{} stock={}",
                        if i.get_image().is_some() {
                            "image"
                        } else {
                            "null"
                        },
                        u8::from(i.get_use_stock())
                    ))
                );
                rows.check("ctor", ctor, name, got);
                if state == 1 {
                    stage.popdown(&menu);
                }
                menu.widget().destroy();
            }
        }
        sweep.finish();
    });
}

struct Base;
impl MenuItemClass for Base {}
impl MenuShellClass for Base {}

/// Logs get_label and draw_indicator and chains up.
struct ItemLog(Log, Rc<Cell<u32>>);

impl MenuItemClass for ItemLog {
    fn get_label(&self, item: &MenuItem) -> Result<Option<String>, MenuError> {
        self.0.push("class:get_label");
        Base.get_label(item)
    }

    fn draw_indicator(
        &self,
        item: &CheckMenuItem,
        bounds: hex_toolkit::geometry::PixelRect,
        metrics: hex_toolkit::WidgetIndicatorMetrics,
    ) -> Result<hex_toolkit::WidgetPaintSnapshot, hex_toolkit::WidgetPaintError> {
        self.1.set(self.1.get() + 1);
        Base.draw_indicator(item, bounds, metrics)
    }
}

const DESTROYED_LABEL: &str = "null|[class:get_label]";

#[test]
fn get_label_class_method_answers_labels_empty_and_childless_items_like_gtk() {
    on_scenario_stack(|| {
        let (_stage, _closer) = Stage::open();
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("item class methods");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let log = Log::default();
        let drawn = Rc::new(Cell::new(0));
        let class = || Rc::new(ItemLog(log.clone(), drawn.clone()));
        let labels = ProbeTable::parse(TABLE, 2);
        let label_row = |rows: &mut Rows, step: &str, item: &MenuItem| {
            let value = item
                .get_label()
                .ok()
                .flatten()
                .unwrap_or_else(|| "null".to_owned());
            let key = format!("label|{step}");
            let mut want = labels.want(&key).to_owned();
            if step == "destroyed" {
                // GTK's disposed item answers "" from its class method; HexTk's destroyed
                // item has released its caption label and answers None (fail-closed read).
                want = DESTROYED_LABEL.to_owned();
            }
            rows.sweep
                .check(&key, "probe", format!("{value}|{}", log.take()), want);
        };
        let i = MenuItem::with_class(Some("x"), false, class()).unwrap();
        log.clear();
        label_row(&mut rows, "labelled", &i);
        i.set_label("").unwrap();
        log.clear();
        label_row(&mut rows, "empty", &i);
        let bare = MenuItem::with_class(None, false, class()).unwrap();
        log.clear();
        label_row(&mut rows, "no child", &bare);
        // A non-label child (probe row "non-label child") has no HexTk twin: MenuItem keeps
        // its caption label and offers no child replacement.
        let _ = labels.want("label|non-label child");
        i.widget().destroy();
        log.clear();
        label_row(&mut rows, "destroyed", &i);
        sweep.finish();
    });
}

/// GTK draws the check indicator through the class draw_indicator on every popped frame.
#[test]
fn draw_indicator_class_method_runs_when_a_popped_menu_draws_like_gtk() {
    on_scenario_stack(|| {
        let (stage, _closer) = Stage::open();
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("draw_indicator");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let log = Log::default();
        let drawn = Rc::new(Cell::new(0));
        let class = || Rc::new(ItemLog(log.clone(), drawn.clone()));
        for (state, name) in STATES.iter().enumerate() {
            let menu = stage.menu();
            let c = CheckMenuItem::with_class(Some("c"), false, class()).unwrap();
            c.item().widget().show().unwrap();
            let h = CheckMenuItem::with_class(Some("h"), false, class()).unwrap();
            menu.shell().append(c.item()).unwrap();
            menu.shell().append(h.item()).unwrap();
            drawn.set(0);
            stage.to_state(&menu, state);
            stage.scene.settle_for(DRAW_SETTLE);
            let painted = |count: u32| if count > 0 { "drawn" } else { "none" };
            rows.check(
                "ind",
                name,
                "visible and hidden items",
                painted(drawn.get()),
            );
            if state == 1 {
                c.set_inconsistent(true).unwrap();
                c.set_draw_as_radio(true).unwrap();
                drawn.set(0);
                menu.widget().queue_draw().unwrap();
                stage.scene.settle_for(DRAW_SETTLE);
                rows.check("ind", name, "inconsistent radio", painted(drawn.get()));
                c.item().widget().set_sensitive(false).unwrap();
                drawn.set(0);
                stage.scene.settle_for(DRAW_SETTLE);
                rows.check("ind", name, "insensitive", painted(drawn.get()));
                stage.popdown(&menu);
            }
            if state < 3 {
                menu.widget().destroy();
            }
        }
        sweep.finish();
    });
}

/// Logs the MenuShell class methods (the probe's S5Shell) and chains up.
struct ShellLog(Log);

impl MenuShellClass for ShellLog {
    fn select_item(&self, shell: &MenuShell, item: &MenuItem) -> Result<(), MenuError> {
        self.0
            .push(format!("class:select_item {}", item.widget().get_name()));
        Base.select_item(shell, item)
    }

    fn deactivate(&self, shell: &MenuShell) -> Result<(), MenuError> {
        self.0.push("class:deactivate");
        Base.deactivate(shell)
    }

    fn cancel(&self, shell: &MenuShell) -> Result<(), MenuError> {
        self.0.push("class:cancel");
        Base.cancel(shell)
    }

    fn selection_done(&self, shell: &MenuShell) {
        self.0.push("class:selection-done");
        Base.selection_done(shell);
    }

    fn move_current(&self, shell: &MenuShell, direction: MenuDirection) -> Result<(), MenuError> {
        let code = match direction {
            MenuDirection::Parent => 0,
            MenuDirection::Child => 1,
            MenuDirection::Next => 2,
            MenuDirection::Previous => 3,
        };
        self.0.push(format!("class:move-current {code}"));
        Base.move_current(shell, direction)
    }

    fn activate_current(&self, shell: &MenuShell, force_hide: bool) -> Result<(), MenuError> {
        self.0
            .push(format!("class:activate-current {}", u8::from(force_hide)));
        Base.activate_current(shell, force_hide)
    }

    fn move_selected(&self, shell: &MenuShell, distance: i32) -> Result<bool, MenuError> {
        self.0.push(format!("class:move-selected {distance}"));
        Base.move_selected(shell, distance)
    }

    fn get_popup_delay(&self, shell: &MenuShell) -> u32 {
        self.0.push("class:get_popup_delay");
        Base.get_popup_delay(shell)
    }
}

#[test]
fn menu_shell_class_methods_follow_the_public_calls_in_every_shell_state_like_gtk() {
    on_scenario_stack(|| {
        let (stage, _closer) = Stage::open();
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("menu shell class methods");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let log = Log::default();
        for (state, name) in ["fresh", "active", "deactivated", "destroyed"]
            .iter()
            .enumerate()
        {
            let shell = MenuShell::with_class(&stage.env, Rc::new(ShellLog(log.clone())));
            let a = stage.item("a");
            let b = stage.item("b");
            let s = stage.item("s");
            b.widget().set_sensitive(false).unwrap();
            let sub = stage.menu_of(&["t"]);
            s.set_submenu(Some(&sub)).unwrap();
            for item in [&a, &b, &s] {
                shell.append(item).unwrap();
            }
            if state >= 1 {
                shell.select_item(&a).unwrap();
            }
            if state >= 2 {
                shell.deactivate().unwrap();
            }
            if state == 3 {
                shell.widget().destroy();
            }
            log.clear();
            let mut row = |call: &str| {
                let got = format!("{}|{}", selected(&shell), log.take());
                if state == 3 && call == "cancel" {
                    // k10 terminal destroy: a destroyed shell emits no cancel (GTK's disposed
                    // menu runs cancel and selection-done).
                    rows.check_named("vf", name, call, &got, "null|[]");
                } else {
                    rows.check("vf", name, call, got);
                }
            };
            let _ = shell.select_item(&a);
            row("select_item a");
            let _ = shell.select_item(&a);
            row("select_item a again");
            let _ = shell.select_item(&b);
            row("select_item insensitive b");
            let _ = shell.select_item(&s);
            stage.scene.settle_for(Duration::from_millis(50));
            row("select_item submenu s");
            let _ = shell.move_selected(0);
            row("move-selected 0");
            let _ = shell.move_selected(99);
            row("move-selected 99");
            let _ = shell.move_current(MenuDirection::Previous);
            row("move-current prev");
            let _ = shell.activate_current(false);
            row("activate-current");
            let _ = shell.deactivate();
            row("deactivate");
            let _ = shell.deactivate();
            row("deactivate inactive");
            let _ = shell.cancel();
            row("cancel");
            shell.selection_done();
            row("selection-done");
            let _ = shell.deselect();
            let _ = shell.activate_current(true);
            row("activate-current no selection");
            shell.widget().destroy();
            sub.widget().destroy();
        }
        sweep.finish();
    });
}

fn monitor_of(menu: &Menu) -> String {
    match menu.property(MenuProperty::Monitor) {
        Ok(MenuPropertyValue::Integer(monitor)) => monitor.to_string(),
        _ => "?".to_owned(),
    }
}

/// GTK crashes on tearoff and popup_at_rect of a destroyed menu and stores its monitor; terminal
/// destroy refuses all three (torn-off 0, unmapped, monitor -1).
const DESTROYED_MENU: [(&str, &str); 3] = [
    ("place_on_monitor 0", "-1|[]"),
    ("set_tearoff_state true", "0|[]"),
    ("popup_at_rect", "0|[]"),
];

#[test]
fn menu_placement_screen_tearoff_and_popup_members_follow_every_menu_state_like_gtk() {
    on_scenario_stack(|| {
        let (stage, _closer) = Stage::open();
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("menu members through states");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let environment = stage.scene.runtime().window_environment();
        let services = environment.native_services().expect("scene services");
        let display = services.displays.get_default_display().expect("display");
        let monitor = display.get_monitor(0).expect("a monitor");
        let default_screen = display.get_default_screen().identity();
        let log = Log::default();
        for (state, name) in STATES.iter().enumerate() {
            let menu = stage.menu_of(&["a", "b", "c"]);
            // Attached to the anchor, as in the probe: HexTk opens an unattached, anchorless
            // menu only through a caller-owned popup binding (no process-default display).
            menu.attach_to_widget(&stage.anchor.widget(), None).unwrap();
            let sink = log.clone();
            menu.connect_popped_up(move |_| sink.push("popped-up"));
            let sink = log.clone();
            menu.widget()
                .connect_notify(Some("tearoff-state"), move |_| sink.push("n:tearoff-state"));
            stage.to_state(&menu, state);
            log.clear();
            let row = |rows: &mut Rows, call: &str, value: String| {
                let got = format!("{value}|{}", log.take());
                match DESTROYED_MENU.iter().find(|(c, _)| *c == call) {
                    Some((_, named)) if state == 3 => {
                        rows.check_named("menu", name, call, &got, named)
                    }
                    _ => rows.check("menu", name, call, got),
                }
            };
            let _ = menu.place_on_monitor(&display, &monitor);
            row(&mut rows, "place_on_monitor 0", monitor_of(&menu));
            // Reset the monitor as before; the edge test checks popups after set_monitor.
            if state != 3 {
                menu.set_monitor(-1).unwrap();
                if state == 1 {
                    stage.popdown(&menu);
                    stage.popup(&menu);
                    log.clear();
                }
            }
            if state == 3 {
                let _ = menu.set_screen(Some(&default_screen));
                row(&mut rows, "set_screen default", "-".to_owned());
                let _ = menu.set_tearoff_state(true);
                row(
                    &mut rows,
                    "set_tearoff_state true",
                    u8::from(menu.get_tearoff_state()).to_string(),
                );
                let _ = menu.reposition();
                row(
                    &mut rows,
                    "reposition",
                    u8::from(menu.widget().get_mapped()).to_string(),
                );
                let anchor = MenuNativePopupAnchor {
                    rect: GdkRectangle {
                        x: 5,
                        y: 5,
                        width: 10,
                        height: 10,
                    },
                    rect_anchor: GdkGravity::South,
                    menu_anchor: GdkGravity::North,
                };
                let _ = menu.popup_at_rect(anchor);
                stage.scene.settle_for(DRAW_SETTLE);
                row(
                    &mut rows,
                    "popup_at_rect",
                    u8::from(menu.widget().get_mapped()).to_string(),
                );
                continue;
            }
            let screen_name = |menu: &Menu| {
                let screen = menu.widget().get_screen(&services.displays).ok().flatten();
                if screen.is_some_and(|s| s.identity() == default_screen) {
                    "default"
                } else {
                    "other"
                }
                .to_owned()
            };
            let _ = menu.set_screen(Some(&default_screen));
            row(&mut rows, "set_screen default", screen_name(&menu));
            let _ = menu.set_screen(None);
            row(&mut rows, "set_screen null", screen_name(&menu));
            if state != 1 {
                let _ = menu.reposition();
                row(
                    &mut rows,
                    "reposition",
                    u8::from(menu.widget().get_mapped()).to_string(),
                );
            } else {
                stage.popdown(&menu);
                log.clear();
            }
            let opened = |rows: &mut Rows, call: &str, result: Result<(), MenuError>| {
                let mapped =
                    result.is_ok() && stage.scene.settle_until(|| menu.widget().get_mapped());
                row(rows, call, u8::from(mapped).to_string());
                stage.popdown(&menu);
                log.clear();
            };
            let anchor = MenuNativePopupAnchor {
                rect: GdkRectangle {
                    x: 5,
                    y: 5,
                    width: 10,
                    height: 10,
                },
                rect_anchor: GdkGravity::South,
                menu_anchor: GdkGravity::North,
            };
            opened(&mut rows, "popup_at_rect", menu.popup_at_rect(anchor));
            opened(
                &mut rows,
                "popup_at_widget static center",
                menu.popup_at_widget(
                    &stage.anchor.widget(),
                    GdkGravity::Static,
                    GdkGravity::Center,
                ),
            );
            menu.widget().destroy();
        }
        sweep.finish();
    });
}

/// Placement, tearoff and popup edges of live menus; the open rows run in the ignored test
/// below.
#[test]
fn menu_monitor_tearoff_and_foreign_anchor_edges_match_gtk() {
    menu_edges(false);
}

/// Synchronous placements (test below): reposition of a popped menu re-places it before it returns
/// and tearing off an anchored menu emits popped-up before the notify.
const OPEN_EDGES: [(&str, &str); 4] = [
    ("popped", "reposition"),
    ("popped", "reposition after dx 7"),
    ("popped", "set_tearoff_state true"),
    ("down", "set_tearoff_state true"),
];

#[test]
fn menu_reposition_and_torn_off_popped_up_follow_gtk() {
    menu_edges(true);
}

fn edge(rows: &mut Rows, open: bool, state: &str, step: &str, got: impl Into<String>) {
    if OPEN_EDGES.contains(&(state, step)) != open {
        return;
    }
    if (state, step) == ("popped", "set_tearoff_state true") {
        let table = ProbeTable::parse(SYNC_TABLE, KEY_FIELDS);
        let mut sync = Rows {
            sweep: &mut *rows.sweep,
            table: &table,
        };
        sync.check("menu", state, step, got);
    } else {
        rows.check("menu", state, step, got);
    }
}

fn menu_edges(open: bool) {
    on_scenario_stack(move || {
        let (stage, _closer) = Stage::open();
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("menu edges");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let environment = stage.scene.runtime().window_environment();
        let services = environment.native_services().expect("scene services");
        let display = services.displays.get_default_display().expect("display");
        let monitor = display.get_monitor(0).expect("a monitor");
        let seat = display.get_default_seat().expect("a seat");
        let pointer = seat.get_pointer();
        let keyboard = seat.get_keyboard();
        let log = Log::default();
        for (state, name) in STATES.iter().enumerate().take(3) {
            let menu = stage.menu_of(&["a", "b", "c"]);
            menu.attach_to_widget(&stage.anchor.widget(), None).unwrap();
            let sink = log.clone();
            menu.connect_popped_up(move |_| sink.push("popped-up"));
            let sink = log.clone();
            menu.widget()
                .connect_notify(Some("tearoff-state"), move |_| sink.push("n:tearoff-state"));
            stage.to_state(&menu, state);
            log.clear();
            let _ = menu.set_tearoff_state(true);
            let torn = matches!(
                menu.property(MenuProperty::TearoffState),
                Ok(MenuPropertyValue::Boolean(true))
            );
            edge(
                &mut rows,
                open,
                name,
                "set_tearoff_state true",
                format!(
                    "{} {}|{}",
                    u8::from(menu.get_tearoff_state()),
                    u8::from(torn),
                    log.take()
                ),
            );
            let _ = menu.set_property(
                MenuProperty::TearoffState,
                MenuPropertyValue::Boolean(false),
            );
            edge(
                &mut rows,
                open,
                name,
                "tearoff-state false",
                format!("{}|{}", u8::from(menu.get_tearoff_state()), log.take()),
            );
            let loose = Button::new("loose");
            let result =
                menu.popup_at_widget(&loose.widget(), GdkGravity::South, GdkGravity::North);
            let mapped = result.is_ok() && stage.scene.settle_until(|| menu.widget().get_mapped());
            edge(
                &mut rows,
                open,
                name,
                "popup_at_widget unrealized anchor",
                format!("{}|{}", u8::from(mapped), log.take()),
            );
            stage.popdown(&menu);
            log.clear();
            if state == 1 {
                stage.popup(&menu);
                log.clear();
            }
            let row = |rows: &mut Rows, call: &str, value: String| {
                edge(rows, open, name, call, format!("{value}|{}", log.take()));
            };
            if state == 1 {
                let _ = menu.reposition();
                row(
                    &mut rows,
                    "reposition",
                    u8::from(menu.widget().get_mapped()).to_string(),
                );
                let origin = |menu: &Menu| {
                    let native = menu.toplevel().and_then(|t| t.widget().get_window());
                    native.map_or(-1, |native| {
                        wait(&stage.scene, native.get_origin()).map_or(-1, |point| point.x as i32)
                    })
                };
                let before = origin(&menu);
                let _ =
                    menu.set_property(MenuProperty::RectAnchorDx, MenuPropertyValue::Integer(7));
                let _ = menu.reposition();
                stage.scene.settle_for(DRAW_SETTLE);
                row(
                    &mut rows,
                    "reposition after dx 7",
                    (origin(&menu) - before).to_string(),
                );
                stage.popdown(&menu);
                log.clear();
            }
            let opened = |rows: &mut Rows, call: &str, result: Result<(), MenuError>| {
                let mapped =
                    result.is_ok() && stage.scene.settle_until(|| menu.widget().get_mapped());
                edge(
                    rows,
                    open,
                    name,
                    call,
                    format!("{}|{}", u8::from(mapped), log.take()),
                );
                stage.popdown(&menu);
                log.clear();
            };
            opened(
                &mut rows,
                "popup_for_device pointer",
                menu.popup_for_device(pointer.as_ref(), None, None, None, 0, 0),
            );
            opened(
                &mut rows,
                "popup_for_device keyboard",
                menu.popup_for_device(keyboard.as_ref(), None, None, None, 0, 0),
            );
            opened(
                &mut rows,
                "popup_for_device null",
                menu.popup_for_device(None, None, None, None, 0, 0),
            );
            opened(
                &mut rows,
                "popup button 0 time 0",
                menu.popup(None, None, None, 0, 0),
            );
            menu.set_monitor(3).unwrap();
            let _ = menu.place_on_monitor(&display, &monitor);
            edge(
                &mut rows,
                open,
                name,
                "place_on_monitor after set_monitor 3",
                format!("{}|{}", monitor_of(&menu), log.take()),
            );
            stage.popup(&menu);
            stage.popdown(&menu);
            menu.widget().destroy();
        }
        sweep.finish();
    });
}

fn scroll_code(action: Option<RangeAction>) -> i32 {
    match action {
        Some(RangeAction::Start) => 14,
        Some(RangeAction::End) => 15,
        Some(RangeAction::PageDown) => 9,
        _ => -1,
    }
}

#[test]
fn move_scroll_handlers_class_method_and_reentrant_handlers_follow_gtk() {
    on_scenario_stack(|| {
        let (stage, _closer) = Stage::open();
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("move-scroll");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let log = Log::default();
        let six = ["a", "b", "c", "d", "e", "f"];
        let emit = |rows: &mut Rows, menu: &Menu, case: &str, step: &str, action: RangeAction| {
            let _ = menu.move_scroll(Some(action));
            let got = format!("{}|{}", selected(&menu.shell()), log.take());
            rows.check("scroll", case, step, got);
        };
        for (state, name) in STATES.iter().enumerate() {
            let menu = stage.menu_of(&six);
            stage.to_state(&menu, state);
            let sink = log.clone();
            menu.connect_move_scroll(move |e| {
                sink.push(format!("scroll {}", scroll_code(e.action)))
            });
            log.clear();
            emit(&mut rows, &menu, name, "end", RangeAction::End);
            emit(&mut rows, &menu, name, "start", RangeAction::Start);
            emit(&mut rows, &menu, name, "page down", RangeAction::PageDown);
            if state == 1 {
                stage.popdown(&menu);
            }
            menu.widget().destroy();
        }
        let menu = stage.menu_of(&six);
        stage.popup(&menu);
        let slot: Rc<Cell<Option<hex_toolkit::signal::HandlerId>>> = Rc::default();
        let (sink, own) = (log.clone(), slot.clone());
        let id = menu.connect_move_scroll(move |e| {
            sink.push("self-off");
            if let Some(id) = own.take() {
                e.menu.disconnect_move_scroll(id);
            }
        });
        slot.set(Some(id));
        let sink = log.clone();
        let plain = menu
            .connect_move_scroll(move |e| sink.push(format!("scroll {}", scroll_code(e.action))));
        log.clear();
        emit(
            &mut rows,
            &menu,
            "reentrant",
            "self-off a",
            RangeAction::End,
        );
        emit(
            &mut rows,
            &menu,
            "reentrant",
            "self-off b",
            RangeAction::Start,
        );
        menu.disconnect_move_scroll(plain);
        let (sink, depth) = (log.clone(), Rc::new(Cell::new(0)));
        let nested = menu.connect_move_scroll(move |e| {
            sink.push(format!("nested {}", scroll_code(e.action)));
            depth.set(depth.get() + 1);
            if depth.get() == 1 {
                let _ = e.menu.move_scroll(Some(RangeAction::Start));
            }
        });
        let sink = log.clone();
        let after = menu.connect_move_scroll_after(move |e| {
            sink.push(format!("scroll {}", scroll_code(e.action)))
        });
        emit(&mut rows, &menu, "reentrant", "nested", RangeAction::End);
        menu.disconnect_move_scroll(nested);
        menu.disconnect_move_scroll(after);
        let sink = log.clone();
        menu.connect_move_scroll(move |e| {
            sink.push("destroy");
            e.menu.widget().destroy();
        });
        let sink = log.clone();
        menu.connect_move_scroll(move |e| sink.push(format!("scroll {}", scroll_code(e.action))));
        emit(
            &mut rows,
            &menu,
            "reentrant",
            "destroy in handler",
            RangeAction::End,
        );
        stage.scene.settle_for(UNGRAB_SETTLE);
        sweep.finish();
    });
}

#[test]
fn move_scroll_after_a_destroying_handler_runs_no_handler_like_gtk() {
    on_scenario_stack(|| {
        let (stage, _closer) = Stage::open();
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("move-scroll after destroy");
        let log = Log::default();
        let menu = stage.menu_of(&["a", "b", "c", "d", "e", "f"]);
        stage.popup(&menu);
        let sink = log.clone();
        menu.connect_move_scroll(move |e| {
            sink.push("destroy");
            e.menu.widget().destroy();
        });
        let _ = menu.move_scroll(Some(RangeAction::End));
        log.clear();
        let _ = menu.move_scroll(Some(RangeAction::Start));
        let got = format!("{}|{}", selected(&menu.shell()), log.take());
        sweep.check(
            "scroll|reentrant|after destroy",
            "probe",
            got,
            table.want("scroll|reentrant|after destroy").to_owned(),
        );
        stage.scene.settle_for(UNGRAB_SETTLE);
        sweep.finish();
    });
}

/// GTK crashes when a popped-up handler destroys the menu and when a destroyed menu pops up;
/// terminal destroy ends the emission at the destroying handler and refuses the popup.
const POP_CRASH_ROWS: [(&str, &str, &str); 2] = [
    ("reentrant", "destroy in handler", "0|[destroy]"),
    ("lifecycle", "after destroy", "0|[]"),
];

#[test]
fn popped_up_handlers_survive_self_disconnect_popdown_and_destroy_like_gtk() {
    on_scenario_stack(|| {
        let (stage, _closer) = Stage::open();
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("popped-up");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let log = Log::default();
        let emit = |rows: &mut Rows, menu: &Menu, case: &str, step: &str| {
            let _ = menu.popup_at_widget(
                &stage.anchor.widget(),
                GdkGravity::SouthWest,
                GdkGravity::NorthWest,
            );
            stage.scene.settle_for(Duration::from_millis(250));
            let got = format!("{}|{}", u8::from(menu.widget().is_visible()), log.take());
            match POP_CRASH_ROWS
                .iter()
                .find(|(c, s, _)| *c == case && *s == step)
            {
                Some((_, _, named)) => {
                    assert_eq!(rows.table.want(&format!("pop|{case}|{step}")), "crash");
                    rows.check_named("pop", case, step, &got, named);
                }
                None => rows.check("pop", case, step, got),
            }
            stage.popdown(menu);
            log.clear();
        };
        let menu = stage.menu_of(&["a", "b", "c"]);
        let slot: Rc<Cell<Option<hex_toolkit::signal::HandlerId>>> = Rc::default();
        let (sink, own) = (log.clone(), slot.clone());
        let id = menu.connect_popped_up(move |e| {
            sink.push("self-off");
            if let Some(id) = own.take() {
                e.menu.disconnect_popped_up(id);
            }
        });
        slot.set(Some(id));
        let sink = log.clone();
        let plain = menu.connect_popped_up(move |_| sink.push("popped-up"));
        emit(&mut rows, &menu, "reentrant", "self-off a");
        emit(&mut rows, &menu, "reentrant", "self-off b");
        menu.disconnect_popped_up(plain);
        let sink = log.clone();
        let down = menu.connect_popped_up(move |e| {
            sink.push("popdown");
            let _ = e.menu.popdown();
        });
        let sink = log.clone();
        let plain = menu.connect_popped_up(move |_| sink.push("popped-up"));
        emit(&mut rows, &menu, "reentrant", "popdown in handler");
        menu.disconnect_popped_up(down);
        menu.disconnect_popped_up(plain);
        menu.widget().destroy();
        let menu = stage.menu_of(&["a", "b", "c"]);
        let sink = log.clone();
        menu.connect_popped_up(move |e| {
            sink.push("destroy");
            e.menu.widget().destroy();
        });
        let sink = log.clone();
        menu.connect_popped_up(move |_| sink.push("popped-up"));
        emit(&mut rows, &menu, "reentrant", "destroy in handler");
        let menu = stage.menu_of(&["a", "b", "c"]);
        menu.widget().destroy();
        let sink = log.clone();
        menu.connect_popped_up(move |_| sink.push("popped-up"));
        emit(&mut rows, &menu, "lifecycle", "after destroy");
        sweep.finish();
    });
}

fn named(label: &str, action: Option<&str>) -> ApplicationMenuEntry {
    ApplicationMenuEntry::NamedAction {
        label: label.to_owned(),
        action: action.unwrap_or("").to_owned(),
        target: None,
        submenu: None,
        hidden_when: ApplicationMenuHideWhen::Never,
    }
}

fn plain(label: &str) -> ApplicationMenuEntry {
    ApplicationMenuEntry::Item(hex_toolkit::application::ApplicationMenuItem {
        label: label.to_owned(),
        action: None,
        submenu: None,
    })
}

/// The probe's model: One (app.one), a section of Two (app.two) and Three, and Sub > Inner.
fn model() -> ApplicationMenu {
    let section =
        ApplicationMenu::from_entries(None, vec![named("Two", Some("app.two")), plain("Three")])
            .unwrap();
    let inner = ApplicationMenu::from_entries(None, vec![plain("Inner")]).unwrap();
    let sub = ApplicationMenuEntry::Item(hex_toolkit::application::ApplicationMenuItem {
        label: "Sub".to_owned(),
        action: None,
        submenu: Some(inner),
    });
    ApplicationMenu::from_entries(
        None,
        vec![
            named("One", Some("app.one")),
            ApplicationMenuEntry::Section {
                label: None,
                model: section,
            },
            sub,
        ],
    )
    .unwrap()
}

fn children(shell: &MenuShell) -> String {
    let parts: Vec<String> = shell
        .items()
        .iter()
        .map(|item| {
            let visible = item.widget().is_visible();
            if item.is_separator_item() {
                return if visible { "sep" } else { "(sep)" }.to_owned();
            }
            format!(
                "{}{}{}",
                label_of(item),
                if item.get_submenu().is_some() {
                    ">"
                } else {
                    ""
                },
                if visible { "" } else { "(hidden)" }
            )
        })
        .collect();
    format!("[{}]", parts.join(","))
}

/// GTK's disposed shell still builds the bound model's items; terminal destroy refuses the
/// bind and keeps the destroyed menu empty.
const DESTROYED_MODEL: &str = "[]";

#[test]
fn bind_model_tracks_items_sections_and_rebinding_in_every_menu_state_like_gtk() {
    on_scenario_stack(|| {
        let (stage, _closer) = Stage::open();
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("bind_model");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        for (state, name) in STATES.iter().enumerate() {
            let menu = stage.menu_of(&["a", "b", "c"]);
            stage.to_state(&menu, state);
            let shell = menu.shell();
            let row = |rows: &mut Rows, step: &str| {
                let got = children(&shell);
                if state == 3 {
                    rows.check_named("model", name, step, &got, DESTROYED_MODEL);
                } else {
                    rows.check("model", name, step, got);
                }
            };
            let m = model();
            let _ = shell.bind_model(Some(&m), None, true);
            row(&mut rows, "bind with separators");
            m.append_entry(plain("Four")).unwrap();
            row(&mut rows, "model append");
            m.remove_entry(0).unwrap();
            row(&mut rows, "model remove first");
            let _ = shell.bind_model(Some(&model()), Some("win"), false);
            row(&mut rows, "rebind without separators");
            let _ = shell.bind_model(None, None, false);
            row(&mut rows, "bind null");
            m.append_entry(plain("Five")).unwrap();
            row(&mut rows, "old model append after unbind");
            if state == 1 {
                stage.popdown(&menu);
            }
            menu.widget().destroy();
        }
        let menu = stage.menu_of(&["a", "b", "c"]);
        let shell = menu.shell();
        let empty = ApplicationMenu::from_entries(None, Vec::new()).unwrap();
        shell.bind_model(Some(&empty), None, true).unwrap();
        rows.check("model", "edge", "empty model", children(&shell));
        let labelled = ApplicationMenu::from_entries(
            None,
            vec![
                ApplicationMenuEntry::Section {
                    label: Some("Label".to_owned()),
                    model: ApplicationMenu::from_entries(None, Vec::new()).unwrap(),
                },
                ApplicationMenuEntry::Section {
                    label: None,
                    model: model(),
                },
            ],
        )
        .unwrap();
        shell.bind_model(Some(&labelled), None, true).unwrap();
        rows.check(
            "model",
            "edge",
            "labelled empty section then section",
            children(&shell),
        );
        menu.widget().destroy();
        sweep.finish();
    });
}
