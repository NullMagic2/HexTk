//! Module: hex_toolkit.tests.verify_smoke.fixes.props
//! Purpose: Regression tests for the props group: EntryCompletion, ToolItemGroup and ToolPalette
//! notify once per real change (set_model and set_label notify on every call, as GTK does),
//! Label stores any direct line count, PrintOperation names jobs "<application> job #N", and a
//! style provider added to an unparented widget's context invalidates its cached size request.
//! Created: 2026-11-17
//! Architecture: Notify scenarios write every property twice and count names in a NameLog. The
//! style scenarios measure shown unparented widgets (hidden ones request 0x0 as in GTK) with the
//! default font map, pinning the box first so a later provider adds an exact padding.

use crate::fixes::Request;
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::column_store::{ColumnListStore, ColumnModel, ColumnType, ColumnValue};
use hex_toolkit::css::CssStylesheet;
use hex_toolkit::entry_completion::{EntryCompletion, EntryCompletionProperty};
use hex_toolkit::gdk_program::GdkProgram;
use hex_toolkit::icon_set::IconSize;
use hex_toolkit::printing::{PrintOperation, PrintPropertyValue};
use hex_toolkit::progress_bar::ProgressBarEllipsize;
use hex_toolkit::style_context::STYLE_PROVIDER_PRIORITY_APPLICATION;
use hex_toolkit::tool_item::{
    ToolButton, ToolEnvironment, ToolItemGroup, ToolPalette, ToolbarStyle,
};
use hex_toolkit::widget::{Button, ButtonRelief, Label, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;
use std::sync::Arc;

const COMPLETION_WORDS: [&str; 2] = ["apple", "apricot"];
const MINIMUM_KEY_LENGTH: usize = 3;
/// A line count below GObject's pspec minimum of -1, which the direct setter still stores.
const BELOW_MINIMUM_LINES: i32 = -5;
const APPLICATION_NAME: &str = "Props Application";
const PROGRAM_NAME: &str = "props-program";
const EXPLICIT_JOB_NAME: &str = "Explicit job";
const JOB_NAME_INFIX: &str = " job #";
/// The style scenarios: the pinned box, then a higher-priority provider adding padding and a
/// larger font size.
const PINNED_LABEL_CSS: &str = "label { padding: 0; margin: 0; border-width: 0; }";
const PINNED_BUTTON_CSS: &str =
    "button { padding: 0; margin: 0; border-width: 0; min-width: 0; min-height: 0; }";
const ADDED_PADDING: i32 = 9;
const PADDED_LABEL_CSS: &str = "label { padding: 9px; }";
const PADDED_BUTTON_CSS: &str = "button { padding: 9px; }";
const LARGE_FONT_CSS: &str = "label { font-size: 40px; }";
const OVERRIDE_PRIORITY: u32 = STYLE_PROVIDER_PRIORITY_APPLICATION + 1;
const CAPTION: &str = "Styled";

fn words() -> ColumnModel {
    let store = ColumnListStore::new(&[ColumnType::String, ColumnType::String]).unwrap();
    for word in COMPLETION_WORDS {
        let iter = store.append().unwrap();
        store
            .set_value(&iter, 0, ColumnValue::String(Some(word.to_owned())))
            .unwrap();
    }
    store.model().clone()
}

fn completion_log(completion: &EntryCompletion) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    completion.connect_property_notify(move |property| sink.push(property.name()));
    log
}

