//! Module: hex_toolkit.tests.verify_gtk.s05.tools
//! Purpose: Sweep the tool button constructors, the toggled, show-menu and create-menu-proxy
//! class methods with handlers (re-entrant show-menu handlers included), rebuild_menu through
//! the tool shell, and the tool palette's adjustments, drag targets, drag source and destination,
//! group positions and drop lookups through their phases, against GTK 3.24.
//! Created: 2026-12-01
//! Architecture: Rows come from probes/tools5.out (V/probes/gtk3-s05/tools5.c). Items live in a
//! toolbar in the phase (destroyed = the item destroyed); class methods are logged by class
//! overrides (C twins: S5* subclasses); GtkToolShell rebuild_menu is reached via a member item.

use crate::fixture::on_scenario_stack;
use crate::gtk_s04_support::{Closer, KEY_FIELDS, Log, Rows};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::gdk_drag::{GdkDragAction, GdkDragActions};
use hex_toolkit::menu::{Menu, MenuEnvironment};
use hex_toolkit::tool_item::{
    MenuToolButton, RadioToolButton, ToggleToolButton, ToolButton, ToolEnvironment, ToolError,
    ToolItem, ToolItemClass, ToolItemGroup, ToolPalette, ToolPaletteDragTargets, Toolbar,
    ToolbarClass,
};
use hex_toolkit::widget::{Label, WidgetDragDefaults, WidgetState};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/tools5.out");
const SETTLE: Duration = Duration::from_millis(100);

fn text(value: Option<String>) -> String {
    value.unwrap_or_else(|| "null".to_owned())
}

/// A toolbar holding the item in the phase (destroyed destroys the item); the window, if any.
struct Shelf {
    toolbar: Toolbar,
    window: Option<Window>,
}

impl Drop for Shelf {
    fn drop(&mut self) {
        if let Some(window) = self.window.take() {
            window.widget().destroy();
        }
    }
}

fn shelf(scene: &Scene, toolbar: Toolbar, item: &ToolItem, phase: Phase) -> Shelf {
    item.widget().show().unwrap();
    toolbar.insert(item, -1).unwrap();
    if phase == Phase::Unrealized {
        return Shelf {
            toolbar,
            window: None,
        };
    }
    let window = scene.window();
    window
        .set_child(Some(&OwnedWidget::new(toolbar.clone())))
        .unwrap();
    toolbar.widget().show().unwrap();
    window.widget().show().unwrap();
    assert!(
        scene.settle_until(|| toolbar.widget().get_mapped()),
        "toolbar maps"
    );
    // An item without label or icon requests 0x0 in HexTk and is not mapped (a GTK question,
    // not part of these rows); the phase is the toolbar's.
    scene.settle_for(SETTLE);
    match phase {
        Phase::Hidden => toolbar.widget().hide().unwrap(),
        Phase::Destroyed => item.widget().destroy(),
        _ => {}
    }
    Shelf {
        toolbar,
        window: Some(window),
    }
}

fn item_state(
    button: &ToolButton,
    group: Option<usize>,
    active: Option<bool>,
    menu: Option<bool>,
) -> String {
    format!(
        "stock={} label={} group={} active={} menu={}",
        text(button.get_stock_id()),
        text(button.get_label()),
        group.map_or(-1, |n| n as i64),
        active.map_or(-1, i64::from),
        menu.map_or("-", |menu| if menu { "menu" } else { "null" })
    )
}

