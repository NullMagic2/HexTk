//! Module: hex_toolkit.tests.verify_v06_builder.menus
//! Purpose: Load a GMenu model next to a classic GtkMenuBar tree and assert the menu model
//! entries, menu item hierarchy, accelerators and the menu button model reference.
//! Created: 2026-11-13
//! Architecture: External scenarios over Builder, ApplicationMenu and menu widget APIs.

use hex_toolkit::accelerator::AcceleratorGroup;
use hex_toolkit::application::{ApplicationMenu, ApplicationMenuEntry};
use hex_toolkit::menu::{CheckMenuItem, Menu, MenuBar, MenuItem, SeparatorMenuItem};
use hex_toolkit::menu_button::MenuButton;
use hex_toolkit::variant::VariantValue;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::{Builder, BuilderCallback, BuilderSignalEvent, OwnedWidget, Window};
use std::cell::RefCell;
use std::rc::Rc;

const MENUS_UI: &str = include_str!("ui/menus.ui");
const ZOOM_IN_TARGET: i32 = 1;
const ZOOM_OUT_TARGET: i32 = -1;

fn load() -> Builder {
    Builder::from_string(MENUS_UI).expect("menus.ui loads")
}

fn app_menu(builder: &Builder) -> ApplicationMenu {
    builder
        .get_object("app_menu")
        .and_then(|object| object.object_ref::<ApplicationMenu>().cloned())
        .expect("app_menu is a GMenu model")
}

fn item(builder: &Builder, id: &str) -> MenuItem {
    builder
        .get_widget(id)
        .and_then(|widget| widget.downcast_ref::<MenuItem>().cloned())
        .expect("named GtkMenuItem")
}

/// Strips presentation wrappers (icon, accelerator, attributes) down to the entry itself.
fn core(entry: &ApplicationMenuEntry) -> &ApplicationMenuEntry {
    match entry {
        ApplicationMenuEntry::WithIcon { entry, .. }
        | ApplicationMenuEntry::WithAccelerator { entry, .. }
        | ApplicationMenuEntry::WithAttribute { entry, .. } => core(entry),
        other => other,
    }
}

fn section(entry: &ApplicationMenuEntry) -> (Option<String>, ApplicationMenu) {
    match core(entry) {
        ApplicationMenuEntry::Section { label, model } => (label.clone(), model.clone()),
        _ => panic!("expected a section"),
    }
}

fn named_action(entry: &ApplicationMenuEntry) -> (String, String, Option<VariantValue>) {
    match core(entry) {
        ApplicationMenuEntry::NamedAction {
            label,
            action,
            target,
            ..
        } => (
            label.clone(),
            action.clone(),
            target
                .as_ref()
                .and_then(|target| target.downcast_ref::<VariantValue>().cloned()),
        ),
        _ => panic!("expected an item with an action"),
    }
}

/// Widget identity: container child lists may hand out a fresh handle for the same body, so
/// both sides compare through the body the widget state owns.
fn same(left: &OwnedWidget, right: &OwnedWidget) -> bool {
    let body = |widget: &OwnedWidget| widget.widget_state().owned_body();
    match (body(left), body(right)) {
        (Some(left), Some(right)) => left.shares_object_with(&right),
        _ => false,
    }
}

fn children(widget: &OwnedWidget) -> Vec<OwnedWidget> {
    widget.children().expect("container children")
}

mod v06_menus {
    use super::*;

    #[test]
    fn menu_model_sections_items_and_targets_follow_the_definition() {
        let builder = load();
        let menu = app_menu(&builder);
        assert_eq!(menu.id(), Some("app_menu"));
        assert_eq!(menu.n_items(), 2);

        let (label, first) = section(&menu.entry(0).unwrap());
        assert_eq!(label, None);
        assert_eq!(first.n_items(), 1);
        let new_window = first.entry(0).unwrap();
        assert!(matches!(
            &new_window,
            ApplicationMenuEntry::WithAccelerator { accelerator, .. }
                if accelerator == "<Primary>n"
        ));
        let (label, action, target) = named_action(&new_window);
        assert_eq!(
            (label.as_str(), action.as_str()),
            ("_New Window", "app.new-window")
        );
        assert_eq!(target, None);

        let (label, view) = section(&menu.entry(1).unwrap());
        assert_eq!(label.as_deref(), Some("View"));
        assert_eq!(view.n_items(), 2);
        let zoom = match core(&view.entry(0).unwrap()) {
            ApplicationMenuEntry::Item(item) => {
                assert_eq!(item.label, "_Zoom");
                assert!(item.action.is_none());
                item.submenu.clone().expect("zoom submenu")
            }
            _ => panic!("submenu element is an item with a submenu link"),
        };
        assert_eq!(zoom.n_items(), 2);
        let zoom_in = named_action(&zoom.entry(0).unwrap());
        assert_eq!(zoom_in.1, "win.zoom");
        assert_eq!(zoom_in.2, Some(VariantValue::Int32(ZOOM_IN_TARGET)));
        let zoom_out = named_action(&zoom.entry(1).unwrap());
        assert_eq!(zoom_out.0, "Zoom _Out");
        assert_eq!(zoom_out.2, Some(VariantValue::Int32(ZOOM_OUT_TARGET)));
        let quit = named_action(&view.entry(1).unwrap());
        assert_eq!((quit.0.as_str(), quit.1.as_str()), ("_Quit", "app.quit"));
    }