#[test]
fn entry_completion_notifies_each_property_once_per_change() {
    on_scenario_stack(|| {
        let completion = EntryCompletion::new().unwrap();
        let log = completion_log(&completion);
        let model = words();
        for _ in 0..2 {
            completion.set_model(Some(model.clone())).unwrap();
            completion.set_text_column(Some(0)).unwrap();
            completion.set_minimum_key_length(MINIMUM_KEY_LENGTH);
            completion.set_inline_completion(true);
            completion.set_inline_selection(true);
            completion.set_popup_completion(false).unwrap();
            completion.set_popup_set_width(false);
            completion.set_popup_single_match(false).unwrap();
        }
        // GTK builds a new filter model and notifies model on every non-NULL set_model.
        assert_eq!(log.count("model"), 2, "model notifies on each set");
        let properties = [
            EntryCompletionProperty::TextColumn,
            EntryCompletionProperty::MinimumKeyLength,
            EntryCompletionProperty::InlineCompletion,
            EntryCompletionProperty::InlineSelection,
            EntryCompletionProperty::PopupCompletion,
            EntryCompletionProperty::PopupSetWidth,
            EntryCompletionProperty::PopupSingleMatch,
        ];
        for property in properties {
            assert_eq!(log.count(property.name()), 1, "{}", property.name());
        }
        assert_eq!(log.len(), properties.len() + 2, "no other notification");

        log.clear();
        completion.set_text_column_property(Some(1)).unwrap();
        completion.set_text_column_property(Some(1)).unwrap();
        assert_eq!(log.count("text-column"), 1, "property form notifies too");
        assert!(
            completion
                .set_text_column(Some(COMPLETION_WORDS.len() + 1))
                .is_err()
        );
        assert_eq!(
            log.count("text-column"),
            1,
            "a rejected column is no change"
        );
        completion.set_model(None).unwrap();
        completion.set_model(None).unwrap();
        assert_eq!(log.count("model"), 0, "a NULL model never notifies");
        assert!(completion.get_model().is_none());

        let typed = NameLog::default();
        let sink = typed.clone();
        completion.connect_popup_property_notify(move |change| sink.push(change.property));
        completion.set_popup_completion(true).unwrap();
        assert_eq!(typed.count("popup-completion"), 1);
        assert_eq!(
            log.count("popup-completion"),
            1,
            "generic notify still fires"
        );
    });
}

#[test]
fn entry_completion_notify_disconnects() {
    on_scenario_stack(|| {
        let completion = EntryCompletion::new().unwrap();
        let log = NameLog::default();
        let sink = log.clone();
        let handler =
            completion.connect_property_notify(move |property| sink.push(property.name()));
        completion.set_inline_completion(true);
        assert!(completion.disconnect_property_notify(handler));
        completion.set_inline_completion(false);
        assert_eq!(log.count("inline-completion"), 1);
        assert!(!completion.disconnect_property_notify(handler));
    });
}

fn shown_label(text: &str) -> OwnedWidget {
    let label = Label::new(text);
    label.widget().show().unwrap();
    OwnedWidget::new(label)
}

#[test]
fn tool_item_group_notifies_its_widget_once_per_change() {
    on_scenario_stack(|| {
        let environment = ToolEnvironment::default();
        let group = ToolItemGroup::new(Some("Group"), &environment).unwrap();
        let notify = NameLog::watch_widget(&group.widget());
        let changed = NameLog::default();
        let sink = changed.clone();
        group.connect_changed(move |name| sink.push(name));
        for _ in 0..2 {
            group.set_collapsed(true).unwrap();
            group.set_ellipsize(ProgressBarEllipsize::End).unwrap();
            // GTK's header relief default is normal (gtk-k10 palette probe); none is a change.
            group.set_header_relief(ButtonRelief::None).unwrap();
        }
        for name in ["collapsed", "ellipsize", "header-relief"] {
            assert_eq!(notify.count(name), 1, "notify::{name}");
            assert_eq!(changed.count(name), 1, "changed {name}");
        }

        notify.clear();
        let custom = shown_label("Custom");
        group.set_label_widget(Some(custom.clone())).unwrap();
        group.set_label_widget(Some(custom)).unwrap();
        assert_eq!(notify.count("label-widget"), 1);
        assert_eq!(
            notify.count("label"),
            1,
            "set_label_widget notifies label and label-widget (GTK, gtk-k10)"
        );

        notify.clear();
        group.set_label(Some("Renamed")).unwrap();
        assert_eq!(notify.count("label-widget"), 1);
        assert_eq!(
            notify.count("label"),
            2,
            "set_label notifies label through set_label_widget and once more itself"
        );
        group.set_label(None).unwrap();
        assert_eq!(notify.count("label-widget"), 2);
        assert_eq!(
            notify.count("label"),
            4,
            "gtk_tool_item_group_set_label notifies label for None too"
        );
        // The typed log was not cleared: one label from set_label_widget, two from each set_label.
        assert_eq!(changed.count("label"), 5);
    });
}

