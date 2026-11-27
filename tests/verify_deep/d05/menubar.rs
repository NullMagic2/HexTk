//! Module: hex_toolkit.tests.verify_deep.d05.menubar
//! Purpose: Verify GTK 3.24 MenuBar keyboard behaviour on Xvfb: selecting a top-level item
//! opens its submenu without delay, Right and Left move between top-level menus (mirrored by
//! a right-to-left pack direction), Escape cancels the whole chain, and F10 activates the
//! first menu bar of a window.
//! Created: 2026-11-17
//! Architecture: A MenuScene's toplevel content is replaced by a column holding a MenuBar
//! whose items own Menus built on the scene's environment; XTEST keys drive the shells and
//! bounded settling waits for the selection and submenu mapping.

use crate::deep_d05_harness::{MenuScene, append_item, record_shell, selected_label, take};
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::menu::{Menu, MenuBar, MenuItem, MenuPackDirection};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;

/// A bar with one top-level item per label, each owning a two-item submenu.
struct BarScene {
    menus: MenuScene,
    bar: MenuBar,
    tops: Vec<MenuItem>,
    submenus: Vec<Menu>,
}

impl BarScene {
    fn open(labels: &[&str]) -> Self {
        let menus = MenuScene::open();
        let bar = MenuBar::new(&menus.menus);
        let mut tops = Vec::new();
        let mut submenus = Vec::new();
        for label in labels {
            let top = append_item(&bar.shell(), label);
            let submenu = menus.new_menu();
            append_item(&submenu.shell(), &format!("{label} one"));
            append_item(&submenu.shell(), &format!("{label} two"));
            top.set_submenu(Some(&submenu)).unwrap();
            tops.push(top);
            submenus.push(submenu);
        }
        let column = WidgetBox::new(BoxOrientation::Vertical, 0);
        column.add(OwnedWidget::new(bar.clone())).unwrap();
        menus
            .scene
            .window
            .set_child(Some(&OwnedWidget::new(column)))
            .unwrap();
        menus.scene.toplevel().show_all().unwrap();
        assert!(menus.scene.settle_until(|| {
            tops.iter().all(|top| top.widget().get_mapped()) && bar.widget().allocation().width > 1
        }));
        menus.scene.focus_native();
        Self {
            menus,
            bar,
            tops,
            submenus,
        }
    }

    fn selected(&self) -> String {
        selected_label(&self.bar.shell())
    }
}

#[test]
fn selecting_a_top_item_opens_its_submenu_and_right_moves_to_the_next_menu() {
    on_scenario_stack(|| {
        let scene = BarScene::open(&["File", "Edit", "View"]);
        assert_eq!(
            scene.bar.shell().get_popup_delay(),
            0,
            "GtkMenuBar opens submenus without delay"
        );
        scene.bar.shell().select_first(false).unwrap();
        assert_eq!(scene.selected(), "File");
        assert!(scene.bar.shell().is_active());
        scene.menus.wait_shown(&scene.submenus[0]);
        assert!(
            scene.submenus[0]
                .shell()
                .get_parent_shell()
                .is_some_and(|parent| parent.id() == scene.bar.shell().id())
        );
        let log = NameLog::default();
        record_shell(&scene.bar.shell(), "bar", &log);
        record_shell(&scene.submenus[0].shell(), "file", &log);
        scene.menus.scene.key("Right");
        assert!(
            scene
                .menus
                .scene
                .settle_until(|| scene.selected() == "Edit"),
            "Right moves to Edit, got {}",
            scene.selected()
        );
        scene.menus.wait_shown(&scene.submenus[1]);
        assert!(scene.menus.wait_hidden(&scene.submenus[0]));
        // The File submenu has no selection, so the key goes to the bar (gtk_menu_shell
        // key_press forwards to the parent shell), where Right is move-current next.
        let names = take(&log);
        assert_eq!(
            names[..2],
            ["bar:move-current:next", "bar:move-selected:1"],
            "{names:?}"
        );
        scene.menus.scene.key("Left");
        assert!(
            scene
                .menus
                .scene
                .settle_until(|| scene.selected() == "File")
        );
        scene.menus.wait_shown(&scene.submenus[0]);
        assert!(scene.menus.wait_hidden(&scene.submenus[1]));
    });
}

#[test]
fn escape_in_an_open_submenu_cancels_the_menu_bar_too() {
    on_scenario_stack(|| {
        let scene = BarScene::open(&["File", "Edit"]);
        scene.bar.shell().select_first(false).unwrap();
        scene.menus.wait_shown(&scene.submenus[0]);
        scene.menus.scene.key("Down");
        assert!(
            scene
                .menus
                .scene
                .settle_until(|| selected_label(&scene.submenus[0].shell()) == "File one")
        );
        let log = NameLog::default();
        record_shell(&scene.bar.shell(), "bar", &log);
        record_shell(&scene.submenus[0].shell(), "file", &log);
        scene.menus.scene.key("Escape");
        assert!(scene.menus.wait_hidden(&scene.submenus[0]));
        assert!(
            scene
                .menus
                .scene
                .settle_until(|| !scene.bar.shell().is_active())
        );
        assert_eq!(scene.selected(), "none");
        let names = take(&log);
        // gtk_menu_deactivate deactivates the parent shell from the submenu's class handler.
        assert_eq!(
            names,
            [
                "file:cancel",
                "bar:deactivate",
                "file:deactivate",
                "file:selection-done"
            ]
        );
    });
}

#[test]
fn a_right_to_left_pack_direction_mirrors_left_and_right() {
    on_scenario_stack(|| {
        let scene = BarScene::open(&["File", "Edit", "View"]);
        scene
            .bar
            .set_pack_direction(MenuPackDirection::RightToLeft)
            .unwrap();
        assert_eq!(
            scene.bar.get_pack_direction(),
            MenuPackDirection::RightToLeft
        );
        scene.bar.shell().select_item(&scene.tops[1]).unwrap();
        scene.menus.wait_shown(&scene.submenus[1]);
        scene.menus.scene.key("Right");
        assert!(
            scene
                .menus
                .scene
                .settle_until(|| scene.selected() == "File"),
            "Right moves backwards in RTL packing, got {}",
            scene.selected()
        );
        scene.menus.scene.key("Left");
        assert!(
            scene
                .menus
                .scene
                .settle_until(|| scene.selected() == "Edit")
        );
        scene.menus.scene.key("Escape");
        assert!(
            scene
                .menus
                .scene
                .settle_until(|| !scene.bar.shell().is_active())
        );
    });
}

#[test]
fn f10_in_the_window_selects_the_first_menu_of_the_menu_bar() {
    on_scenario_stack(|| {
        let scene = BarScene::open(&["File", "Edit"]);
        // xdotool adds Alt to function keys on Xvfb's keymap; the keycode arrives plain.
        crate::deep_gap_popovers::press_plain_key("F10");
        assert!(
            scene
                .menus
                .scene
                .settle_until(|| scene.selected() == "File")
        );
        scene.menus.wait_shown(&scene.submenus[0]);
        scene.menus.scene.key("Escape");
        assert!(
            scene
                .menus
                .scene
                .settle_until(|| !scene.bar.shell().is_active())
        );
    });
}
