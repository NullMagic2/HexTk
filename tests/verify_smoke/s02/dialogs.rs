//! Module: hex_toolkit.tests.verify_smoke.s02.dialogs
//! Purpose: Smoke Dialog, MessageDialog, NativeDialog, FileChooserButton, FileChooserDialog,
//! FileChooserNative, FileFilter and RecentFilter.
//! Created: 2026-11-16
//! Architecture: Dialog toplevels realize in the Xvfb fixture's window environment with the
//! fixture font services; file choosers get a private main context that is never iterated and
//! an empty MIME database, so no folder scan runs. Filters are evaluated on explicit info.

use crate::fixture::{NameLog, NativeFixture, bind_text_services, on_scenario_stack, same_widget};
use hex_toolkit::dialog::{
    DialogWindow, MessageButtons, MessageDialog, MessageType, MessageValue, NativeDialog,
    NativeDialogValue, ResponseId,
};
use hex_toolkit::file_chooser::{
    FileChooserAction, FileChooserButton, FileChooserButtonProperty, FileChooserButtonValue,
    FileChooserDesktopSettings, FileChooserDialog, FileChooserError, FileChooserNative,
};
use hex_toolkit::file_filter::{
    FileFilter, FileFilterFlags, FileFilterInfo, FilterMimeDatabase, RecentFilter,
    RecentFilterFlags, RecentFilterInfo,
};
use hex_toolkit::places_sidebar::DesktopPlaces;
use hex_toolkit::widget::{Button, Label};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::{MainContext, Window};
use std::cell::Cell;
use std::rc::Rc;

const CUSTOM_RESPONSE: ResponseId = ResponseId::new(7);
const BUTTON_TITLE: &str = "Select a File";
const WIDTH_CHARS: i32 = 12;
const RECENT_AGE_DAYS: i32 = 7;
const OLD_AGE_DAYS: i32 = 30;

/// Explicit places (no home, mounts or bookmarks): no chooser here discovers the process mount
/// table, so no test touches the user's mounted drives.
fn explicit_desktop() -> FileChooserDesktopSettings {
    FileChooserDesktopSettings::with_places(DesktopPlaces::default())
}

fn titled_dialog(title: Option<&str>, action: FileChooserAction) -> FileChooserDialog {
    FileChooserDialog::with_desktop(
        title,
        None,
        action,
        MainContext::new(),
        FilterMimeDatabase::new(),
        &[
            ("_Cancel", ResponseId::CANCEL),
            ("_Open", ResponseId::ACCEPT),
        ],
        explicit_desktop(),
    )
    .unwrap()
}

fn chooser_dialog(action: FileChooserAction) -> FileChooserDialog {
    titled_dialog(Some("Open"), action)
}

/// gtk_file_chooser_button_new(NULL, action) over explicit places: the untitled dialog gets
/// GTK's default title.
fn chooser_button(action: FileChooserAction) -> Result<FileChooserButton, FileChooserError> {
    FileChooserButton::new_with_dialog(titled_dialog(None, action))
}

fn message_log(dialog: &MessageDialog) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    dialog.connect_notify(move |change| sink.push(change.name));
    log
}

