//! Module: hex_toolkit.tests.verify_smoke.s04.popovers
//! Purpose: Smoke Popover, PopoverMenu, MenuBar, MenuButton, ModelButton and Activatable.
//! Created: 2026-11-16
//! Architecture: Anchors and bars run in the shared offscreen host; popovers pop up over a
//! mapped anchor. Notify names come from each class's own change signal or the widget notify
//! signal; Activatable is exercised through MenuItem, its menu proxy implementation.

use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack, same_widget};
use hex_toolkit::action::{Action, ActionEnvironment, Activatable};
use hex_toolkit::application::{ApplicationMenu, ApplicationMenuItem};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::geometry::GdkRectangle;
use hex_toolkit::image::ImageGicon;
use hex_toolkit::menu::{
    Menu, MenuBar, MenuBarProperty, MenuEnvironment, MenuItem, MenuItemProperty, MenuPackDirection,
};
use hex_toolkit::menu_button::{
    MenuButton, MenuButtonDirection, MenuButtonError, MenuButtonProperty, MenuButtonValue,
};
use hex_toolkit::model_button::{ModelButton, ModelButtonRole, ModelButtonValue};
use hex_toolkit::popover::{
    Popover, PopoverConstraint, PopoverError, PopoverMenu, PopoverMenuValue, PopoverPosition,
    PopoverProperty, PopoverTransitionState, PopoverValue,
};
use hex_toolkit::widget::{Button, Label};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::{OwnedWidget, WidgetObject};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

const POINTING: GdkRectangle = GdkRectangle {
    x: 2,
    y: 3,
    width: 4,
    height: 5,
};
const ICON_NAME: &str = "document-open";

fn label(text: &str) -> OwnedWidget {
    let label = Label::new(text);
    label.widget().show().unwrap();
    OwnedWidget::new(label)
}

fn shown(object: impl WidgetObject + 'static) -> OwnedWidget {
    let owned = OwnedWidget::new(object);
    owned.widget_state().show().unwrap();
    owned
}

fn menu_model() -> ApplicationMenu {
    let item = |text: &str| ApplicationMenuItem {
        label: text.to_owned(),
        action: None,
        submenu: None,
    };
    ApplicationMenu::new(Some("smoke-menu"), vec![item("Open"), item("Close")]).unwrap()
}

fn popover_name(property: PopoverProperty) -> &'static str {
    match property {
        PopoverProperty::RelativeTo => "relative-to",
        PopoverProperty::PointingTo => "pointing-to",
        PopoverProperty::Position => "position",
        PopoverProperty::Modal => "modal",
        PopoverProperty::ConstrainTo => "constrain-to",
        PopoverProperty::TransitionsEnabled => "transitions-enabled",
    }
}