#[test]
fn tool_palette_notifies_its_widget_and_child_properties_once_per_change() {
    on_scenario_stack(|| {
        let environment = ToolEnvironment::default();
        let palette = ToolPalette::new().unwrap();
        let group = ToolItemGroup::new(Some("Group"), &environment).unwrap();
        let item = ToolButton::new(&environment, None, Some("Tool")).unwrap();
        item.item().widget().show().unwrap();
        group.insert(item.item(), -1).unwrap();
        group.widget().show().unwrap();
        palette.add_group(&group).unwrap();

        let notify = NameLog::watch_widget(&palette.widget());
        for _ in 0..2 {
            palette.set_icon_size(IconSize::MENU).unwrap();
            palette.set_style(ToolbarStyle::Text).unwrap();
        }
        for name in ["icon-size", "icon-size-set", "toolbar-style"] {
            assert_eq!(notify.count(name), 1, "notify::{name}");
        }
        notify.clear();
        palette.unset_icon_size().unwrap();
        palette.unset_icon_size().unwrap();
        assert_eq!(
            notify.count("icon-size"),
            2,
            "GTK notifies a restored size twice"
        );
        assert_eq!(notify.count("icon-size-set"), 1);
        palette.unset_style().unwrap();
        assert_eq!(notify.count("toolbar-style"), 1);

        let children = NameLog::default();
        let sink = children.clone();
        group
            .widget()
            .connect_child_notify(move |change| sink.push(&change.property))
            .unwrap();
        for _ in 0..2 {
            palette.set_exclusive(&group, true).unwrap();
            palette.set_expand(&group, true).unwrap();
        }
        assert_eq!(children.count("exclusive"), 1);
        assert_eq!(children.count("expand"), 1);
    });
}

#[test]
fn label_set_lines_stores_values_below_the_property_minimum() {
    on_scenario_stack(|| {
        let label = Label::new(CAPTION);
        label.widget().show().unwrap();
        let notify = NameLog::watch_widget(&label.widget());
        label.set_lines(BELOW_MINIMUM_LINES).unwrap();
        assert_eq!(label.lines(), BELOW_MINIMUM_LINES);
        label.set_lines(BELOW_MINIMUM_LINES).unwrap();
        assert_eq!(notify.count("lines"), 1);
        assert!(
            label.set_lines_property(BELOW_MINIMUM_LINES - 1).is_err(),
            "the property write keeps GObject's minimum"
        );
        assert_eq!(label.lines(), BELOW_MINIMUM_LINES);
        assert!(
            Request::of(&label.widget()).is_non_zero(),
            "the label still measures"
        );
    });
}

fn job_number(name: &str, application: &str) -> u32 {
    let number = name
        .strip_prefix(application)
        .and_then(|rest| rest.strip_prefix(JOB_NAME_INFIX))
        .unwrap_or_else(|| panic!("{name:?} is \"{application}{JOB_NAME_INFIX}N\""));
    number.parse().expect("job number")
}

fn job_name(operation: &PrintOperation) -> String {
    operation.properties().job_name
}