#[test]
fn dialog_buttons_responses_and_areas() {
    on_scenario_stack(|| {
        let dialog = DialogWindow::new(Some("Smoke"), false).unwrap();
        assert!(!dialog.use_header_bar());
        assert!(dialog.get_header_bar().is_none());
        let content = dialog.get_content_area();
        content
            .pack_start(OwnedWidget::new(Label::new("body")), true, true, 0)
            .unwrap();
        let _ = dialog.get_action_area();

        let ok = dialog.add_button("_OK", ResponseId::OK).unwrap();
        let buttons = dialog
            .add_buttons(&[("_Cancel", ResponseId::CANCEL), ("_Help", ResponseId::HELP)])
            .unwrap();
        assert_eq!(buttons.len(), 2);
        let custom = Button::new("Custom");
        dialog
            .add_action_widget(OwnedWidget::new(custom.clone()), CUSTOM_RESPONSE)
            .unwrap();
        assert!(
            dialog
                .add_action_widget(OwnedWidget::new(custom.clone()), CUSTOM_RESPONSE)
                .is_err(),
            "a parented widget is refused"
        );
        assert_eq!(
            dialog.get_response_for_widget(&ok.widget()),
            Some(ResponseId::OK)
        );
        assert_eq!(
            dialog.get_response_for_widget(&Label::new("x").widget()),
            None
        );
        let found = dialog.get_widget_for_response(CUSTOM_RESPONSE).unwrap();
        assert!(same_widget(&found.widget_state(), &custom.widget()));
        assert!(dialog.get_widget_for_response(ResponseId::YES).is_none());
        dialog
            .set_response_sensitive(ResponseId::OK, false)
            .unwrap();
        assert!(!ok.widget().is_sensitive());
        dialog.set_default_response(ResponseId::CANCEL).unwrap();
        dialog
            .set_alternative_button_order(&[ResponseId::OK, ResponseId::CANCEL, ResponseId::NONE])
            .unwrap();
        dialog
            .set_alternative_button_order_from_array(&[ResponseId::CANCEL, ResponseId::OK])
            .unwrap();

        let responses = Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = responses.clone();
        dialog.connect_response(move |(_, response)| sink.borrow_mut().push(*response));
        dialog.response(CUSTOM_RESPONSE).unwrap();
        assert_eq!(*responses.borrow(), [CUSTOM_RESPONSE]);
        assert!(
            dialog.run_default().is_err(),
            "run needs native window services"
        );

        let with_buttons = DialogWindow::new_with_buttons(
            None,
            false,
            &[("_Yes", ResponseId::YES), ("_No", ResponseId::NO)],
        )
        .unwrap();
        assert!(
            with_buttons
                .get_widget_for_response(ResponseId::NO)
                .is_some()
        );
        let header = DialogWindow::new(None, true).unwrap();
        assert!(header.use_header_bar());
        assert!(header.get_header_bar().is_some());
        for owner in [&dialog, &with_buttons, &header] {
            owner.window().widget().destroy();
        }
        assert!(dialog.response(ResponseId::OK).is_err(), "destroyed");
    });
}

#[test]
fn dialog_close_and_native_lifecycle() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let dialog =
            DialogWindow::with_environment(Some("Native"), false, &fixture.environment).unwrap();
        dialog.add_button("_Close", ResponseId::CLOSE).unwrap();
        let closes = Rc::new(Cell::new(0));
        let counter = closes.clone();
        dialog.connect_close(move |_| counter.set(counter.get() + 1));
        let responses = Rc::new(std::cell::RefCell::new(Vec::new()));
        let sink = responses.clone();
        dialog.connect_response(move |(_, response)| sink.borrow_mut().push(*response));
        dialog.close().unwrap();
        assert_eq!(closes.get(), 1);
        assert!(
            responses.borrow().is_empty(),
            "gtk_window_close ignores an unrealized window"
        );

        let window = dialog.window().widget();
        bind_text_services(&window);
        window.show().unwrap();
        assert!(fixture.pump_until(|| window.get_mapped()), "dialog maps");
        dialog.close().unwrap();
        assert!(
            fixture.pump_until(|| !responses.borrow().is_empty()),
            "close delivers a delete event"
        );
        assert_eq!(responses.borrow()[0], ResponseId::DELETE_EVENT);
        assert!(
            fixture.pump_until(|| window.is_destroyed()),
            "an unhandled delete event destroys the dialog"
        );
        assert!(!window.get_mapped() && !window.get_realized());
        assert!(dialog.response(ResponseId::OK).is_err(), "destroyed");
    });
}

#[test]
fn message_dialog_defaults_and_constructors() {
    on_scenario_stack(|| {
        let dialog = MessageDialog::new(
            None,
            MessageType::Warning,
            MessageButtons::OkCancel,
            "Careful",
        )
        .unwrap();
        assert!(matches!(
            dialog.property("text"),
            Some(MessageValue::Text(Some(text))) if text == "Careful"
        ));
        assert!(matches!(
            dialog.property("message-type"),
            Some(MessageValue::Type(MessageType::Warning))
        ));
        assert!(matches!(
            dialog.property("buttons"),
            Some(MessageValue::Buttons(MessageButtons::OkCancel))
        ));
        assert!(matches!(
            dialog.property("use-markup"),
            Some(MessageValue::Bool(false))
        ));
        assert!(matches!(
            dialog.property("secondary-text"),
            Some(MessageValue::Text(None))
        ));
        assert!(matches!(
            dialog.property("secondary-use-markup"),
            Some(MessageValue::Bool(false))
        ));
        // gtkmessagedialog.ui's template image: GTK reads an image by default (gtk2-r02 probe).
        assert!(matches!(
            dialog.property("image"),
            Some(MessageValue::Image(Some(_)))
        ));
        assert!(dialog.get_image().is_some());
        assert!(matches!(
            dialog.property("message-area"),
            Some(MessageValue::Area(_))
        ));
        let _ = dialog.get_message_area();
        assert!(dialog.property("no-such-property").is_none());
        let actions = dialog.dialog();
        assert!(actions.get_widget_for_response(ResponseId::OK).is_some());
        assert!(
            actions
                .get_widget_for_response(ResponseId::CANCEL)
                .is_some()
        );

        let markup = MessageDialog::new_with_markup(
            None,
            MessageType::Info,
            MessageButtons::None,
            Some("<b>Bold</b>"),
        )
        .unwrap();
        assert!(matches!(
            markup.property("use-markup"),
            Some(MessageValue::Bool(true))
        ));
        assert_eq!(markup.primary_label().label(), "<b>Bold</b>");
        let empty =
            MessageDialog::new_with_markup(None, MessageType::Other, MessageButtons::None, None)
                .unwrap();
        assert!(
            matches!(empty.property("text"), Some(MessageValue::Text(Some(text))) if text.is_empty())
        );
        for owner in [&dialog, &markup, &empty] {
            owner.dialog().window().widget().destroy();
        }
    });
}

