//! Module: hex_toolkit.tests.verify_smoke.s01.actions
//! Purpose: Smoke Action, ToggleAction, RadioAction, ActionGroup, Actionable and UIManager.
//! Created: 2026-11-13
//! Architecture: Actions share one ActionEnvironment; property notifications are counted from
//! each action's changed signal, Actionable runs through a Button and UIManager merges a small
//! UI definition from a string.

use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::action::{
    Action, ActionCallbackData, ActionEntry, ActionEnvironment, ActionGroup, ActionGroupProperty,
    Actionable, RadioAction, RadioActionEntry, ToggleAction, ToggleActionEntry,
};
use hex_toolkit::tool_item::ToolEnvironment;
use hex_toolkit::variant::VariantValue;
use hex_toolkit::widget::Button;
use hex_toolkit::{UiManager, UiManagerItemType};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const GROUP_NAME: &str = "smoke";
const MENU_UI: &str = "<ui><menubar name='MenuBar'><menu action='FileMenu'>\
    <menuitem action='quit'/></menu></menubar></ui>";
const RADIO_FIRST: i32 = 1;
const RADIO_SECOND: i32 = 2;
const MISSING_RADIO_VALUE: i32 = 99;

/// Records each property notification of an action by its GTK name.
fn action_log(action: &Action) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    action.connect_changed(move |change| sink.push(change.property.name()));
    log
}

fn counter() -> (Rc<Cell<u32>>, impl Fn() + 'static) {
    let count = Rc::new(Cell::new(0));
    let sink = count.clone();
    (count, move || sink.set(sink.get() + 1))
}

fn entry(name: &str, label: &str) -> ActionEntry {
    ActionEntry {
        name: name.to_owned(),
        label: Some(label.to_owned()),
        tooltip: None,
        stock_id: None,
        accelerator: None,
        callback: None,
    }
}

#[test]
fn action_constructor_defaults() {
    let environment = ActionEnvironment::default();
    let action = Action::new(
        &environment,
        "save",
        Some("_Save"),
        Some("Save the file"),
        None,
    )
    .unwrap();
    assert_eq!(action.get_name(), "save");
    assert_eq!(action.get_label().as_deref(), Some("_Save"));
    assert_eq!(action.get_short_label().as_deref(), Some("_Save"));
    assert_eq!(action.get_tooltip().as_deref(), Some("Save the file"));
    assert!(action.get_stock_id().is_none());
    assert!(action.get_icon_name().is_none());
    assert!(action.get_gicon().is_none());
    assert!(action.get_sensitive() && action.is_sensitive());
    assert!(action.get_visible() && action.is_visible());
    assert!(action.get_visible_horizontal());
    assert!(action.get_visible_vertical());
    assert!(action.get_visible_overflown());
    assert!(!action.get_is_important());
    assert!(action.get_hide_if_empty());
    assert!(!action.get_always_show_image());
    assert!(action.get_accel_path().is_none());
    assert!(action.get_action_group().is_none());
    assert!(action.get_proxies().is_empty());

    let bare = Action::new(&environment, "bare", None, None, None).unwrap();
    assert!(bare.get_label().is_none());
    assert!(bare.get_short_label().is_none());
    assert!(bare.get_tooltip().is_none());
}

