//! Module: hex_toolkit.tests.verify_smoke.s01.dialogs
//! Purpose: Smoke AboutDialog, Assistant, ApplicationWindow and the application choosers.
//! Created: 2026-11-13
//! Architecture: Toplevels are built in the Xvfb fixture's window environment (or the runtime
//! opened by gtk_init_check) with the fixture font services, so they realize and map natively;
//! choosers read an explicit one-application catalog instead of the desktop registry.

use crate::fixture::{
    NameLog, NativeFixture, OffscreenHost, bind_text_services, cycle_toplevel, on_scenario_stack,
    open_runtime_display,
};
use hex_toolkit::about_dialog::{AboutDefaults, AboutDialog, AboutLicense};
use hex_toolkit::app_chooser::{
    AppAssociations, AppCatalog, AppChooserCustomItem, AppChooserDialogFlags, AppInfo,
};
use hex_toolkit::application::{Application, ApplicationWindow};
use hex_toolkit::assistant::{
    Assistant, AssistantClass, AssistantOptions, AssistantPageProperty, AssistantPageType,
};
use hex_toolkit::widget::{Button, Label};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::{AppChooser, AppChooserButton, AppChooserDialog, AppChooserWidget};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

const PROGRAM: &str = "Smoke";
const CONTENT_TYPE: &str = "text/plain";
const EDITOR_ID: &str = "org.smoke.Editor.desktop";
const TEMPLATE_LOGO_ICON: &str = "image-missing";
const MISSING_PAGE: i32 = 5;
const CUSTOM_ITEM: &str = "custom";

/// An assistant class with GTK's default handlers.
struct PlainAssistant;

impl AssistantClass for PlainAssistant {}

fn about_defaults() -> AboutDefaults {
    AboutDefaults {
        program_name: Some(Arc::from(PROGRAM)),
        ..AboutDefaults::default()
    }
}

/// One editor application that is the default for text/plain.
fn catalog() -> AppCatalog {
    let catalog = AppCatalog::empty();
    let editor = AppInfo::new(EDITOR_ID, "Editor", Some("editor")).unwrap();
    let mut associations = BTreeMap::new();
    associations.insert(
        CONTENT_TYPE.to_owned(),
        AppAssociations {
            description: Some("Plain text".to_owned()),
            default: Some(EDITOR_ID.to_owned()),
            recommended: vec![EDITOR_ID.to_owned()],
            fallback: Vec::new(),
        },
    );
    catalog.replace(vec![editor], associations).unwrap();
    catalog
}

#[test]
fn about_dialog_defaults() {
    on_scenario_stack(|| {
        let about = AboutDialog::new_with_defaults(about_defaults()).unwrap();
        assert_eq!(about.get_program_name().as_deref(), Some(PROGRAM));
        for value in [
            about.get_version(),
            about.get_copyright(),
            about.get_comments(),
            about.get_license(),
            about.get_website(),
            about.get_website_label(),
            about.get_translator_credits(),
        ] {
            assert!(value.is_none());
        }
        assert!(about.get_authors().is_none());
        assert!(about.get_documenters().is_none());
        assert!(about.get_artists().is_none());
        assert_eq!(about.get_license_type(), AboutLicense::Unknown);
        assert!(!about.get_wrap_license());
        assert!(about.get_logo().is_none());
        assert_eq!(
            about.get_logo_icon_name().as_deref(),
            Some(TEMPLATE_LOGO_ICON)
        );
        let process = AboutDialog::new().unwrap();
        assert!(
            process
                .get_program_name()
                .is_some_and(|name| !name.is_empty()),
            "the process name is the default program name"
        );
        about.widget().destroy();
        process.widget().destroy();
    });
}

