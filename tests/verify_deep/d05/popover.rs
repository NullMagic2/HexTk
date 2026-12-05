//! Module: hex_toolkit.tests.verify_deep.d05.popover
//! Purpose: Verify GTK 3.24 Popover and MenuButton behaviour on Xvfb: closed emitted once
//! per popdown, modal focus moving into the popover and back, dismissal by a real click
//! outside or Escape (modal only), the relative-to widget's destruction, MenuButton toggling
//! its popover or menu and following their closing, direction to position mapping, and
//! PopoverMenu submenu switching.
//! Created: 2026-11-17
//! Architecture: Scenarios open the d01 Scene with a column holding the anchor widgets, build
//! popovers with transitions disabled so state changes are immediate, then drive XTEST input
//! and wait with bounded settling. Emissions go into a NameLog.

use crate::deep_d01_harness::{QUIET_PERIOD, Scene};
use crate::deep_d05_harness::{MenuScene, take};
use crate::fixture::{NameLog, on_scenario_stack, same_widget};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::menu_button::{MenuButton, MenuButtonDirection};
use hex_toolkit::popover::{Popover, PopoverMenu, PopoverPosition};
use hex_toolkit::widget::Button;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;

/// Space below the anchors, so a point there is outside every popover.
const FILLER_HEIGHT: i32 = 160;
const FILLER_WIDTH: i32 = 220;

/// A focused Scene: a column with the anchor, a focusable "other" button and a filler.
fn popover_scene(anchor: &Button, other: &Button) -> (Scene, Button) {
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    column.add(OwnedWidget::new(anchor.clone())).unwrap();
    column.add(OwnedWidget::new(other.clone())).unwrap();
    let filler = Button::new("filler");
    filler
        .widget()
        .set_size_request(FILLER_WIDTH, FILLER_HEIGHT)
        .unwrap();
    column.add(OwnedWidget::new(filler.clone())).unwrap();
    let scene = Scene::open(&OwnedWidget::new(column));
    scene.focus_native();
    (scene, filler)
}

/// A popover on the anchor holding one focusable button, transitions off.
fn popover_on(anchor: &Button) -> (Popover, Button) {
    let popover = Popover::new(Some(anchor.widget())).unwrap();
    popover.set_transitions_enabled(false).unwrap();
    let inside = Button::new("inside");
    inside.widget().show().unwrap();
    popover
        .set_child(Some(&OwnedWidget::new(inside.clone())))
        .unwrap();
    (popover, inside)
}

/// Clicks a widget's center through the GdkWindow it draws on (popovers have their own).
fn click_in_own_window(widget: &hex_toolkit::widget::WidgetState) {
    let window = widget.get_window().expect("realized widget");
    let allocation = widget.allocation();
    let x = (allocation.x + allocation.width / 2).to_string();
    let y = (allocation.y + allocation.height / 2).to_string();
    let id = window.native_window().id().to_string();
    let button = crate::deep_d01_harness::PRIMARY_BUTTON.to_string();
    crate::deep_d01_harness::xdotool(&["mousemove", "--window", &id, &x, &y, "click", &button]);
}

fn record_closed(popover: &Popover, log: &NameLog) {
    let sink = log.clone();
    popover.connect_closed(move |_| sink.push("closed"));
}

fn wait_shown(scene: &Scene, popover: &Popover) {
    assert!(
        scene.settle_until(|| popover.widget().get_mapped()),
        "popover maps: {:?}",
        popover.take_error()
    );
}

#[test]
fn popdown_emits_closed_once_per_opening() {
    on_scenario_stack(|| {
        let anchor = Button::new("anchor");
        let other = Button::new("other");
        let (scene, _) = popover_scene(&anchor, &other);
        let (popover, _) = popover_on(&anchor);
        let log = NameLog::default();
        record_closed(&popover, &log);
        popover.popdown().unwrap();
        assert!(
            log.names().is_empty(),
            "a hidden popover does not close again"
        );
        popover.popup().unwrap();
        wait_shown(&scene, &popover);
        popover.popup().unwrap();
        popover.popdown().unwrap();
        popover.popdown().unwrap();
        assert_eq!(take(&log), ["closed"]);
        assert!(!popover.widget().is_visible());
        popover.popup().unwrap();
        wait_shown(&scene, &popover);
        popover.popdown().unwrap();
        assert_eq!(take(&log), ["closed"]);
    });
}