#[test]
fn action_property_round_trips_notify() {
    let environment = ActionEnvironment::default();
    let action = Action::new(&environment, "open", Some("Open"), None, None).unwrap();
    let log = action_log(&action);
    action.set_label(Some("Open file")).unwrap();
    assert_eq!(action.get_label().as_deref(), Some("Open file"));
    assert_eq!(
        action.get_short_label().as_deref(),
        Some("Open file"),
        "an unset short label follows the label"
    );
    assert_eq!(log.count("label"), 1);
    action.set_short_label(Some("Open")).unwrap();
    assert_eq!(action.get_short_label().as_deref(), Some("Open"));
    action.set_tooltip(Some("Tip")).unwrap();
    action.set_tooltip(Some("Tip")).unwrap();
    assert_eq!(
        log.count("tooltip"),
        2,
        "gtk_action_set_tooltip always notifies"
    );
    action.set_icon_name(Some("document-open")).unwrap();
    assert_eq!(action.get_icon_name().as_deref(), Some("document-open"));

    for _ in 0..2 {
        action.set_sensitive(false).unwrap();
        action.set_visible(false).unwrap();
        action.set_visible_horizontal(false).unwrap();
        action.set_visible_vertical(false).unwrap();
        action.set_visible_overflown(false).unwrap();
        action.set_is_important(true).unwrap();
        action.set_hide_if_empty(false).unwrap();
        action.set_always_show_image(true).unwrap();
    }
    for name in [
        "sensitive",
        "visible",
        "visible-horizontal",
        "visible-vertical",
        "visible-overflown",
        "is-important",
        "hide-if-empty",
        "always-show-image",
    ] {
        assert_eq!(log.count(name), 1, "{name}");
    }
    assert!(!action.get_sensitive() && !action.is_sensitive());
    assert!(!action.get_visible() && !action.is_visible());
    assert!(!action.get_visible_horizontal());
    assert!(!action.get_visible_vertical());
    assert!(!action.get_visible_overflown());
    assert!(action.get_is_important());
    assert!(!action.get_hide_if_empty());
    assert!(action.get_always_show_image());

    action.set_accel_path(Some("<Actions>/smoke/open")).unwrap();
    assert_eq!(
        action.get_accel_path().as_deref(),
        Some("<Actions>/smoke/open")
    );
}

#[test]
fn action_activation_block_and_proxies() {
    on_scenario_stack(|| {
        let environment = ActionEnvironment::default();
        let action = Action::new(&environment, "run", Some("Run"), None, None).unwrap();
        let (activations, bump) = counter();
        action.connect_activate(move |_| bump());
        action.activate().unwrap();
        assert_eq!(activations.get(), 1);
        action.block_activate();
        action.activate().unwrap();
        assert_eq!(activations.get(), 1, "a blocked action ignores activation");
        action.unblock_activate();
        action.set_sensitive(false).unwrap();
        action.activate().unwrap();
        assert_eq!(
            activations.get(),
            1,
            "an insensitive action ignores activation"
        );
        action.set_sensitive(true).unwrap();
        action.activate().unwrap();
        assert_eq!(activations.get(), 2);

        let item = action.create_menu_item().unwrap();
        let tool = action.create_tool_item().unwrap();
        assert_eq!(action.get_proxy_widgets().len(), 2);
        item.widget_state().destroy();
        tool.widget_state().destroy();
        assert_eq!(action.get_name(), "run");
    });
}

#[test]
fn action_group_defaults_membership_and_signals() {
    let environment = ActionEnvironment::default();
    let group = ActionGroup::new(&environment, GROUP_NAME);
    assert_eq!(group.get_name(), GROUP_NAME);
    assert!(group.get_sensitive());
    assert!(group.get_visible());
    assert!(group.get_accel_group().is_none());
    assert!(group.list_actions().is_empty());
    assert!(group.get_action("missing").is_none());

    let action = Action::new(&environment, "quit", Some("Quit"), None, None).unwrap();
    group.add_action(&action).unwrap();
    assert!(
        group
            .get_action("quit")
            .is_some_and(|found| found.same_action(&action))
    );
    assert!(
        action
            .get_action_group()
            .is_some_and(|owner| owner.get_name() == GROUP_NAME)
    );
    let twin = Action::new(&environment, "quit", None, None, None).unwrap();
    assert!(group.add_action(&twin).is_err(), "names are unique");
    assert!(
        group.add_action(&action).is_err(),
        "an action joins one group"
    );

    let changes = NameLog::default();
    let sink = changes.clone();
    group.connect_changed(move |change| {
        let name = match change.property {
            ActionGroupProperty::Sensitive => "sensitive",
            ActionGroupProperty::Visible => "visible",
            _ => "other",
        };
        sink.push(name);
    });
    group.set_sensitive(false);
    group.set_sensitive(false);
    group.set_visible(false);
    assert!(!group.get_sensitive() && !group.get_visible());
    assert!(action.get_sensitive() && !action.is_sensitive());
    assert!(action.get_visible() && !action.is_visible());
    assert_eq!(changes.count("sensitive"), 1);
    assert_eq!(changes.count("visible"), 1);
    group.set_sensitive(true);
    group.set_visible(true);

    let (pre, bump_pre) = counter();
    let (post, bump_post) = counter();
    group.connect_pre_activate(move |_| bump_pre());
    group.connect_post_activate(move |_| bump_post());
    action.activate().unwrap();
    assert_eq!((pre.get(), post.get()), (1, 1));

    assert!(group.remove_action(&action).is_some());
    assert!(action.get_action_group().is_none());
    assert!(group.remove_action(&action).is_none());

    let accelerated = Action::new(&environment, "close", None, None, None).unwrap();
    group
        .add_action_with_accel(&accelerated, Some("<Control>w"))
        .unwrap();
    assert_eq!(
        accelerated.get_accel_path().as_deref(),
        Some("<Actions>/smoke/close")
    );
    assert_eq!(group.list_actions().len(), 1);
}

