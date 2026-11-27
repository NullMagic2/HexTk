//! Module: hex_toolkit.tests.verify_smoke.s05.recent
//! Purpose: Smoke RecentManager, RecentInfo, the RecentChooser interface and its widget, menu,
//! dialog and action implementations.
//! Created: 2026-11-16
//! Architecture: Managers are in memory, except the default manager, which a RecentEnvironment
//! opens from an explicit file under the cargo test scratch directory; the user's real
//! recently-used.xbel is never named. Item URIs point at files that do not exist.

use crate::fixture::{NATIVE_TIMEOUT, OffscreenHost, on_scenario_stack};
use hex_toolkit::MainContext;
use hex_toolkit::action::ActionEnvironment;
use hex_toolkit::context::MainLoop;
use hex_toolkit::dialog::ResponseId;
use hex_toolkit::file_filter::{FilterMimeDatabase, RecentFilter};
use hex_toolkit::gdk_program::GdkProgram;
use hex_toolkit::menu::MenuEnvironment;
use hex_toolkit::recent::{
    RecentAction, RecentApplicationDefaults, RecentChooser, RecentChooserDialog, RecentChooserMenu,
    RecentChooserProperty, RecentChooserValue, RecentChooserWidget, RecentControlError, RecentData,
    RecentEnvironment, RecentError, RecentManager, RecentSortType,
};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

const OLD_URI: &str = "file:///smoke-s05/missing/old.txt";
const NEW_URI: &str = "file:///smoke-s05/missing/new.txt";
const PRIVATE_URI: &str = "file:///smoke-s05/missing/private.txt";
const MOVED_URI: &str = "file:///smoke-s05/missing/moved.txt";
const REMOTE_URI: &str = "https://example.invalid/remote.txt";
const MIME: &str = "text/plain";
const APP_NAME: &str = "smoke-editor";
const APP_EXEC: &str = "smoke-editor %u";
const GROUP: &str = "smoke-group";
const OLD_STAMP: i64 = 1_000_000;
const NEW_STAMP: i64 = 2_000_000;
const DAY_SECONDS: i64 = 86_400;
const LIMIT: i32 = 1;

fn data(is_private: bool) -> RecentData {
    RecentData {
        display_name: None,
        description: Some("A smoke file".to_owned()),
        mime_type: MIME.to_owned(),
        app_name: APP_NAME.to_owned(),
        app_exec: APP_EXEC.to_owned(),
        groups: vec![GROUP.to_owned()],
        is_private,
    }
}

/// Two public local items (old and new) and one private item, in memory.
fn populated() -> RecentManager {
    let manager = RecentManager::new();
    manager.add_full(OLD_URI, &data(false), OLD_STAMP).unwrap();
    manager.add_full(NEW_URI, &data(false), NEW_STAMP).unwrap();
    manager
        .add_full(PRIVATE_URI, &data(true), NEW_STAMP)
        .unwrap();
    manager
}

fn scratch_file(name: &str) -> PathBuf {
    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("smoke-s05-recent");
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join(name);
    let _ = std::fs::remove_file(&path);
    path
}

fn uris(chooser: &RecentChooser) -> Vec<String> {
    chooser.get_uris().unwrap()
}