#[test]
fn about_dialog_round_trips_notify() {
    on_scenario_stack(|| {
        let about = AboutDialog::new_with_defaults(about_defaults()).unwrap();
        let log = NameLog::watch_widget(&about.widget());
        about.set_program_name(Some("Renamed")).unwrap();
        about.set_version(Some("1.0")).unwrap();
        about.set_copyright(Some("(c) Smoke")).unwrap();
        about.set_comments(Some("Comments")).unwrap();
        about.set_website(Some("https://example.org")).unwrap();
        about.set_website_label(Some("Site")).unwrap();
        about.set_translator_credits(Some("Translator")).unwrap();
        about.set_authors(Some(&["Author"])).unwrap();
        about.set_documenters(Some(&["Writer"])).unwrap();
        about.set_artists(Some(&["Artist"])).unwrap();
        for name in [
            "program-name",
            "version",
            "copyright",
            "comments",
            "website",
            "website-label",
            "translator-credits",
            "authors",
            "documenters",
            "artists",
        ] {
            assert_eq!(log.count(name), 1, "{name}");
        }
        assert_eq!(about.get_program_name().as_deref(), Some("Renamed"));
        assert_eq!(about.get_version().as_deref(), Some("1.0"));
        assert_eq!(about.get_website_label().as_deref(), Some("Site"));
        assert_eq!(about.get_authors().map(|people| people.len()), Some(1));
        about.set_program_name(None).unwrap();
        assert_eq!(
            about.get_program_name().as_deref(),
            Some(PROGRAM),
            "None restores the default name"
        );

        about.set_wrap_license(true).unwrap();
        about.set_wrap_license(true).unwrap();
        assert!(about.get_wrap_license());
        assert_eq!(log.count("wrap-license"), 1);
        about.set_license(Some("Custom terms")).unwrap();
        assert_eq!(about.get_license_type(), AboutLicense::Custom);
        assert_eq!(about.get_license().as_deref(), Some("Custom terms"));
        about.set_license(None).unwrap();
        assert_eq!(about.get_license_type(), AboutLicense::Unknown);
        about.set_license_type(AboutLicense::Gpl30OrLater).unwrap();
        assert_eq!(about.get_license_type(), AboutLicense::Gpl30OrLater);
        assert!(
            about
                .get_license()
                .is_some_and(|text| text.contains("GNU General Public License"))
        );
        about.add_credit_section("Testers", &["Tester"]).unwrap();
        about.widget().destroy();
        assert_eq!(about.get_version().as_deref(), Some("1.0"));
    });
}

#[test]
fn about_dialog_activate_link_and_lifecycle() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let about = AboutDialog::new_with_environment(about_defaults(), None, &fixture.environment)
            .unwrap();
        let links = NameLog::default();
        let sink = links.clone();
        about.connect_activate_link(move |uri| {
            sink.push(uri);
            true
        });
        assert!(about.activate_link("https://example.org"));
        assert_eq!(links.count("https://example.org"), 1);

        bind_text_services(&about.widget());
        fixture.cycle_toplevel(&about.widget());
        assert_eq!(about.get_program_name().as_deref(), Some(PROGRAM));
    });
}

#[test]
fn assistant_pages_and_child_properties() {
    on_scenario_stack(|| {
        let assistant = Assistant::with_environment(
            AssistantOptions::default(),
            Rc::new(PlainAssistant),
            None,
            None,
        )
        .unwrap();
        assert!(!assistant.use_header_bar());
        assert_eq!(assistant.n_pages(), 0);
        assert_eq!(assistant.current_page(), -1);
        assert!(assistant.nth_page(0).is_none());

        let first = assistant
            .append_page(&OwnedWidget::new(Label::new("first")))
            .unwrap();
        let intro = assistant
            .prepend_page(&OwnedWidget::new(Label::new("intro")))
            .unwrap();
        let middle = assistant
            .insert_page(&OwnedWidget::new(Label::new("middle")), 1)
            .unwrap();
        assert_eq!(assistant.n_pages(), 3);
        assert!(assistant.nth_page(-1).is_some(), "-1 is the last page");
        assert!(assistant.nth_page(MISSING_PAGE).is_none());
        assert_eq!(
            assistant.page_type(first).unwrap(),
            AssistantPageType::Content
        );
        assert!(assistant.page_title(first).unwrap().is_none());
        assert!(!assistant.page_complete(first).unwrap());
        assert!(assistant.page_has_padding(first).unwrap());

        let notes = Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = notes.clone();
        assistant.connect_page_notify(move |event| sink.borrow_mut().push(event.property));
        assistant.set_page_title(intro, Some("Welcome")).unwrap();
        assistant.set_page_title(intro, Some("Welcome")).unwrap();
        assistant
            .set_page_type(intro, AssistantPageType::Intro)
            .unwrap();
        assistant.set_page_complete(intro, true).unwrap();
        assistant.set_page_has_padding(intro, false).unwrap();
        let count = |property: AssistantPageProperty| {
            notes
                .borrow()
                .iter()
                .filter(|seen| **seen == property)
                .count()
        };
        assert_eq!(count(AssistantPageProperty::Title), 1);
        assert_eq!(count(AssistantPageProperty::Type), 1);
        assert_eq!(count(AssistantPageProperty::Complete), 1);
        assert_eq!(count(AssistantPageProperty::HasPadding), 1);
        assert_eq!(
            assistant.page_title(intro).unwrap().as_deref(),
            Some("Welcome")
        );
        assert!(assistant.set_page_title(intro, Some("bad\0title")).is_err());

        let button = Button::new("extra");
        let action = OwnedWidget::new(button);
        assistant.add_action_widget(&action).unwrap();
        assert!(assistant.add_action_widget(&action).is_err());
        assistant.remove_action_widget(&action).unwrap();

        assistant.remove_page(middle).unwrap();
        assert_eq!(assistant.n_pages(), 2);
        assert!(assistant.remove_page(middle).is_err());
        assistant.widget().destroy();
        assert_eq!(assistant.n_pages(), 0, "destroy releases the pages");
        assert_eq!(assistant.current_page(), -1);
    });
}

