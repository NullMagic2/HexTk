//! Module: hex_toolkit.tests.verify_v10_menus.smoke
//! Purpose: A menu opened with popup_at_widget maps its own popup toplevel on the X server.
//! Created: 2026-11-13
//! Architecture: Uses the shared fixture; the anchor lives in a realized native toplevel.

use crate::v10_harness::Fixture;
use hex_toolkit::gdk_window::GdkGravity;
use hex_toolkit::{Menu, MenuItem, OwnedWidget};

#[test]
fn popup_maps() {
    crate::v10_harness::on_scenario_stack(popup_maps_scenario);
}

fn popup_maps_scenario() {
    let fixture = Fixture::new();
    let window = hex_toolkit::Window::with_type_environment(
        hex_toolkit::WindowType::Toplevel,
        &fixture.environment(),
    )
    .unwrap();
    // Menu items measure their label captions; the popup takes its font services from the
    // transient parent, so the anchor window carries them.
    crate::v10_harness::bind_text_services(&window.widget());
    let button = hex_toolkit::Button::new("Anchor");
    button.widget().set_visible(true).unwrap();
    window
        .set_child(Some(&OwnedWidget::new(button.clone())))
        .unwrap();
    window.widget().show().unwrap();
    assert!(fixture.settle_until(|| window.widget().get_mapped()));

    // Placement needs the screen's monitors, loaded when the display opens.
    let screen = window.get_screen().unwrap();
    assert_eq!(screen.get_n_monitors(), 1);
    assert!(
        screen
            .get_monitor(0)
            .is_some_and(|monitor| monitor.is_valid())
    );
    let menu = Menu::new(&fixture.menus()).unwrap();
    let toplevel = menu.toplevel().expect("a menu owns its popup toplevel");
    assert_eq!(toplevel.get_window_type(), hex_toolkit::WindowType::Popup);
    let item = MenuItem::new_with_label("One").unwrap();
    item.widget().set_visible(true).unwrap();
    menu.shell().append(&item).unwrap();
    menu.popup_at_widget(
        &button.widget(),
        GdkGravity::SouthWest,
        GdkGravity::NorthWest,
    )
    .unwrap();
    assert!(menu.widget().is_visible());
    let mapped = fixture.settle_until(|| toplevel.widget().get_mapped());
    assert!(
        mapped,
        "popup failed: {:?}",
        menu.shell().take_class_error()
    );
    assert!(fixture.settle_until(|| menu.widget().get_mapped()));
    assert!(fixture.settle_until(|| item.widget().get_mapped()));
    assert!(
        toplevel
            .transient_for()
            .is_some_and(|parent| crate::v10_harness::same_widget(
                &parent.widget(),
                &window.widget()
            ))
    );

    menu.popdown().unwrap();
    assert!(fixture.settle_until(|| !toplevel.widget().get_mapped()));
    assert!(!menu.widget().is_visible());
}

/// popup_maps without the harness's bind_text_services: nothing in the anchor window, the menu
/// or its popup binds font services, so captions measure with the default font map as in GTK.
#[test]
fn popup_maps_without_bound_text_services() {
    crate::v10_harness::on_scenario_stack(popup_maps_without_bound_text_services_scenario);
}

fn popup_maps_without_bound_text_services_scenario() {
    let fixture = Fixture::new();
    let window = hex_toolkit::Window::with_type_environment(
        hex_toolkit::WindowType::Toplevel,
        &fixture.environment(),
    )
    .unwrap();
    let button = hex_toolkit::Button::new("Anchor");
    button.widget().set_visible(true).unwrap();
    window
        .set_child(Some(&OwnedWidget::new(button.clone())))
        .unwrap();
    window.widget().show().unwrap();
    assert!(fixture.settle_until(|| window.widget().get_mapped()));

    let menu = Menu::new(&fixture.menus()).unwrap();
    let toplevel = menu.toplevel().expect("a menu owns its popup toplevel");
    let item = MenuItem::new_with_label("One").unwrap();
    item.widget().set_visible(true).unwrap();
    menu.shell().append(&item).unwrap();
    for widget in [window.widget(), menu.widget(), toplevel.widget()] {
        assert!(widget.get_font_map().is_none());
        assert!(widget.get_label_render_services().is_none());
    }
    menu.popup_at_widget(
        &button.widget(),
        GdkGravity::SouthWest,
        GdkGravity::NorthWest,
    )
    .unwrap();
    let mapped = fixture.settle_until(|| toplevel.widget().get_mapped());
    assert!(
        mapped,
        "popup failed: {:?}",
        menu.shell().take_class_error()
    );
    assert!(fixture.settle_until(|| item.widget().get_mapped()));
    let (minimum, _) = item.widget().get_preferred_size().unwrap();
    assert!(minimum.width > 0 && minimum.height > 0, "{minimum:?}");

    menu.popdown().unwrap();
    assert!(fixture.settle_until(|| !toplevel.widget().get_mapped()));
}