#[test]
fn tool_button_constructors_keep_their_state_through_every_toolbar_phase_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("tool button constructors");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let env = ToolEnvironment::default();
        for phase in Phase::ALL {
            let p = phase.label();
            let tool = ToolButton::new_from_stock(&env, "gtk-ok").unwrap();
            let s = shelf(&scene, Toolbar::new(&env), tool.item(), phase);
            rows.check(
                "ctor",
                "tool new_from_stock",
                p,
                item_state(&tool, None, None, None),
            );
            drop(s);
            let toggle = ToggleToolButton::new_from_stock(&env, "gtk-ok").unwrap();
            let s = shelf(&scene, Toolbar::new(&env), toggle.item(), phase);
            rows.check(
                "ctor",
                "toggle new_from_stock",
                p,
                item_state(&toggle.tool_button(), None, Some(toggle.get_active()), None),
            );
            drop(s);
            let radio_row = |r: &RadioToolButton| {
                item_state(
                    &r.tool_button(),
                    Some(r.get_group().map_or(0, |group| group.len())),
                    Some(r.toggle().get_active()),
                    None,
                )
            };
            let radio = RadioToolButton::new_from_stock(&env, None, "gtk-ok").unwrap();
            let s = shelf(&scene, Toolbar::new(&env), radio.item(), phase);
            rows.check("ctor", "radio new_from_stock", p, radio_row(&radio));
            drop(s);
            for ctor in ["radio new_from_widget", "radio new_with_stock_from_widget"] {
                let peer = RadioToolButton::new(&env, None).unwrap();
                let radio = if ctor == "radio new_from_widget" {
                    RadioToolButton::new_from_widget(&peer).unwrap()
                } else {
                    RadioToolButton::new_with_stock_from_widget(&peer, "gtk-ok").unwrap()
                };
                let s = shelf(&scene, Toolbar::new(&env), radio.item(), phase);
                if phase != Phase::Destroyed {
                    peer.item().widget().show().unwrap();
                    s.toolbar.insert(peer.item(), -1).unwrap();
                }
                rows.check("ctor", ctor, p, radio_row(&radio));
                drop(s);
            }
            let menu = MenuToolButton::new_from_stock(&env, "gtk-ok").unwrap();
            let s = shelf(&scene, Toolbar::new(&env), menu.item(), phase);
            rows.check(
                "ctor",
                "menu new_from_stock",
                p,
                item_state(
                    &menu.tool_button(),
                    None,
                    None,
                    Some(menu.get_menu().is_some()),
                ),
            );
            drop(s);
        }
        sweep.finish();
    });
}

/// Logs the toggled, show-menu and create-menu-proxy class methods (proxy chains up).
struct Logging(Log);

impl ToolItemClass for Logging {
    fn create_menu_proxy(&self, item: &ToolItem) -> Result<bool, ToolError> {
        self.0.push("class");
        item.create_menu_proxy_default()
    }

    fn toggled(&self, _item: &ToggleToolButton) -> Result<(), ToolError> {
        self.0.push("class");
        Ok(())
    }

    fn show_menu(&self, _item: &MenuToolButton) -> Result<(), ToolError> {
        self.0.push("class");
        Ok(())
    }
}

/// GTK's destroyed toggle item still runs its toggled class method and handlers on a direct
/// emission; terminal destroy refuses it.
const DESTROYED_TOGGLED: &str = "0|[]";
/// GTK's destroyed menu tool button still runs show-menu's class method (and, live in the
/// phase sweep, its handlers); terminal destroy emits nothing.
const DESTROYED_SHOW_MENU: &str = "null|[]";

#[test]
fn toggled_class_method_and_handlers_follow_set_active_and_emissions_in_every_phase_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("toggled");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let env = ToolEnvironment::default();
        let log = Log::default();
        for phase in Phase::ALL {
            let p = phase.label();
            let t = ToggleToolButton::with_class(&env, Rc::new(Logging(log.clone()))).unwrap();
            let s = shelf(&scene, Toolbar::new(&env), t.item(), phase);
            let sink = log.clone();
            t.connect_toggled(move |_| sink.push("handler"));
            log.clear();
            let mut row = |step: &str, got: String| {
                if phase == Phase::Destroyed && step == "emit toggled" {
                    rows.check_named("toggle", p, step, &got, DESTROYED_TOGGLED);
                } else {
                    rows.check("toggle", p, step, got);
                }
            };
            let _ = t.set_active(true);
            row(
                "set_active true",
                format!("{}|{}", u8::from(t.get_active()), log.take()),
            );
            let _ = t.set_active(true);
            row(
                "set_active true again",
                format!("{}|{}", u8::from(t.get_active()), log.take()),
            );
            let _ = t.toggled();
            row(
                "emit toggled",
                format!("{}|{}", u8::from(t.get_active()), log.take()),
            );
            let _ = t.set_active(false);
            row(
                "set_active false",
                format!("{}|{}", u8::from(t.get_active()), log.take()),
            );
            drop(s);
        }
        sweep.finish();
    });
}

fn menu_state(b: &MenuToolButton) -> &'static str {
    if b.get_menu().is_some() {
        "menu"
    } else {
        "null"
    }
}

