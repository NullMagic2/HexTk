//! Module: hex_toolkit.tests.verify_deep.d05.shell
//! Purpose: Verify GTK 3.24 MenuShell signal dispatch driven through the public API: insert
//! positions, select and deselect, cancel, activate_item with and without force, hide on
//! activate for check items, move-selected handlers that stop the class handler, cycle-focus
//! emission stops, take-focus notification, and handlers that destroy the menu, remove the
//! item or pop up another menu while the shell is activating.
//! Created: 2026-11-17
//! Architecture: Scenarios open a MenuScene so shells can take their window-group grab and
//! popups can map on Xvfb; emissions go into one NameLog as "label:signal".

use crate::deep_d01_harness::QUIET_PERIOD;
use crate::deep_d05_harness::{
    MenuScene, append_item, record_item, record_shell, selected_label, take,
};
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::menu::{
    CheckMenuItem, MenuDirection, MenuItem, SeparatorMenuItem, TearoffMenuItem,
};
use hex_toolkit::widget::WidgetFocusDirection;
use std::cell::RefCell;
use std::rc::Rc;

#[test]
fn insert_runs_first_with_the_requested_position_and_the_child_in_place() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, _) = scene.menu(&[]);
        let shell = menu.shell();
        let log = NameLog::default();
        let sink = log.clone();
        shell.connect_insert(move |event| {
            // RUN_FIRST: the class handler already placed the child.
            let index = event
                .shell
                .items()
                .iter()
                .position(|item| item.id() == event.item.id());
            sink.push(&format!(
                "insert:{}@{}:index{}",
                event.item.get_label().unwrap().unwrap_or_default(),
                event.position,
                index.map_or(-1, |index| i32::try_from(index).unwrap())
            ));
        });
        let first = MenuItem::new_with_label("first").unwrap();
        let second = MenuItem::new_with_label("second").unwrap();
        let middle = MenuItem::new_with_label("middle").unwrap();
        shell.append(&first).unwrap();
        shell.prepend(&second).unwrap();
        shell.insert(&middle, 1).unwrap();
        assert_eq!(
            take(&log),
            [
                "insert:first@-1:index0",
                "insert:second@0:index0",
                "insert:middle@1:index1"
            ]
        );
        let labels: Vec<_> = shell
            .items()
            .iter()
            .map(|item| item.get_label().unwrap().unwrap())
            .collect();
        assert_eq!(labels, ["second", "middle", "first"]);
        // A child of another shell is refused without an insert emission.
        let (other, _) = scene.menu(&[]);
        assert!(other.shell().append(&first).is_err());
        assert!(log.names().is_empty());
    });
}

#[test]
fn select_item_twice_selects_once_and_deselect_without_selection_is_silent() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, items) = scene.menu(&["A", "B"]);
        let shell = menu.shell();
        let log = NameLog::default();
        record_item(&items[0], "A", &log);
        record_item(&items[1], "B", &log);
        shell.deselect().unwrap();
        assert!(log.names().is_empty(), "nothing selected, nothing emitted");
        shell.select_item(&items[0]).unwrap();
        assert!(shell.is_active(), "selecting activates the shell");
        shell.select_item(&items[0]).unwrap();
        shell.select_item(&items[1]).unwrap();
        shell.deselect().unwrap();
        assert_eq!(
            take(&log),
            ["A:select", "A:deselect", "B:select", "B:deselect"]
        );
        let (other, _) = scene.menu(&[]);
        let stranger = append_item(&other.shell(), "stranger");
        assert!(shell.select_item(&stranger).is_err());
        assert_eq!(selected_label(&shell), "none");
        shell.deactivate().unwrap();
    });
}

#[test]
fn cancel_on_an_inactive_shell_still_signals_cancel_and_selection_done() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, _) = scene.menu(&["A"]);
        let log = NameLog::default();
        record_shell(&menu.shell(), "menu", &log);
        assert!(!menu.shell().is_active());
        menu.shell().cancel().unwrap();
        // gtk_real_menu_shell_cancel: deselect, deactivate (no-op while inactive), then
        // selection-done; cancel is RUN_LAST so its handlers run first.
        assert_eq!(take(&log), ["menu:cancel", "menu:selection-done"]);
        // deactivate on an inactive shell emits nothing.
        menu.shell().deactivate().unwrap();
        assert!(log.names().is_empty());
    });
}

