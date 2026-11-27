//! Module: hex_toolkit.tests.verify_deep.d05.items
//! Purpose: Verify GTK 3.24 menu item dispatch: check items activating through set_active
//! (toggled, notify, then activate handlers), radio group switching order, inconsistent and
//! draw-as-radio notification, activate versus activate-item, toggle-size handlers, item
//! re-entrancy, submenu replacement while the old submenu is shown, and attach-widget
//! destruction calling the detacher.
//! Created: 2026-11-17
//! Architecture: Pure item scenarios need no display; scenarios that pop menus up or need a
//! window-group grab open a MenuScene on Xvfb. Emissions are recorded as "label:signal".

use crate::deep_d05_harness::{MenuScene, append_item, take};
use crate::fixture::{NameLog, on_scenario_stack, same_widget};
use hex_toolkit::menu::{
    CheckMenuItem, MenuDetach, MenuItem, MenuItemProperty, MenuProperty, RadioMenuItem,
};
use hex_toolkit::widget::Button;
use std::cell::RefCell;
use std::rc::Rc;

/// A toggle request handlers raise above every built-in indicator width.
const HANDLER_TOGGLE_WIDTH: i32 = 41;
const TOGGLE_ALLOCATION: i32 = 17;

fn record_check(item: &CheckMenuItem, label: &str, log: &NameLog) {
    let (sink, name) = (log.clone(), label.to_owned());
    item.connect_toggled(move |item| {
        sink.push(&format!("{name}:toggled:{}", item.get_active()));
    });
    let (sink, name) = (log.clone(), label.to_owned());
    item.item()
        .connect_activate(move |_| sink.push(&format!("{name}:activate")));
    let (sink, name) = (log.clone(), label.to_owned());
    item.item().connect_changed(move |change| {
        let property = match change.property {
            MenuItemProperty::Active => "active",
            MenuItemProperty::Inconsistent => "inconsistent",
            MenuItemProperty::DrawAsRadio => "draw-as-radio",
            _ => return,
        };
        sink.push(&format!("{name}:notify:{property}"));
    });
}

#[test]
fn check_set_active_runs_toggled_and_notify_inside_activate() {
    let check = CheckMenuItem::new_with_label("Check").unwrap();
    let log = NameLog::default();
    record_check(&check, "check", &log);
    check.set_active(true).unwrap();
    // gtk_check_menu_item_set_active calls gtk_menu_item_activate; the RUN_FIRST class
    // handler toggles and notifies before the activate handlers run.
    assert_eq!(
        take(&log),
        [
            "check:toggled:true",
            "check:notify:active",
            "check:activate"
        ]
    );
    check.set_active(true).unwrap();
    assert!(log.names().is_empty(), "an unchanged value emits nothing");
    check.set_active(false).unwrap();
    assert_eq!(
        take(&log),
        [
            "check:toggled:false",
            "check:notify:active",
            "check:activate"
        ]
    );
}

#[test]
fn a_toggled_handler_that_flips_the_item_back_re_enters_once() {
    let check = CheckMenuItem::new_with_label("Check").unwrap();
    let log = NameLog::default();
    let (sink, depth) = (log.clone(), Rc::new(RefCell::new(0)));
    check.connect_toggled(move |item| {
        sink.push(&format!("toggled:{}", item.get_active()));
        let mut level = depth.borrow_mut();
        if *level == 0 {
            *level += 1;
            drop(level);
            item.set_active(false).unwrap();
        }
    });
    check.set_active(true).unwrap();
    assert_eq!(take(&log), ["toggled:true", "toggled:false"]);
    assert!(!check.get_active(), "the nested change wins");
}

#[test]
fn inconsistent_and_draw_as_radio_notify_without_touching_active() {
    let check = CheckMenuItem::new_with_label("Check").unwrap();
    let log = NameLog::default();
    record_check(&check, "check", &log);
    check.set_inconsistent(true).unwrap();
    check.set_inconsistent(true).unwrap();
    check.set_draw_as_radio(true).unwrap();
    check.set_draw_as_radio(true).unwrap();
    assert_eq!(
        take(&log),
        ["check:notify:inconsistent", "check:notify:draw-as-radio"]
    );
    assert!(!check.get_active());
    assert!(check.get_inconsistent() && check.get_draw_as_radio());
    // Activating an inconsistent item still toggles it; inconsistent stays set.
    check.item().activate().unwrap();
    assert!(check.get_active() && check.get_inconsistent());
}