#[test]
fn action_group_translation_and_batches() {
    let environment = ActionEnvironment::default();
    let group = ActionGroup::new(&environment, GROUP_NAME);
    assert_eq!(group.translate_string(None).unwrap(), None);
    assert_eq!(
        group.translate_string(Some("Open")).unwrap().as_deref(),
        Some("Open")
    );
    group.set_translate_func(Some(Rc::new(|text: &str| Some(text.to_uppercase()))));
    assert_eq!(
        group.translate_string(Some("Open")).unwrap().as_deref(),
        Some("OPEN")
    );
    group.set_translation_domain(Some("smoke-domain"));
    assert_eq!(
        group.translate_string(Some("Open")).unwrap().as_deref(),
        Some("Open"),
        "an empty catalog keeps the message"
    );

    group
        .add_actions(
            &[entry("new", "New"), entry("save", "Save")],
            ActionCallbackData::new(()),
        )
        .unwrap();
    group
        .add_toggle_actions(
            &[ToggleActionEntry {
                entry: entry("bold", "Bold"),
                active: true,
            }],
            ActionCallbackData::new(()),
        )
        .unwrap();
    group
        .add_radio_actions(
            &[
                RadioActionEntry {
                    entry: entry("left", "Left"),
                    value: RADIO_FIRST,
                },
                RadioActionEntry {
                    entry: entry("right", "Right"),
                    value: RADIO_SECOND,
                },
            ],
            RADIO_SECOND,
            None,
            ActionCallbackData::new(()),
        )
        .unwrap();
    assert_eq!(group.list_actions().len(), 5);
    assert_eq!(
        group
            .get_action("new")
            .and_then(|action| action.get_label()),
        Some("New".to_owned())
    );
    assert!(
        group
            .get_action("bold")
            .is_some_and(|action| action.snapshot().active == Some(true))
    );
    assert!(
        group
            .get_action("right")
            .is_some_and(|action| action.snapshot().active == Some(true))
    );
    assert!(
        group
            .add_actions(&[entry("new", "Again")], ActionCallbackData::new(()))
            .is_err()
    );
}

#[test]
fn toggle_action_active_draw_as_radio_and_toggled() {
    let environment = ActionEnvironment::default();
    let toggle = ToggleAction::new(&environment, "bold", Some("Bold"), None, None).unwrap();
    assert!(!toggle.get_active());
    assert!(!toggle.get_draw_as_radio());
    let (toggles, bump) = counter();
    toggle.connect_toggled(move |_| bump());
    let log = action_log(toggle.action());
    toggle.set_active(true).unwrap();
    toggle.set_active(true).unwrap();
    assert!(toggle.get_active());
    assert_eq!(toggles.get(), 1);
    assert_eq!(log.count("active"), 1);
    toggle.action().activate().unwrap();
    assert!(!toggle.get_active(), "activation flips the state");
    toggle.set_draw_as_radio(true).unwrap();
    toggle.set_draw_as_radio(true).unwrap();
    assert!(toggle.get_draw_as_radio());
    assert_eq!(log.count("draw-as-radio"), 1);
    toggle.toggled();
    assert_eq!(toggles.get(), 3);
}