#[test]
fn popover_defaults_round_trips_and_popup() {
    on_scenario_stack(|| {
        let popover = Popover::new(None).unwrap();
        assert!(popover.get_relative_to().is_none());
        assert!(popover.get_pointing_to().is_none());
        assert_eq!(popover.get_position(), PopoverPosition::Top);
        assert_eq!(popover.get_constrain_to(), PopoverConstraint::Window);
        assert!(popover.get_modal());
        assert!(popover.get_transitions_enabled());
        assert!(popover.get_default_widget().is_none());
        assert_eq!(popover.transition_state(), PopoverTransitionState::Hidden);
        // gtk_popover_popup shows an unanchored popover too (visible, never mapped; gtk-k10).
        popover.popup().unwrap();
        assert!(popover.widget().is_visible() && !popover.widget().get_mapped());
        popover.popdown().unwrap();

        let log = NameLog::default();
        let sink = log.clone();
        popover.connect_changed(move |change| sink.push(popover_name(change.property)));
        for _ in 0..2 {
            popover.set_pointing_to(Some(POINTING)).unwrap();
            popover.set_position(PopoverPosition::Bottom).unwrap();
            popover.set_constrain_to(PopoverConstraint::None).unwrap();
            popover.set_modal(false).unwrap();
            popover.set_transitions_enabled(false).unwrap();
        }
        assert_eq!(popover.get_pointing_to(), Some(POINTING));
        assert_eq!(popover.get_position(), PopoverPosition::Bottom);
        assert_eq!(popover.get_constrain_to(), PopoverConstraint::None);
        assert!(!popover.get_modal() && !popover.get_transitions_enabled());
        // gtk_popover_set_pointing_to notifies on every call (gtk-k10 popover probe).
        assert_eq!(log.count("pointing-to"), 2);
        for name in ["position", "constrain-to", "modal", "transitions-enabled"] {
            assert_eq!(log.count(name), 1, "{name}");
        }
        let negative = GdkRectangle {
            width: -1,
            ..POINTING
        };
        // GTK has no size guard on pointing-to: a negative width is stored (gtk-k10).
        popover.set_pointing_to(Some(negative)).unwrap();
        assert_eq!(popover.get_pointing_to(), Some(negative));
        popover.set_pointing_to(Some(POINTING)).unwrap();
        assert!(matches!(
            popover.set_property(
                PopoverProperty::Modal,
                PopoverValue::Position(PopoverPosition::Left)
            ),
            Err(PopoverError::WrongValue)
        ));
        assert!(matches!(
            popover.property(PopoverProperty::Position),
            PopoverValue::Position(PopoverPosition::Bottom)
        ));

        let default = Button::new_with_label("Default");
        default.widget().set_can_default(true).unwrap();
        let default = OwnedWidget::new(default);
        popover.set_default_widget(Some(&default)).unwrap();
        assert!(popover.get_default_widget().is_some());
        let plain = label("not a default");
        assert!(matches!(
            popover.set_default_widget(Some(&plain)),
            Err(PopoverError::InvalidDefault)
        ));
        popover.set_default_widget(None).unwrap();
        assert!(popover.get_default_widget().is_none());
        popover.set_child(Some(&label("content"))).unwrap();
        assert!(popover.child().is_some());

        let anchor = shown(Button::new_with_label("Anchor"));
        let host = OffscreenHost::new();
        host.map(&anchor);
        popover
            .set_relative_to(Some(&anchor.widget_state()))
            .unwrap();
        assert!(
            popover
                .get_relative_to()
                .is_some_and(|relative| same_widget(&relative, &anchor.widget_state()))
        );
        // A first anchor notifies relative-to once; replacing one notifies twice (probes
        // gtk2-r08 popedge and fin-last popanchor).
        assert_eq!(log.count("relative-to"), 1);
        let closed = Rc::new(Cell::new(0));
        let counter = closed.clone();
        popover.connect_closed(move |_| counter.set(counter.get() + 1));
        popover.popup().unwrap();
        assert_eq!(popover.transition_state(), PopoverTransitionState::Shown);
        assert!(popover.widget().is_visible());
        popover.popup().unwrap();
        popover.popdown().unwrap();
        popover.popdown().unwrap();
        assert_eq!(closed.get(), 1, "closed is emitted once");
        assert!(!popover.widget().is_visible());
        assert_eq!(popover.transition_state(), PopoverTransitionState::Hidden);

        host.unmap_and_destroy(&anchor);
        assert!(
            popover
                .get_relative_to()
                .is_some_and(|anchor| anchor.is_destroyed()),
            "GTK keeps a destroyed anchor (probe fin-last popanchor)"
        );
        popover.widget().destroy();
        assert!(popover.child().is_none(), "destroy drops the content");
        assert_eq!(
            popover.get_position(),
            PopoverPosition::Bottom,
            "getters after destroy"
        );
        assert!(popover.set_modal(true).is_err());
    });
}

