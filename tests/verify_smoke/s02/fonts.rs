//! Module: hex_toolkit.tests.verify_smoke.s02.fonts
//! Purpose: Smoke FlowBox and FlowBoxChild, FontButton, the FontChooser interface and widget,
//! FontChooserDialog, FontSelection and FontSelectionDialog.
//! Created: 2026-11-16
//! Architecture: Font classes read the fixture's one-face font map; flow boxes hold labels.
//! Widgets run the shared offscreen host lifecycle; notify names come from each class's own
//! property signal.

use crate::fixture::{NameLog, OffscreenHost, fixture_font_map, on_scenario_stack, same_widget};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::flow_box::{
    DEFAULT_FLOW_BOX_MAX_LINE_CHILDREN, FlowBox, FlowBoxChild, FlowBoxFilterCallback,
    FlowBoxProperty, FlowBoxSortCallback,
};
use hex_toolkit::font_chooser::{
    DEFAULT_FONT_PREVIEW_TEXT, FontButton, FontButtonProperty, FontChooser, FontChooserDialog,
    FontChooserLevel, FontChooserProperty, FontChooserValue, FontChooserWidget, FontSelection,
    FontSelectionDialog,
};
use hex_toolkit::list_model::ListModel;
use hex_toolkit::list_selection::ListSelectionMode;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const SPACING: u32 = 6;
const MIN_PER_LINE: u32 = 2;
const MAX_PER_LINE: u32 = 4;
const CHOOSER_FONT: &str = "Sans 10";
const BUTTON_FONT: &str = "Sans 12";
/// GtkFontSelection starts at 12 points, like the font button.
/// GtkFontSelection names DEFAULT_FONT_NAME until a screen loads a face (probes gtk-k11 fonts,
/// gtk3-s04 fonts4).
const SELECTION_FONT: &str = "Sans 10";
const LARGE_FONT: &str = "Sans 20";
const BUTTON_TITLE: &str = "Pick a Font";
const SELECTION_TITLE: &str = "Font Selection";
const PREVIEW: &str = "Smoke preview";
/// GtkFontSelection keeps the GTK 2 preview sample.
const LEGACY_PREVIEW: &str = "abcdefghijk ABCDEFGHIJK";
/// Unallocated GTK children sit at (-1, -1), so a lookup far outside any allocation is empty.
const FAR_POSITION: i32 = 10_000;

fn label(text: &str) -> OwnedWidget {
    let label = Label::new(text);
    label.widget().show().unwrap();
    OwnedWidget::new(label)
}

fn flow_log(flow: &FlowBox) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    flow.connect_property_changed(move |change| {
        sink.push(match change.property {
            FlowBoxProperty::SelectionMode => "selection-mode",
            FlowBoxProperty::ActivateOnSingleClick => "activate-on-single-click",
            FlowBoxProperty::Homogeneous => "homogeneous",
            FlowBoxProperty::ColumnSpacing => "column-spacing",
            FlowBoxProperty::RowSpacing => "row-spacing",
            FlowBoxProperty::MinChildrenPerLine => "min-children-per-line",
            FlowBoxProperty::MaxChildrenPerLine => "max-children-per-line",
            FlowBoxProperty::Orientation => "orientation",
        })
    });
    log
}

fn chooser_log(chooser: &FontChooser) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    chooser.connect_property_changed(move |property| {
        sink.push(match property {
            FontChooserProperty::Font => "font",
            FontChooserProperty::FontDescription => "font-desc",
            FontChooserProperty::FontFeatures => "font-features",
            FontChooserProperty::Language => "language",
            FontChooserProperty::Level => "level",
            FontChooserProperty::PreviewText => "preview-text",
            FontChooserProperty::ShowPreviewEntry => "show-preview-entry",
            FontChooserProperty::TweakAction => "tweak-action",
        })
    });
    log
}