#[test]
fn message_dialog_round_trips_notify() {
    on_scenario_stack(|| {
        let dialog =
            MessageDialog::new(None, MessageType::Info, MessageButtons::Close, "Primary").unwrap();
        let log = message_log(&dialog);
        dialog.set_markup("<i>Marked</i>").unwrap();
        assert!(matches!(
            dialog.property("use-markup"),
            Some(MessageValue::Bool(true))
        ));
        assert_eq!(dialog.primary_label().label(), "<i>Marked</i>");
        dialog.format_secondary_text(Some("Secondary")).unwrap();
        assert!(matches!(
            dialog.property("secondary-text"),
            Some(MessageValue::Text(Some(text))) if text == "Secondary"
        ));
        dialog
            .format_secondary_markup(Some("<b>Strong</b>"))
            .unwrap();
        assert!(matches!(
            dialog.property("secondary-use-markup"),
            Some(MessageValue::Bool(true))
        ));
        log.clear();
        dialog
            .set_property("message-type", MessageValue::Type(MessageType::Error))
            .unwrap();
        assert!(matches!(
            dialog.property("message-type"),
            Some(MessageValue::Type(MessageType::Error))
        ));
        assert_eq!(log.count("message-type"), 1);
        dialog
            .set_property("text", MessageValue::Text(Some("Plain".to_owned())))
            .unwrap();
        assert_eq!(log.count("text"), 1);
        dialog
            .set_property("use-markup", MessageValue::Bool(false))
            .unwrap();
        assert_eq!(log.count("use-markup"), 1);

        let image = OwnedWidget::new(Label::new("icon"));
        dialog.set_image(Some(image.clone())).unwrap();
        assert!(
            dialog
                .get_image()
                .is_some_and(|current| same_widget(&current.widget_state(), &image.widget_state()))
        );
        assert_eq!(log.count("image"), 1);
        dialog.set_image(None).unwrap();
        assert!(dialog.get_image().is_none());
        assert!(
            dialog
                .set_property("buttons", MessageValue::Buttons(MessageButtons::Ok))
                .is_err(),
            "buttons is construct-only"
        );
        dialog.dialog().window().widget().destroy();
    });
}

#[test]
fn native_dialog_properties_and_response() {
    on_scenario_stack(|| {
        let native = NativeDialog::new(Window::new());
        assert!(native.get_title().is_none());
        assert!(!native.get_modal());
        assert!(!native.get_visible());
        assert!(native.get_transient_for().is_none());
        let log = NameLog::default();
        let sink = log.clone();
        native.connect_notify(move |name| sink.push(name));
        native.set_title(Some("Native")).unwrap();
        native.set_modal(true).unwrap();
        assert_eq!(native.get_title().as_deref(), Some("Native"));
        assert!(native.get_modal());
        assert_eq!(log.count("title"), 1);
        assert_eq!(log.count("modal"), 1);
        let parent = Window::new();
        native.set_transient_for(Some(&parent)).unwrap();
        assert!(native.get_transient_for().is_some());
        assert_eq!(log.count("transient-for"), 1);
        assert!(matches!(
            native.get_property("modal").unwrap(),
            NativeDialogValue::Bool(true)
        ));
        assert!(native.get_property("no-such-property").is_err());

        native.show().unwrap();
        assert!(native.get_visible());
        assert_eq!(log.count("visible"), 1);
        let responses = Rc::new(Cell::new(0));
        let counter = responses.clone();
        native.connect_response(move |_| counter.set(counter.get() + 1));
        native.response(ResponseId::ACCEPT).unwrap();
        assert_eq!(responses.get(), 1);
        assert!(!native.get_visible(), "a response hides the dialog");
        native.show().unwrap();
        native.hide().unwrap();
        assert!(!native.get_visible());

        native.destroy().unwrap();
        assert!(native.show().is_err(), "destroyed");
        assert_eq!(native.get_title().as_deref(), Some("Native"));
        parent.widget().destroy();
    });
}

