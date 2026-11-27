//! Module: hex_toolkit.tests.verify_smoke.s04.places
//! Purpose: Smoke PlacesSidebar, MountOperation and NumerableIcon.
//! Created: 2026-11-16
//! Architecture: The sidebar shows a fixed in-memory catalog (no desktop discovery, bookmark
//! file or mount service is read); MountOperation prompts on the Xvfb screen and is aborted, so
//! nothing is mounted. NumerableIcon uses providers that load nothing.

use crate::fixture::{
    NATIVE_TIMEOUT, NameLog, NativeFixture, OffscreenHost, on_scenario_stack, same_widget,
};
use hex_toolkit::image::{
    ImageError, ImageGicon, ImageIconProvider, ImageIconRequest, ImagePixels,
};
use hex_toolkit::mount_operation::{
    MountError, MountOperation, MountProperty, MountReply, MountValue,
};
use hex_toolkit::numerable_icon::{
    NUMERABLE_COUNT_LIMIT, NumerableFont, NumerableFontProvider, NumerableIcon, NumerableIconError,
    NumerableIconProperty, NumerableIconPropertyValue,
};
use hex_toolkit::places_sidebar::{
    Place, PlaceKind, PlaceLocation, PlacesAction, PlacesBoolean, PlacesCatalog, PlacesError,
    PlacesOpenFlags, PlacesPropertyValue, PlacesSidebar,
};
use hex_toolkit::style_context::StyleContext;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

const HOME_URI: &str = "file:///smoke-home";
const BOOKMARK_URI: &str = "file:///smoke-bookmark";
const REMOTE_URI: &str = "sftp://smoke.invalid/share";
const SHORTCUT_URI: &str = "file:///smoke-shortcut";
const RECENT_URI: &str = "recent:///";
const TRASH_URI: &str = "trash:///";
const BADGE_COUNT: i32 = 7;
const BASE_ICON: &str = "mail-unread";
const BACKGROUND_ICON: &str = "emblem-default";

fn location(uri: &str) -> PlaceLocation {
    PlaceLocation::from_uri(uri).unwrap()
}

fn place(title: &str, uri: Option<&str>, kind: PlaceKind) -> Place {
    Place {
        title: title.to_owned(),
        location: uri.map(location),
        kind,
        icon_name: None,
        volume: None,
    }
}

fn catalog() -> PlacesCatalog {
    PlacesCatalog {
        places: vec![
            place("Bookmark", Some(BOOKMARK_URI), PlaceKind::Bookmark),
            place("Home", Some(HOME_URI), PlaceKind::Home),
            place("Recent", Some(RECENT_URI), PlaceKind::Recent),
            place("Trash", Some(TRASH_URI), PlaceKind::Trash),
            place("Remote", Some(REMOTE_URI), PlaceKind::Bookmark),
            place("Connect", None, PlaceKind::ConnectToServer),
            place("Other", None, PlaceKind::OtherLocations),
        ],
    }
}

fn row_titles(sidebar: &PlacesSidebar) -> Vec<String> {
    sidebar
        .rows()
        .into_iter()
        .map(|row| row.place.title)
        .collect()
}

fn boolean_name(value: &PlacesPropertyValue) -> &'static str {
    match value {
        PlacesPropertyValue::Boolean(property, _) => property.name(),
        PlacesPropertyValue::Location(_) => "location",
        PlacesPropertyValue::OpenFlags(_) => "open-flags",
    }
}

/// Icon lookups find nothing; no theme directory is read.
struct NoIcons;

impl ImageIconProvider for NoIcons {
    fn load(&self, _request: &ImageIconRequest) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        Ok(None)
    }
}

/// Badge rendering is not exercised; the provider refuses to supply a font.
struct NoFonts;

impl NumerableFontProvider for NoFonts {
    fn bold_font(
        &self,
        _text: &str,
        _style: Option<&StyleContext>,
    ) -> Result<NumerableFont, NumerableIconError> {
        Err(NumerableIconError::Render(
            "no font in smoke tests".to_owned(),
        ))
    }
}