// The counter is process-wide, so numbers are checked relative to the first operation here.
#[test]
fn print_operation_default_job_names_count_operations() {
    let program = GdkProgram::new(Some(PROGRAM_NAME)).unwrap();
    program.set_application_name(APPLICATION_NAME).unwrap();
    let first = PrintOperation::new();
    let second = PrintOperation::new();
    first.set_program(Some(program.clone()));
    second.set_program(Some(program));
    let number = job_number(&job_name(&first), APPLICATION_NAME);
    assert!(number >= 1, "numbering starts at 1");
    assert_eq!(job_number(&job_name(&second), APPLICATION_NAME), number + 1);
    assert!(matches!(
        first.property("job-name"),
        Some(PrintPropertyValue::Text(Some(name))) if name == job_name(&first)
    ));

    let unnamed = GdkProgram::new(Some(PROGRAM_NAME)).unwrap();
    let fallback = PrintOperation::new();
    fallback.set_program(Some(unnamed));
    assert_eq!(
        job_number(&job_name(&fallback), PROGRAM_NAME),
        number + 2,
        "g_get_application_name falls back to the program name"
    );
    let anonymous = PrintOperation::new();
    assert_eq!(
        job_number(&job_name(&anonymous), ""),
        number + 3,
        "no application name leaves it empty"
    );

    let explicit = PrintOperation::new();
    explicit.set_job_name(EXPLICIT_JOB_NAME.to_owned()).unwrap();
    explicit.set_program(Some(GdkProgram::new(Some(PROGRAM_NAME)).unwrap()));
    assert_eq!(job_name(&explicit), EXPLICIT_JOB_NAME);
    let after = PrintOperation::new();
    assert_eq!(
        job_number(&job_name(&after), ""),
        number + 5,
        "an explicitly named operation still takes a number, as in gtk_print_operation_init"
    );
}

fn add_css(
    widget: &WidgetState,
    css: &str,
    priority: u32,
) -> hex_toolkit::style_context::StyleProviderId {
    let sheet = CssStylesheet::parse(css, priority).unwrap();
    widget
        .get_style_context()
        .unwrap()
        .add_provider(Arc::new(sheet))
}

#[test]
fn unparented_label_measures_a_provider_added_after_measuring() {
    on_scenario_stack(|| {
        let label = Label::new(CAPTION);
        label.widget().show().unwrap();
        let widget = label.widget();
        add_css(
            &widget,
            PINNED_LABEL_CSS,
            STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let before = Request::of(&widget);
        assert!(before.is_non_zero());
        assert_eq!(Request::of(&widget), before, "the cached request is stable");

        let padding = add_css(&widget, PADDED_LABEL_CSS, OVERRIDE_PRIORITY);
        let padded = Request::of(&widget);
        assert_eq!(
            padded.width.minimum,
            before.width.minimum + 2 * ADDED_PADDING
        );
        assert_eq!(
            padded.height.minimum,
            before.height.minimum + 2 * ADDED_PADDING
        );

        widget
            .get_style_context()
            .unwrap()
            .remove_provider(padding)
            .unwrap();
        assert_eq!(
            Request::of(&widget),
            before,
            "removing the provider restores the size"
        );

        add_css(&widget, LARGE_FONT_CSS, OVERRIDE_PRIORITY);
        let large = Request::of(&widget);
        assert!(
            large.width.minimum > before.width.minimum
                && large.height.minimum > before.height.minimum,
            "a larger font size grows the request: {before:?} -> {large:?}"
        );
    });
}

#[test]
fn unparented_button_measures_a_provider_added_after_measuring() {
    on_scenario_stack(|| {
        let button = Button::new(CAPTION);
        button.widget().show().unwrap();
        let widget = button.widget();
        add_css(
            &widget,
            PINNED_BUTTON_CSS,
            STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        let before = Request::of(&widget);
        assert!(before.is_non_zero());

        add_css(&widget, PADDED_BUTTON_CSS, OVERRIDE_PRIORITY);
        let padded = Request::of(&widget);
        assert_eq!(
            padded.width.minimum,
            before.width.minimum + 2 * ADDED_PADDING
        );
        assert_eq!(
            padded.height.minimum,
            before.height.minimum + 2 * ADDED_PADDING
        );

        let caption = button.caption_label().expect("button keeps its caption");
        add_css(&caption.widget(), LARGE_FONT_CSS, OVERRIDE_PRIORITY);
        let large = Request::of(&widget);
        assert!(
            large.height.minimum > padded.height.minimum,
            "the caption's font change reaches the unparented button: {padded:?} -> {large:?}"
        );
    });
}