#[test]
fn file_chooser_dialog_and_native_labels() {
    on_scenario_stack(|| {
        let dialog = chooser_dialog(FileChooserAction::Open);
        assert_eq!(dialog.window().title().as_deref(), Some("Open"));
        assert!(
            dialog
                .dialog()
                .get_widget_for_response(ResponseId::ACCEPT)
                .is_some()
        );
        let _ = dialog.chooser();
        dialog.window().widget().destroy();

        let native = FileChooserNative::with_desktop(
            Some("Save"),
            None,
            FileChooserAction::Save,
            MainContext::new(),
            FilterMimeDatabase::new(),
            explicit_desktop(),
        )
        .unwrap();
        assert_eq!(native.get_accept_label(), None);
        assert_eq!(native.get_cancel_label(), None);
        native.set_accept_label(Some("_Store"));
        native.set_cancel_label(Some("_Back"));
        assert_eq!(native.get_accept_label().as_deref(), Some("_Store"));
        assert_eq!(native.get_cancel_label().as_deref(), Some("_Back"));
        assert_eq!(
            native.property("accept-label"),
            Some(Some("_Store".to_owned()))
        );
        native.set_property("cancel-label", None).unwrap();
        assert_eq!(native.get_cancel_label(), None);
        assert!(native.property("no-such-property").is_none());
        native.destroy().unwrap();
    });
}

#[test]
fn file_chooser_button_defaults_and_round_trips() {
    on_scenario_stack(|| {
        let button = chooser_button(FileChooserAction::Open).unwrap();
        assert_eq!(button.get_title().as_deref(), Some(BUTTON_TITLE));
        assert_eq!(button.get_width_chars(), -1);
        assert!(button.get_focus_on_click());
        assert!(button.get_file().is_none());
        assert!(
            button.property(FileChooserButtonProperty::Dialog).is_err(),
            "dialog is write-only and construct-only"
        );
        assert!(
            button
                .set_property(FileChooserButtonValue::Dialog(button.dialog()))
                .is_err()
        );
        assert!(matches!(
            button
                .property(FileChooserButtonProperty::WidthChars)
                .unwrap(),
            FileChooserButtonValue::WidthChars(-1)
        ));
        assert!(
            FileChooserButton::new(
                None,
                FileChooserAction::Save,
                MainContext::new(),
                FilterMimeDatabase::new(),
            )
            .is_err()
                && chooser_button(FileChooserAction::Save).is_err(),
            "a button cannot save"
        );

        let log = NameLog::default();
        let sink = log.clone();
        button.connect_property_notify(move |change| {
            sink.push(match change.property {
                FileChooserButtonProperty::Dialog => "dialog",
                FileChooserButtonProperty::Title => "title",
                FileChooserButtonProperty::WidthChars => "width-chars",
            })
        });
        button.set_title("Pick").unwrap();
        assert_eq!(button.get_title().as_deref(), Some("Pick"));
        assert_eq!(log.count("title"), 1);
        button.set_width_chars(WIDTH_CHARS).unwrap();
        button.set_width_chars(WIDTH_CHARS).unwrap();
        assert_eq!(button.get_width_chars(), WIDTH_CHARS);
        assert_eq!(
            log.count("width-chars"),
            2,
            "GTK notifies an equal write too"
        );
        button.set_focus_on_click(false).unwrap();
        assert!(!button.get_focus_on_click());

        let with_dialog =
            FileChooserButton::new_with_dialog(chooser_dialog(FileChooserAction::SelectFolder))
                .unwrap();
        assert_eq!(with_dialog.get_title().as_deref(), Some("Open"));
        assert!(
            FileChooserButton::new_with_dialog(chooser_dialog(FileChooserAction::Save)).is_err()
        );
        let sets = Rc::new(Cell::new(0));
        let counter = sets.clone();
        with_dialog.connect_file_set(move |_| counter.set(counter.get() + 1));
        assert_eq!(sets.get(), 0, "file-set needs a user choice");

        button.widget().destroy();
        with_dialog.widget().destroy();
        assert!(
            button.property(FileChooserButtonProperty::Title).is_err(),
            "a destroyed button refuses property reads"
        );
    });
}