#[test]
fn popover_model_and_popover_menu_submenus() {
    on_scenario_stack(|| {
        let model = menu_model();
        let popover = Popover::new_from_model(None, &model).unwrap();
        assert!(popover.bound_model().is_some());
        assert!(popover.model_stack().is_some(), "the model builds a stack");
        popover.bind_model(None, None).unwrap();
        assert!(popover.bound_model().is_none());
        assert!(
            popover
                .bind_model(Some(&model), Some("bad namespace"))
                .is_err()
        );
        popover.bind_model(Some(&model), Some("app")).unwrap();
        assert!(popover.model_stack().is_some());
        popover.widget().destroy();

        let menu = PopoverMenu::new().unwrap();
        assert_eq!(
            menu.widget().style_class().get_type_name(),
            "GtkPopoverMenu"
        );
        assert!(menu.visible_submenu().is_none());
        let changes = NameLog::default();
        let sink = changes.clone();
        menu.connect_visible_submenu_changed(move |change| {
            sink.push(change.visible_submenu.as_deref().unwrap_or("none"))
        });
        menu.add(label("main page")).unwrap();
        let second = menu.add(label("second page")).unwrap();
        menu.set_page_submenu(second, Some("more")).unwrap();
        assert_eq!(menu.visible_submenu().as_deref(), Some("main"));
        menu.open_submenu("more").unwrap();
        assert_eq!(menu.visible_submenu().as_deref(), Some("more"));
        assert_eq!(changes.count("more"), 1);
        menu.open_submenu("missing").unwrap();
        assert_eq!(
            menu.visible_submenu().as_deref(),
            Some("more"),
            "unknown is ignored"
        );
        assert!(menu.open_submenu("bad\0name").is_err());
        menu.set_property(PopoverMenuValue::VisibleSubmenu(Some("main".to_owned())))
            .unwrap();
        assert_eq!(
            menu.property(),
            PopoverMenuValue::VisibleSubmenu(Some("main".to_owned()))
        );
        menu.remove_page(second).unwrap();
        menu.widget().destroy();
        assert!(menu.open_submenu("main").is_err(), "destroyed menu");
    });
}

#[test]
fn menu_bar_pack_directions_items_and_lifecycle() {
    on_scenario_stack(|| {
        let environment = MenuEnvironment::default();
        let bar = MenuBar::new(&environment);
        assert_eq!(bar.get_pack_direction(), MenuPackDirection::LeftToRight);
        assert_eq!(
            bar.get_child_pack_direction(),
            MenuPackDirection::LeftToRight
        );
        let log = NameLog::default();
        let sink = log.clone();
        bar.connect_property_changed(move |change| {
            sink.push(match change.property {
                MenuBarProperty::PackDirection => "pack-direction",
                MenuBarProperty::ChildPackDirection => "child-pack-direction",
            })
        });
        for _ in 0..2 {
            bar.set_pack_direction(MenuPackDirection::RightToLeft)
                .unwrap();
            bar.set_child_pack_direction(MenuPackDirection::TopToBottom)
                .unwrap();
        }
        assert_eq!(bar.get_pack_direction(), MenuPackDirection::RightToLeft);
        assert_eq!(
            bar.property(MenuBarProperty::ChildPackDirection),
            MenuPackDirection::TopToBottom
        );
        assert_eq!(log.count("pack-direction"), 1);
        assert_eq!(log.count("child-pack-direction"), 1);

        let item = MenuItem::new_with_label("File").unwrap();
        item.widget().show().unwrap();
        bar.shell().append(&item).unwrap();
        assert_eq!(bar.shell().items().len(), 1);
        OffscreenHost::cycle(&shown(bar.clone()));
        assert_eq!(bar.get_pack_direction(), MenuPackDirection::RightToLeft);

        let from_model = MenuBar::new_from_model(&environment, &menu_model()).unwrap();
        assert_eq!(
            from_model.shell().items().len(),
            2,
            "one item per model entry"
        );
        OffscreenHost::cycle(&shown(from_model.clone()));
    });
}