    #[test]
    fn menu_button_references_the_published_model() {
        let builder = load();
        let button = builder
            .get_widget("gear_button")
            .and_then(|widget| widget.downcast_ref::<MenuButton>().cloned())
            .expect("GtkMenuButton");
        let model = button.get_menu_model().expect("menu-model property");
        assert!(model.shares_model_with(&app_menu(&builder)));
    }

    #[test]
    fn menu_bar_owns_items_submenu_and_typed_menu_items() {
        let builder = load();
        let window = builder.get_widget("menu_window").expect("window");
        let window_body = window.downcast_ref::<Window>().expect("GtkWindow");
        let menu_box = builder.get_widget("menu_box").expect("menu box");
        assert!(window_body.child().unwrap().shares_object_with(&menu_box));
        let packed = menu_box
            .downcast_ref::<WidgetBox>()
            .expect("GtkBox")
            .snapshot();
        assert_eq!(packed.children.len(), 2);
        assert!(
            packed.children[0]
                .object
                .shares_object_with(&builder.get_widget("menubar").unwrap())
        );
        assert!(!packed.children[0].packing.expand);
        assert!(packed.children[0].packing.fill);

        let menubar = builder.get_widget("menubar").unwrap();
        assert!(menubar.downcast_ref::<MenuBar>().is_some());
        let bar_items = children(&menubar);
        assert_eq!(bar_items.len(), 1);
        assert!(same(
            &bar_items[0],
            &builder.get_widget("file_item").unwrap()
        ));

        let file = item(&builder, "file_item");
        assert_eq!(file.get_label().unwrap().as_deref(), Some("_File"));
        assert!(file.get_use_underline().unwrap());
        let submenu: Menu = file.get_submenu().expect("submenu child type");
        let file_menu = builder.get_widget("file_menu").unwrap();
        assert!(file_menu.downcast_ref::<Menu>().is_some());
        let submenu_body = submenu.widget().owned_body().expect("menu body");
        assert!(same(&submenu_body, &file_menu));
        let attach = submenu
            .get_attach_widget()
            .expect("submenu attached to its item");
        let attach = attach.owned_body().expect("attach body");
        assert!(same(&attach, &builder.get_widget("file_item").unwrap()));

        let entries = children(&file_menu);
        assert_eq!(entries.len(), 4);
        let ids = ["open_item", "file_sep", "wrap_item", "quit_item"];
        for (entry, id) in entries.iter().zip(ids) {
            assert!(same(entry, &builder.get_widget(id).unwrap()), "{id}");
        }
        let types: Vec<String> = entries
            .iter()
            .map(|entry| entry.widget_state().style_class().get_type_name())
            .collect();
        assert_eq!(
            types,
            [
                "GtkMenuItem",
                "GtkSeparatorMenuItem",
                "GtkCheckMenuItem",
                "GtkMenuItem"
            ]
        );
        let separator = builder.get_widget("file_sep").unwrap();
        assert!(separator.downcast_ref::<SeparatorMenuItem>().is_some());
        let wrap = builder.get_widget("wrap_item").unwrap();
        let wrap = wrap.downcast_ref::<CheckMenuItem>().expect("check item");
        assert!(wrap.get_active());
        assert_eq!(wrap.item().get_label().unwrap().as_deref(), Some("_Wrap"));
    }

    #[test]
    fn accelerator_tags_join_their_toplevel_accel_group() {
        let builder = load();
        let group = builder
            .get_object("accelgroup")
            .and_then(|object| object.object_ref::<AcceleratorGroup>().cloned())
            .expect("GtkAccelGroup");
        // The window already holds accelgroup (accel-groups), so GTK reuses it.
        let gear = builder.get_widget("gear_button").unwrap();
        let closures = gear.widget_state().list_accel_closures();
        assert_eq!(closures.len(), 1);
        assert!(
            closures[0]
                .group()
                .expect("closure group")
                .same_group(&group)
        );
        // A menu item's toplevel is its menu's own popup window, which has no group yet, so
        // GTK gives that window a new group instead of the application window's.
        let open = builder.get_widget("open_item").unwrap();
        let closures = open.widget_state().list_accel_closures();
        assert_eq!(closures.len(), 1);
        assert!(
            !closures[0]
                .group()
                .expect("closure group")
                .same_group(&group)
        );
    }

    #[test]
    fn activate_handler_connects_and_disconnects() {
        let builder = load();
        let log = Rc::new(RefCell::new(Vec::new()));
        let hook_log = log.clone();
        let hook: BuilderCallback = Rc::new(move |event: &BuilderSignalEvent| {
            hook_log.borrow_mut().push((
                event.object_id.clone(),
                event.signal.clone(),
                event.swapped,
            ));
        });
        builder
            .add_callback_symbol("on_open_activate", hook)
            .unwrap();
        let connections = builder.connect_signals().unwrap();
        assert_eq!(connections.len(), 1);
        let open = item(&builder, "open_item");
        open.activate().unwrap();
        assert_eq!(
            *log.borrow(),
            [(Some("open_item".to_owned()), "activate".to_owned(), false)]
        );
        assert!(connections[0].disconnect());
        assert!(!connections[0].disconnect());
        open.activate().unwrap();
        assert_eq!(log.borrow().len(), 1);
    }
}