#[test]
fn recent_manager_items_and_changed() {
    let manager = RecentManager::new();
    assert_eq!(manager.size(), 0);
    assert!(manager.get_items().is_empty() && !manager.has_item(OLD_URI));
    assert!(
        manager.filename().is_none(),
        "an in-memory manager has no file"
    );
    assert!(matches!(
        manager.lookup_item(OLD_URI),
        Err(RecentControlError::NotFound(_))
    ));
    let changes = Rc::new(Cell::new(0));
    let counter = changes.clone();
    manager.connect_changed(move |_| counter.set(counter.get() + 1));

    manager.add_full(OLD_URI, &data(false), OLD_STAMP).unwrap();
    assert!(manager.has_item(OLD_URI) && manager.size() == 1);
    assert_eq!(changes.get(), 1);
    assert!(matches!(
        manager.add_item(NEW_URI),
        Err(RecentControlError::Metadata(
            RecentError::ApplicationIdentityRequired
        ))
    ));
    let program = GdkProgram::new(Some("smoke-program")).unwrap();
    manager.set_application_defaults(Some(
        RecentApplicationDefaults::new(&program, Some("Smoke")).unwrap(),
    ));
    manager.add_item(NEW_URI).unwrap();
    let added = manager.lookup_item(NEW_URI).unwrap();
    assert_eq!(added.get_mime_type(), "application/octet-stream");
    assert!(added.has_application("Smoke"));
    assert_eq!(manager.size(), 2);

    manager.move_item(OLD_URI, Some(MOVED_URI)).unwrap();
    assert!(!manager.has_item(OLD_URI) && manager.has_item(MOVED_URI));
    assert!(
        manager.move_item(OLD_URI, Some(NEW_URI)).is_err(),
        "a missing item"
    );
    manager.move_item(MOVED_URI, None).unwrap();
    assert!(!manager.has_item(MOVED_URI), "moving to NULL removes");
    manager.remove_item(NEW_URI).unwrap();
    assert!(matches!(
        manager.remove_item(NEW_URI),
        Err(RecentControlError::NotFound(_))
    ));
    manager.add_full(OLD_URI, &data(false), OLD_STAMP).unwrap();
    manager.add_full(NEW_URI, &data(false), NEW_STAMP).unwrap();
    assert_eq!(manager.purge_items().unwrap(), 2);
    assert_eq!(manager.purge_items().unwrap(), 0);
    assert_eq!(manager.size(), 0);
    assert!(changes.get() >= 6, "each commit emits changed");
}

#[test]
fn recent_default_manager_uses_an_explicit_scratch_file() {
    on_scenario_stack(|| {
        let default = RecentEnvironment::default_filename().unwrap();
        assert!(default.ends_with("recently-used.xbel"));
        if let Some(data_home) = std::env::var_os("XDG_DATA_HOME") {
            assert!(
                default.starts_with(data_home),
                "XDG_DATA_HOME decides the default"
            );
        }

        let context = MainContext::new();
        let path = scratch_file("recently-used.xbel");
        let environment =
            RecentEnvironment::new(MainLoop::new(context.clone()), None, Some(path.clone()))
                .unwrap();
        let manager = context
            .wait_future(environment.get_default(), NATIVE_TIMEOUT)
            .unwrap()
            .unwrap();
        assert_eq!(manager.filename(), Some(path.clone()));
        assert_eq!(manager.size(), 0, "a missing file opens empty");
        let again = context
            .wait_future(environment.get_default(), NATIVE_TIMEOUT)
            .unwrap()
            .unwrap();
        assert!(
            again.same_manager(&manager),
            "the default manager is shared"
        );

        let mime = FilterMimeDatabase::new();
        let widget = context
            .wait_future(
                RecentChooserWidget::new(&environment, mime.clone()),
                NATIVE_TIMEOUT,
            )
            .unwrap()
            .unwrap();
        assert!(widget.chooser().get_recent_manager().same_manager(&manager));
        let menus = MenuEnvironment::default();
        let menu = context
            .wait_future(
                RecentChooserMenu::new(&menus, &environment, mime.clone()),
                NATIVE_TIMEOUT,
            )
            .unwrap()
            .unwrap();
        assert!(menu.chooser().get_recent_manager().same_manager(&manager));
        let dialog = context
            .wait_future(
                RecentChooserDialog::new(Some("Recent"), None, &environment, mime.clone(), &[]),
                NATIVE_TIMEOUT,
            )
            .unwrap()
            .unwrap();
        assert!(
            dialog
                .chooser_widget()
                .chooser()
                .get_recent_manager()
                .same_manager(&manager)
        );
        let action = context
            .wait_future(
                RecentAction::new(
                    &ActionEnvironment::default(),
                    &menus,
                    &environment,
                    mime,
                    "recent",
                    Some("Recent"),
                    None,
                    None,
                ),
                NATIVE_TIMEOUT,
            )
            .unwrap()
            .unwrap();
        assert!(action.chooser().get_recent_manager().same_manager(&manager));
        dialog.window().widget().destroy();
        widget.widget().destroy();
        menu.menu().widget().destroy();
    });
}

