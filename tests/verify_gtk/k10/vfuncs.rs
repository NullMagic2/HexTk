//! Module: hex_toolkit.tests.verify_gtk.k10.vfuncs
//! Purpose: Prove the class methods of menu items, check items, menu shells, tool items, tool
//! buttons, toolbars and statusbars run where GTK 3.24's signal flags put them relative to
//! ordinary handlers (RUN_FIRST: class first; RUN_LAST: handlers first).
//! Created: 2026-11-23
//! Architecture: Rows come from probes/vfuncs.out (V/probes/gtk-k10/vfuncs.c), whose subclasses
//! log each class method and chain up. Here each class trait implementation logs and chains up
//! through a unit struct that keeps the trait defaults (the k01 subclass chaining rule).

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::Log;
use crate::gtk_k10_support::{KEY_FIELDS, menus};
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::menu::{
    CheckMenuItem, MenuDirection, MenuError, MenuItem, MenuItemClass, MenuShell, MenuShellClass,
};
use hex_toolkit::statusbar::{Statusbar, StatusbarClass, StatusbarError, StatusbarText};
use hex_toolkit::tool_item::{
    ToolButton, ToolEnvironment, ToolError, ToolItem, ToolItemClass, Toolbar, ToolbarClass,
    ToolbarPopupRequest, ToolbarStyle,
};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/vfuncs.out");

struct Base;
impl MenuItemClass for Base {}
impl MenuShellClass for Base {}
impl ToolItemClass for Base {}
impl ToolbarClass for Base {}
impl StatusbarClass for Base {}

struct Logged(Log);

impl MenuItemClass for Logged {
    fn activate(&self, item: &MenuItem) -> Result<(), MenuError> {
        self.0.push("class:activate");
        Base.activate(item)
    }

    fn select(&self, item: &MenuItem) -> Result<(), MenuError> {
        self.0.push("class:select");
        Base.select(item)
    }

    fn deselect(&self, item: &MenuItem) -> Result<(), MenuError> {
        self.0.push("class:deselect");
        Base.deselect(item)
    }

    fn toggle_size_request(&self, item: &MenuItem, initial: i32) -> i32 {
        self.0.push(&format!("class:toggle-size-request {initial}"));
        MenuItemClass::toggle_size_request(&Base, item, initial)
    }

    fn toggle_size_allocate(&self, item: &MenuItem, size: i32) -> Result<(), MenuError> {
        self.0.push(&format!("class:toggle-size-allocate {size}"));
        Base.toggle_size_allocate(item, size)
    }

    fn set_label(&self, item: &MenuItem, label: &str) -> Result<(), MenuError> {
        self.0.push(&format!("class:set_label {label}"));
        Base.set_label(item, label)
    }

    fn get_label(&self, item: &MenuItem) -> Result<Option<String>, MenuError> {
        self.0.push("class:get_label");
        Base.get_label(item)
    }

    fn toggled(&self, item: &CheckMenuItem) {
        self.0.push("class:toggled");
        MenuItemClass::toggled(&Base, item);
    }
}

impl MenuShellClass for Logged {
    fn insert(&self, shell: &MenuShell, item: &MenuItem, position: i32) -> Result<(), MenuError> {
        self.0.push(&format!("class:insert {position}"));
        Base.insert(shell, item, position)
    }

    fn select_item(&self, shell: &MenuShell, item: &MenuItem) -> Result<(), MenuError> {
        self.0.push("class:select_item");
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
        self.0.push(&format!("class:move-current {code}"));
        Base.move_current(shell, direction)
    }

    fn activate_current(&self, shell: &MenuShell, force_hide: bool) -> Result<(), MenuError> {
        self.0
            .push(&format!("class:activate-current {}", u32::from(force_hide)));
        Base.activate_current(shell, force_hide)
    }

    fn move_selected(&self, shell: &MenuShell, distance: i32) -> Result<bool, MenuError> {
        self.0.push(&format!("class:move-selected {distance}"));
        Base.move_selected(shell, distance)
    }
}

