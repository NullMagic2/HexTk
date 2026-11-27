//! Module: hex_toolkit.tests.verify_deep.d05.popup
//! Purpose: Verify GTK 3.24 popup menus on Xvfb: placement and popped-up values for widget,
//! rectangle and pointer anchors (with flipping at the screen edge), and the MenuShell
//! signal order for keyboard navigation, Escape, Return, space, clicks on items, clicks
//! outside the menu, hovering and submenus opened with Right.
//! Created: 2026-11-17
//! Architecture: Each scenario opens a MenuScene (d01 Scene with an anchor Button), pops a
//! Menu up through the public API, drives XTEST keys and clicks and waits with bounded
//! settling for the recorded "label:signal" sequence.

use crate::deep_d01_harness::{PRIMARY_BUTTON, QUIET_PERIOD, SETTLE_DEADLINE};
use crate::deep_d05_harness::{
    MenuScene, append_item, record_item, record_shell, selected_label, take,
};
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::gdk_window::GdkGravity;
use hex_toolkit::geometry::{GdkRectangle, PixelRect};
use hex_toolkit::menu::{CheckMenuItem, Menu, MenuNativePopupAnchor, MenuPoppedUpGeometry};
use hex_toolkit::widget::{WidgetEventKind, WidgetState};
use std::cell::RefCell;
use std::rc::Rc;

/// Height of the xvfb-run screen ("-screen 0 1280x1024x24").
const SCREEN_HEIGHT: i32 = 1024;
/// A rectangle this close to the bottom edge leaves no room for a menu below it.
const BOTTOM_MARGIN: i32 = 4;
const ANCHOR_RECT_SIDE: i32 = 2;

/// The root origin of a realized widget's GdkWindow.
fn root_origin(scene: &MenuScene, widget: &WidgetState) -> (i64, i64) {
    let window = widget.get_window().expect("realized widget");
    let point = scene
        .scene
        .runtime
        .context()
        .wait_future(window.get_origin(), SETTLE_DEADLINE)
        .expect("origin reply arrives")
        .expect("origin query succeeds");
    (i64::from(point.native_x), i64::from(point.native_y))
}

/// Records every popped-up emission's geometry.
fn record_popped_up(menu: &Menu) -> Rc<RefCell<Vec<MenuPoppedUpGeometry>>> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    menu.connect_popped_up(move |event| sink.borrow_mut().push(event.geometry));
    seen
}

fn final_rect(seen: &Rc<RefCell<Vec<MenuPoppedUpGeometry>>>) -> PixelRect {
    seen.borrow()
        .last()
        .and_then(|geometry| geometry.final_rect)
        .expect("popped-up reports the final rectangle")
}

/// Presses one key and waits until the selection label matches.
fn key_selects(scene: &MenuScene, menu: &Menu, chord: &str, expected: &str) {
    scene.scene.key(chord);
    assert!(
        scene
            .scene
            .settle_until(|| selected_label(&menu.shell()) == expected),
        "{chord} selects {expected}, got {} ({:?})",
        selected_label(&menu.shell()),
        menu.shell().take_class_error()
    );
}

#[test]
fn popup_at_widget_emits_popped_up_with_the_rect_below_the_anchor() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, _items) = scene.menu(&["One", "Two"]);
        let seen = record_popped_up(&menu);
        scene.popup_below_anchor(&menu);
        assert!(scene.scene.settle_until(|| !seen.borrow().is_empty()));
        scene.scene.settle_for(QUIET_PERIOD);
        assert_eq!(seen.borrow().len(), 1, "one popped-up per placement");
        let geometry = *seen.borrow().last().unwrap();
        assert!(!geometry.flipped_x && !geometry.flipped_y, "{geometry:?}");
        let placed = final_rect(&seen);
        let anchor = scene.anchor.widget();
        let (anchor_x, anchor_y) = root_origin(&scene, &scene.scene.toplevel());
        let allocation = anchor.allocation();
        // SouthWest of the anchor meets NorthWest of the menu.
        assert_eq!(placed.x(), anchor_x + i64::from(allocation.x));
        assert_eq!(
            placed.y(),
            anchor_y + i64::from(allocation.y + allocation.height)
        );
        let toplevel = menu.toplevel().unwrap().widget();
        assert_eq!(root_origin(&scene, &toplevel), (placed.x(), placed.y()));
        assert_eq!(
            i64::from(toplevel.allocation().width),
            i64::from(placed.width())
        );
        assert!(menu.shell().is_active(), "a popped-up menu is active");
        menu.popdown().unwrap();
        assert!(scene.wait_hidden(&menu));
        assert!(!menu.shell().is_active());
    });
}