#[test]
fn recent_info_metadata_and_applications() {
    let manager = populated();
    let info = manager.lookup_item(OLD_URI).unwrap();
    assert_eq!(info.get_uri(), OLD_URI);
    assert_eq!(
        info.get_display_name(),
        "old.txt",
        "the display name is the basename"
    );
    assert_eq!(info.get_short_name(), "old.txt");
    assert_eq!(info.get_description(), Some("A smoke file"));
    assert_eq!(info.get_mime_type(), MIME);
    assert_eq!(info.get_added(), OLD_STAMP);
    assert_eq!(info.get_modified(), OLD_STAMP);
    assert_eq!(info.get_visited(), OLD_STAMP);
    assert!(!info.get_private_hint());
    assert!(manager.lookup_item(PRIVATE_URI).unwrap().get_private_hint());
    assert!(
        info.is_local() && !info.exists(),
        "a local URI to a missing file"
    );
    assert_eq!(
        info.get_uri_display().as_deref(),
        Some("/smoke-s05/missing/old.txt")
    );
    assert_eq!(info.get_age_at(OLD_STAMP + 2 * DAY_SECONDS), 2);
    assert!(info.get_age() > 0, "the stamp is far in the past");
    assert_eq!(info.get_applications(), vec![APP_NAME.to_owned()]);
    assert!(info.has_application(APP_NAME) && !info.has_application("other"));
    let application = info.get_application_info(APP_NAME).expect("registered app");
    assert_eq!((application.count, application.stamp), (1, OLD_STAMP));
    assert_eq!(info.last_application(), Some(APP_NAME));
    assert_eq!(info.get_groups(), vec![GROUP.to_owned()]);
    assert!(info.has_group(GROUP) && !info.has_group("other"));
    let app = info.create_app_info(Some(APP_NAME), None).unwrap();
    assert_eq!(app.name, APP_NAME);
    assert_eq!(app.executable(), "smoke-editor");
    assert!(matches!(
        info.create_app_info(Some("other"), None),
        Err(RecentError::UnknownApplication(_))
    ));
    let same = manager.lookup_item(OLD_URI).unwrap();
    assert!(info.matches(&same), "match compares URIs");
    assert!(!info.matches(&manager.lookup_item(NEW_URI).unwrap()));
    let reference = info.clone();
    assert_eq!(reference.get_uri(), info.get_uri());
    drop(reference);
    let _ = info.get_gicon(&FilterMimeDatabase::new());
    let remote = RecentManager::new();
    remote
        .add_full(REMOTE_URI, &data(false), OLD_STAMP)
        .unwrap();
    assert!(!remote.lookup_item(REMOTE_URI).unwrap().is_local());
}