#[test]
fn a_modal_popover_takes_focus_and_returns_it_on_popdown() {
    on_scenario_stack(|| {
        let anchor = Button::new("anchor");
        let other = Button::new("other");
        let (scene, _) = popover_scene(&anchor, &other);
        let (popover, _) = popover_on(&anchor);
        assert!(popover.get_modal(), "GTK default TRUE");
        assert!(other.widget().grab_focus().unwrap());
        assert!(scene.settle_until(|| other.widget().has_focus()));
        popover.popup().unwrap();
        wait_shown(&scene, &popover);
        // gtk_popover_apply_modality unsets the window focus before focusing inside.
        assert!(!other.widget().has_focus());
        popover.popdown().unwrap();
        assert!(
            scene.settle_until(|| other.widget().has_focus()),
            "focus returns to the widget focused before"
        );
        // Without a remembered widget the window itself takes the focus back.
        scene.window.set_focus(None).unwrap();
        popover.popup().unwrap();
        wait_shown(&scene, &popover);
        popover.popdown().unwrap();
        assert!(!other.widget().has_focus());
    });
}

#[test]
fn a_modal_popover_focuses_its_first_child() {
    on_scenario_stack(|| {
        let anchor = Button::new("anchor");
        let other = Button::new("other");
        let (scene, _) = popover_scene(&anchor, &other);
        let (popover, inside) = popover_on(&anchor);
        // The window focused the anchor when it mapped; the popover saves this focus instead.
        assert!(other.widget().grab_focus().unwrap());
        popover.popup().unwrap();
        wait_shown(&scene, &popover);
        assert!(
            scene.settle_until(|| inside.widget().has_focus()),
            "the modal popover focuses its first child"
        );
        popover.popdown().unwrap();
        assert!(
            scene.settle_until(|| other.widget().has_focus()),
            "focus returns to the widget focused before"
        );
    });
}

#[test]
fn a_real_click_outside_a_modal_popover_closes_it() {
    on_scenario_stack(|| {
        let anchor = Button::new("anchor");
        let other = Button::new("other");
        let (scene, filler) = popover_scene(&anchor, &other);
        let (popover, inside) = popover_on(&anchor);
        popover.set_position(PopoverPosition::Bottom).unwrap();
        let log = NameLog::default();
        record_closed(&popover, &log);
        let sink = log.clone();
        filler
            .connect_clicked(move |_| sink.push("filler:clicked"))
            .unwrap();
        let sink = log.clone();
        inside
            .connect_clicked(move |_| sink.push("inside:clicked"))
            .unwrap();
        popover.popup().unwrap();
        wait_shown(&scene, &popover);
        scene.settle_for(QUIET_PERIOD);
        // A click inside reaches the child and keeps the popover open.
        click_in_own_window(&inside.widget());
        assert!(scene.settle_until(|| log.count("inside:clicked") == 1));
        assert!(popover.widget().is_visible());
        // The modal grab keeps the outside button from clicking; the release closes.
        let corner = scene.point_in(&filler.widget(), FILLER_WIDTH - 2, FILLER_HEIGHT - 2);
        scene.click_at(corner, crate::deep_d01_harness::PRIMARY_BUTTON);
        assert!(scene.settle_until(|| log.count("closed") == 1));
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(take(&log), ["inside:clicked", "closed"]);
        assert!(!popover.widget().is_visible());
    });
}