#[test]
fn show_menu_class_method_handlers_and_reentrant_handlers_follow_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("show-menu");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let env = ToolEnvironment::default();
        let menus = MenuEnvironment::default();
        let log = Log::default();
        let make =
            || MenuToolButton::with_class(&env, None, None, Rc::new(Logging(log.clone()))).unwrap();
        for phase in Phase::ALL {
            let p = phase.label();
            let b = make();
            let s = shelf(&scene, Toolbar::new(&env), b.item(), phase);
            let sink = log.clone();
            b.connect_show_menu(move |_| sink.push("handler"));
            log.clear();
            let _ = b.show_menu();
            let got = format!("{}|{}", menu_state(&b), log.take());
            if phase == Phase::Destroyed {
                rows.check_named("showmenu", p, "emit", &got, DESTROYED_SHOW_MENU);
            } else {
                rows.check("showmenu", p, "emit", got);
            }
            drop(s);
        }
        let b = make();
        let s = shelf(&scene, Toolbar::new(&env), b.item(), Phase::Mapped);
        let emit = |rows: &mut Rows, step: &str| {
            let _ = b.show_menu();
            let got = format!("{}|{}", menu_state(&b), log.take());
            if step == "after destroy" {
                rows.check_named("showmenu", "reentrant", step, &got, DESTROYED_SHOW_MENU);
            } else {
                rows.check("showmenu", "reentrant", step, got);
            }
        };
        log.clear();
        let sink = log.clone();
        let menus_for_handler = menus.clone();
        let set = b.connect_show_menu(move |b| {
            sink.push("set-menu");
            let menu = Menu::new(&menus_for_handler).unwrap();
            b.set_menu(Some(&menu)).unwrap();
        });
        let sink = log.clone();
        let plain = b.connect_show_menu(move |_| sink.push("handler"));
        emit(&mut rows, "set menu in handler");
        b.item().disconnect(set);
        b.item().disconnect(plain);
        let slot: Rc<Cell<Option<hex_toolkit::signal::HandlerId>>> = Rc::default();
        let (sink, own) = (log.clone(), slot.clone());
        let id = b.connect_show_menu(move |b| {
            sink.push("self-off");
            if let Some(id) = own.take() {
                b.item().disconnect(id);
            }
        });
        slot.set(Some(id));
        let sink = log.clone();
        let plain = b.connect_show_menu(move |_| sink.push("handler"));
        emit(&mut rows, "self-off a");
        emit(&mut rows, "self-off b");
        b.item().disconnect(plain);
        let (sink, depth) = (log.clone(), Rc::new(Cell::new(0)));
        let nested = b.connect_show_menu(move |b| {
            sink.push("nested");
            depth.set(depth.get() + 1);
            if depth.get() == 1 {
                let _ = b.show_menu();
            }
        });
        let sink = log.clone();
        let plain = b.connect_show_menu(move |_| sink.push("handler"));
        emit(&mut rows, "nested");
        b.item().disconnect(nested);
        b.item().disconnect(plain);
        let sink = log.clone();
        b.connect_show_menu(move |b| {
            sink.push("destroy");
            b.item().widget().destroy();
        });
        let sink = log.clone();
        b.connect_show_menu(move |_| sink.push("handler"));
        emit(&mut rows, "destroy in handler");
        emit(&mut rows, "after destroy");
        drop(s);
        sweep.finish();
    });
}

/// GTK's destroyed tool button still builds its proxy (handler, class); terminal destroy
/// refuses the create-menu-proxy emission.
const DESTROYED_PROXY: [(&str, &str); 2] =
    [("retrieve", "null null|[]"), ("retrieve again", "null|[]")];

#[test]
fn create_menu_proxy_runs_handlers_then_the_class_method_in_every_phase_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("create-menu-proxy");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let env = ToolEnvironment::default();
        let log = Log::default();
        for phase in Phase::ALL {
            let p = phase.label();
            let b = ToolButton::with_class(&env, None, Some("x"), Rc::new(Logging(log.clone())))
                .unwrap();
            let s = shelf(&scene, Toolbar::new(&env), b.item(), phase);
            let sink = log.clone();
            b.item().connect_create_menu_proxy(move |_| {
                sink.push("handler");
                false
            });
            log.clear();
            let first = b.item().retrieve_proxy_menu_item().ok().flatten();
            let kind = if b
                .item()
                .get_proxy_menu_item("gtk-tool-button-menu-id")
                .is_some()
            {
                "image-menu-item"
            } else {
                "null"
            };
            let got = format!(
                "{} {kind}|{}",
                if first.is_some() { "proxy" } else { "null" },
                log.take()
            );
            let again = b.item().retrieve_proxy_menu_item().ok().flatten();
            let got_again = format!(
                "{}|{}",
                if again.is_some() { "proxy" } else { "null" },
                log.take()
            );
            for (step, value) in [("retrieve", got), ("retrieve again", got_again)] {
                match DESTROYED_PROXY.iter().find(|(s, _)| *s == step) {
                    Some((_, named)) if phase == Phase::Destroyed => {
                        rows.check_named("proxy", p, step, &value, named)
                    }
                    _ => rows.check("proxy", p, step, value),
                }
            }
            drop(s);
        }
        sweep.finish();
    });
}