#[test]
fn recent_chooser_policy_filters_and_selection() {
    let manager = populated();
    let chooser = RecentChooser::new(&manager, FilterMimeDatabase::new());
    assert!(chooser.get_recent_manager().same_manager(&manager));
    assert!(chooser.get_local_only() && chooser.get_show_icons() && chooser.get_show_not_found());
    assert!(!chooser.get_select_multiple() && !chooser.get_show_private());
    assert!(!chooser.get_show_tips());
    assert_eq!(chooser.get_sort_type(), RecentSortType::None);
    assert!(chooser.get_filter().is_none() && chooser.list_filters().is_empty());
    // GTK 3.24 _gtk_recent_chooser_get_items applies local-only, show-private and
    // show-not-found only while a filter is set; without one every item is listed.
    assert_eq!(uris(&chooser).len(), 3, "no filter lists private items too");

    let changes = Rc::new(RefCell::new(Vec::new()));
    let sink = changes.clone();
    chooser.connect_changed(move |change| sink.borrow_mut().push(change.property));
    chooser.set_sort_type(RecentSortType::Mru).unwrap();
    assert_eq!(
        uris(&chooser).last().map(String::as_str),
        Some(OLD_URI),
        "MRU: oldest last"
    );
    chooser.set_sort_type(RecentSortType::Lru).unwrap();
    assert_eq!(uris(&chooser)[0], OLD_URI, "LRU: oldest first");

    let text = RecentFilter::new();
    text.add_mime_type(MIME);
    chooser.add_filter(&text).unwrap();
    assert!(
        chooser
            .get_filter()
            .is_some_and(|current| current.same_filter(&text))
    );
    assert_eq!(uris(&chooser).len(), 2, "a filter hides private items");
    chooser.set_show_private(true).unwrap();
    assert_eq!(uris(&chooser).len(), 3);
    chooser.set_show_not_found(false).unwrap();
    assert!(
        uris(&chooser).is_empty(),
        "missing files hide without show-not-found"
    );
    chooser.set_show_not_found(true).unwrap();
    chooser.set_limit(LIMIT).unwrap();
    assert_eq!(chooser.get_limit(), LIMIT);
    assert_eq!(
        uris(&chooser),
        vec![OLD_URI.to_owned()],
        "the limit truncates"
    );
    assert!(matches!(
        chooser.set_limit(-2),
        Err(RecentControlError::InvalidValue)
    ));
    chooser.set_limit(-1).unwrap();
    for (setter, property) in [
        (chooser.set_show_tips(true), RecentChooserProperty::ShowTips),
        (
            chooser.set_show_icons(false),
            RecentChooserProperty::ShowIcons,
        ),
        (
            chooser.set_local_only(false),
            RecentChooserProperty::LocalOnly,
        ),
    ] {
        setter.unwrap();
        assert!(changes.borrow().contains(&property), "{property:?}");
    }
    assert!(chooser.get_show_tips() && !chooser.get_show_icons() && !chooser.get_local_only());
    assert!(chooser.get_show_private() && chooser.get_show_not_found());
    for property in [
        RecentChooserProperty::SortType,
        RecentChooserProperty::Limit,
        RecentChooserProperty::ShowPrivate,
        RecentChooserProperty::ShowNotFound,
    ] {
        assert!(changes.borrow().contains(&property), "{property:?}");
    }
    assert!(matches!(
        chooser.property(RecentChooserProperty::SortType),
        RecentChooserValue::SortType(RecentSortType::Lru)
    ));
    chooser
        .set_sort_func(Some(Rc::new(|left, right| {
            right.get_uri().cmp(left.get_uri())
        })))
        .unwrap();
    chooser.set_sort_type(RecentSortType::Custom).unwrap();
    assert_eq!(
        uris(&chooser)[0],
        PRIVATE_URI,
        "the custom function sorts descending"
    );

    let none = RecentFilter::new();
    none.add_group("nothing-matches");
    chooser.add_filter(&none).unwrap();
    assert_eq!(chooser.list_filters().len(), 2);
    chooser.set_filter(Some(&none)).unwrap();
    assert!(uris(&chooser).is_empty(), "the filter hides every item");
    chooser.remove_filter(&none).unwrap();
    chooser.remove_filter(&text).unwrap();
    assert!(chooser.list_filters().is_empty() && chooser.get_filter().is_none());
    chooser.set_filter(Some(&text)).unwrap();
    assert!(chooser.get_filter().is_some());
    chooser.set_filter(None).unwrap();

    let selections = Rc::new(Cell::new(0));
    let counter = selections.clone();
    chooser.connect_selection_changed(move |_| counter.set(counter.get() + 1));
    chooser.select_uri(OLD_URI).unwrap();
    assert_eq!(chooser.selected_uris(), vec![OLD_URI.to_owned()]);
    chooser.set_current_uri(NEW_URI).unwrap();
    assert_eq!(chooser.get_current_uri().as_deref(), Some(NEW_URI));
    let current = chooser.get_current_item().unwrap().expect("current item");
    assert_eq!(current.get_uri(), NEW_URI);
    assert!(chooser.select_uri("file:///not/listed").is_err());
    chooser.unselect_uri(NEW_URI).unwrap();
    assert!(chooser.get_current_uri().is_none());
    chooser.select_all().unwrap();
    assert!(
        chooser.selected_uris().is_empty(),
        "select_all needs select-multiple"
    );
    chooser.set_select_multiple(true).unwrap();
    chooser.select_all().unwrap();
    assert_eq!(chooser.selected_uris().len(), 3);
    assert!(
        chooser.get_current_uri().is_none(),
        "no current item in multiple mode"
    );
    chooser.unselect_all().unwrap();
    assert!(chooser.selected_uris().is_empty());
    assert!(
        selections.get() >= 4,
        "selection-changed follows each change"
    );
}