#[test]
fn assistant_maps_on_display() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let assistant = Assistant::with_environment(
            AssistantOptions::default(),
            Rc::new(PlainAssistant),
            Some(&fixture.environment),
            None,
        )
        .unwrap();
        let page = assistant
            .append_page(&OwnedWidget::new(Label::new("page")))
            .unwrap();
        assistant
            .set_page_type(page, AssistantPageType::Confirm)
            .unwrap();
        bind_text_services(&assistant.widget());
        fixture.cycle_toplevel(&assistant.widget());
        assert_eq!(assistant.n_pages(), 0, "destroy releases the pages");
        assert!(assistant.page_type(page).is_err());
    });
}

#[test]
fn application_window_menubar_id_and_lifecycle() {
    on_scenario_stack(|| {
        let (runtime, _init) = open_runtime_display("smoke-s01");
        let application = Application::new(None, &runtime).unwrap();
        assert!(
            ApplicationWindow::new(&application).is_err(),
            "needs startup"
        );
        application.register().unwrap();
        let window = ApplicationWindow::new(&application).unwrap();
        assert!(window.get_show_menubar());
        assert!(window.get_id() >= 1);
        assert!(window.get_help_overlay().is_none());
        assert!(window.application().is_some());
        let log = NameLog::default();
        let sink = log.clone();
        window.connect_changed(move |name| sink.push(name));
        window.set_show_menubar(false).unwrap();
        window.set_show_menubar(false).unwrap();
        assert!(!window.get_show_menubar());
        assert_eq!(log.count("show-menubar"), 1);
        window.set_help_overlay(None).unwrap();

        let widget = window.window().widget();
        bind_text_services(&widget);
        cycle_toplevel(&runtime.context(), &widget);
        assert!(!window.get_show_menubar());
    });
}

#[test]
fn app_chooser_widget_defaults_round_trip_and_selection() {
    on_scenario_stack(|| {
        let catalog = catalog();
        let chooser = AppChooserWidget::new(Some(CONTENT_TYPE), &catalog).unwrap();
        assert_eq!(chooser.get_content_type().as_deref(), Some(CONTENT_TYPE));
        assert!(!chooser.get_show_default());
        assert!(chooser.get_show_recommended());
        assert!(!chooser.get_show_fallback());
        assert!(!chooser.get_show_other());
        assert!(!chooser.get_show_all());
        assert!(chooser.get_default_text().is_none());
        assert_eq!(
            chooser.get_app_info().map(|app| app.id).as_deref(),
            Some(EDITOR_ID),
            "GTK selects the default application after populating"
        );

        let log = NameLog::default();
        let sink = log.clone();
        chooser.connect_changed(move |change| sink.push(&format!("{:?}", change.property)));
        for _ in 0..2 {
            chooser.set_show_default(true).unwrap();
            chooser.set_show_all(true).unwrap();
            chooser.set_show_other(true).unwrap();
            chooser.set_show_fallback(true).unwrap();
            chooser.set_show_recommended(false).unwrap();
            chooser.set_default_text(Some("Nothing")).unwrap();
        }
        assert!(chooser.get_show_default() && chooser.get_show_all());
        assert!(chooser.get_show_other() && chooser.get_show_fallback());
        assert!(!chooser.get_show_recommended());
        assert_eq!(chooser.get_default_text().as_deref(), Some("Nothing"));
        for name in [
            "ShowDefault",
            "ShowAll",
            "ShowOther",
            "ShowFallback",
            "ShowRecommended",
            "DefaultText",
        ] {
            assert_eq!(log.count(name), 1, "{name}");
        }

        let selected = NameLog::default();
        let sink = selected.clone();
        chooser.connect_application_selected(move |app| sink.push(&app.id));
        chooser.refresh().unwrap();
        assert!(!chooser.rows().is_empty());
        chooser.select_application(EDITOR_ID).unwrap();
        assert_eq!(
            selected.count(EDITOR_ID),
            0,
            "reselecting the row emits nothing"
        );
        assert_eq!(
            chooser.get_app_info().map(|app| app.id).as_deref(),
            Some(EDITOR_ID)
        );
        assert!(chooser.select_application("org.missing.desktop").is_err());

        OffscreenHost::cycle(&OwnedWidget::new(chooser.clone()));
        assert!(chooser.get_show_all());
    });
}