/// Logs the toolbar's GtkToolShell rebuild_menu and chains to the default.
struct ShellLog(Log);

impl ToolbarClass for ShellLog {
    fn rebuild_menu(&self, toolbar: &Toolbar) -> Result<(), ToolError> {
        self.0.push("rebuild_menu");
        toolbar.rebuild_menu_default()
    }
}

/// GTK's disposed toolbar still runs its shell class method; terminal destroy refuses it.
const DESTROYED_TOOLBAR: &str = "[]";

#[test]
fn rebuild_menu_reaches_the_tool_shell_class_method_only_through_a_live_shell_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("rebuild_menu");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let env = ToolEnvironment::default();
        let log = Log::default();
        for phase in Phase::ALL {
            let p = phase.label();
            let toolbar = Toolbar::with_class(&env, Rc::new(ShellLog(log.clone())));
            let b = ToolButton::new(&env, None, Some("x")).unwrap();
            let s = shelf(&scene, toolbar.clone(), b.item(), phase);
            log.clear();
            let _ = b.item().rebuild_menu();
            rows.check("rebuild", p, "item rebuild_menu", log.take());
            // GtkToolShell's own entry: the shell reached through a live member.
            let member = ToolButton::new(&env, None, Some("m")).unwrap();
            toolbar.insert(member.item(), -1).unwrap();
            log.clear();
            let _ = member.item().rebuild_menu();
            rows.check("rebuild", p, "shell rebuild_menu", log.take());
            drop(s);
        }
        let loose = ToolButton::new(&env, None, Some("x")).unwrap();
        let _ = loose.item().rebuild_menu();
        rows.check("rebuild", "edge", "item without shell", log.take());
        let group = ToolItemGroup::new(Some("G"), &env).unwrap();
        let member = ToolButton::new(&env, None, Some("y")).unwrap();
        group.insert(member.item(), -1).unwrap();
        let _ = member.item().rebuild_menu();
        rows.check("rebuild", "edge", "item in a group", log.take());
        let toolbar = Toolbar::with_class(&env, Rc::new(ShellLog(log.clone())));
        let member = ToolButton::new(&env, None, Some("z")).unwrap();
        toolbar.insert(member.item(), -1).unwrap();
        toolbar.widget().destroy();
        log.clear();
        let _ = member.item().rebuild_menu();
        rows.check_named(
            "rebuild",
            "edge",
            "destroyed toolbar",
            &log.take(),
            DESTROYED_TOOLBAR,
        );
        sweep.finish();
    });
}

struct PaletteScene {
    palette: ToolPalette,
    groups: [ToolItemGroup; 3],
    x: ToolButton,
    dest: Label,
    window: Option<Window>,
}

impl Drop for PaletteScene {
    fn drop(&mut self) {
        if let Some(window) = self.window.take() {
            window.widget().destroy();
        }
    }
}

fn palette_scene(scene: &Scene, env: &ToolEnvironment, phase: Phase) -> PaletteScene {
    let palette = ToolPalette::new().unwrap();
    let groups = ["G1", "G2", "G3"].map(|title| ToolItemGroup::new(Some(title), env).unwrap());
    for (group, name) in groups.iter().zip(["g1", "g2", "g3"]) {
        group.widget().set_name(Some(name)).unwrap();
    }
    let x = ToolButton::new(env, None, Some("x")).unwrap();
    x.item().widget().set_name(Some("x")).unwrap();
    let y = ToolButton::new(env, None, Some("y")).unwrap();
    for (item, group) in [(&x, &groups[0]), (&y, &groups[1])] {
        item.item().widget().show().unwrap();
        group.insert(item.item(), -1).unwrap();
    }
    for group in &groups {
        palette.add_group(group).unwrap();
    }
    let dest = Label::new("dest");
    if phase == Phase::Unrealized {
        return PaletteScene {
            palette,
            groups,
            x,
            dest,
            window: None,
        };
    }
    let window = scene.window();
    window.set_default_size(100, 200).unwrap();
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    column
        .pack_start(OwnedWidget::new(palette.clone()), true, true, 0)
        .unwrap();
    column
        .pack_start(OwnedWidget::new(dest.clone()), false, false, 0)
        .unwrap();
    window
        .set_child(Some(&OwnedWidget::new(column.clone())))
        .unwrap();
    for widget in [palette.widget(), dest.widget().clone(), column.widget()] {
        widget.show().unwrap();
    }
    window.widget().show().unwrap();
    assert!(
        scene.settle_until(|| palette.widget().get_mapped()),
        "palette maps"
    );
    scene.settle_for(SETTLE);
    match phase {
        Phase::Hidden => palette.widget().hide().unwrap(),
        Phase::Destroyed => palette.widget().destroy(),
        _ => {}
    }
    PaletteScene {
        palette,
        groups,
        x,
        dest,
        window: Some(window),
    }
}