#[test]
fn places_sidebar_defaults_rows_and_properties() {
    on_scenario_stack(|| {
        let sidebar = PlacesSidebar::new(catalog()).unwrap();
        assert_eq!(
            sidebar.widget().style_class().get_type_name(),
            "GtkPlacesSidebar"
        );
        let defaults = [
            (PlacesBoolean::LocalOnly, false),
            (PlacesBoolean::PopulateAll, false),
            (PlacesBoolean::ShowConnectToServer, false),
            (PlacesBoolean::ShowDesktop, true),
            (PlacesBoolean::ShowEnterLocation, false),
            (PlacesBoolean::ShowOtherLocations, false),
            (PlacesBoolean::ShowRecent, true),
            (PlacesBoolean::ShowStarredLocation, false),
            (PlacesBoolean::ShowTrash, true),
        ];
        for (property, value) in defaults {
            assert_eq!(sidebar.get_boolean(property), value, "{}", property.name());
        }
        assert_eq!(sidebar.get_open_flags(), PlacesOpenFlags::NORMAL);
        assert!(sidebar.get_location().is_none());
        assert!(sidebar.list_shortcuts().is_empty());
        assert_eq!(
            row_titles(&sidebar),
            ["Recent", "Home", "Trash", "Bookmark", "Remote"],
            "rows follow GTK section order; hidden kinds are filtered"
        );
        assert_eq!(sidebar.get_nth_bookmark(0), Some(location(BOOKMARK_URI)));
        assert_eq!(sidebar.get_nth_bookmark(1), Some(location(REMOTE_URI)));
        assert!(sidebar.get_nth_bookmark(2).is_none());

        let log = NameLog::default();
        let sink = log.clone();
        sidebar.connect_property_notify(move |change| sink.push(boolean_name(&change.value)));
        for (property, value) in defaults {
            for _ in 0..2 {
                sidebar.set_boolean(property, !value).unwrap();
            }
            assert_eq!(sidebar.get_boolean(property), !value);
            // GTK's boolean properties notify equal writes too (gtk-k11 places.c).
            assert_eq!(log.count(property.name()), 2, "{}", property.name());
        }
        let titles = row_titles(&sidebar);
        assert!(
            !titles.contains(&"Remote".to_owned()),
            "local-only hides remote places"
        );
        assert!(!titles.contains(&"Recent".to_owned()) && !titles.contains(&"Trash".to_owned()));
        assert!(titles.contains(&"Other".to_owned()));
        assert!(
            !titles.contains(&"Connect".to_owned()),
            "local-only hides connect"
        );
        for (property, value) in defaults {
            sidebar.set_boolean(property, value).unwrap();
        }

        let flags = PlacesOpenFlags::from_bits(
            PlacesOpenFlags::NORMAL.bits() | PlacesOpenFlags::NEW_TAB.bits(),
        )
        .unwrap();
        for _ in 0..2 {
            sidebar.set_open_flags(flags).unwrap();
        }
        assert_eq!(sidebar.get_open_flags(), flags);
        assert_eq!(log.count("open-flags"), 1);
        assert!(matches!(
            PlacesOpenFlags::from_bits(u8::MAX),
            Err(PlacesError::InvalidFlags)
        ));

        sidebar.set_location(Some(&location(HOME_URI))).unwrap();
        assert_eq!(sidebar.get_location(), Some(location(HOME_URI)));
        assert!(log.count("location") >= 1);
        sidebar.set_location(Some(&location(SHORTCUT_URI))).unwrap();
        assert!(
            sidebar.get_location().is_none(),
            "an unshown location reads as unset"
        );
        sidebar.set_location(None).unwrap();
        assert!(matches!(
            PlaceLocation::from_uri("no scheme"),
            Err(PlacesError::InvalidLocation)
        ));
        assert!(location(HOME_URI).is_local() && !location(REMOTE_URI).is_local());

        let shortcut = location(SHORTCUT_URI);
        sidebar.add_shortcut(&shortcut).unwrap();
        sidebar.add_shortcut(&shortcut).unwrap();
        // GTK 3.24 keeps duplicate shortcuts (gtk-k11 places.c); removal drops one at a time.
        assert_eq!(
            sidebar.list_shortcuts(),
            [shortcut.clone(), shortcut.clone()]
        );
        assert_eq!(sidebar.rows().len(), 7, "each shortcut adds one row");
        sidebar.remove_shortcut(&shortcut).unwrap();
        sidebar.remove_shortcut(&shortcut).unwrap();
        assert!(sidebar.list_shortcuts().is_empty());

        sidebar.set_drop_targets_visible(true, None).unwrap();
        assert!(
            sidebar
                .rows()
                .iter()
                .any(|row| row.place.kind == PlaceKind::NewBookmark),
            "drop targets reveal the new-bookmark row"
        );
        sidebar.set_drop_targets_visible(false, None).unwrap();
        assert!(
            sidebar
                .rows()
                .iter()
                .all(|row| row.place.kind != PlaceKind::NewBookmark)
        );
    });
}