#[test]
fn escape_closes_a_popover_and_a_non_modal_one_ignores_outside_clicks() {
    on_scenario_stack(|| {
        let anchor = Button::new("anchor");
        let other = Button::new("other");
        let (scene, filler) = popover_scene(&anchor, &other);
        let (popover, _) = popover_on(&anchor);
        let log = NameLog::default();
        record_closed(&popover, &log);
        popover.popup().unwrap();
        wait_shown(&scene, &popover);
        scene.key("Escape");
        assert!(scene.settle_until(|| log.count("closed") == 1));
        assert!(!popover.widget().is_visible());

        popover.set_modal(false).unwrap();
        popover.popup().unwrap();
        wait_shown(&scene, &popover);
        let sink = log.clone();
        filler
            .connect_clicked(move |_| sink.push("filler:clicked"))
            .unwrap();
        scene.click(&filler.widget());
        assert!(scene.settle_until(|| log.count("filler:clicked") == 1));
        scene.settle_for(QUIET_PERIOD);
        assert!(popover.widget().is_visible(), "no grab, no dismissal");
        assert_eq!(take(&log), ["closed", "filler:clicked"]);
        popover.popdown().unwrap();
    });
}

#[test]
fn destroying_the_relative_widget_hides_the_popover_and_keeps_the_anchor() {
    on_scenario_stack(|| {
        let anchor = Button::new("anchor");
        let other = Button::new("other");
        let (scene, _) = popover_scene(&anchor, &other);
        let (popover, _) = popover_on(&anchor);
        let log = NameLog::default();
        record_closed(&popover, &log);
        let sink = log.clone();
        popover.connect_changed(move |change| {
            if change.property == hex_toolkit::popover::PopoverProperty::RelativeTo {
                sink.push("notify:relative-to");
            }
        });
        popover.popup().unwrap();
        wait_shown(&scene, &popover);
        anchor.widget().destroy();
        assert!(scene.settle_until(|| !popover.widget().is_visible()));
        // GTK keeps the destroyed anchor and does not notify (probe fin-last popanchor).
        assert!(
            popover
                .get_relative_to()
                .is_some_and(|anchor| anchor.is_destroyed())
        );
        let names = take(&log);
        assert!(names.contains(&"closed".to_owned()), "{names:?}");
        assert!(
            !names.contains(&"notify:relative-to".to_owned()),
            "{names:?}"
        );
        // gtk_popover_popup shows an unanchored popover too (visible, never mapped; gtk-k10).
        popover.popup().unwrap();
        assert!(popover.widget().is_visible() && !popover.widget().get_mapped());
        popover.popdown().unwrap();
    });
}

#[test]
fn a_menu_button_toggles_its_popover_and_follows_its_closing() {
    on_scenario_stack(|| {
        let button = MenuButton::new();
        button.set_caption("menu").unwrap();
        let other = Button::new("other");
        let column = WidgetBox::new(BoxOrientation::Vertical, 0);
        column.add(OwnedWidget::new(button.clone())).unwrap();
        column.add(OwnedWidget::new(other.clone())).unwrap();
        let scene = Scene::open(&OwnedWidget::new(column));
        scene.focus_native();
        let popover = Popover::new(None).unwrap();
        popover.set_transitions_enabled(false).unwrap();
        let inside = Button::new("inside");
        inside.widget().show().unwrap();
        popover
            .set_child(Some(&OwnedWidget::new(inside.clone())))
            .unwrap();
        button.set_popover(Some(&popover)).unwrap();
        assert!(
            popover
                .get_relative_to()
                .is_some_and(|widget| same_widget(&widget, &button.widget())),
            "set_popover anchors the popover to the button"
        );
        assert_eq!(popover.get_position(), PopoverPosition::Bottom);
        button.set_direction(MenuButtonDirection::Up).unwrap();
        assert_eq!(popover.get_position(), PopoverPosition::Top);
        button.set_direction(MenuButtonDirection::Right).unwrap();
        assert_eq!(popover.get_position(), PopoverPosition::Right);
        button.set_direction(MenuButtonDirection::Down).unwrap();
        let log = NameLog::default();
        record_closed(&popover, &log);
        scene.click(&button.widget());
        assert!(scene.settle_until(|| button.body().is_active()));
        wait_shown(&scene, &popover);
        popover.popdown().unwrap();
        assert_eq!(log.count("closed"), 1);
        assert!(
            scene.settle_until(|| !button.body().is_active()),
            "the closed popover releases the toggle"
        );
        button.body().set_active(true).unwrap();
        wait_shown(&scene, &popover);
        button.body().set_active(false).unwrap();
        assert!(scene.settle_until(|| !popover.widget().is_visible()));
        assert_eq!(log.count("closed"), 2);
    });
}