#[test]
fn flow_box_defaults_round_trips_and_lifecycle() {
    on_scenario_stack(|| {
        let flow = FlowBox::new();
        assert_eq!(flow.selection_mode(), ListSelectionMode::Single);
        assert!(flow.activate_on_single_click());
        assert!(!flow.homogeneous());
        assert_eq!(flow.column_spacing(), 0);
        assert_eq!(flow.row_spacing(), 0);
        assert_eq!(flow.min_children_per_line(), 0);
        assert_eq!(
            flow.max_children_per_line(),
            DEFAULT_FLOW_BOX_MAX_LINE_CHILDREN
        );
        assert!(flow.children().is_empty());
        assert!(flow.selected_children().is_empty());

        let log = flow_log(&flow);
        for _ in 0..2 {
            flow.set_selection_mode(ListSelectionMode::Multiple)
                .unwrap();
            flow.set_activate_on_single_click(false).unwrap();
            flow.set_homogeneous(true).unwrap();
            flow.set_column_spacing(SPACING).unwrap();
            flow.set_row_spacing(SPACING).unwrap();
            flow.set_min_children_per_line(MIN_PER_LINE).unwrap();
            flow.set_max_children_per_line(MAX_PER_LINE).unwrap();
        }
        assert_eq!(flow.selection_mode(), ListSelectionMode::Multiple);
        assert!(!flow.activate_on_single_click() && flow.homogeneous());
        assert_eq!(
            (flow.column_spacing(), flow.row_spacing()),
            (SPACING, SPACING)
        );
        assert_eq!(flow.min_children_per_line(), MIN_PER_LINE);
        assert_eq!(flow.max_children_per_line(), MAX_PER_LINE);
        for name in [
            "selection-mode",
            "activate-on-single-click",
            "homogeneous",
            "column-spacing",
            "row-spacing",
            "min-children-per-line",
            "max-children-per-line",
        ] {
            assert_eq!(log.count(name), 1, "{name}");
        }
        assert!(
            flow.set_max_children_per_line(0).is_err(),
            "at least one per line"
        );
        let adjustment = Adjustment::new(0.0, 0.0, 10.0, 1.0, 1.0, 1.0).unwrap();
        flow.set_hadjustment(Some(adjustment.clone())).unwrap();
        flow.set_vadjustment(Some(adjustment)).unwrap();
        assert!(flow.hadjustment().is_some() && flow.vadjustment().is_some());

        let first = flow.insert(label("one"), -1).unwrap();
        flow.insert(label("two"), -1).unwrap();
        OffscreenHost::cycle(&OwnedWidget::new(flow.clone()));
        assert!(!first.is_selected(), "getters stay safe after destroy");
        assert_eq!(flow.max_children_per_line(), MAX_PER_LINE);
    });
}

#[test]
fn flow_box_children_selection_sort_and_filter() {
    on_scenario_stack(|| {
        let flow = FlowBox::new();
        let first = flow.insert(label("b"), -1).unwrap();
        let second = flow.insert(label("a"), -1).unwrap();
        let wrapped = FlowBoxChild::new();
        wrapped.set_child(Some(&label("c"))).unwrap();
        wrapped.widget().show().unwrap();
        let third = flow.insert(OwnedWidget::new(wrapped.clone()), 0).unwrap();
        assert!(
            third.same_child(&wrapped),
            "an existing child is not rewrapped"
        );
        assert_eq!(flow.children().len(), 3);
        assert_eq!(wrapped.index(), 0);
        assert_eq!(first.index(), 1);
        assert!(
            flow.child_at_index(2)
                .is_some_and(|child| child.same_child(&second))
        );
        assert!(flow.child_at_index(9).is_none());
        assert!(flow.child_at_pos(FAR_POSITION, FAR_POSITION).is_none());

        let changes = Rc::new(Cell::new(0));
        let counter = changes.clone();
        flow.connect_selected_children_changed(move |_| counter.set(counter.get() + 1));
        flow.select_child(&first).unwrap();
        assert!(first.is_selected());
        assert_eq!(flow.selected_children().len(), 1);
        assert_eq!(changes.get(), 1);
        flow.unselect_child(&first).unwrap();
        assert!(!first.is_selected());
        assert!(flow.select_all().is_err() || flow.selected_children().is_empty());
        flow.set_selection_mode(ListSelectionMode::Multiple)
            .unwrap();
        flow.select_all().unwrap();
        assert_eq!(flow.selected_children().len(), 3);
        let mut visited = 0;
        flow.selected_foreach(|_, _| visited += 1);
        assert_eq!(visited, 3);
        flow.unselect_all().unwrap();
        assert!(flow.selected_children().is_empty());

        let sort: Rc<FlowBoxSortCallback> = Rc::new(|a, b| a.index().cmp(&b.index()).reverse());
        flow.set_sort_func(Some(sort)).unwrap();
        flow.invalidate_sort().unwrap();
        flow.set_sort_func(None).unwrap();
        let hidden = wrapped.clone();
        let filter: Rc<FlowBoxFilterCallback> = Rc::new(move |child| !child.same_child(&hidden));
        flow.set_filter_func(Some(filter)).unwrap();
        flow.invalidate_filter().unwrap();
        assert!(
            !wrapped.widget().is_child_visible(),
            "the filter hides the child"
        );
        flow.set_filter_func(None).unwrap();
        assert!(wrapped.widget().is_child_visible());

        let activations = Rc::new(Cell::new(0));
        let counter = activations.clone();
        flow.connect_child_activated(move |_| counter.set(counter.get() + 1));
        let child_activations = Rc::new(Cell::new(0));
        let counter = child_activations.clone();
        first.connect_activate(move |_| counter.set(counter.get() + 1));
        first.activate().unwrap();
        assert_eq!(child_activations.get(), 1);
        assert_eq!(activations.get(), 1, "the box reports the activated child");
        first.changed().unwrap();
        assert!(first.flow_box().is_some());

        flow.remove(&first).unwrap();
        assert!(first.flow_box().is_none());
        assert_eq!(first.index(), -1, "a removed child has no index");
        let model = ListModel::<String>::new();
        flow.bind_model(&model, |text| Ok(label(text))).unwrap();
        assert!(flow.children().is_empty(), "binding replaces the children");
        flow.unbind_model().unwrap();
    });
}