#[test]
fn popup_at_rect_flips_above_a_rect_at_the_bottom_edge() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, _items) = scene.menu(&["One", "Two", "Three"]);
        menu.attach_to_widget(&scene.anchor.widget(), None).unwrap();
        let seen = record_popped_up(&menu);
        let (_, window_y) = root_origin(&scene, &scene.scene.toplevel());
        let rect_y = SCREEN_HEIGHT - BOTTOM_MARGIN - i32::try_from(window_y).unwrap();
        let rect = GdkRectangle {
            x: 0,
            y: rect_y,
            width: ANCHOR_RECT_SIDE,
            height: ANCHOR_RECT_SIDE,
        };
        menu.popup_at_rect(MenuNativePopupAnchor {
            rect,
            rect_anchor: GdkGravity::SouthWest,
            menu_anchor: GdkGravity::NorthWest,
        })
        .unwrap();
        scene.wait_shown(&menu);
        assert!(scene.scene.settle_until(|| !seen.borrow().is_empty()));
        let geometry = *seen.borrow().last().unwrap();
        assert!(geometry.flipped_y, "no room below: {geometry:?}");
        assert!(!geometry.flipped_x);
        let placed = final_rect(&seen);
        let rect_top = window_y + i64::from(rect_y);
        assert_eq!(
            placed.bottom(),
            rect_top,
            "flipped: the menu's bottom meets the rect's top"
        );
        menu.popdown().unwrap();
        assert!(scene.wait_hidden(&menu));
    });
}

#[test]
fn popup_at_pointer_in_a_press_handler_opens_south_east_of_the_pointer() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, _items) = scene.menu(&["One"]);
        let seen = record_popped_up(&menu);
        let error = Rc::new(RefCell::new(None));
        let (weak, sink) = (menu.downgrade(), error.clone());
        scene
            .anchor
            .widget()
            .connect_specific_event(WidgetEventKind::ButtonPress, move |event| {
                let menu = weak.upgrade().expect("menu alive");
                *sink.borrow_mut() = menu.popup_at_pointer(Some(&event.event)).err();
                true
            })
            .unwrap();
        let point = scene.scene.center_of(&scene.anchor.widget());
        scene.scene.press_at(point, PRIMARY_BUTTON);
        scene.scene.release(PRIMARY_BUTTON);
        scene.wait_shown(&menu);
        assert!(error.borrow().is_none(), "{:?}", error.borrow());
        assert!(scene.scene.settle_until(|| !seen.borrow().is_empty()));
        let (window_x, window_y) = root_origin(&scene, &scene.scene.toplevel());
        let placed = final_rect(&seen);
        // A 1x1 rectangle at the pointer, its south-east corner on the menu's north-west.
        assert_eq!(
            (placed.x(), placed.y()),
            (
                window_x + i64::from(point.0) + 1,
                window_y + i64::from(point.1) + 1
            )
        );
        menu.popdown().unwrap();
        assert!(scene.wait_hidden(&menu));
    });
}

#[test]
fn popup_at_pointer_without_any_event_is_refused() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, _items) = scene.menu(&["One"]);
        let seen = record_popped_up(&menu);
        assert!(menu.popup_at_pointer(None).is_err());
        scene.scene.settle_for(QUIET_PERIOD);
        assert!(seen.borrow().is_empty());
        assert!(!menu.widget().get_mapped());
        assert!(!menu.shell().is_active());
    });
}