#[test]
fn places_sidebar_activation_signals_and_lifecycle() {
    on_scenario_stack(|| {
        let sidebar = PlacesSidebar::new(catalog()).unwrap();
        let actions = Rc::new(RefCell::new(Vec::new()));
        let sink = actions.clone();
        sidebar.connect_action(move |action| {
            sink.borrow_mut().push(match action {
                PlacesAction::OpenLocation { location, .. } => location.uri().to_owned(),
                PlacesAction::ShowErrorMessage { primary, .. } => primary.clone(),
                PlacesAction::ShowOtherLocations => "other".to_owned(),
                PlacesAction::ShowOtherLocationsWithFlags(_) => "other-flags".to_owned(),
                _ => "action".to_owned(),
            })
        });
        let asks = Rc::new(Cell::new(0));
        let counter = asks.clone();
        sidebar.connect_drag_action_ask(false, move |request| {
            counter.set(counter.get() + 1);
            request.actions
        });

        let owned = OwnedWidget::new(sidebar.clone());
        owned.widget_state().show().unwrap();
        let host = OffscreenHost::new();
        host.map(&owned);
        let home = sidebar
            .rows()
            .iter()
            .position(|row| row.place.kind == PlaceKind::Home)
            .unwrap();
        sidebar.activate(home, PlacesOpenFlags::NORMAL).unwrap();
        assert_eq!(actions.borrow().last().map(String::as_str), Some(HOME_URI));
        assert!(matches!(
            sidebar.activate(99, PlacesOpenFlags::NORMAL),
            Err(PlacesError::UnknownPlace)
        ));
        sidebar.show_error_message("Failed", "detail").unwrap();
        assert_eq!(actions.borrow().last().map(String::as_str), Some("Failed"));
        assert!(matches!(
            sidebar.show_error_message("bad\0", ""),
            Err(PlacesError::InvalidText)
        ));
        assert_eq!(sidebar.ask_drag_action(2).unwrap(), 2);
        assert_eq!(asks.get(), 1);

        host.unmap_and_destroy(&owned);
        assert!(
            sidebar.get_boolean(PlacesBoolean::ShowTrash),
            "getters after destroy"
        );
        assert!(
            sidebar
                .set_boolean(PlacesBoolean::ShowTrash, false)
                .is_err()
        );
        assert!(sidebar.add_shortcut(&location(SHORTCUT_URI)).is_err());
    });
}

#[test]
fn mount_operation_parent_screen_and_aborted_prompt() {
    let fixture = NativeFixture::open();
    let screen = fixture.display().get_default_screen();
    let operation = MountOperation::new(None, &screen).unwrap();
    assert!(operation.get_parent().is_none());
    assert!(!operation.is_showing());
    assert_eq!(
        operation.get_screen().unwrap().get_number(),
        screen.get_number()
    );
    assert!(matches!(
        operation.get_property(MountProperty::Screen),
        MountValue::Screen(None)
    ));

    let log = NameLog::default();
    let sink = log.clone();
    operation.connect_changed(move |property| {
        sink.push(match property {
            MountProperty::Parent => "parent",
            MountProperty::Screen => "screen",
            MountProperty::IsShowing => "is-showing",
        })
    });
    for _ in 0..2 {
        operation.set_screen(&screen).unwrap();
    }
    assert_eq!(log.count("screen"), 1);
    let parent = fixture.window();
    for _ in 0..2 {
        operation.set_parent(Some(&parent)).unwrap();
    }
    assert!(
        operation
            .get_parent()
            .is_some_and(|current| same_widget(&current.widget(), &parent.widget()))
    );
    assert_eq!(log.count("parent"), 1);
    assert!(matches!(
        operation.set_property(MountProperty::IsShowing, MountValue::Boolean(true)),
        Err(MountError::ReadOnly)
    ));

    let replies = Rc::new(Cell::new(0));
    let counter = replies.clone();
    operation.connect_reply(move |reply| {
        if matches!(**reply, MountReply::Aborted) {
            counter.set(counter.get() + 1);
        }
    });
    let request = operation
        .ask_question("Smoke question", &["One", "Two"])
        .unwrap();
    assert!(operation.is_showing());
    assert_eq!(request.prompt().choices(), ["One", "Two"]);
    assert!(
        operation.ask_question("Again", &["One"]).is_err(),
        "one prompt at a time"
    );
    operation.abort().unwrap();
    assert!(!operation.is_showing());
    assert_eq!(log.count("is-showing"), 2);
    let reply = fixture
        .context
        .wait_future(request, NATIVE_TIMEOUT)
        .expect("reply finishes")
        .expect("aborted reply");
    assert!(matches!(*reply, MountReply::Aborted));
    assert_eq!(
        replies.get(),
        0,
        "GTK's aborted closes the dialog without a reply"
    );

    parent.widget().destroy();
    assert!(
        operation.get_parent().is_none(),
        "a destroyed parent is dropped"
    );
    operation.set_parent(None).unwrap();
    drop(operation);
}