#[test]
fn flow_box_child_lifecycle() {
    on_scenario_stack(|| {
        let child = FlowBoxChild::new();
        assert!(child.child().is_none());
        assert!(child.flow_box().is_none());
        assert_eq!(child.index(), -1);
        assert!(!child.is_selected());
        let content = label("content");
        child.set_child(Some(&content)).unwrap();
        assert!(
            child.child().is_some_and(|current| same_widget(
                &current.widget_state(),
                &content.widget_state()
            ))
        );
        let owned = OwnedWidget::new(child.clone());
        owned.widget_state().show().unwrap();
        OffscreenHost::cycle(&owned);
        assert_eq!(child.index(), -1, "getters stay safe after destroy");
        assert!(child.activate().is_err());
    });
}

#[test]
fn font_button_defaults_round_trips_and_lifecycle() {
    on_scenario_stack(|| {
        let button = FontButton::new(fixture_font_map()).unwrap();
        assert_eq!(button.font_name(), BUTTON_FONT);
        assert!(button.show_size() && button.show_style());
        assert!(!button.use_font() && !button.use_size());
        assert_eq!(button.title().as_deref(), Some(BUTTON_TITLE));
        let larger = FontButton::new_with_font(fixture_font_map(), LARGE_FONT).unwrap();
        assert_eq!(larger.font_name(), LARGE_FONT);
        assert!(FontButton::new_with_font(fixture_font_map(), "bad\0font").is_err());

        let log = NameLog::default();
        let sink = log.clone();
        button.connect_property_changed(move |property| {
            sink.push(match property {
                FontButtonProperty::FontName => "font-name",
                FontButtonProperty::ShowSize => "show-size",
                FontButtonProperty::ShowStyle => "show-style",
                FontButtonProperty::Title => "title",
                FontButtonProperty::UseFont => "use-font",
                FontButtonProperty::UseSize => "use-size",
            })
        });
        for _ in 0..2 {
            button.set_show_size(false).unwrap();
            button.set_show_style(false).unwrap();
            button.set_use_font(true).unwrap();
            button.set_use_size(true).unwrap();
        }
        assert!(!button.show_size() && !button.show_style());
        assert!(button.use_font() && button.use_size());
        for name in ["show-size", "show-style", "use-font", "use-size"] {
            assert_eq!(log.count(name), 1, "{name}");
        }
        button.set_title(Some("Choose")).unwrap();
        assert_eq!(button.title().as_deref(), Some("Choose"));
        assert_eq!(log.count("title"), 1);
        assert!(button.set_font_name(LARGE_FONT).unwrap());
        assert_eq!(button.font_name(), LARGE_FONT);
        assert!(log.count("font-name") >= 1);

        let sets = Rc::new(Cell::new(0));
        let counter = sets.clone();
        button.connect_font_set(move |_| counter.set(counter.get() + 1));
        button.accept_font(&button.chooser().font_desc()).unwrap();
        assert_eq!(sets.get(), 1, "font-set follows an accepted font");

        OffscreenHost::cycle(&OwnedWidget::new(button.clone()));
        assert_eq!(
            button.font_name(),
            LARGE_FONT,
            "getters stay safe after destroy"
        );
        assert!(button.set_font_name(BUTTON_FONT).is_err());
    });
}