#[test]
fn arrow_keys_move_the_selection_with_wrap_and_home_end_jump() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, _items) = scene.menu(&["A", "B", "C"]);
        scene.popup_below_anchor(&menu);
        let log = NameLog::default();
        record_shell(&menu.shell(), "menu", &log);
        assert_eq!(selected_label(&menu.shell()), "none");
        key_selects(&scene, &menu, "Down", "A");
        key_selects(&scene, &menu, "Down", "B");
        key_selects(&scene, &menu, "Down", "C");
        key_selects(&scene, &menu, "Down", "A");
        key_selects(&scene, &menu, "Up", "C");
        key_selects(&scene, &menu, "Home", "A");
        key_selects(&scene, &menu, "End", "C");
        let names = take(&log);
        assert_eq!(
            names,
            [
                "menu:move-current:next",
                "menu:move-selected:1",
                "menu:move-current:next",
                "menu:move-selected:1",
                "menu:move-current:next",
                "menu:move-selected:1",
                "menu:move-current:next",
                "menu:move-selected:1",
                "menu:move-current:prev",
                "menu:move-selected:-1",
            ],
            "move-selected runs even with no selection; Home and End move-scroll instead"
        );
        menu.popdown().unwrap();
        assert!(scene.wait_hidden(&menu));
    });
}

#[test]
fn escape_cancels_then_deselects_deactivates_and_signals_selection_done() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, items) = scene.menu(&["A", "B"]);
        scene.popup_below_anchor(&menu);
        key_selects(&scene, &menu, "Down", "A");
        let log = NameLog::default();
        record_shell(&menu.shell(), "menu", &log);
        record_item(&items[0], "A", &log);
        scene.scene.key("Escape");
        assert!(scene.wait_hidden(&menu));
        scene.scene.settle_for(QUIET_PERIOD);
        assert_eq!(
            take(&log),
            [
                "menu:cancel",
                "A:deselect",
                "menu:deactivate",
                "menu:selection-done"
            ]
        );
        assert!(!menu.shell().is_active());
    });
}

#[test]
fn return_deactivates_then_activates_the_selected_item_then_selection_done() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, items) = scene.menu(&["A", "B"]);
        scene.popup_below_anchor(&menu);
        key_selects(&scene, &menu, "Down", "A");
        key_selects(&scene, &menu, "Down", "B");
        let log = NameLog::default();
        record_shell(&menu.shell(), "menu", &log);
        record_item(&items[0], "A", &log);
        record_item(&items[1], "B", &log);
        scene.scene.key("Return");
        assert!(scene.wait_hidden(&menu));
        scene.scene.settle_for(QUIET_PERIOD);
        assert_eq!(
            take(&log),
            [
                "menu:activate-current:true",
                "B:deselect",
                "menu:deactivate",
                "B:activate",
                "menu:selection-done",
            ]
        );
    });
}

#[test]
fn space_on_a_check_item_toggles_it_and_still_hides_the_menu() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let menu = scene.new_menu();
        let check = CheckMenuItem::new_with_label("Check").unwrap();
        check.item().widget().show().unwrap();
        menu.shell().append(check.item()).unwrap();
        scene.popup_below_anchor(&menu);
        key_selects(&scene, &menu, "Down", "Check");
        let log = NameLog::default();
        record_shell(&menu.shell(), "menu", &log);
        record_item(check.item(), "check", &log);
        let sink = log.clone();
        check.connect_toggled(move |item| {
            sink.push(&format!("check:toggled:{}", item.get_active()));
        });
        scene.scene.key("space");
        // GtkCheckMenuItem keeps GtkMenuItem's hide_on_activate, so space (force_hide FALSE)
        // still deactivates the menu before the item activates.
        assert!(scene.wait_hidden(&menu));
        scene.scene.settle_for(QUIET_PERIOD);
        assert_eq!(
            take(&log),
            [
                "menu:activate-current:false",
                "check:deselect",
                "menu:deactivate",
                "check:toggled:true",
                "check:activate",
                "menu:selection-done",
            ]
        );
        assert!(check.get_active());
    });
}

#[test]
fn clicking_an_item_deactivates_then_activates_it_once() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, items) = scene.menu(&["A", "B", "C"]);
        scene.popup_below_anchor(&menu);
        scene.scene.settle_for(QUIET_PERIOD);
        let log = NameLog::default();
        record_shell(&menu.shell(), "menu", &log);
        record_item(&items[1], "B", &log);
        scene.click_item(&items[1]);
        assert!(scene.wait_hidden(&menu));
        scene.scene.settle_for(QUIET_PERIOD);
        assert_eq!(
            take(&log),
            [
                "B:select",
                "B:deselect",
                "menu:deactivate",
                "B:activate",
                "menu:selection-done"
            ]
        );
    });
}