#[test]
fn radio_action_groups_and_current_value() {
    let environment = ActionEnvironment::default();
    let first = RadioAction::new(&environment, "left", None, None, None, RADIO_FIRST).unwrap();
    let second = RadioAction::new(&environment, "right", None, None, None, RADIO_SECOND).unwrap();
    assert_eq!(first.value(), RADIO_FIRST);
    assert_eq!(
        first.get_group().len(),
        1,
        "a new radio action is its own group"
    );
    assert!(first.toggle().get_draw_as_radio());
    assert!(!first.toggle().get_active());
    assert_eq!(first.get_current_value(), RADIO_FIRST);

    second.join_group(Some(&first)).unwrap();
    assert_eq!(first.get_group().len(), 2);
    assert_eq!(second.get_group().len(), 2);
    let currents = Rc::new(RefCell::new(Vec::new()));
    let sink = currents.clone();
    first.connect_changed(move |event| sink.borrow_mut().push(event.current.value()));
    second.set_current_value(RADIO_SECOND).unwrap();
    assert!(second.toggle().get_active());
    assert_eq!(first.get_current_value(), RADIO_SECOND);
    assert_eq!(*currents.borrow(), vec![RADIO_SECOND]);
    assert!(first.set_current_value(MISSING_RADIO_VALUE).is_err());

    first.set_group(None).unwrap();
    assert_eq!(first.get_group().len(), 1);
    assert!(
        first.toggle().get_active(),
        "leaving for a new group activates it"
    );
    assert_eq!(second.get_group().len(), 1);
}

#[test]
fn actionable_button_name_and_target() {
    let button = Button::new("act");
    assert!(button.get_action_name().is_none());
    assert!(button.get_action_target_value().is_none());
    let log = NameLog::watch_widget(&button.widget());
    button.set_action_name(Some("app.quit")).unwrap();
    assert_eq!(button.get_action_name().as_deref(), Some("app.quit"));
    assert_eq!(log.count("action-name"), 1);

    button
        .set_detailed_action_name(Some("app.open::file"))
        .unwrap();
    assert_eq!(button.get_action_name().as_deref(), Some("app.open"));
    let target = button.get_action_target_value().expect("target");
    assert_eq!(
        target.downcast_ref::<VariantValue>(),
        Some(&VariantValue::String("file".to_owned()))
    );
    button
        .set_action_target_value(Some(Rc::new(VariantValue::Int32(RADIO_SECOND))))
        .unwrap();
    let target = button.get_action_target_value().expect("target");
    assert_eq!(
        target.downcast_ref::<VariantValue>(),
        Some(&VariantValue::Int32(RADIO_SECOND))
    );
    button.set_action_target_value(None).unwrap();
    assert!(button.get_action_target_value().is_none());
    assert!(button.set_detailed_action_name(Some("")).is_err());
    button.set_action_name(None).unwrap();
    assert!(button.get_action_name().is_none());
}

#[test]
fn ui_manager_merges_and_removes_ui() {
    on_scenario_stack(|| {
        let environment = ActionEnvironment::default();
        let manager = UiManager::new(&environment, &ToolEnvironment::default());
        assert!(!manager.get_add_tearoffs());
        assert!(manager.get_action_groups().is_empty());
        let log = NameLog::default();
        let sink = log.clone();
        manager.connect_property_changed(move |name| sink.push(name));
        manager.set_add_tearoffs(true).unwrap();
        manager.set_add_tearoffs(true).unwrap();
        assert!(manager.get_add_tearoffs());
        assert_eq!(log.count("add-tearoffs"), 1);
        manager.set_add_tearoffs(false).unwrap();

        let group = ActionGroup::new(&environment, GROUP_NAME);
        group
            .add_actions(
                &[entry("FileMenu", "_File"), entry("quit", "_Quit")],
                ActionCallbackData::new(()),
            )
            .unwrap();
        manager.insert_action_group(&group, 0).unwrap();
        assert_eq!(manager.get_action_groups().len(), 1);

        let first_id = manager.new_merge_id();
        assert!(manager.new_merge_id() > first_id);
        let merge = manager.add_ui_from_string(MENU_UI).unwrap();
        manager.ensure_update().unwrap();
        assert!(manager.get_widget("/MenuBar").unwrap().is_some());
        let quit = manager.get_action("/MenuBar/FileMenu/quit").unwrap();
        assert!(quit.is_some_and(|action| action.get_name() == "quit"));
        let toplevels = manager
            .get_toplevels(&[UiManagerItemType::Menubar])
            .unwrap();
        assert_eq!(toplevels.len(), 1);
        assert!(manager.get_ui().contains("MenuBar"));
        assert!(manager.add_ui_from_string("<ui><bogus/></ui>").is_err());

        manager.remove_ui(merge).unwrap();
        manager.ensure_update().unwrap();
        assert!(manager.get_widget("/MenuBar").unwrap().is_none());
        manager.remove_action_group(&group).unwrap();
        assert!(manager.get_action_groups().is_empty());
    });
}