fn targets_of(widget: &WidgetState) -> Option<Vec<String>> {
    widget.drag_dest_get_target_list().map(|list| {
        list.to_table()
            .iter()
            .map(|entry| entry.target.name().to_owned())
            .collect()
    })
}

/// GTK's destroyed palette has no scrolled window (NULL adjustments); HexTk's handles keep
/// their adjustments.
const DESTROYED_ADJUSTMENTS: &str = "h=adj v=adj same=1";

#[test]
fn tool_palette_adjustments_drag_targets_and_drop_lookups_follow_every_phase_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("tool palette");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let env = ToolEnvironment::default();
        for phase in Phase::ALL {
            let p = phase.label();
            let s = palette_scene(&scene, &env, phase);
            let pal = &s.palette;
            let (h, v) = (pal.get_hadjustment(), pal.get_vadjustment());
            let same = pal.get_hadjustment().same_owner(&h) && pal.get_vadjustment().same_owner(&v);
            let got = format!("h=adj v=adj same={}", u8::from(same));
            if phase == Phase::Destroyed {
                rows.check_named("pal", p, "adjustments", &got, DESTROYED_ADJUSTMENTS);
            } else {
                rows.check("pal", p, "adjustments", got);
            }
            let (ti, tg) = (
                ToolPalette::get_drag_target_item(),
                ToolPalette::get_drag_target_group(),
            );
            rows.check(
                "pal",
                p,
                "drag targets",
                format!(
                    "{} {} {} {} {} {}",
                    ti.mime_type,
                    u8::from(ti.same_application),
                    ti.info,
                    tg.mime_type,
                    u8::from(tg.same_application),
                    tg.info
                ),
            );
            let _ = pal.set_drag_source(ToolPaletteDragTargets::ITEMS);
            let source = s.x.button().widget().drag_source_get_target_list();
            rows.check(
                "pal",
                p,
                "set_drag_source items",
                if source.is_some() { "source" } else { "null" },
            );
            let copy = GdkDragActions::new([GdkDragAction::Copy]);
            let _ = pal.add_drag_dest(
                s.dest.widget(),
                WidgetDragDefaults::ALL,
                ToolPaletteDragTargets::ITEMS | ToolPaletteDragTargets::GROUPS,
                copy,
            );
            let both = targets_of(s.dest.widget()).unwrap_or_default();
            rows.check(
                "pal",
                p,
                "add_drag_dest both",
                format!(
                    "{} {}",
                    both.len(),
                    both.first().map_or("-", String::as_str)
                ),
            );
            let dest2 = Label::new("dest2");
            let _ = pal.add_drag_dest(
                dest2.widget(),
                WidgetDragDefaults::ALL,
                ToolPaletteDragTargets::default(),
                copy,
            );
            let none = targets_of(dest2.widget());
            rows.check(
                "pal",
                p,
                "add_drag_dest none",
                format!(
                    "{} {}",
                    if none.is_some() { "list" } else { "null" },
                    none.map_or(0, |list| list.len())
                ),
            );
            if phase == Phase::Mapped {
                let g1 = s.groups[0].widget().allocation();
                let at = s.x.item().widget().allocation();
                let pa = pal.widget().allocation();
                let name = |widget: Option<WidgetState>| {
                    widget.map_or_else(|| "null".to_owned(), |w| w.get_name().to_string())
                };
                let group = pal
                    .get_drop_group(g1.x - pa.x + 1, g1.y - pa.y + 1)
                    .ok()
                    .flatten()
                    .map(|g| g.widget());
                rows.check("pal", p, "get_drop_group g1", name(group));
                let item = pal
                    .get_drop_item(at.x - pa.x + 1, at.y - pa.y + 1)
                    .ok()
                    .flatten()
                    .map(|i| i.widget());
                rows.check("pal", p, "get_drop_item x", name(item));
                let item = s.groups[0]
                    .get_drop_item(at.x - g1.x + 1, at.y - g1.y + 1)
                    .ok()
                    .flatten()
                    .map(|i| i.widget());
                rows.check("pal", p, "group get_drop_item x", name(item));
            }
            drop(s);
        }
        sweep.finish();
    });
}