#[test]
fn clicking_outside_the_menu_deactivates_without_cancel() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, items) = scene.menu(&["A", "B"]);
        scene.popup_below_anchor(&menu);
        scene.scene.settle_for(QUIET_PERIOD);
        let log = NameLog::default();
        record_shell(&menu.shell(), "menu", &log);
        record_item(&items[0], "A", &log);
        let clicked = NameLog::default();
        let sink = clicked.clone();
        scene
            .anchor
            .connect_clicked(move |_| sink.push("anchor:clicked"))
            .unwrap();
        // The anchor sits above the menu, so this point is outside it.
        scene.scene.click(&scene.anchor.widget());
        assert!(scene.wait_hidden(&menu));
        scene.scene.settle_for(QUIET_PERIOD);
        assert_eq!(take(&log), ["menu:deactivate", "menu:selection-done"]);
        assert!(
            clicked.names().is_empty(),
            "the menu grab swallows the click: {:?}",
            clicked.names()
        );
    });
}

#[test]
fn hovering_items_moves_the_selection_with_select_and_deselect() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, items) = scene.menu(&["A", "B"]);
        scene.popup_below_anchor(&menu);
        scene.scene.settle_for(QUIET_PERIOD);
        let log = NameLog::default();
        record_item(&items[0], "A", &log);
        record_item(&items[1], "B", &log);
        scene.hover_item(&items[0]);
        assert!(
            scene
                .scene
                .settle_until(|| selected_label(&menu.shell()) == "A")
        );
        scene.hover_item(&items[1]);
        assert!(
            scene
                .scene
                .settle_until(|| selected_label(&menu.shell()) == "B")
        );
        scene.scene.settle_for(QUIET_PERIOD);
        assert_eq!(take(&log), ["A:select", "A:deselect", "B:select"]);
        menu.popdown().unwrap();
        assert!(scene.wait_hidden(&menu));
        assert_eq!(take(&log), ["B:deselect"], "popdown deselects");
    });
}

#[test]
fn right_opens_the_submenu_selecting_its_first_item_and_left_returns() {
    on_scenario_stack(|| {
        let scene = MenuScene::open();
        let (menu, items) = scene.menu(&["Plain", "More"]);
        let submenu = scene.new_menu();
        let inner = append_item(&submenu.shell(), "Inner");
        append_item(&submenu.shell(), "Other");
        items[1].set_submenu(Some(&submenu)).unwrap();
        scene.popup_below_anchor(&menu);
        let log = NameLog::default();
        record_shell(&submenu.shell(), "sub", &log);
        record_item(&inner, "inner", &log);
        key_selects(&scene, &menu, "Down", "Plain");
        key_selects(&scene, &menu, "Down", "More");
        scene.scene.key("Right");
        assert!(
            scene
                .scene
                .settle_until(|| selected_label(&submenu.shell()) == "Inner")
        );
        scene.wait_shown(&submenu);
        assert!(
            submenu
                .shell()
                .get_parent_shell()
                .is_some_and(|parent| parent.id() == menu.shell().id())
        );
        assert_eq!(selected_label(&menu.shell()), "More", "the parent keeps it");
        scene.scene.key("Left");
        assert!(
            scene
                .scene
                .settle_until(|| selected_label(&submenu.shell()) == "none")
        );
        assert_eq!(selected_label(&menu.shell()), "More");
        // With no selection in the submenu, keys go to the parent shell.
        key_selects(&scene, &menu, "Up", "Plain");
        assert!(
            scene.wait_hidden(&submenu),
            "deselecting the parent item pops its submenu down"
        );
        let names = take(&log);
        assert_eq!(
            names,
            ["inner:select", "sub:move-current:parent", "inner:deselect"]
        );
        menu.popdown().unwrap();
        assert!(scene.wait_hidden(&menu));
    });
}