impl ToolItemClass for Logged {
    fn create_menu_proxy(&self, item: &ToolItem) -> Result<bool, ToolError> {
        self.0.push("class:create-menu-proxy");
        Base.create_menu_proxy(item)
    }

    fn toolbar_reconfigured(&self, item: &ToolItem) -> Result<(), ToolError> {
        self.0.push("class:toolbar-reconfigured");
        ToolItemClass::toolbar_reconfigured(&Base, item)
    }

    fn clicked(&self, item: &ToolButton) -> Result<(), ToolError> {
        self.0.push("class:clicked");
        Base.clicked(item)
    }
}

impl ToolbarClass for Logged {
    fn style_changed(&self, toolbar: &Toolbar, style: ToolbarStyle) -> Result<(), ToolError> {
        self.0
            .push(&format!("class:style-changed {}", style as i32));
        Base.style_changed(toolbar, style)
    }

    fn orientation_changed(
        &self,
        toolbar: &Toolbar,
        orientation: BoxOrientation,
    ) -> Result<(), ToolError> {
        let code = match orientation {
            BoxOrientation::Horizontal => 0,
            BoxOrientation::Vertical => 1,
        };
        self.0.push(&format!("class:orientation-changed {code}"));
        Base.orientation_changed(toolbar, orientation)
    }

    fn popup_context_menu(&self, request: &ToolbarPopupRequest) -> bool {
        self.0.push(&format!(
            "class:popup-context-menu {} {} {}",
            request.x, request.y, request.button
        ));
        false
    }
}

impl StatusbarClass for Logged {
    fn text_pushed(&self, bar: &Statusbar, event: &StatusbarText) -> Result<(), StatusbarError> {
        let text = event.text.as_deref().unwrap_or("null");
        self.0.push(&format!("class:text-pushed {text}"));
        Base.text_pushed(bar, event)
    }

    fn text_popped(&self, bar: &Statusbar, event: &StatusbarText) -> Result<(), StatusbarError> {
        let text = event.text.as_deref().unwrap_or("null");
        self.0.push(&format!("class:text-popped {text}"));
        Base.text_popped(bar, event)
    }
}

fn handler<T: ?Sized>(log: &Log, name: &'static str) -> impl Fn(&T) + 'static {
    let log = log.clone();
    move |_| log.push(&format!("handler:{name}"))
}

struct Rows {
    table: ProbeTable,
    sweep: Sweep,
    log: Log,
}

impl Rows {
    fn row(&mut self, call: &str, value: &str) {
        let got = format!("{value}|{}", self.log.take());
        let want = self.table.want(&format!("vf|{call}"));
        self.sweep.check(call, "class", got.as_str(), want);
    }
}

fn rows(title: &str, log: &Log) -> Rows {
    Rows {
        table: ProbeTable::parse(TABLE, KEY_FIELDS),
        sweep: Sweep::new(title),
        log: log.clone(),
    }
}

#[test]
fn menu_item_class_methods_run_in_gtk_signal_order() {
    on_scenario_stack(|| {
        let log = Log::default();
        let item =
            CheckMenuItem::with_class(Some("i"), false, Rc::new(Logged(log.clone()))).unwrap();
        let i = item.item();
        i.connect_activate(handler(&log, "activate"));
        i.connect_select(handler(&log, "select"));
        i.connect_deselect(handler(&log, "deselect"));
        i.connect_toggle_size_request(handler(&log, "toggle-size-request"));
        i.connect_toggle_size_allocate(handler(&log, "toggle-size-allocate"));
        item.connect_toggled(handler(&log, "toggled"));
        let mut r = rows("menu item class methods", &log);
        log.take();
        let _ = i.activate();
        r.row("item activate", &u32::from(item.get_active()).to_string());
        let _ = i.select();
        r.row("item select", "-");
        let _ = i.deselect();
        r.row("item deselect", "-");
        let _ = i.toggle_size_request(3);
        r.row("item toggle_size_request", "-");
        let _ = i.toggle_size_allocate(6);
        r.row("item toggle_size_allocate", "-");
        let _ = i.set_label("j");
        r.row("item set_label", "-");
        let label = i.get_label().ok().flatten().unwrap_or_default();
        r.row("item get_label", &label);
        item.toggled();
        r.row("item toggled", "-");
        r.sweep.finish();
    });
}

#[test]
fn menu_shell_class_methods_run_in_gtk_signal_order() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let log = Log::default();
        let shell = MenuShell::with_class(&menus(&scene), Rc::new(Logged(log.clone())));
        shell.connect_insert(handler(&log, "insert"));
        shell.connect_deactivate(handler(&log, "deactivate"));
        shell.connect_cancel(handler(&log, "cancel"));
        shell.connect_selection_done(handler(&log, "selection-done"));
        shell.connect_move_current(handler(&log, "move-current"));
        shell.connect_activate_current(handler(&log, "activate-current"));
        let sink = log.clone();
        shell.connect_move_selected(move |_| {
            sink.push("handler:move-selected");
            false
        });
        let mut r = rows("menu shell class methods", &log);
        let a = MenuItem::new_with_label("a").unwrap();
        a.widget().show().unwrap();
        let _ = shell.append(&a);
        r.row("shell append", "-");
        let _ = shell.select_item(&a);
        r.row("shell select_item", "-");
        let _ = shell.deactivate();
        r.row("shell deactivate", "-");
        let _ = shell.cancel();
        r.row("shell cancel", "-");
        shell.selection_done();
        r.row("shell selection-done", "-");
        let _ = shell.move_current(MenuDirection::Next);
        r.row("shell move-current", "-");
        let _ = shell.activate_current(false);
        r.row("shell activate-current", "-");
        let moved = shell.move_selected(1).unwrap_or(false);
        r.row("shell move-selected", &u32::from(moved).to_string());
        shell.widget().destroy();
        r.sweep.finish();
    });
}

