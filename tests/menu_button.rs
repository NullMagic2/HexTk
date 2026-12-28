//! Native MenuButton content and popup lifecycle.
use hex_toolkit::menu::{Menu, MenuEnvironment, MenuItem};
use hex_toolkit::menu_button::{MenuButton, MenuButtonDirection};
use hex_toolkit::widget::{ButtonImagePosition, Label};
use hex_toolkit::widget_object::OwnedWidget;

fn popup() -> Menu {
    let menu = Menu::new(&MenuEnvironment::default()).unwrap();
    let item = MenuItem::new_with_label("New note").unwrap();
    menu.shell().append(&item).unwrap();
    OwnedWidget::new(item).show_all().unwrap();
    menu
}

fn arrow(btn: &MenuButton) -> String {
    btn.arrow_image()
        .unwrap()
        .get_icon_name()
        .0
        .unwrap()
        .to_string()
}

#[test]
fn caption_uses_native_button_image_and_preserves_custom_children() {
    let btn = MenuButton::new();
    assert!(!btn.widget().is_sensitive());
    assert_eq!(arrow(&btn), "pan-down-symbolic");
    btn.set_caption("Options").unwrap();
    btn.set_caption("More options").unwrap();
    let button = btn.body().button();
    assert_eq!(button.caption_label().unwrap().text(), "More options");
    assert_eq!(button.image_position(), ButtonImagePosition::Right);
    assert_eq!(button.image_spacing(), 9);
    assert!(button.always_show_image());
    assert_eq!(arrow(&btn), "pan-down-symbolic");
    let custom = Label::new("Custom");
    btn.set_child(Some(&OwnedWidget::new(custom.clone())))
        .unwrap();
    btn.set_direction(MenuButtonDirection::Left).unwrap();
    assert!(btn.arrow_image().is_none());
    assert!(button.image().is_none());
    custom.set_text("Updated").unwrap();
    assert_eq!(
        button
            .get_child()
            .unwrap()
            .downcast_ref::<Label>()
            .unwrap()
            .text(),
        "Updated"
    );
    btn.reset_caption().unwrap();
    assert_eq!(arrow(&btn), "pan-start-symbolic");
}

#[test]
fn caption_and_chevron_share_activation_and_dismissal() {
    let btn = MenuButton::new();
    btn.set_caption("Options").unwrap();
    let menu = popup();
    btn.set_popup(Some(&menu)).unwrap();
    OwnedWidget::new(btn.clone()).show_all().unwrap();
    assert!(btn.widget().is_sensitive());
    let closed = btn.widget().get_preferred_width().unwrap();
    for close_directly in [true, false] {
        btn.body().button().clicked().unwrap();
        assert!(btn.take_error().is_none());
        assert!(btn.body().is_active());
        assert!(menu.widget().is_visible());
        assert_eq!(arrow(&btn), "pan-up-symbolic");
        assert_eq!(closed, btn.widget().get_preferred_width().unwrap());
        if close_directly {
            menu.popdown().unwrap();
        } else {
            menu.shell().deactivate().unwrap();
        }
        assert!(!menu.widget().is_visible());
        assert!(!btn.body().is_active());
        assert_eq!(arrow(&btn), "pan-down-symbolic");
    }
    btn.set_direction(MenuButtonDirection::Right).unwrap();
    btn.body().set_active(true).unwrap();
    assert_eq!(arrow(&btn), "pan-start-symbolic");
    btn.set_popup(None).unwrap();
    assert_eq!(arrow(&btn), "pan-end-symbolic");
    assert!(!btn.widget().is_sensitive());
}