#[test]
fn font_chooser_widget_defaults_and_round_trips() {
    on_scenario_stack(|| {
        let widget = FontChooserWidget::new(fixture_font_map()).unwrap();
        let chooser: &FontChooser = &widget;
        assert_eq!(chooser.get_font().as_deref(), Some(CHOOSER_FONT));
        assert!(chooser.get_font_desc().is_some());
        assert_eq!(chooser.preview_text(), DEFAULT_FONT_PREVIEW_TEXT);
        assert!(chooser.show_preview_entry());
        assert_eq!(chooser.level(), FontChooserLevel::DEFAULT);
        assert!(
            chooser.get_language().is_some(),
            "the default Pango language is preselected"
        );
        assert_eq!(chooser.font_features(), "");
        assert!(chooser.font_map().is_none(), "no custom font map is set");
        assert!(chooser.font_family().is_some());
        assert!(chooser.font_face().is_some());
        assert!(chooser.font_size() > 0);
        assert!(matches!(
            chooser.property(FontChooserProperty::TweakAction),
            FontChooserValue::TweakAction(_)
        ));
        assert!(!chooser.get_tweak_action().state());
        assert!(
            chooser
                .set_property(
                    FontChooserProperty::TweakAction,
                    FontChooserValue::Boolean(true)
                )
                .is_err(),
            "tweak-action is read-only"
        );

        let log = chooser_log(chooser);
        chooser.set_font(LARGE_FONT).unwrap();
        assert_eq!(chooser.get_font().as_deref(), Some(LARGE_FONT));
        assert!(log.count("font") >= 1 && log.count("font-desc") >= 1);
        for _ in 0..2 {
            chooser.set_preview_text(PREVIEW).unwrap();
            chooser.set_show_preview_entry(false).unwrap();
            chooser.set_language("fr").unwrap();
            chooser.set_level(FontChooserLevel::FAMILY).unwrap();
        }
        assert_eq!(chooser.preview_text(), PREVIEW);
        assert!(!chooser.show_preview_entry());
        assert_eq!(chooser.get_language().as_deref(), Some("fr"));
        assert_eq!(chooser.level(), FontChooserLevel::FAMILY);
        // preview-text is not explicit-notify (gtk-k11 fonts.c): the equal write notifies too.
        for (name, count) in [
            ("preview-text", 2),
            ("show-preview-entry", 1),
            ("language", 1),
            ("level", 1),
        ] {
            assert_eq!(log.count(name), count, "{name}");
        }
        let description = chooser.font_desc();
        chooser.set_font_desc(&description).unwrap();
        assert!(chooser.set_font("bad\0font").is_err());
        assert!(chooser.set_preview_text("bad\0text").is_err());
        chooser.set_filter_func(Some(Rc::new(|_, _| true))).unwrap();
        assert_eq!(chooser.visible_faces().len(), 1);
        chooser.set_filter_func(None).unwrap();
        chooser.set_font_map(Some(fixture_font_map())).unwrap();
        assert!(chooser.font_map().is_some());

        let activated = Rc::new(Cell::new(0));
        let counter = activated.clone();
        chooser.connect_font_activated(move |_| counter.set(counter.get() + 1));
        chooser.activate_font().unwrap();
        assert_eq!(activated.get(), 1);

        widget.widget().destroy();
        assert_eq!(
            chooser.preview_text(),
            PREVIEW,
            "getters stay safe after destroy"
        );
    });
}