#[test]
fn activating_an_inactive_radio_deactivates_the_old_one_through_its_activate() {
    let first = RadioMenuItem::new_with_label(None, "first").unwrap();
    let second = RadioMenuItem::new_with_label(Some(&first), "second").unwrap();
    let third = RadioMenuItem::new_with_label(Some(&first), "third").unwrap();
    assert!(first.check().get_active(), "the first member starts active");
    let log = NameLog::default();
    record_check(&first.check(), "first", &log);
    record_check(&second.check(), "second", &log);
    record_check(&third.check(), "third", &log);
    second.item().activate().unwrap();
    // gtk_radio_menu_item_activate: the new member turns on silently, activates the old
    // member (which turns off and toggles inside its own activate), then toggles itself.
    let names = take(&log);
    assert_eq!(
        names,
        [
            "first:toggled:false",
            "first:activate",
            "second:toggled:true",
            "second:activate"
        ]
    );
    assert!(!first.check().get_active() && second.check().get_active());
    // Re-activating the only active member changes nothing but still emits activate.
    second.item().activate().unwrap();
    assert_eq!(take(&log), ["second:activate"]);
    assert!(second.check().get_active());
    // set_active(false) on the active member cannot leave the group empty.
    second.check().set_active(false).unwrap();
    assert!(second.check().get_active());
    assert_eq!(take(&log), ["second:activate"]);
}

#[test]
fn moving_a_radio_to_another_group_emits_group_changed_on_both_sides() {
    let first = RadioMenuItem::new_with_label(None, "first").unwrap();
    let second = RadioMenuItem::new_with_label(Some(&first), "second").unwrap();
    let other = RadioMenuItem::new_with_label(None, "other").unwrap();
    let log = NameLog::default();
    for (item, name) in [(&first, "first"), (&second, "second"), (&other, "other")] {
        let (sink, name) = (log.clone(), name.to_owned());
        item.connect_group_changed(move |change| {
            sink.push(&format!("{name}:group-changed:{}", change.group.len()));
        });
    }
    second.join_group(Some(&other)).unwrap();
    let names = take(&log);
    assert!(
        names.contains(&"second:group-changed:2".to_owned()),
        "{names:?}"
    );
    assert_eq!(first.get_group().len(), 1);
    assert_eq!(other.get_group().len(), 2);
    // A member that was active in its old group joins inactive when the new one has an
    // active member; the old group keeps its own active member.
    assert!(first.check().get_active());
    assert!(other.check().get_active());
    assert!(!second.check().get_active());
    second.item().widget().destroy();
    assert_eq!(
        other.get_group().len(),
        1,
        "a destroyed member leaves its group"
    );
}

#[test]
fn activate_item_without_a_parent_shell_only_emits_activate_item() {
    let item = MenuItem::new_with_label("Lonely").unwrap();
    let log = NameLog::default();
    let sink = log.clone();
    item.connect_activate(move |_| sink.push("activate"));
    let sink = log.clone();
    item.connect_activate_item(move |_| sink.push("activate-item"));
    item.activate_item().unwrap();
    assert_eq!(take(&log), ["activate-item"]);
    item.activate().unwrap();
    assert_eq!(take(&log), ["activate"]);
}

#[test]
fn activate_item_on_a_shell_child_activates_through_the_shell() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, items) = scene.menu(&["A"]);
        scene.popup_below_anchor(&menu);
        let log = NameLog::default();
        let sink = log.clone();
        items[0].connect_activate(move |_| sink.push("A:activate"));
        let sink = log.clone();
        items[0].connect_activate_item(move |_| sink.push("A:activate-item"));
        let sink = log.clone();
        menu.shell()
            .connect_deactivate(move |_| sink.push("menu:deactivate"));
        items[0].activate_item().unwrap();
        // gtk_real_menu_item_activate_item: a leaf item asks its shell to activate it with
        // force_deactivate TRUE before the activate-item handlers run (RUN_FIRST).
        assert_eq!(
            take(&log),
            ["menu:deactivate", "A:activate", "A:activate-item"]
        );
        assert!(scene.wait_hidden(&menu));
    });
}