#[test]
fn numerable_icon_count_label_background_and_style() {
    let base = Arc::new(ImageGicon::Themed(Arc::from([Arc::<str>::from(BASE_ICON)])));
    let icon = NumerableIcon::new(base.clone(), Rc::new(NoIcons), Rc::new(NoFonts)).unwrap();
    assert_eq!(icon.get_count(), 0);
    assert!(icon.get_label().is_none());
    assert!(icon.get_style_context().is_none());
    assert!(icon.get_background_gicon().is_none());
    assert!(icon.get_background_icon_name().is_none());
    let empty = Arc::new(ImageGicon::Themed(Arc::from(Vec::<Arc<str>>::new())));
    assert!(matches!(
        NumerableIcon::new(empty.clone(), Rc::new(NoIcons), Rc::new(NoFonts)),
        Err(NumerableIconError::InvalidValue)
    ));

    let log = NameLog::default();
    let sink = log.clone();
    icon.connect_notify(move |property| {
        sink.push(match property {
            NumerableIconProperty::Count => "count",
            NumerableIconProperty::Label => "label",
            NumerableIconProperty::StyleContext => "style-context",
            NumerableIconProperty::BackgroundIcon => "background-icon",
            NumerableIconProperty::BackgroundIconName => "background-icon-name",
        })
    });
    for _ in 0..2 {
        icon.set_count(BADGE_COUNT);
    }
    assert_eq!(icon.get_count(), BADGE_COUNT);
    assert_eq!(log.count("count"), 1);
    icon.set_count(NUMERABLE_COUNT_LIMIT + 50);
    assert_eq!(
        icon.get_count(),
        NUMERABLE_COUNT_LIMIT,
        "count clamps to 99"
    );
    assert!(
        icon.set_property(
            NumerableIconProperty::Count,
            NumerableIconPropertyValue::Count(NUMERABLE_COUNT_LIMIT + 1)
        )
        .is_err()
    );
    for _ in 0..2 {
        icon.set_label(Some("new"));
    }
    assert_eq!(icon.get_label().as_deref(), Some("new"));
    assert_eq!(icon.get_count(), 0, "a label clears the count");
    assert_eq!(log.count("label"), 1);
    icon.set_count(BADGE_COUNT);
    assert!(icon.get_label().is_none(), "a count clears the label");

    icon.set_background_icon_name(Some(BACKGROUND_ICON));
    icon.set_background_icon_name(Some(BACKGROUND_ICON));
    assert_eq!(
        icon.get_background_icon_name().as_deref(),
        Some(BACKGROUND_ICON)
    );
    assert!(
        icon.get_background_gicon().is_none(),
        "a named background hides the gicon"
    );
    assert_eq!(log.count("background-icon-name"), 1);
    icon.set_background_gicon(Some(base.clone())).unwrap();
    assert!(icon.get_background_icon_name().is_none());
    assert!(icon.get_background_gicon().is_some());
    assert_eq!(log.count("background-icon"), 1);
    assert!(icon.set_background_gicon(Some(empty)).is_err());
    icon.set_background_gicon(None).unwrap();
    assert!(icon.get_background_gicon().is_none());

    let style = StyleContext::new_standalone().unwrap();
    for _ in 0..2 {
        icon.set_style_context(style.clone());
    }
    assert!(
        icon.get_style_context()
            .is_some_and(|current| current.id() == style.id())
    );
    assert_eq!(log.count("style-context"), 1);
    let styled = NumerableIcon::new_with_style_context(
        base,
        StyleContext::new_standalone().unwrap(),
        Rc::new(NoIcons),
        Rc::new(NoFonts),
    )
    .unwrap();
    assert!(styled.get_style_context().is_some());
    assert!(matches!(
        styled.property(NumerableIconProperty::Count),
        NumerableIconPropertyValue::Count(0)
    ));
    drop(styled);
}