#[test]
fn font_chooser_dialog_constructor() {
    on_scenario_stack(|| {
        let dialog = FontChooserDialog::new(Some("Fonts"), None, fixture_font_map()).unwrap();
        assert_eq!(dialog.window().title().as_deref(), Some("Fonts"));
        assert_eq!(dialog.get_font().as_deref(), Some(CHOOSER_FONT));
        let _ = (dialog.ok_button(), dialog.cancel_button());
        let untitled = FontChooserDialog::new(None, None, fixture_font_map()).unwrap();
        dialog.window().widget().destroy();
        untitled.window().widget().destroy();
        assert_eq!(dialog.preview_text(), DEFAULT_FONT_PREVIEW_TEXT);
    });
}

#[test]
fn font_selection_defaults_and_lifecycle() {
    on_scenario_stack(|| {
        let selection = FontSelection::new(fixture_font_map()).unwrap();
        assert_eq!(selection.font_name(), SELECTION_FONT);
        assert_eq!(selection.preview_text(), LEGACY_PREVIEW);
        // Without a screen GTK has loaded no family or face yet (probe gtk-k11 fs-unrealized).
        assert!(selection.family().is_none());
        assert!(selection.face().is_none());
        assert!(selection.size().unwrap() > 0);
        let _ = (selection.preview_entry(), selection.size_entry());
        assert!(selection.family_list().is_ok());
        assert!(selection.face_list().is_ok());
        assert!(selection.size_list().is_ok());
        assert!(matches!(
            selection.property("font-name").unwrap(),
            FontChooserValue::Text(name) if name == SELECTION_FONT
        ));
        assert!(
            !selection.set_font_name(LARGE_FONT).unwrap(),
            "no screen before the widget is anchored"
        );

        selection.set_preview_text(PREVIEW).unwrap();
        assert_eq!(selection.preview_text(), PREVIEW);
        assert!(matches!(
            selection.property("preview-text").unwrap(),
            FontChooserValue::Text(text) if text == PREVIEW
        ));

        selection.widget().destroy();
        assert_eq!(
            selection.preview_text(),
            PREVIEW,
            "getters stay safe after destroy"
        );
        assert!(selection.set_font_name(LARGE_FONT).is_err());
    });
}

#[test]
fn font_selection_dialog_parts() {
    on_scenario_stack(|| {
        let dialog = FontSelectionDialog::new(None, fixture_font_map()).unwrap();
        assert_eq!(dialog.window().title().as_deref(), Some(SELECTION_TITLE));
        assert_eq!(dialog.font_name(), SELECTION_FONT);
        assert_eq!(dialog.preview_text(), LEGACY_PREVIEW);
        let _ = (dialog.ok_button(), dialog.cancel_button());
        let selection = dialog.font_selection();
        dialog.set_preview_text(PREVIEW).unwrap();
        assert_eq!(selection.preview_text(), PREVIEW);
        // GTK's toplevel dialog has the default screen at once (probe gtk3-s04 fsdialog).
        assert!(dialog.set_font_name(LARGE_FONT).unwrap());
        assert_eq!(dialog.font_name(), LARGE_FONT);
        let titled = FontSelectionDialog::new(Some("Pick"), fixture_font_map()).unwrap();
        assert_eq!(titled.window().title().as_deref(), Some("Pick"));
        dialog.window().widget().destroy();
        titled.window().widget().destroy();
    });
}

#[test]
fn font_chooser_widget_maps_offscreen() {
    on_scenario_stack(|| {
        let widget = FontChooserWidget::new(fixture_font_map()).unwrap();
        OffscreenHost::cycle(&OwnedWidget::new(widget.clone()));
        assert!(widget.take_source_error().is_none());
    });
}

#[test]
fn font_selection_maps_and_selects_font_name() {
    on_scenario_stack(|| {
        let selection = FontSelection::new(fixture_font_map()).unwrap();
        let changes = Rc::new(Cell::new(0));
        let counter = changes.clone();
        selection.connect_font_name_changed(move |_| counter.set(counter.get() + 1));
        let host = OffscreenHost::new();
        let owned = OwnedWidget::new(selection.clone());
        host.map(&owned);
        assert!(selection.set_font_name(LARGE_FONT).unwrap());
        assert_eq!(selection.font_name(), LARGE_FONT);
        assert!(changes.get() >= 1);
        host.unmap_and_destroy(&owned);
    });
}
