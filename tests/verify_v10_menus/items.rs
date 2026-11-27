//! Module: hex_toolkit.tests.verify_v10_menus.items
//! Purpose: Verify menu, check, radio, image, separator and tearoff item behavior.
//! Created: 2026-11-13
//! Architecture: Items are exercised without a display; property notification is observed
//! through each item's changed signal and signal handlers record their order.

use hex_toolkit::{
    CheckMenuItem, ImageMenuItem, MenuEnvironment, MenuItem, MenuItemKind, MenuItemProperty,
    MenuItemPropertyValue, RadioMenuItem, SeparatorMenuItem, TearoffMenuItem,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn record_changes(item: &MenuItem) -> Rc<RefCell<Vec<MenuItemProperty>>> {
    let log = Rc::new(RefCell::new(Vec::new()));
    let sink = log.clone();
    item.connect_changed(move |change| sink.borrow_mut().push(change.property));
    log
}

fn count(log: &Rc<RefCell<Vec<MenuItemProperty>>>, property: MenuItemProperty) -> usize {
    log.borrow()
        .iter()
        .filter(|seen| **seen == property)
        .count()
}

#[test]
fn constructors_label_and_mnemonic() {
    let plain = MenuItem::new().unwrap();
    assert_eq!(plain.kind(), MenuItemKind::Plain);
    assert_eq!(plain.get_label().unwrap().as_deref(), Some(""));
    assert!(!plain.get_use_underline().unwrap());

    let labelled = MenuItem::new_with_label("Open").unwrap();
    assert_eq!(labelled.get_label().unwrap().as_deref(), Some("Open"));
    assert!(!labelled.get_use_underline().unwrap());

    let mnemonic = MenuItem::new_with_mnemonic("_Save").unwrap();
    assert_eq!(mnemonic.get_label().unwrap().as_deref(), Some("_Save"));
    assert!(mnemonic.get_use_underline().unwrap());

    let empty = MenuItem::new_with_label("").unwrap();
    assert_eq!(empty.get_label().unwrap().as_deref(), Some(""));
    assert!(MenuItem::new_with_label("bad\0label").is_err());
}

#[test]
fn label_and_underline_notify() {
    let item = MenuItem::new_with_label("One").unwrap();
    let log = record_changes(&item);
    item.set_label("Two").unwrap();
    assert_eq!(item.get_label().unwrap().as_deref(), Some("Two"));
    assert_eq!(count(&log, MenuItemProperty::Label), 1);

    item.set_use_underline(true).unwrap();
    item.set_use_underline(true).unwrap();
    assert!(item.get_use_underline().unwrap());
    assert_eq!(count(&log, MenuItemProperty::UseUnderline), 1);
    item.set_use_underline(false).unwrap();
    assert_eq!(count(&log, MenuItemProperty::UseUnderline), 2);

    match item.property(MenuItemProperty::Label).unwrap() {
        MenuItemPropertyValue::Text(text) => assert_eq!(text.as_deref(), Some("Two")),
        _ => panic!("label is text"),
    }
    item.set_property(
        MenuItemProperty::Label,
        MenuItemPropertyValue::Text(Some(String::from("Three"))),
    )
    .unwrap();
    assert_eq!(item.get_label().unwrap().as_deref(), Some("Three"));
    assert_eq!(count(&log, MenuItemProperty::Label), 2);
    item.set_property(MenuItemProperty::Label, MenuItemPropertyValue::Text(None))
        .unwrap();
    assert_eq!(item.get_label().unwrap().as_deref(), Some(""));
    item.set_property(
        MenuItemProperty::UseUnderline,
        MenuItemPropertyValue::Boolean(true),
    )
    .unwrap();
    assert!(item.get_use_underline().unwrap());
    assert!(
        item.set_property(
            MenuItemProperty::UseUnderline,
            MenuItemPropertyValue::Text(None)
        )
        .is_err()
    );
    item.set_label("Three").unwrap();
    assert!(item.set_label("nul\0").is_err());
    assert_eq!(item.get_label().unwrap().as_deref(), Some("Three"));
}

#[test]
fn right_justified_and_reserve_indicator() {
    let item = MenuItem::new_with_label("Help").unwrap();
    let log = record_changes(&item);
    assert!(!item.get_right_justified());
    item.set_right_justified(true).unwrap();
    item.set_right_justified(true).unwrap();
    assert!(item.get_right_justified());
    assert_eq!(count(&log, MenuItemProperty::RightJustified), 1);
    match item.property(MenuItemProperty::RightJustified).unwrap() {
        MenuItemPropertyValue::Boolean(value) => assert!(value),
        _ => panic!("right-justified is boolean"),
    }

    assert!(!item.get_reserve_indicator());
    item.set_reserve_indicator(true).unwrap();
    assert!(item.get_reserve_indicator());
    item.set_reserve_indicator(false).unwrap();
    assert!(!item.get_reserve_indicator());
}

#[test]
fn submenu_set_get_and_notify() {
    let environment = MenuEnvironment::default();
    let item = MenuItem::new_with_label("File").unwrap();
    let log = record_changes(&item);
    assert!(item.get_submenu().is_none());
    let submenu = hex_toolkit::Menu::new(&environment).unwrap();
    item.set_submenu(Some(&submenu)).unwrap();
    item.set_submenu(Some(&submenu)).unwrap();
    assert_eq!(item.get_submenu().map(|menu| menu.id()), Some(submenu.id()));
    assert_eq!(count(&log, MenuItemProperty::Submenu), 1);
    assert!(
        submenu
            .get_attach_widget()
            .is_some_and(|widget| crate::v10_harness::same_widget(&widget, &item.widget()))
    );
    item.set_submenu(None).unwrap();
    assert!(item.get_submenu().is_none());
    assert!(submenu.get_attach_widget().is_none());
    assert_eq!(count(&log, MenuItemProperty::Submenu), 2);
}

#[test]
fn accel_path_round_trip_and_validation() {
    let item = MenuItem::new_with_label("Quit").unwrap();
    assert!(item.get_accel_path().is_none());
    item.set_accel_path(Some("<App>/File/Quit")).unwrap();
    assert_eq!(item.get_accel_path().as_deref(), Some("<App>/File/Quit"));
    assert!(item.set_accel_path(Some("no-brackets")).is_err());
    assert_eq!(item.get_accel_path().as_deref(), Some("<App>/File/Quit"));
    item.set_accel_path(None).unwrap();
    assert!(item.get_accel_path().is_none());
}

#[test]
fn activate_select_deselect_signals() {
    let item = MenuItem::new_with_label("Go").unwrap();
    let order = Rc::new(RefCell::new(Vec::new()));
    let sink = order.clone();
    item.connect_activate_after(move |_| sink.borrow_mut().push("activate-after"));
    let sink = order.clone();
    item.connect_activate(move |_| sink.borrow_mut().push("activate"));
    let sink = order.clone();
    item.connect_activate_item(move |_| sink.borrow_mut().push("activate-item"));
    let sink = order.clone();
    item.connect_select(move |_| sink.borrow_mut().push("select"));
    let sink = order.clone();
    item.connect_deselect(move |_| sink.borrow_mut().push("deselect"));

    item.activate().unwrap();
    assert_eq!(*order.borrow(), ["activate", "activate-after"]);
    order.borrow_mut().clear();

    item.select().unwrap();
    assert!(item.is_selected());
    item.deselect().unwrap();
    assert!(!item.is_selected());
    item.activate_item().unwrap();
    assert_eq!(*order.borrow(), ["select", "deselect", "activate-item"]);
}

#[test]
fn activate_handler_disconnect_and_reentrancy() {
    let item = MenuItem::new_with_label("Go").unwrap();
    let hits = Rc::new(Cell::new(0));
    let sink = hits.clone();
    let weak = item.downgrade();
    let slot: Rc<Cell<Option<hex_toolkit::HandlerId>>> = Rc::new(Cell::new(None));
    let own = slot.clone();
    let handler = item.connect_activate(move |_| {
        sink.set(sink.get() + 1);
        if let (Some(item), Some(id)) = (weak.upgrade(), own.get()) {
            assert!(item.disconnect(id));
            item.set_label("changed in handler").unwrap();
        }
    });
    slot.set(Some(handler));
    item.activate().unwrap();
    item.activate().unwrap();
    assert_eq!(hits.get(), 1);
    assert_eq!(
        item.get_label().unwrap().as_deref(),
        Some("changed in handler")
    );
    assert!(!item.disconnect(handler));
}

#[test]
fn toggle_size_request_and_allocate() {
    let item = MenuItem::new_with_label("Plain").unwrap();
    assert_eq!(item.toggle_size_request(0).unwrap(), 0);
    let check = CheckMenuItem::new_with_label("Check").unwrap();
    let requested = check.item().toggle_size_request(0).unwrap();
    assert!(requested > 0, "check items reserve their indicator");

    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    item.connect_toggle_size_request(move |request| {
        request.requisition.set(request.requisition.get() + 7);
        sink.borrow_mut()
            .push(("request", request.requisition.get()));
    });
    let sink = seen.clone();
    item.connect_toggle_size_allocate(move |allocation| {
        sink.borrow_mut().push(("allocate", allocation.allocation));
    });
    assert_eq!(item.toggle_size_request(0).unwrap(), 7);
    item.toggle_size_allocate(19).unwrap();
    item.toggle_size_allocate(-3).unwrap();
    assert_eq!(
        *seen.borrow(),
        [("request", 7), ("allocate", 19), ("allocate", -3)]
    );
}

#[test]
fn check_item_active_toggled_and_notify() {
    let check = CheckMenuItem::new_with_label("Bold").unwrap();
    assert_eq!(check.item().kind(), MenuItemKind::Check);
    assert!(!check.get_active());
    let log = record_changes(check.item());
    let toggles = Rc::new(RefCell::new(Vec::new()));
    let sink = toggles.clone();
    check.connect_toggled(move |item| sink.borrow_mut().push(item.get_active()));

    check.set_active(true).unwrap();
    assert!(check.get_active());
    check.set_active(true).unwrap();
    assert_eq!(*toggles.borrow(), [true]);
    assert_eq!(count(&log, MenuItemProperty::Active), 1);

    check.item().activate().unwrap();
    assert!(!check.get_active());
    assert_eq!(*toggles.borrow(), [true, false]);
    assert_eq!(count(&log, MenuItemProperty::Active), 2);

    check.toggled();
    assert!(!check.get_active(), "toggled() only emits the signal");
    assert_eq!(*toggles.borrow(), [true, false, false]);
}

#[test]
fn check_item_inconsistent_and_draw_as_radio() {
    let check = CheckMenuItem::new_with_mnemonic("_Wrap").unwrap();
    assert!(check.item().get_use_underline().unwrap());
    let log = record_changes(check.item());
    assert!(!check.get_inconsistent());
    check.set_inconsistent(true).unwrap();
    check.set_inconsistent(true).unwrap();
    assert!(check.get_inconsistent());
    assert_eq!(count(&log, MenuItemProperty::Inconsistent), 1);
    assert!(!check.get_active(), "inconsistent does not change active");

    assert!(!check.get_draw_as_radio());
    check.set_draw_as_radio(true).unwrap();
    check.set_draw_as_radio(true).unwrap();
    assert!(check.get_draw_as_radio());
    assert_eq!(count(&log, MenuItemProperty::DrawAsRadio), 1);
    check.set_draw_as_radio(false).unwrap();
    assert_eq!(count(&log, MenuItemProperty::DrawAsRadio), 2);
}

#[test]
fn check_toggled_reentrant_handler() {
    let check = CheckMenuItem::new_with_label("Re").unwrap();
    let depth = Rc::new(Cell::new(0));
    let sink = depth.clone();
    let weak = check.item().downgrade();
    check.connect_toggled(move |item| {
        sink.set(sink.get() + 1);
        if sink.get() == 1 {
            // Setting the opposite state from inside toggled re-enters activate once.
            item.set_active(!item.get_active()).unwrap();
        }
        assert!(weak.upgrade().is_some());
    });
    check.set_active(true).unwrap();
    assert_eq!(depth.get(), 2);
    assert!(!check.get_active());
}

#[test]
fn check_indicator_paint_tracks_kind() {
    // Snapshot capture covers caption-less items; caption widgets are not snapshot content.
    let check = CheckMenuItem::new().unwrap();
    let bounds = hex_toolkit::geometry::PixelRect::new(0, 0, 16, 16).unwrap();
    let metrics = hex_toolkit::WidgetIndicatorMetrics::default();
    let unchecked = check.item().capture_paint(bounds, metrics).unwrap();
    check.set_active(true).unwrap();
    let checked = check.item().capture_paint(bounds, metrics).unwrap();
    check.set_draw_as_radio(true).unwrap();
    let radio = check.item().capture_paint(bounds, metrics).unwrap();
    assert!(!unchecked.selected);
    assert_ne!(
        format!("{:?}", unchecked.paint),
        format!("{:?}", checked.paint)
    );
    assert_ne!(format!("{:?}", checked.paint), format!("{:?}", radio.paint));
}

#[test]
fn radio_group_construction_and_exclusivity() {
    let first = RadioMenuItem::new_with_label(None, "A").unwrap();
    assert_eq!(first.item().kind(), MenuItemKind::Radio);
    assert!(
        first.check().get_active(),
        "a lone radio item starts active"
    );
    let second = RadioMenuItem::new_with_label_from_widget(Some(&first), "B").unwrap();
    let third = RadioMenuItem::new_with_mnemonic_from_widget(Some(&first), "_C").unwrap();
    assert!(!second.check().get_active());
    assert!(!third.check().get_active());
    assert!(third.item().get_use_underline().unwrap());
    assert_eq!(first.get_group().len(), 3);
    assert_eq!(second.get_group().len(), 3);

    second.check().set_active(true).unwrap();
    assert!(!first.check().get_active());
    assert!(second.check().get_active());
    assert!(!third.check().get_active());

    // Activating the only active member keeps it active.
    second.item().activate().unwrap();
    assert!(second.check().get_active());

    let plain = RadioMenuItem::new(Some(&first)).unwrap();
    let mnemonic = RadioMenuItem::new_with_mnemonic(Some(&first), "_D").unwrap();
    let from_widget = RadioMenuItem::new_from_widget(Some(&first)).unwrap();
    assert_eq!(first.get_group().len(), 6);
    assert!(!plain.check().get_active());
    assert!(!mnemonic.check().get_active());
    assert!(!from_widget.check().get_active());
}

#[test]
fn radio_toggled_order_on_switch() {
    let first = RadioMenuItem::new_with_label(None, "A").unwrap();
    let second = RadioMenuItem::new_with_label(Some(&first), "B").unwrap();
    let order = Rc::new(RefCell::new(Vec::new()));
    let sink = order.clone();
    first
        .check()
        .connect_toggled(move |item| sink.borrow_mut().push(("A", item.get_active())));
    let sink = order.clone();
    second
        .check()
        .connect_toggled(move |item| sink.borrow_mut().push(("B", item.get_active())));
    second.item().activate().unwrap();
    // GTK deactivates the previous member from inside the new member's activation.
    assert_eq!(*order.borrow(), [("A", false), ("B", true)]);
}

#[test]
fn radio_set_group_join_and_group_changed() {
    let first = RadioMenuItem::new_with_label(None, "A").unwrap();
    let second = RadioMenuItem::new_with_label(None, "B").unwrap();
    assert!(second.check().get_active());
    let changes = Rc::new(RefCell::new(Vec::new()));
    let sink = changes.clone();
    first.connect_group_changed(move |change| sink.borrow_mut().push(("A", change.group.len())));
    let sink = changes.clone();
    second.connect_group_changed(move |change| sink.borrow_mut().push(("B", change.group.len())));
    let log = record_changes(second.item());

    second.join_group(Some(&first)).unwrap();
    assert_eq!(first.get_group().len(), 2);
    assert!(
        !second.check().get_active(),
        "joining an existing group deactivates"
    );
    assert!(first.check().get_active());
    assert_eq!(count(&log, MenuItemProperty::Group), 1);
    assert!(changes.borrow().contains(&("B", 2)));
    assert!(changes.borrow().contains(&("A", 2)));

    // Same group again is a no-op.
    changes.borrow_mut().clear();
    second.set_group(Some(&first)).unwrap();
    assert!(changes.borrow().is_empty());

    second.set_group(None).unwrap();
    assert_eq!(first.get_group().len(), 1);
    assert_eq!(second.get_group().len(), 1);
    assert!(
        second.check().get_active(),
        "a radio leaving for no group becomes active"
    );
    assert_eq!(count(&log, MenuItemProperty::Group), 2);
}

#[test]
fn radio_group_survives_member_drop() {
    let first = RadioMenuItem::new_with_label(None, "A").unwrap();
    {
        let second = RadioMenuItem::new_with_label(Some(&first), "B").unwrap();
        assert_eq!(first.get_group().len(), 2);
        second.item().widget().destroy();
        assert_eq!(first.get_group().len(), 1);
    }
    assert_eq!(first.get_group().len(), 1);
    assert!(first.check().get_active());
}

#[test]
fn separator_and_tearoff_items() {
    let separator = SeparatorMenuItem::new().unwrap();
    assert!(separator.menu_item().is_separator_item());
    assert!(!separator.menu_item().is_selectable());
    assert_eq!(
        separator.menu_item().get_label().unwrap().as_deref(),
        Some("")
    );
    let tearoff = TearoffMenuItem::new().unwrap();
    assert!(!tearoff.menu_item().is_separator_item());
    tearoff.menu_item().widget().set_visible(true).unwrap();
    assert!(tearoff.menu_item().is_selectable());
}

#[test]
fn image_item_properties_and_notify() {
    let item = ImageMenuItem::new_with_label("Picture").unwrap();
    assert_eq!(item.item().get_label().unwrap().as_deref(), Some("Picture"));
    assert!(item.get_image().is_none());
    assert!(!item.get_use_stock());
    assert!(!item.get_always_show_image());
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    item.connect_property_changed(move |change| sink.borrow_mut().push(change.property));

    let image = hex_toolkit::image::Image::new();
    item.set_image(Some(&image)).unwrap();
    assert!(
        item.get_image()
            .is_some_and(|current| crate::v10_harness::same_widget(
                &current.widget(),
                &image.widget()
            ))
    );
    item.set_always_show_image(true).unwrap();
    item.set_always_show_image(true).unwrap();
    assert!(item.get_always_show_image());
    item.set_image(None).unwrap();
    assert!(item.get_image().is_none());
    let seen = seen.borrow();
    let images = seen
        .iter()
        .filter(|property| **property == hex_toolkit::ImageMenuProperty::Image)
        .count();
    let always = seen
        .iter()
        .filter(|property| **property == hex_toolkit::ImageMenuProperty::AlwaysShowImage)
        .count();
    assert_eq!(images, 2);
    assert_eq!(always, 1);

    let mnemonic = ImageMenuItem::new_with_mnemonic("_Pic").unwrap();
    assert!(mnemonic.item().get_use_underline().unwrap());
    // gtk_image_menu_item_get_label returns the stored label, NULL for a label-less item.
    let blank = ImageMenuItem::new().unwrap();
    assert_eq!(blank.item().get_label().unwrap(), None);
}

#[test]
fn image_item_from_stock_and_use_stock() {
    let policy = hex_toolkit::accelerator::AcceleratorPolicy::default();
    let group = hex_toolkit::accelerator::AcceleratorGroup::new(&policy);
    let environment = hex_toolkit::ImageMenuEnvironment::default();
    let item = ImageMenuItem::new_from_stock(&environment, "gtk-open", Some(&group)).unwrap();
    assert!(item.get_use_stock());
    assert_eq!(
        item.item().get_label().unwrap().as_deref(),
        Some("gtk-open")
    );
    item.set_accel_group(None).unwrap();
    item.set_use_stock(false).unwrap();
    assert!(!item.get_use_stock());
}

#[test]
fn item_use_after_destroy_is_safe() {
    let item = MenuItem::new_with_label("Gone").unwrap();
    let check = CheckMenuItem::new_with_label("Gone").unwrap();
    item.widget().destroy();
    check.item().widget().destroy();
    let _ = item.set_label("after");
    let _ = item.activate();
    let _ = item.select();
    let _ = check.set_active(true);
    let _ = check.set_inconsistent(true);
    check.toggled();
    assert!(item.widget().is_destroyed());
}