#[test]
fn app_chooser_button_items_and_heading() {
    on_scenario_stack(|| {
        let button = AppChooserButton::new(Some(CONTENT_TYPE), &catalog()).unwrap();
        assert_eq!(button.get_content_type().as_deref(), Some(CONTENT_TYPE));
        assert!(button.get_heading().is_none());
        assert!(!button.get_show_default_item());
        assert!(!button.get_show_dialog_item());

        let log = NameLog::default();
        let sink = log.clone();
        button.connect_changed(move |name| sink.push(name));
        for _ in 0..2 {
            button.set_heading(Some("Open with")).unwrap();
            button.set_show_default_item(true).unwrap();
            button.set_show_dialog_item(true).unwrap();
        }
        assert_eq!(button.get_heading().as_deref(), Some("Open with"));
        assert!(button.get_show_default_item() && button.get_show_dialog_item());
        for name in ["heading", "show-default-item", "show-dialog-item"] {
            assert_eq!(log.count(name), 1, "{name}");
        }

        let item = AppChooserCustomItem {
            name: CUSTOM_ITEM.to_owned(),
            label: "Custom".to_owned(),
            icon: None,
        };
        button.append_custom_item(item.clone()).unwrap();
        assert!(button.append_custom_item(item).is_err(), "names are unique");
        button.append_separator().unwrap();
        let activated = NameLog::default();
        let sink = activated.clone();
        button.connect_custom_item_activated(Some(CUSTOM_ITEM), move |name| sink.push(name));
        button.set_active_custom_item(CUSTOM_ITEM).unwrap();
        assert!(button.set_active_custom_item("missing").is_err());
        button.refresh().unwrap();

        OffscreenHost::cycle(&OwnedWidget::new(button.clone()));
        assert_eq!(button.get_heading().as_deref(), Some("Open with"));
    });
}

#[test]
fn app_chooser_dialog_for_content_type() {
    on_scenario_stack(|| {
        let catalog = catalog();
        let flags = AppChooserDialogFlags::NONE;
        assert!(AppChooserDialog::new_for_content_type(None, flags, "", &catalog, None).is_err());
        let dialog =
            AppChooserDialog::new_for_content_type(None, flags, CONTENT_TYPE, &catalog, None)
                .unwrap();
        assert_eq!(dialog.get_content_type().as_deref(), Some(CONTENT_TYPE));
        assert!(dialog.get_widget().is_some());
        assert!(dialog.get_gfile().is_none());
        assert!(dialog.get_heading().is_none());
        assert_eq!(dialog.property("gfile").unwrap(), None);
        assert!(dialog.set_property("gfile", Some("file:///x")).is_err());

        let log = NameLog::watch_widget(&dialog.window().widget());
        dialog.set_heading(Some("Pick an <b>app</b>")).unwrap();
        assert_eq!(dialog.get_heading().as_deref(), Some("Pick an <b>app</b>"));
        assert_eq!(log.count("heading"), 1);
        dialog.refresh().unwrap();
        dialog.window().widget().destroy();
        assert_eq!(dialog.get_content_type().as_deref(), Some(CONTENT_TYPE));
    });
}