#[test]
fn toggle_size_handlers_see_and_override_the_class_request() {
    let item = MenuItem::new_with_label("Item").unwrap();
    let log = NameLog::default();
    let sink = log.clone();
    item.connect_toggle_size_request(move |request| {
        sink.push(&format!("request:{}", request.requisition.get()));
        request.requisition.set(HANDLER_TOGGLE_WIDTH);
    });
    let sink = log.clone();
    item.connect_toggle_size_allocate(move |allocation| {
        sink.push(&format!("allocate:{}", allocation.allocation));
    });
    assert_eq!(item.toggle_size_request(0).unwrap(), HANDLER_TOGGLE_WIDTH);
    item.toggle_size_allocate(TOGGLE_ALLOCATION).unwrap();
    // A plain item's class handler requests nothing; the handler sees that value.
    assert_eq!(
        take(&log),
        [
            "request:0",
            format!("allocate:{TOGGLE_ALLOCATION}").as_str()
        ]
    );
}

#[test]
fn a_select_handler_that_destroys_the_item_leaves_the_shell_without_selection() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, items) = scene.menu(&["A", "B"]);
        let shell = menu.shell();
        let log = NameLog::default();
        let sink = log.clone();
        items[0].connect_select(move |item| {
            sink.push("A:select");
            item.widget().destroy();
        });
        let sink = log.clone();
        items[0].connect_deselect(move |_| sink.push("A:deselect"));
        shell.select_item(&items[0]).unwrap();
        assert_eq!(take(&log), ["A:select"]);
        assert!(items[0].widget().is_destroyed());
        assert_eq!(shell.items().len(), 1, "the destroyed child left the shell");
        assert!(shell.get_selected_item().is_none());
        shell.select_item(&items[1]).unwrap();
        assert!(
            log.names().is_empty(),
            "the destroyed item hears nothing more"
        );
        shell.deactivate().unwrap();
    });
}

#[test]
fn replacing_a_shown_submenu_pops_the_old_one_down_and_detaches_it() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, items) = scene.menu(&["More"]);
        let old = scene.new_menu();
        append_item(&old.shell(), "old child");
        items[0].set_submenu(Some(&old)).unwrap();
        assert!(
            old.get_attach_widget()
                .is_some_and(|widget| same_widget(&widget, &items[0].widget()))
        );
        scene.popup_below_anchor(&menu);
        menu.shell().select_item(&items[0]).unwrap();
        old.popup(Some(&menu.shell()), Some(&items[0]), None, 0, 0)
            .unwrap();
        scene.wait_shown(&old);
        let replacement = scene.new_menu();
        append_item(&replacement.shell(), "new child");
        items[0].set_submenu(Some(&replacement)).unwrap();
        assert!(
            old.get_attach_widget().is_none(),
            "the old submenu is detached"
        );
        assert!(
            replacement
                .get_attach_widget()
                .is_some_and(|widget| same_widget(&widget, &items[0].widget()))
        );
        // gtk_menu_detach unrealizes a realized menu.
        assert!(
            scene
                .scene
                .settle_until(|| !old.widget().get_realized() && !old.widget().get_mapped()),
            "a detached submenu is unrealized"
        );
        assert!(
            items[0]
                .get_submenu()
                .is_some_and(|submenu| submenu.id() == replacement.id())
        );
        menu.popdown().unwrap();
        assert!(scene.wait_hidden(&menu));
    });
}

#[test]
fn destroying_the_attach_widget_detaches_the_menu_and_calls_the_detacher() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, _) = scene.menu(&["A"]);
        let target = Button::new("target");
        let log = NameLog::default();
        let sink = log.clone();
        target.widget().set_name(Some("detach-target")).unwrap();
        let menu_id = menu.id();
        menu.attach_to_widget(
            target.widget(),
            Some(Rc::new(move |detach: &MenuDetach| {
                assert_eq!(detach.menu, menu_id);
                assert_eq!(&*detach.widget.get_name(), "detach-target");
                sink.push("detacher");
            })),
        )
        .unwrap();
        let sink = log.clone();
        menu.connect_changed(move |change| {
            if change.property == MenuProperty::AttachWidget {
                sink.push("notify:attach-widget");
            }
        });
        assert_eq!(
            scene.menus.get_for_attach_widget(target.widget()).len(),
            1,
            "gtk_menu_get_for_attach_widget lists the menu"
        );
        // A second attach while attached is refused (g_return_if_fail).
        assert!(
            menu.attach_to_widget(&scene.anchor.widget().clone(), None)
                .is_err()
        );
        target.widget().destroy();
        let names = take(&log);
        assert_eq!(
            names.iter().filter(|name| *name == "detacher").count(),
            1,
            "{names:?}"
        );
        assert!(menu.get_attach_widget().is_none());
        assert!(
            scene
                .menus
                .get_for_attach_widget(target.widget())
                .is_empty(),
            "the destroyed widget lists no menus"
        );
    });
}