#[test]
fn a_menu_button_pops_its_menu_and_a_cancel_releases_the_toggle() {
    on_scenario_stack(|| {
        let menus = MenuScene::open();
        let button = MenuButton::new();
        button.set_caption("menu").unwrap();
        // Reuse the scene's anchor slot: the menu button replaces the anchor's content.
        let (menu, items) = menus.menu(&["One", "Two"]);
        button.set_popup(Some(&menu)).unwrap();
        assert!(
            menu.get_attach_widget()
                .is_some_and(|widget| same_widget(&widget, &button.widget()))
        );
        let column = WidgetBox::new(BoxOrientation::Vertical, 0);
        column.add(OwnedWidget::new(button.clone())).unwrap();
        menus
            .scene
            .window
            .set_child(Some(&OwnedWidget::new(column)))
            .unwrap();
        menus.scene.toplevel().show_all().unwrap();
        assert!(menus.scene.settle_until(
            || button.widget().get_mapped() && button.widget().allocation().width > 1
        ));
        menus.scene.focus_native();
        let log = NameLog::default();
        let sink = log.clone();
        items[0].connect_activate(move |_| sink.push("One:activate"));
        menus.scene.click(&button.widget());
        assert!(menus.scene.settle_until(|| button.body().is_active()));
        menus.wait_shown(&menu);
        menus.scene.key("Escape");
        assert!(menus.wait_hidden(&menu));
        assert!(
            menus.scene.settle_until(|| !button.body().is_active()),
            "the menu's deactivate releases the toggle"
        );
        // Keyboard activation pops the menu up with its first item selected.
        button.widget().grab_focus().unwrap();
        menus.scene.key("space");
        menus.wait_shown(&menu);
        assert!(
            menus
                .scene
                .settle_until(|| menu.shell().get_selected_item().is_some())
        );
        menus.scene.key("Return");
        assert!(menus.scene.settle_until(|| log.count("One:activate") == 1));
        assert!(menus.wait_hidden(&menu));
        assert!(menus.scene.settle_until(|| !button.body().is_active()));
    });
}

#[test]
fn popover_menu_switches_submenus_and_notifies_visible_submenu() {
    let menu = PopoverMenu::new().unwrap();
    let main = Button::new("main page");
    let more = Button::new("more page");
    main.widget().show().unwrap();
    more.widget().show().unwrap();
    let main_page = menu.add(OwnedWidget::new(main.clone())).unwrap();
    let more_page = menu.add(OwnedWidget::new(more.clone())).unwrap();
    menu.set_page_submenu(main_page, Some("main")).unwrap();
    menu.set_page_submenu(more_page, Some("more")).unwrap();
    let log = NameLog::default();
    let sink = log.clone();
    menu.connect_visible_submenu_changed(move |change| {
        sink.push(&format!("visible-submenu:{:?}", change.visible_submenu));
    });
    menu.open_submenu("more").unwrap();
    assert_eq!(menu.visible_submenu().as_deref(), Some("more"));
    menu.open_submenu("more").unwrap();
    menu.set_visible_submenu(Some("main")).unwrap();
    assert_eq!(menu.visible_submenu().as_deref(), Some("main"));
    assert_eq!(
        take(&log),
        [
            "visible-submenu:Some(\"more\")",
            "visible-submenu:Some(\"main\")"
        ]
    );
    // gtk_stack_set_visible_child_name warns about an unknown name and changes nothing.
    let _ = menu.open_submenu("missing");
    assert!(log.names().is_empty());
    assert_eq!(menu.visible_submenu().as_deref(), Some("main"));
}