#[test]
fn activate_item_deactivates_the_chain_before_activating_then_selection_done() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, items) = scene.menu(&["Top"]);
        let submenu = scene.new_menu();
        let leaf = append_item(&submenu.shell(), "Leaf");
        items[0].set_submenu(Some(&submenu)).unwrap();
        scene.popup_below_anchor(&menu);
        menu.shell().select_item(&items[0]).unwrap();
        submenu
            .popup(Some(&menu.shell()), Some(&items[0]), None, 0, 0)
            .unwrap();
        scene.wait_shown(&submenu);
        let log = NameLog::default();
        record_shell(&menu.shell(), "menu", &log);
        record_shell(&submenu.shell(), "sub", &log);
        record_item(&leaf, "leaf", &log);
        submenu.shell().activate_item(&leaf, false).unwrap();
        // gtk_menu_deactivate pops the submenu down and deactivates its parent first.
        let names = take(&log);
        assert_eq!(
            names,
            [
                "menu:deactivate",
                "sub:deactivate",
                "leaf:activate",
                "sub:selection-done",
                "menu:selection-done"
            ]
        );
        assert!(scene.wait_hidden(&menu));
        assert!(scene.wait_hidden(&submenu));
    });
}

#[test]
fn activate_item_of_a_check_item_hides_like_any_menu_item() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let menu = scene.new_menu();
        let check = CheckMenuItem::new_with_label("Check").unwrap();
        check.item().widget().show().unwrap();
        menu.shell().append(check.item()).unwrap();
        scene.popup_below_anchor(&menu);
        let log = NameLog::default();
        record_shell(&menu.shell(), "menu", &log);
        let sink = log.clone();
        check.connect_toggled(move |_| sink.push("check:toggled"));
        record_item(check.item(), "check", &log);
        // hide_on_activate is a GtkMenuItem class field GtkCheckMenuItem keeps TRUE.
        menu.shell().activate_item(check.item(), false).unwrap();
        assert_eq!(
            take(&log),
            [
                "menu:deactivate",
                "check:toggled",
                "check:activate",
                "menu:selection-done"
            ]
        );
        assert!(scene.wait_hidden(&menu));
    });
}

#[test]
fn activate_item_of_a_tearoff_item_keeps_the_menu_up() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, _items) = scene.menu(&["A"]);
        let tearoff = TearoffMenuItem::new().unwrap();
        tearoff.widget().show().unwrap();
        menu.shell().prepend(&tearoff).unwrap();
        scene.popup_below_anchor(&menu);
        menu.shell().select_item(&tearoff).unwrap();
        let log = NameLog::default();
        record_shell(&menu.shell(), "menu", &log);
        let sink = log.clone();
        tearoff.connect_activate(move |_| sink.push("tearoff:activate"));
        // GtkTearoffMenuItem sets hide_on_activate FALSE.
        menu.shell().activate_item(&tearoff, false).unwrap();
        assert_eq!(take(&log), ["tearoff:activate"]);
        assert!(
            menu.get_tearoff_state(),
            "activating the tearoff item tears the menu off"
        );
        menu.set_tearoff_state(false).unwrap();
    });
}

#[test]
fn a_move_selected_handler_returning_true_stops_the_class_handler() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, items) = scene.menu(&["A", "B", "C"]);
        let shell = menu.shell();
        shell.select_item(&items[0]).unwrap();
        let stop = Rc::new(RefCell::new(true));
        let flag = stop.clone();
        shell.connect_move_selected(move |_| *flag.borrow());
        shell.move_current(MenuDirection::Next).unwrap();
        assert_eq!(
            selected_label(&shell),
            "A",
            "the handled emission moves nothing"
        );
        *stop.borrow_mut() = false;
        shell.move_current(MenuDirection::Next).unwrap();
        assert_eq!(selected_label(&shell), "B");
        assert!(shell.move_selected(1).unwrap());
        assert_eq!(selected_label(&shell), "C");
        shell.deactivate().unwrap();
    });
}

#[test]
fn move_current_skips_separators_and_insensitive_items() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, items) = scene.menu(&["A", "B"]);
        let shell = menu.shell();
        let separator = SeparatorMenuItem::new().unwrap();
        separator.widget().show().unwrap();
        shell.insert(&separator, 1).unwrap();
        let c = append_item(&shell, "C");
        items[1].widget().set_sensitive(false).unwrap();
        shell.move_current(MenuDirection::Next).unwrap();
        assert_eq!(selected_label(&shell), "A");
        shell.move_current(MenuDirection::Next).unwrap();
        assert_eq!(
            selected_label(&shell),
            "C",
            "separator and insensitive B are skipped"
        );
        c.widget().hide().unwrap();
        // The selected item hid; the next move starts over from the remaining ones.
        shell.move_current(MenuDirection::Next).unwrap();
        assert_eq!(selected_label(&shell), "A");
        shell.deactivate().unwrap();
        assert_eq!(selected_label(&shell), "none");
    });
}