#[test]
fn tool_palette_set_group_position_in_every_phase_matches_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("tool palette group positions");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let env = ToolEnvironment::default();
        for phase in Phase::ALL {
            let p = phase.label();
            let s = palette_scene(&scene, &env, phase);
            let order = |s: &PaletteScene| {
                let mut named: Vec<(usize, String)> = s
                    .groups
                    .iter()
                    .filter_map(|g| {
                        s.palette
                            .get_group_position(g)
                            .map(|at| (at, g.widget().get_name().to_string()))
                    })
                    .collect();
                named.sort();
                named
                    .into_iter()
                    .map(|(_, name)| name)
                    .collect::<Vec<_>>()
                    .join(",")
            };
            let _ = s.palette.set_group_position(&s.groups[2], 0);
            rows.check("pal", p, "set_group_position g3 0", order(&s));
            let _ = s.palette.set_group_position(&s.groups[2], -1);
            rows.check("pal", p, "set_group_position g3 -1", order(&s));
            drop(s);
        }
        sweep.finish();
    });
}

const DRAG_TABLE: &str = include_str!("probes/dragitem5.out");

/// The palette's drag data of item x: a toolkit drag begun from x's button (its drag source
/// target list, set by set_drag_source) and the button's drag-data-get answer.
fn item_drag_data(
    scene: &Scene,
    s: &PaletteScene,
) -> (
    hex_toolkit::selection_data::SelectionData,
    hex_toolkit::widget::WidgetDragContext,
) {
    let source = s.x.button().widget().clone();
    let targets = source
        .drag_source_get_target_list()
        .expect("set_drag_source made the button a source");
    let context = crate::gtk_k02_support::wait(
        scene,
        source.drag_begin_with_coordinates(
            Some(&targets),
            GdkDragActions::new([GdkDragAction::Copy]),
            1,
            None,
            2,
            2,
        ),
    )
    .expect("a drag from the mapped item");
    let target = hex_toolkit::selection_data::SelectionTarget::new(
        ToolPalette::get_drag_target_item().mime_type,
    )
    .unwrap();
    let data = source
        .drag_source_get_data(&context, &target, 0)
        .expect("the palette answers drag-data-get");
    (data, context)
}

/// GTK's finalized palette is no palette any more (critical, NULL); a destroyed HexTk palette
/// resolves no payload either.
const DESTROYED_DRAG_ITEM: &str = "null";

#[test]
fn tool_palette_resolves_the_dragged_item_from_its_drag_data_and_not_after_destroy_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let table = ProbeTable::parse(DRAG_TABLE, 2);
        let mut sweep = Sweep::new("tool palette drag item");
        let env = ToolEnvironment::default();
        for case in ["item", "palette destroyed"] {
            let s = palette_scene(&scene, &env, Phase::Mapped);
            s.palette
                .set_drag_source(ToolPaletteDragTargets::ITEMS)
                .unwrap();
            let (data, context) = item_drag_data(&scene, &s);
            if case == "palette destroyed" {
                s.palette.widget().destroy();
            }
            let item = match s.palette.get_drag_item(&data) {
                Some(hex_toolkit::tool_item::ToolPaletteDragItem::Item(item)) => {
                    item.widget().get_name().to_string()
                }
                Some(_) => "group".to_owned(),
                None => "null".to_owned(),
            };
            let got = format!("{item}|{}", data.target().name());
            let key = format!("drag|{case}");
            let want = table.want(&key).to_owned();
            if case == "palette destroyed" {
                let named = format!("{DESTROYED_DRAG_ITEM}|{}", data.target().name());
                assert_eq!(
                    want, named,
                    "GTK answers no item for a destroyed palette too"
                );
            }
            sweep.check(&key, "probe", got, want);
            let _ = crate::gtk_k02_support::wait(
                &scene,
                hex_toolkit::widget::drag_cancel(context.native()),
            );
            scene.settle_for(Duration::from_millis(300));
            drop(s);
        }
        sweep.finish();
    });
}
