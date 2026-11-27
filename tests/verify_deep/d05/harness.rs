//! Module: hex_toolkit.tests.verify_deep.d05.harness
//! Purpose: Share the menu scene, shell and item signal recorders of the d05 menus batch.
//! Created: 2026-11-17
//! Architecture: A MenuScene wraps the d01 Scene (gtk_init on Xvfb, XTEST through xdotool,
//! bounded settling) around an anchor Button and builds Menus on the scene's window
//! environment, binding font services on each popup toplevel. Recorders push
//! "label:signal" names into one fixture NameLog so scenarios assert whole emission orders.

use crate::deep_d01_harness::{PRIMARY_BUTTON, Scene, xdotool};
use crate::fixture::{NameLog, bind_text_services};
use hex_toolkit::gdk_window::GdkGravity;
use hex_toolkit::menu::{Menu, MenuDirection, MenuEnvironment, MenuItem, MenuShell, WeakMenu};
use hex_toolkit::widget::Button;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::time::Duration;

/// Halves an extent to find a widget's center.
const CENTER_DIVISOR: i32 = 2;
/// Lets popdown ungrabs reach the server before the next scenario opens its display.
const RELEASE_PERIOD: Duration = Duration::from_millis(50);

/// A shown toplevel with an anchor Button and a menu environment on its display; dropping it
/// pops down and destroys every menu it built, even while unwinding, so no grab outlives it.
pub struct MenuScene {
    pub scene: Scene,
    pub anchor: Button,
    pub menus: MenuEnvironment,
    built: RefCell<Vec<WeakMenu>>,
}

impl MenuScene {
    pub fn open() -> Self {
        let anchor = Button::new("Anchor");
        anchor.widget().set_name(Some("anchor")).unwrap();
        let scene = Scene::open(&OwnedWidget::new(anchor.clone()));
        let menus = MenuEnvironment::default();
        menus.set_window_environment(&scene.runtime.window_environment());
        Self {
            scene,
            anchor,
            menus,
            built: RefCell::new(Vec::new()),
        }
    }

    /// An empty Menu with font services on its popup toplevel, destroyed with the scene.
    pub fn new_menu(&self) -> Menu {
        let menu = Menu::new(&self.menus).unwrap();
        bind_menu_services(&menu);
        self.built.borrow_mut().push(menu.downgrade());
        menu
    }

    /// A Menu holding labelled items, with font services on its popup toplevel.
    pub fn menu(&self, labels: &[&str]) -> (Menu, Vec<MenuItem>) {
        let menu = self.new_menu();
        let items: Vec<MenuItem> = labels
            .iter()
            .map(|label| {
                let item = MenuItem::new_with_label(label).unwrap();
                item.widget().show().unwrap();
                menu.shell().append(&item).unwrap();
                item
            })
            .collect();
        (menu, items)
    }

    /// Pops the menu up below the anchor and waits until it and its items are mapped and
    /// the native grab window is viewable.
    pub fn popup_below_anchor(&self, menu: &Menu) {
        menu.popup_at_widget(
            &self.anchor.widget(),
            GdkGravity::SouthWest,
            GdkGravity::NorthWest,
        )
        .unwrap();
        self.wait_shown(menu);
    }

    pub fn wait_shown(&self, menu: &Menu) {
        let toplevel = menu.toplevel().expect("a menu owns its popup toplevel");
        assert!(
            self.scene.settle_until(|| toplevel.widget().get_mapped()
                && menu.widget().get_mapped()
                && menu
                    .shell()
                    .items()
                    .iter()
                    .all(|item| !item.widget().is_visible() || item.widget().get_mapped())
                && toplevel
                    .widget()
                    .get_window()
                    .is_some_and(|window| window.is_logically_viewable().unwrap_or(false))),
            "menu maps: {:?}",
            menu.shell().take_class_error()
        );
        // The popup pass ends by taking the menu grab after mapping; keys sent before that
        // land on the focused toplevel instead.
        assert!(
            self.scene
                .settle_until(|| menu.widget().has_grab().unwrap_or(false)),
            "the popup pass finishes with the menu grab"
        );
    }

    /// Waits until the menu's toplevel is unmapped.
    pub fn wait_hidden(&self, menu: &Menu) -> bool {
        let toplevel = menu.toplevel().expect("a menu owns its popup toplevel");
        self.scene
            .settle_until(|| !toplevel.widget().get_mapped() && !menu.widget().get_mapped())
    }

    /// Clicks the center of a mapped menu item through its own event window.
    pub fn click_item(&self, item: &MenuItem) {
        let target = item.button().get_event_window().expect("item event window");
        assert!(
            self.scene
                .settle_until(|| target.is_logically_viewable().unwrap_or(false))
        );
        let row = item.widget().allocation();
        let id = target.native_window().id().to_string();
        let (x, y) = (
            (row.width / CENTER_DIVISOR).to_string(),
            (row.height / CENTER_DIVISOR).to_string(),
        );
        let button = PRIMARY_BUTTON.to_string();
        xdotool(&[
            "mousemove",
            "--window",
            &id,
            &x,
            &y,
            "mousedown",
            &button,
            "mouseup",
            &button,
        ]);
    }