#[test]
fn cycle_focus_stop_in_a_handler_skips_the_class_and_after_handlers() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, _) = scene.menu(&["A"]);
        let shell = menu.shell();
        let log = NameLog::default();
        let (sink, weak) = (log.clone(), shell.downgrade());
        shell.connect_cycle_focus(move |event| {
            sink.push(&format!("first:{:?}", event.direction));
            if event.direction == WidgetFocusDirection::TabBackward {
                weak.upgrade().unwrap().stop_cycle_focus_emission();
            }
        });
        let sink = log.clone();
        shell.connect_cycle_focus(move |_| sink.push("second"));
        let sink = log.clone();
        shell.connect_cycle_focus_after(move |_| sink.push("after"));
        shell.cycle_focus(WidgetFocusDirection::TabForward).unwrap();
        assert_eq!(take(&log), ["first:TabForward", "second", "after"]);
        shell
            .cycle_focus(WidgetFocusDirection::TabBackward)
            .unwrap();
        assert_eq!(take(&log), ["first:TabBackward"]);
        assert!(!shell.stop_cycle_focus_emission(), "no emission is running");
    });
}

#[test]
fn take_focus_notifies_once_per_change() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, _) = scene.menu(&["A"]);
        let shell = menu.shell();
        assert!(shell.get_take_focus(), "GTK default TRUE");
        let log = NameLog::default();
        let sink = log.clone();
        shell
            .connect_take_focus_changed(move |shell| {
                sink.push(&format!("take-focus:{}", shell.get_take_focus()));
            })
            .unwrap();
        shell.set_take_focus(false).unwrap();
        shell.set_take_focus(false).unwrap();
        shell.set_take_focus(true).unwrap();
        assert_eq!(take(&log), ["take-focus:false", "take-focus:true"]);
    });
}

#[test]
fn an_activate_handler_that_destroys_the_menu_ends_the_sequence_safely() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, items) = scene.menu(&["A", "B"]);
        scene.popup_below_anchor(&menu);
        let log = NameLog::default();
        record_shell(&menu.shell(), "menu", &log);
        let (sink, weak) = (log.clone(), menu.downgrade());
        items[0].connect_activate(move |_| {
            sink.push("A:activate");
            weak.upgrade().unwrap().widget().destroy();
        });
        let sink = log.clone();
        items[0].connect_activate(move |_| sink.push("A:activate-second"));
        menu.shell().activate_item(&items[0], true).unwrap();
        // Destroying the menu destroys its items; their remaining handlers and the shell's
        // selection-done handlers are gone with them.
        assert_eq!(take(&log), ["menu:deactivate", "A:activate"]);
        assert!(menu.widget().is_destroyed());
        assert!(items[0].widget().is_destroyed());
        scene.scene.settle_for(QUIET_PERIOD);
        assert!(log.names().is_empty());
    });
}

#[test]
fn an_activate_handler_that_removes_its_item_still_finishes_the_shell() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, items) = scene.menu(&["A", "B"]);
        scene.popup_below_anchor(&menu);
        let log = NameLog::default();
        record_shell(&menu.shell(), "menu", &log);
        let (sink, weak) = (log.clone(), menu.shell().downgrade());
        items[0].connect_activate(move |item| {
            sink.push("A:activate");
            weak.upgrade().unwrap().remove(item).unwrap();
        });
        menu.shell().activate_item(&items[0], true).unwrap();
        assert_eq!(
            take(&log),
            ["menu:deactivate", "A:activate", "menu:selection-done"]
        );
        assert_eq!(menu.shell().items().len(), 1);
        assert!(items[0].parent_shell().is_none());
        assert!(scene.wait_hidden(&menu));
    });
}

#[test]
fn an_activate_handler_can_pop_up_another_menu() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, items) = scene.menu(&["Open other"]);
        let (other, _) = scene.menu(&["Other item"]);
        scene.popup_below_anchor(&menu);
        let anchor = scene.anchor.widget().clone();
        let weak = other.downgrade();
        items[0].connect_activate(move |_| {
            weak.upgrade()
                .unwrap()
                .popup_at_widget(
                    &anchor,
                    hex_toolkit::gdk_window::GdkGravity::SouthWest,
                    hex_toolkit::gdk_window::GdkGravity::NorthWest,
                )
                .unwrap();
        });
        menu.shell().activate_item(&items[0], true).unwrap();
        assert!(scene.wait_hidden(&menu));
        scene.wait_shown(&other);
        assert!(other.shell().is_active());
        assert!(!menu.shell().is_active());
        other.popdown().unwrap();
        assert!(scene.wait_hidden(&other));
    });
}