#[test]
fn tool_item_toolbar_and_statusbar_class_methods_run_in_gtk_signal_order() {
    on_scenario_stack(|| {
        let log = Log::default();
        let environment = ToolEnvironment::default();
        let bar = Toolbar::with_class(&environment, Rc::new(Logged(log.clone())));
        let tool =
            ToolButton::with_class(&environment, None, Some("t"), Rc::new(Logged(log.clone())))
                .unwrap();
        let sink = log.clone();
        tool.item().connect_create_menu_proxy(move |_| {
            sink.push("handler:create-menu-proxy");
            false
        });
        tool.item()
            .connect_toolbar_reconfigured(handler(&log, "toolbar-reconfigured"));
        tool.connect_clicked(handler(&log, "clicked"));
        let mut r = rows("tool and statusbar class methods", &log);
        log.take();
        let _ = bar.insert(tool.item(), -1);
        r.row("tool insert", "-");
        let _ = tool.item().toolbar_reconfigured();
        r.row("tool toolbar_reconfigured", "-");
        let _ = tool.item().rebuild_menu();
        let _ = tool.item().retrieve_proxy_menu_item();
        r.row("tool retrieve_proxy_menu_item", "-");
        let _ = tool.clicked();
        r.row("tool clicked", "-");
        bar.connect_style_changed(handler(&log, "style-changed"));
        bar.connect_orientation_changed(handler(&log, "orientation-changed"));
        let sink = log.clone();
        bar.connect_popup_context_menu(move |_| {
            sink.push("handler:popup-context-menu");
            false
        });
        let _ = bar.set_style(ToolbarStyle::Text);
        r.row("bar set_style", "-");
        let _ = bar.set_orientation(BoxOrientation::Vertical);
        r.row("bar set_orientation", "-");
        let handled = bar.popup_context_menu(4, 5, 3);
        r.row("bar popup-context-menu", &u32::from(handled).to_string());
        let status = Statusbar::with_class(Rc::new(Logged(log.clone()))).unwrap();
        status.connect_text_pushed(handler(&log, "text-pushed"));
        status.connect_text_popped(handler(&log, "text-popped"));
        let _ = status.push(1, "m");
        r.row("status push", "-");
        let _ = status.pop(1);
        r.row("status pop", "-");
        r.sweep.finish();
    });
}