#[test]
fn menu_button_sources_direction_and_lifecycle() {
    on_scenario_stack(|| {
        let button = MenuButton::new();
        assert!(button.get_popup().is_none() && button.get_popover().is_none());
        assert!(button.get_menu_model().is_none());
        assert!(button.get_align_widget().is_none());
        assert_eq!(button.get_direction(), MenuButtonDirection::Down);
        assert!(button.get_use_popover());
        assert!(
            !button.widget().is_sensitive(),
            "insensitive without a source"
        );
        assert!(button.arrow_image().is_some());

        let log = NameLog::default();
        let sink = log.clone();
        button.connect_changed(move |property| {
            sink.push(match property {
                MenuButtonProperty::Popup => "popup",
                MenuButtonProperty::Popover => "popover",
                MenuButtonProperty::Direction => "direction",
                MenuButtonProperty::AlignWidget => "align-widget",
                MenuButtonProperty::MenuModel => "menu-model",
                MenuButtonProperty::UsePopover => "use-popover",
            })
        });
        for _ in 0..2 {
            button.set_direction(MenuButtonDirection::Up).unwrap();
            button.set_use_popover(false).unwrap();
        }
        assert_eq!(button.get_direction(), MenuButtonDirection::Up);
        assert!(!button.get_use_popover());
        assert_eq!(log.count("direction"), 1);
        assert_eq!(log.count("use-popover"), 1);

        let popover = Popover::new(None).unwrap();
        button.set_popover(Some(&popover)).unwrap();
        button.set_popover(Some(&popover)).unwrap();
        // GTK 3.24 (gtk-k08 buttons2 probe): gtk_menu_button_set_popover notifies on every call.
        assert_eq!(log.count("popover"), 2);
        assert!(button.widget().is_sensitive());
        assert!(
            popover
                .get_relative_to()
                .is_some_and(|relative| same_widget(&relative, &button.widget()))
        );
        assert_eq!(popover.get_position(), PopoverPosition::Top, "direction up");

        let menu = Menu::new(&MenuEnvironment::default()).unwrap();
        button.set_popup(Some(&menu)).unwrap();
        assert!(button.get_popup().is_some());
        assert!(button.get_popover().is_none(), "one source at a time");
        button.set_popup(None).unwrap();
        assert!(button.get_popup().is_none());

        button.set_menu_model(Some(&menu_model())).unwrap();
        assert!(button.get_menu_model().is_some());
        assert!(
            button.get_popup().is_some(),
            "use-popover false builds a menu"
        );
        button.set_use_popover(true).unwrap();
        assert!(
            button.get_popover().is_some(),
            "the model rebuilds as a popover"
        );
        assert!(matches!(
            button.property(MenuButtonProperty::MenuModel),
            MenuButtonValue::MenuModel(Some(_))
        ));
        button.set_menu_model(None).unwrap();
        assert!(button.get_menu_model().is_none() && button.get_popover().is_none());

        let stranger = Label::new("stranger");
        assert!(matches!(
            button.set_align_widget(Some(&stranger.widget())),
            Err(MenuButtonError::InvalidAlignment)
        ));
        let holder = WidgetBox::new(BoxOrientation::Horizontal, 0);
        holder.add(shown(button.clone())).unwrap();
        button.set_align_widget(Some(&holder.widget())).unwrap();
        assert!(
            button
                .get_align_widget()
                .is_some_and(|align| same_widget(&align, &holder.widget()))
        );
        assert_eq!(log.count("align-widget"), 1);
        button.set_align_widget(None).unwrap();
        assert!(button.get_align_widget().is_none());

        OffscreenHost::cycle(&shown(holder.clone()));
        assert!(
            button.widget().is_destroyed(),
            "destroying the holder destroys the button"
        );
        assert!(button.get_menu_model().is_none(), "getters after destroy");
    });
}