#[test]
fn recent_chooser_widget_maps_with_its_scrolled_list() {
    on_scenario_stack(|| {
        let manager = populated();
        let widget =
            RecentChooserWidget::new_for_manager(&manager, FilterMimeDatabase::new()).unwrap();
        widget.refresh().unwrap();
        assert_eq!(widget.rows().unwrap().len(), 3);
        assert_eq!(&*widget.widget().get_name(), "GtkRecentChooserWidget");
        let activated = Rc::new(RefCell::new(Vec::new()));
        let sink = activated.clone();
        widget
            .chooser()
            .connect_item_activated(move |uri| sink.borrow_mut().push(uri.clone()));
        let owned = OwnedWidget::new(widget.clone());
        let host = OffscreenHost::new();
        host.map(&owned);
        assert!(
            widget.scrolled_window().widget().get_mapped(),
            "the list maps"
        );
        assert!(widget.take_tree_error().is_none());
        widget.chooser().set_current_uri(NEW_URI).unwrap();
        assert_eq!(widget.chooser().get_current_uri().as_deref(), Some(NEW_URI));
        host.unmap_and_destroy(&owned);
        assert_eq!(
            activated.borrow().as_slice(),
            &[NEW_URI.to_owned()],
            "GTK's default chooser activates the row set_current_uri selects"
        );
        let _ = widget.chooser().get_current_uri();

        let dialog = RecentChooserDialog::new_for_manager(
            Some("Open Recent"),
            None,
            &manager,
            FilterMimeDatabase::new(),
            &[("_Open", ResponseId::ACCEPT)],
        )
        .unwrap();
        assert_eq!(dialog.window().title().as_deref(), Some("Open Recent"));
        assert!(
            dialog
                .chooser_widget()
                .chooser()
                .get_recent_manager()
                .same_manager(&manager)
        );
        dialog.window().widget().destroy();
        assert!(dialog.take_activation_error().is_none());
    });
}

#[test]
fn recent_chooser_menu_and_action_show_numbers() {
    on_scenario_stack(|| {
        let manager = populated();
        let menus = MenuEnvironment::default();
        let menu = RecentChooserMenu::new_for_manager(&menus, &manager, FilterMimeDatabase::new())
            .unwrap();
        assert!(!menu.get_show_numbers());
        menu.refresh().unwrap();
        assert_eq!(menu.rows().unwrap().len(), 3);
        let numbers = Rc::new(Cell::new(0));
        let counter = numbers.clone();
        menu.connect_show_numbers_changed(move |_| counter.set(counter.get() + 1));
        menu.set_show_numbers(true).unwrap();
        menu.set_show_numbers(true).unwrap();
        assert!(menu.get_show_numbers());
        assert_eq!(numbers.get(), 1, "show-numbers notifies only on change");
        assert!(matches!(
            menu.chooser().set_select_multiple(true),
            Err(RecentControlError::UnsupportedSelectionMode)
        ));
        let multiple = RecentChooser::new(&manager, FilterMimeDatabase::new());
        multiple.set_select_multiple(true).unwrap();
        assert!(matches!(
            RecentChooserMenu::from_chooser(&menus, multiple),
            Err(RecentControlError::UnsupportedSelectionMode)
        ));
        menu.menu().widget().destroy();
        assert!(menu.is_dirty(), "a destroyed menu is dirty");
        let _ = menu.get_show_numbers();

        let action = RecentAction::new_for_manager(
            &ActionEnvironment::default(),
            &menus,
            &manager,
            FilterMimeDatabase::new(),
            "recent",
            Some("Recent"),
            None,
            None,
        )
        .unwrap();
        assert!(!action.get_show_numbers());
        let changes = Rc::new(Cell::new(0));
        let counter = changes.clone();
        action.connect_show_numbers_changed(move |_| counter.set(counter.get() + 1));
        action.set_show_numbers(true);
        action.set_show_numbers(true);
        assert!(action.get_show_numbers());
        assert_eq!(changes.get(), 1);
        assert!(matches!(action.get_property("show-numbers"), Ok(true)));
        assert!(action.get_property("missing").is_err());
        action.set_current_uri(OLD_URI).unwrap();
        assert!(
            action.get_current_uri().is_none(),
            "GTK's action reports only the last activated proxy item"
        );
        let proxy = action.create_menu().unwrap();
        assert!(proxy.get_show_numbers(), "proxies follow show-numbers");
        proxy.menu().widget().destroy();
    });
}