    /// Moves the pointer over the center of a mapped menu item.
    pub fn hover_item(&self, item: &MenuItem) {
        let target = item.button().get_event_window().expect("item event window");
        assert!(
            self.scene
                .settle_until(|| target.is_logically_viewable().unwrap_or(false))
        );
        let row = item.widget().allocation();
        let id = target.native_window().id().to_string();
        let (x, y) = (
            (row.width / CENTER_DIVISOR).to_string(),
            (row.height / CENTER_DIVISOR).to_string(),
        );
        xdotool(&["mousemove", "--window", &id, &x, &y]);
    }
}

impl Drop for MenuScene {
    fn drop(&mut self) {
        for menu in self.built.take().iter().filter_map(WeakMenu::upgrade) {
            if !menu.widget().is_destroyed() {
                let _ = menu.popdown();
                menu.widget().destroy();
            }
        }
        self.scene.settle_for(RELEASE_PERIOD);
    }
}

/// Binds font services on the menu's own popup toplevel so its labels can measure.
pub fn bind_menu_services(menu: &Menu) {
    let toplevel = menu.toplevel().expect("a menu owns its popup toplevel");
    bind_text_services(&toplevel.widget());
}

/// A shown labelled item appended to the shell.
pub fn append_item(shell: &MenuShell, label: &str) -> MenuItem {
    let item = MenuItem::new_with_label(label).unwrap();
    item.widget().show().unwrap();
    shell.append(&item).unwrap();
    item
}

pub fn direction_name(direction: MenuDirection) -> &'static str {
    match direction {
        MenuDirection::Parent => "parent",
        MenuDirection::Child => "child",
        MenuDirection::Next => "next",
        MenuDirection::Previous => "prev",
    }
}

/// Records MenuShell signals as "label:<signal>", with the insert position, force_hide,
/// direction or distance appended ("label:insert@0", "label:move-current:next").
pub fn record_shell(shell: &MenuShell, label: &str, log: &NameLog) {
    let (sink, name) = (log.clone(), label.to_owned());
    shell.connect_insert(move |event| sink.push(&format!("{name}:insert@{}", event.position)));
    let (sink, name) = (log.clone(), label.to_owned());
    shell.connect_deactivate(move |_| sink.push(&format!("{name}:deactivate")));
    let (sink, name) = (log.clone(), label.to_owned());
    shell.connect_cancel(move |_| sink.push(&format!("{name}:cancel")));
    let (sink, name) = (log.clone(), label.to_owned());
    shell.connect_selection_done(move |_| sink.push(&format!("{name}:selection-done")));
    let (sink, name) = (log.clone(), label.to_owned());
    shell.connect_activate_current(move |event| {
        sink.push(&format!("{name}:activate-current:{}", event.force_hide));
    });
    let (sink, name) = (log.clone(), label.to_owned());
    shell.connect_move_current(move |event| {
        sink.push(&format!(
            "{name}:move-current:{}",
            direction_name(event.direction)
        ));
    });
    let (sink, name) = (log.clone(), label.to_owned());
    shell.connect_move_selected(move |event| {
        sink.push(&format!("{name}:move-selected:{}", event.distance));
        false
    });
    let (sink, name) = (log.clone(), label.to_owned());
    shell.connect_cycle_focus(move |_| sink.push(&format!("{name}:cycle-focus")));
}

/// Records "label:select", "label:deselect", "label:activate" and "label:activate-item".
pub fn record_item(item: &MenuItem, label: &str, log: &NameLog) {
    let (sink, name) = (log.clone(), label.to_owned());
    item.connect_select(move |_| sink.push(&format!("{name}:select")));
    let (sink, name) = (log.clone(), label.to_owned());
    item.connect_deselect(move |_| sink.push(&format!("{name}:deselect")));
    let (sink, name) = (log.clone(), label.to_owned());
    item.connect_activate(move |_| sink.push(&format!("{name}:activate")));
    let (sink, name) = (log.clone(), label.to_owned());
    item.connect_activate_item(move |_| sink.push(&format!("{name}:activate-item")));
}

/// The log names, then cleared.
pub fn take(log: &NameLog) -> Vec<String> {
    let names = log.names();
    log.clear();
    names
}

/// The selected item's name tag, or "none".
pub fn selected_label(shell: &MenuShell) -> String {
    shell
        .get_selected_item()
        .and_then(|item| item.get_label().ok().flatten())
        .unwrap_or_else(|| "none".to_owned())
}