#[test]
fn model_button_properties_and_lifecycle() {
    on_scenario_stack(|| {
        let button = ModelButton::new().unwrap();
        assert!(matches!(
            button.get_property("role"),
            Ok(ModelButtonValue::Role(ModelButtonRole::Normal))
        ));
        for name in ["active", "centered", "iconic", "inverted", "use-markup"] {
            assert!(
                matches!(button.get_property(name), Ok(ModelButtonValue::Bool(false))),
                "{name}"
            );
        }
        assert!(matches!(
            button.get_property("menu-name"),
            Ok(ModelButtonValue::Text(None))
        ));
        assert!(matches!(
            button.get_property("text"),
            Ok(ModelButtonValue::Text(Some(text))) if text.is_empty()
        ));
        assert!(matches!(
            button.get_property("icon"),
            Ok(ModelButtonValue::Icon(None))
        ));
        assert!(button.get_property("missing").is_err());

        let log = NameLog::default();
        let sink = log.clone();
        button.connect_changed(move |name| sink.push(name));
        for _ in 0..2 {
            button
                .set_property("role", ModelButtonValue::Role(ModelButtonRole::Check))
                .unwrap();
            for name in ["active", "centered", "iconic", "inverted", "use-markup"] {
                button
                    .set_property(name, ModelButtonValue::Bool(true))
                    .unwrap();
            }
        }
        for name in [
            "role",
            "active",
            "centered",
            "iconic",
            "inverted",
            "use-markup",
        ] {
            assert_eq!(log.count(name), 1, "{name}");
            assert!(!matches!(
                button.get_property(name),
                Ok(ModelButtonValue::Bool(false))
            ));
        }
        button
            .set_property("text", ModelButtonValue::Text(Some("_Open".to_owned())))
            .unwrap();
        assert!(matches!(
            button.get_property("text"),
            Ok(ModelButtonValue::Text(Some(text))) if text == "Open"
        ));
        button
            .set_property("menu-name", ModelButtonValue::Text(Some("more".to_owned())))
            .unwrap();
        assert!(matches!(
            button.get_property("menu-name"),
            Ok(ModelButtonValue::Text(Some(name))) if name == "more"
        ));
        let icon = Arc::new(ImageGicon::Themed(Arc::from([Arc::<str>::from(ICON_NAME)])));
        button
            .set_property("icon", ModelButtonValue::Icon(Some(icon)))
            .unwrap();
        assert!(matches!(
            button.get_property("icon"),
            Ok(ModelButtonValue::Icon(Some(_)))
        ));
        assert_eq!(log.count("text"), 1);
        assert_eq!(log.count("menu-name"), 1);
        assert_eq!(log.count("icon"), 1);
        assert!(
            button
                .set_property("role", ModelButtonValue::Bool(true))
                .is_err()
        );

        OffscreenHost::cycle(&shown(button.clone()));
        assert!(matches!(
            button.get_property("role"),
            Ok(ModelButtonValue::Role(ModelButtonRole::Check))
        ));
    });
}

#[test]
fn activatable_related_action_through_menu_item() {
    on_scenario_stack(|| {
        let environment = ActionEnvironment::default();
        let action = Action::new(&environment, "open", Some("_Open"), None, None).unwrap();
        let item = MenuItem::new_with_label("Item").unwrap();
        let proxy: &dyn Activatable = &item;
        assert!(proxy.get_related_action().is_none());
        assert!(proxy.get_use_action_appearance());

        let log = NameLog::default();
        let sink = log.clone();
        item.connect_changed(move |change| match change.property {
            MenuItemProperty::RelatedAction => sink.push("related-action"),
            MenuItemProperty::UseActionAppearance => sink.push("use-action-appearance"),
            _ => {}
        });
        for _ in 0..2 {
            proxy.set_related_action(Some(&action)).unwrap();
        }
        assert!(
            proxy
                .get_related_action()
                .is_some_and(|related| related.same_action(&action))
        );
        assert_eq!(log.count("related-action"), 1);
        assert_eq!(
            item.get_label().unwrap().as_deref(),
            Some("_Open"),
            "the action appearance is synced"
        );
        for _ in 0..2 {
            proxy.set_use_action_appearance(false).unwrap();
        }
        assert!(!proxy.get_use_action_appearance());
        assert_eq!(log.count("use-action-appearance"), 1);
        proxy.set_related_action(None).unwrap();
        assert!(proxy.get_related_action().is_none());
        assert_eq!(log.count("related-action"), 2);

        item.widget().show().unwrap();
        OffscreenHost::cycle(&OwnedWidget::new(item.clone()));
        assert!(!proxy.get_use_action_appearance(), "getters after destroy");
    });
}

#[test]
fn menu_button_requests_its_arrow_size() {
    on_scenario_stack(|| {
        let button = MenuButton::new();
        button.set_caption("Menu").unwrap();
        let owned = shown(button.clone());
        let host = OffscreenHost::new();
        host.map(&owned);
        let width = button.widget().get_preferred_width().unwrap();
        assert!(width.minimum > 0, "GTK requests the caption label size");
        host.unmap_and_destroy(&owned);
    });
}