#[test]
fn file_filter_rules_and_variant() {
    let mime = FilterMimeDatabase::new();
    let filter = FileFilter::new();
    assert_eq!(filter.get_name(), None);
    assert_eq!(filter.get_needed(), FileFilterFlags::NONE);
    filter.set_name(Some("Text"));
    assert_eq!(filter.get_name().as_deref(), Some("Text"));
    filter.add_pattern("*.txt");
    assert_eq!(filter.get_needed(), FileFilterFlags::DISPLAY_NAME);
    filter.add_mime_type("text/plain");
    assert!(filter.get_needed().contains(FileFilterFlags::MIME_TYPE));

    let notes = FileFilterInfo {
        display_name: Some("notes.txt"),
        ..FileFilterInfo::default()
    };
    let image = FileFilterInfo {
        display_name: Some("photo.png"),
        mime_type: Some("image/png"),
        ..FileFilterInfo::default()
    };
    assert!(filter.filter(&notes, &mime));
    assert!(!filter.filter(&image, &mime));
    assert!(
        !filter.filter(&FileFilterInfo::default(), &mime),
        "no fields match nothing"
    );

    filter.add_custom(FileFilterFlags::URI, |info| info.uri.is_some());
    let by_uri = FileFilterInfo {
        uri: Some("file:///x"),
        ..FileFilterInfo::default()
    };
    assert!(filter.filter(&by_uri, &mime));

    let variant = filter.to_gvariant().unwrap();
    assert_eq!(variant.name, "Text");
    assert_eq!(variant.rules.len(), 2, "custom rules are omitted");
    let copy = FileFilter::new_from_gvariant(&variant);
    assert_eq!(copy.get_name().as_deref(), Some("Text"));
    assert!(copy.filter(&notes, &mime));
    assert!(
        FileFilter::new().to_gvariant().is_err(),
        "an unnamed filter has no variant"
    );

    let images = FileFilter::new();
    images.add_pixbuf_formats();
    assert!(images.get_needed().contains(FileFilterFlags::MIME_TYPE));
    assert!(images.filter(&image, &mime));
}

#[test]
fn recent_filter_rules() {
    let mime = FilterMimeDatabase::new();
    let filter = RecentFilter::new();
    assert_eq!(filter.get_name(), None);
    assert_eq!(filter.get_needed(), RecentFilterFlags::NONE);
    filter.set_name(Some("Recent"));
    assert_eq!(filter.get_name().as_deref(), Some("Recent"));
    filter.add_application("editor");
    filter.add_group("work");
    filter.add_age(RECENT_AGE_DAYS);
    filter.add_pattern("*.odt");
    filter.add_mime_type("text/plain");
    filter.add_pixbuf_formats();
    let needed = filter.get_needed();
    for flag in [
        RecentFilterFlags::APPLICATION,
        RecentFilterFlags::GROUP,
        RecentFilterFlags::AGE,
        RecentFilterFlags::DISPLAY_NAME,
        RecentFilterFlags::MIME_TYPE,
    ] {
        assert!(needed.contains(flag), "{flag:?}");
    }

    let applications = vec!["editor".to_owned()];
    let used = RecentFilterInfo {
        applications: Some(&applications),
        ..RecentFilterInfo::default()
    };
    assert!(filter.filter(&used, &mime));
    let groups = vec!["work".to_owned()];
    let grouped = RecentFilterInfo {
        groups: Some(&groups),
        ..RecentFilterInfo::default()
    };
    assert!(filter.filter(&grouped, &mime));
    let fresh = RecentFilterInfo {
        age: Some(1),
        ..RecentFilterInfo::default()
    };
    assert!(filter.filter(&fresh, &mime));
    let old = RecentFilterInfo {
        age: Some(OLD_AGE_DAYS),
        ..RecentFilterInfo::default()
    };
    assert!(!filter.filter(&old, &mime));
    let unknown_age = RecentFilterInfo {
        age: Some(-1),
        ..RecentFilterInfo::default()
    };
    assert!(!filter.filter(&unknown_age, &mime), "age -1 never matches");

    let custom = RecentFilter::new();
    custom.add_custom(RecentFilterFlags::URI, |info| {
        info.uri.is_some_and(|uri| uri.ends_with(".md"))
    });
    let readme = RecentFilterInfo {
        uri: Some("file:///README.md"),
        ..RecentFilterInfo::default()
    };
    assert!(custom.filter(&readme, &mime));
    assert!(!custom.filter(&RecentFilterInfo::default(), &mime));
}
