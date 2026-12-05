//! Module: hex_toolkit.tests.verify_smoke.s02.containers
//! Purpose: Smoke Container and its class metadata, CssProvider and CssSection, DrawingArea,
//! EventBox, Fixed, Layout and Expander.
//! Created: 2026-11-16
//! Architecture: Widgets run the shared offscreen host lifecycle with labels as children;
//! notify names come from each class's own change signal. CSS files are written below Cargo's
//! per-target temporary directory, never in the source tree.

use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack, same_widget};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::column_store::{ColumnType, ColumnValue};
use hex_toolkit::container::{
    Container, ContainerChildProperty, ContainerChildType, ContainerChildValue,
    ContainerClassMetadata, ContainerProperty, ContainerPropertyFlags, ContainerPropertySpec,
    ContainerResizeMode, ContainerValue,
};
use hex_toolkit::css::{CssProvider, CssProviders, CssSectionType};
use hex_toolkit::drawing_area::{DrawingArea, DrawingAreaWindowPolicy};
use hex_toolkit::event_box::{EventBox, EventBoxChangeKind};
use hex_toolkit::expander::{Expander, ExpanderProperty, ExpanderPropertyValue, ExpanderSlot};
use hex_toolkit::fixed::{DEFAULT_LAYOUT_CANVAS_EXTENT, Fixed, LayoutCanvas, LayoutCanvasProperty};
use hex_toolkit::style_context::STYLE_PROVIDER_PRIORITY_APPLICATION;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_box::WidgetBoxPack;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const BORDER_WIDTH: u16 = 6;
const CHILD_PADDING: u16 = 3;
const CHILD_PROPERTY_ID: u32 = 1;
const PUT_POSITION: (i32, i32) = (10, 20);
const MOVED_POSITION: (i32, i32) = (30, 40);
const LAYOUT_SIZE: (u32, u32) = (300, 200);
const EXPANDER_SPACING: u32 = 4;
const VALID_CSS: &str = "label { color: red; }";
const INVALID_CSS: &str = "label {\n  color: nonsense-color;\n}";

fn label(text: &str) -> OwnedWidget {
    let label = Label::new(text);
    label.widget().show().unwrap();
    OwnedWidget::new(label)
}

fn shown(object: impl hex_toolkit::widget_object::WidgetObject + 'static) -> OwnedWidget {
    let owned = OwnedWidget::new(object);
    owned.widget_state().show().unwrap();
    owned
}

#[test]
fn container_children_signals_and_properties() {
    on_scenario_stack(|| {
        let container = Container::new(BoxOrientation::Horizontal);
        assert_eq!(container.border_width(), 0);
        assert_eq!(container.resize_mode(), ContainerResizeMode::Parent);
        assert_eq!(container.child_type(), ContainerChildType::Widget);
        assert!(container.children().unwrap().is_empty());
        assert!(container.focus_child().is_none());
        assert!(container.focus_hadjustment().is_none());
        assert!(container.focus_vadjustment().is_none());
        assert!(container.focus_chain().is_none());

        let added = Rc::new(Cell::new(0));
        let removed = Rc::new(Cell::new(0));
        let counter = added.clone();
        container.connect_add(move |_| counter.set(counter.get() + 1));
        let counter = removed.clone();
        container.connect_remove(move |_| counter.set(counter.get() + 1));
        let first = label("first");
        let second = label("second");
        container.add(&first).unwrap();
        container
            .add_with_properties(
                &second,
                [(
                    ContainerChildProperty::Padding,
                    ContainerChildValue::Padding(CHILD_PADDING),
                )],
            )
            .unwrap();
        assert_eq!(added.get(), 2);
        assert!(container.add(&first).is_err(), "a child is added once");
        assert_eq!(container.children().unwrap().len(), 2);
        let mut visited = 0;
        assert_eq!(container.foreach(|_| visited += 1).unwrap(), 2);
        assert_eq!(visited, 2);
        assert!(container.forall(|_| {}).unwrap() >= 2);

        let children = NameLog::default();
        let sink = children.clone();
        container.connect_child_notify(move |change| {
            sink.push(match change.property {
                ContainerChildProperty::Expand => "expand",
                ContainerChildProperty::Fill => "fill",
                ContainerChildProperty::Padding => "padding",
                ContainerChildProperty::PackType => "pack-type",
                ContainerChildProperty::Position => "position",
            })
        });
        assert_eq!(
            container
                .child_property(&second, ContainerChildProperty::Padding)
                .unwrap(),
            ContainerChildValue::Padding(CHILD_PADDING)
        );
        container
            .set_child_property(
                &first,
                ContainerChildProperty::Expand,
                ContainerChildValue::Boolean(true),
            )
            .unwrap();
        assert_eq!(children.count("expand"), 1);
        container
            .child_set(
                &first,
                [
                    (
                        ContainerChildProperty::PackType,
                        ContainerChildValue::PackType(WidgetBoxPack::End),
                    ),
                    (
                        ContainerChildProperty::Fill,
                        ContainerChildValue::Boolean(false),
                    ),
                ],
            )
            .unwrap();
        assert_eq!(
            container
                .child_get(
                    &first,
                    [
                        ContainerChildProperty::Expand,
                        ContainerChildProperty::Fill,
                        ContainerChildProperty::PackType,
                        ContainerChildProperty::Position,
                    ]
                )
                .unwrap(),
            [
                ContainerChildValue::Boolean(true),
                ContainerChildValue::Boolean(false),
                ContainerChildValue::PackType(WidgetBoxPack::End),
                ContainerChildValue::Position(0),
            ]
        );
        container
            .notify_child(&first, ContainerChildProperty::Position)
            .unwrap();
        assert_eq!(children.count("position"), 1);
        assert!(
            container
                .set_child_property(
                    &first,
                    ContainerChildProperty::Expand,
                    ContainerChildValue::Padding(1),
                )
                .is_err()
        );
        let stranger = label("stranger");
        // GTK 3.24.52 (probe gtk-k02/step0_policy): GtkBox reads a stranger's zero defaults.
        assert!(matches!(
            container.child_property(&stranger, ContainerChildProperty::Expand),
            Ok(ContainerChildValue::Boolean(false))
        ));

        let path = container.get_path_for_child(&first.widget_state()).unwrap();
        assert!(path.get_object_type().is_some());
        assert!(
            container
                .get_path_for_child(&stranger.widget_state())
                .is_err()
        );

        container.remove(&second).unwrap();
        assert_eq!(removed.get(), 1);
        assert!(container.remove(&second).is_err());
        assert_eq!(container.children().unwrap().len(), 1);
    });
}

#[test]
fn container_border_resize_focus_and_lifecycle() {
    on_scenario_stack(|| {
        let container = Container::new(BoxOrientation::Vertical);
        let log = NameLog::default();
        let sink = log.clone();
        container.connect_property_changed(move |change| {
            sink.push(match change.property {
                ContainerProperty::BorderWidth => "border-width",
                ContainerProperty::ResizeMode => "resize-mode",
                ContainerProperty::Child => "child",
            })
        });
        for _ in 0..2 {
            container.set_border_width(BORDER_WIDTH).unwrap();
            container
                .set_resize_mode(ContainerResizeMode::Queue)
                .unwrap();
        }
        assert_eq!(container.border_width(), BORDER_WIDTH);
        assert_eq!(container.resize_mode(), ContainerResizeMode::Queue);
        assert_eq!(log.count("border-width"), 1);
        assert_eq!(log.count("resize-mode"), 1);
        let child = label("child");
        container
            .set_property(
                ContainerProperty::Child,
                ContainerValue::Child(child.clone()),
            )
            .unwrap();
        assert_eq!(container.children().unwrap().len(), 1, "child adds");
        assert!(
            container
                .set_property(
                    ContainerProperty::BorderWidth,
                    ContainerValue::ResizeMode(ContainerResizeMode::Queue),
                )
                .is_err()
        );

        let check_resizes = Rc::new(Cell::new(0));
        let counter = check_resizes.clone();
        container.connect_check_resize(move || counter.set(counter.get() + 1));
        container.check_resize().unwrap();
        assert_eq!(check_resizes.get(), 1);
        container.resize_children().unwrap();
        container.set_reallocate_redraws(true);

        container.set_focus_child(Some(&child)).unwrap();
        assert!(
            container
                .focus_child()
                .is_some_and(|focus| same_widget(&focus.widget_state(), &child.widget_state()))
        );
        container.set_focus_child(None).unwrap();
        assert!(container.focus_child().is_none());
        let adjustment = Adjustment::new(0.0, 0.0, 1.0, 0.1, 0.5, 0.0).unwrap();
        container.set_focus_hadjustment(Some(adjustment.clone()));
        container.set_focus_vadjustment(Some(adjustment));
        assert!(container.focus_hadjustment().is_some());
        assert!(container.focus_vadjustment().is_some());
        container.set_focus_chain(std::slice::from_ref(&child));
        assert_eq!(container.focus_chain().map(|chain| chain.len()), Some(1));
        container.unset_focus_chain();
        assert!(container.focus_chain().is_none());

        OffscreenHost::cycle(&shown(container.clone()));
        assert_eq!(
            container.border_width(),
            BORDER_WIDTH,
            "getters stay safe after destroy"
        );
    });
}

#[test]
fn container_class_metadata_child_properties() {
    let getter: hex_toolkit::container::ContainerNamedChildGetter =
        Rc::new(|_, _, _, spec| Ok(spec.default_value()));
    let setter: hex_toolkit::container::ContainerNamedChildSetter = Rc::new(|_, _, _, _, _| Ok(()));
    let metadata = ContainerClassMetadata::new(None, Some(getter), Some(setter));
    let spec = ContainerPropertySpec::new(
        "smoke_weight",
        ColumnType::I32,
        ColumnValue::I32(0),
        ContainerPropertyFlags::READ_WRITE,
    )
    .unwrap();
    assert_eq!(spec.name(), "smoke-weight", "underscores become dashes");
    metadata
        .install_child_property(CHILD_PROPERTY_ID, &spec)
        .unwrap();
    assert!(
        metadata
            .install_child_property(CHILD_PROPERTY_ID + 1, &spec)
            .is_err(),
        "a specification installs once"
    );
    assert!(
        metadata
            .install_child_property(
                0,
                &ContainerPropertySpec::new(
                    "other",
                    ColumnType::Bool,
                    ColumnValue::Bool(false),
                    ContainerPropertyFlags::READ_WRITE,
                )
                .unwrap()
            )
            .is_err(),
        "id zero is invalid"
    );
    let first = ContainerPropertySpec::new(
        "first",
        ColumnType::Bool,
        ColumnValue::Bool(false),
        ContainerPropertyFlags::READ_WRITE,
    )
    .unwrap();
    metadata
        .install_child_properties(&[None, Some(first.clone())])
        .unwrap();
    assert!(metadata.install_child_properties(&[Some(first)]).is_err());
    assert!(
        metadata
            .find_child_property("smoke_weight")
            .unwrap()
            .is_some()
    );
    assert!(metadata.find_child_property("missing").unwrap().is_none());
    assert!(metadata.find_child_property("9bad").is_err());
    assert_eq!(metadata.list_child_properties().len(), 2);
    metadata.handle_border_width().unwrap();

    let child_class = ContainerClassMetadata::new(Some(&metadata), None, None);
    assert_eq!(child_class.list_child_properties().len(), 2, "inherited");
    assert!(
        metadata.handle_border_width().is_err(),
        "a parent class freezes once derived"
    );
}

#[test]
fn css_provider_loads_and_reports_errors() {
    let provider = CssProvider::new();
    assert_eq!(provider.to_string(), "");
    provider
        .load_from_data(VALID_CSS, STYLE_PROVIDER_PRIORITY_APPLICATION)
        .unwrap();
    assert!(provider.to_string().contains("color"));

    let errors = Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = errors.clone();
    provider.connect_parsing_error(move |error| sink.borrow_mut().push(error.section.clone()));
    assert!(
        provider
            .load_from_data(INVALID_CSS, STYLE_PROVIDER_PRIORITY_APPLICATION)
            .is_err()
    );
    assert!(!errors.borrow().is_empty(), "parsing-error is emitted");

    let directory = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("smoke-s02-css");
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("smoke.css");
    std::fs::write(&path, VALID_CSS).unwrap();
    let from_file = CssProvider::new();
    from_file
        .load_from_file(&path, STYLE_PROVIDER_PRIORITY_APPLICATION)
        .unwrap();
    assert!(from_file.to_string().contains("color"));
    let from_path = CssProvider::new();
    from_path
        .load_from_path(&path, STYLE_PROVIDER_PRIORITY_APPLICATION)
        .unwrap();
    assert_eq!(from_path.to_string(), from_file.to_string());
    assert!(
        CssProvider::new()
            .load_from_path(
                &directory.join("missing.css"),
                STYLE_PROVIDER_PRIORITY_APPLICATION
            )
            .is_err()
    );
    assert!(
        CssProvider::new()
            .load_from_resource(
                "/org/smoke/missing.css",
                STYLE_PROVIDER_PRIORITY_APPLICATION
            )
            .is_err()
    );

    let providers = CssProviders::new();
    assert!(
        providers
            .get_default()
            .same_provider(&providers.get_default())
    );
    providers.register_named("Smoke", None, &from_file).unwrap();
    assert!(
        providers
            .get_named("Smoke", None)
            .is_some_and(|named| named.same_provider(&from_file))
    );
    assert!(providers.get_named("", None).is_none());
    assert!(providers.register_named("", None, &from_file).is_err());
}

#[test]
fn css_section_positions_and_parents() {
    let provider = CssProvider::new();
    let sections = Rc::new(std::cell::RefCell::new(Vec::new()));
    let sink = sections.clone();
    provider.connect_parsing_error(move |error| sink.borrow_mut().push(error.section.clone()));
    let _ = provider.load_from_data(INVALID_CSS, STYLE_PROVIDER_PRIORITY_APPLICATION);
    let section = sections
        .borrow()
        .first()
        .cloned()
        .expect("an error section");
    assert!(section.get_file().is_none(), "data has no file");
    assert_eq!(
        section.get_start_line(),
        1,
        "zero-based line of the declaration"
    );
    // Read after the load, GTK's value section has closed where recovery resumed: past the
    // semicolon and newline, at the start of the next line (gtk2-r06 probe css.c, data 0).
    assert_eq!(section.get_end_line(), 2);
    assert_eq!(section.get_end_position(), 0);
    assert_eq!(section.get_section_type(), CssSectionType::Value);
    let mut root = section.clone();
    while let Some(parent) = root.get_parent() {
        root = parent;
    }
    assert_eq!(root.get_section_type(), CssSectionType::Document);
    let held = section.retain();
    assert_eq!(held.get_start_line(), section.get_start_line());
    held.release();
    assert_eq!(section.get_end_line(), 2, "the original survives a release");
}

#[test]
fn drawing_area_constructor_and_lifecycle() {
    on_scenario_stack(|| {
        let area = DrawingArea::new();
        let snapshot = area.snapshot();
        assert_eq!(snapshot.window_policy, DrawingAreaWindowPolicy::ChildWindow);
        assert!(!snapshot.destroyed);
        assert!(area.widget().get_has_window());
        OffscreenHost::cycle(&shown(area.clone()));
        assert!(area.snapshot().destroyed, "getters stay safe after destroy");
    });
}

#[test]
fn event_box_policies_and_lifecycle() {
    on_scenario_stack(|| {
        let event_box = EventBox::new();
        assert!(event_box.visible_window());
        assert!(!event_box.above_child());
        assert!(event_box.child().is_none());
        let log = NameLog::default();
        let sink = log.clone();
        event_box.connect_changed(move |change| {
            sink.push(match change.kind {
                EventBoxChangeKind::VisibleWindow => "visible-window",
                EventBoxChangeKind::AboveChild => "above-child",
                EventBoxChangeKind::Added => "added",
                EventBoxChangeKind::Removed => "removed",
            })
        });
        for _ in 0..2 {
            event_box.set_visible_window(false).unwrap();
            event_box.set_above_child(true).unwrap();
        }
        assert!(!event_box.visible_window());
        assert!(event_box.above_child());
        assert_eq!(log.count("visible-window"), 1);
        assert_eq!(log.count("above-child"), 1);

        let child = label("inside");
        event_box.add(&child).unwrap();
        assert!(
            event_box.add(&label("second")).is_err(),
            "a bin holds one child"
        );
        event_box.remove(&child).unwrap();
        assert!(event_box.child().is_none());
        event_box.add(&child).unwrap();
        event_box.set_visible_window(true).unwrap();

        OffscreenHost::cycle(&shown(event_box.clone()));
        assert!(event_box.above_child(), "getters stay safe after destroy");
    });
}

#[test]
fn fixed_put_move_and_lifecycle() {
    on_scenario_stack(|| {
        let fixed = Fixed::new();
        assert!(fixed.children().is_empty());
        let child = label("fixed");
        let id = fixed.put(&child, PUT_POSITION.0, PUT_POSITION.1).unwrap();
        assert_eq!(fixed.child_position(id).unwrap(), PUT_POSITION);
        assert!(fixed.put(&child, 0, 0).is_err(), "a child is put once");
        fixed
            .move_child(id, MOVED_POSITION.0, MOVED_POSITION.1)
            .unwrap();
        assert_eq!(fixed.child_position(id).unwrap(), MOVED_POSITION);
        assert_eq!(fixed.child_id(&child), Some(id));

        OffscreenHost::cycle(&shown(fixed.clone()));
        assert!(fixed.children().is_empty(), "destroy releases the children");
        assert!(fixed.move_child(id, 0, 0).is_err());
    });
}

#[test]
fn layout_size_adjustments_and_lifecycle() {
    on_scenario_stack(|| {
        let layout = LayoutCanvas::new(None, None).unwrap();
        assert_eq!(
            layout.get_size(),
            (DEFAULT_LAYOUT_CANVAS_EXTENT, DEFAULT_LAYOUT_CANVAS_EXTENT)
        );
        assert!(layout.get_bin_window().is_none(), "unrealized");
        let log = NameLog::default();
        let sink = log.clone();
        layout.connect_property_notify(move |change| sink.push(change.property.name()));
        for _ in 0..2 {
            layout.set_size(LAYOUT_SIZE.0, LAYOUT_SIZE.1).unwrap();
        }
        assert_eq!(layout.get_size(), LAYOUT_SIZE);
        assert_eq!(
            layout.get_property(LayoutCanvasProperty::Width),
            LAYOUT_SIZE.0
        );
        assert_eq!(log.count("width"), 1);
        assert_eq!(log.count("height"), 1);

        let horizontal = Adjustment::new(0.0, 0.0, 10.0, 1.0, 1.0, 1.0).unwrap();
        layout.set_hadjustment(Some(horizontal.clone())).unwrap();
        assert!(layout.get_hadjustment().same_owner(&horizontal));
        let vertical = Adjustment::new(0.0, 0.0, 10.0, 1.0, 1.0, 1.0).unwrap();
        layout.set_vadjustment(Some(vertical.clone())).unwrap();
        assert!(layout.get_vadjustment().same_owner(&vertical));
        layout.set_hadjustment(None).unwrap();
        assert!(
            !layout.get_hadjustment().same_owner(&horizontal),
            "None installs a fresh adjustment"
        );

        let child = label("layout");
        let id = layout.put(&child, PUT_POSITION.0, PUT_POSITION.1).unwrap();
        layout
            .move_child(id, MOVED_POSITION.0, MOVED_POSITION.1)
            .unwrap();
        OffscreenHost::cycle(&shown(layout.clone()));
        assert_eq!(
            layout.get_size(),
            LAYOUT_SIZE,
            "getters stay safe after destroy"
        );
    });
}

#[test]
fn expander_defaults_and_constructors() {
    on_scenario_stack(|| {
        let expander = Expander::new(Some("Details")).unwrap();
        assert_eq!(expander.label().as_deref(), Some("Details"));
        assert!(expander.label_widget().is_some());
        assert!(!expander.expanded());
        assert_eq!(expander.spacing(), 0);
        assert!(!expander.label_fill());
        assert!(!expander.resize_toplevel());
        assert!(!expander.use_underline());
        assert!(!expander.use_markup());
        let mnemonic = Expander::new_with_mnemonic(Some("_Details")).unwrap();
        assert!(mnemonic.use_underline());
        assert_eq!(mnemonic.label().as_deref(), Some("_Details"));
        let unlabelled = Expander::new(None).unwrap();
        assert!(unlabelled.label().is_none());
        assert!(unlabelled.label_widget().is_none());

        expander
            .set_child(ExpanderSlot::Content, Some(label("content")))
            .unwrap();
        expander.set_expanded(true).unwrap();
        OffscreenHost::cycle(&shown(expander.clone()));
        assert!(expander.expanded(), "getters stay safe after destroy");
    });
}

#[test]
fn expander_round_trips_and_activate() {
    on_scenario_stack(|| {
        let expander = Expander::new(Some("Details")).unwrap();
        let log = NameLog::default();
        let sink = log.clone();
        expander.connect_property_changed(move |change| {
            sink.push(match change.property {
                ExpanderProperty::Expanded => "expanded",
                ExpanderProperty::Label => "label",
                ExpanderProperty::LabelWidget => "label-widget",
                ExpanderProperty::LabelFill => "label-fill",
                ExpanderProperty::ResizeToplevel => "resize-toplevel",
                ExpanderProperty::Spacing => "spacing",
                ExpanderProperty::UseUnderline => "use-underline",
                ExpanderProperty::UseMarkup => "use-markup",
            })
        });
        for _ in 0..2 {
            expander.set_expanded(true).unwrap();
            expander.set_spacing(EXPANDER_SPACING).unwrap();
            expander.set_label_fill(true).unwrap();
            expander.set_resize_toplevel(true).unwrap();
            expander.set_use_underline(true).unwrap();
            expander.set_use_markup(true).unwrap();
        }
        assert!(expander.expanded());
        assert_eq!(expander.spacing(), EXPANDER_SPACING);
        assert!(expander.label_fill() && expander.resize_toplevel());
        assert!(expander.use_underline() && expander.use_markup());
        for name in [
            "expanded",
            "spacing",
            "label-fill",
            "resize-toplevel",
            "use-underline",
            "use-markup",
        ] {
            assert_eq!(log.count(name), 1, "{name}");
        }
        log.clear();
        expander.set_label(Some("<b>More</b>")).unwrap();
        assert_eq!(expander.label().as_deref(), Some("<b>More</b>"));
        assert!(log.count("label") >= 1);
        assert!(matches!(
            expander.property(ExpanderProperty::Spacing),
            ExpanderPropertyValue::Spacing(EXPANDER_SPACING)
        ));
        let title = label("custom title");
        expander.set_label_widget(Some(title.clone())).unwrap();
        assert!(
            expander
                .label_widget()
                .is_some_and(|current| same_widget(&current.widget_state(), &title.widget_state()))
        );
        assert!(log.count("label-widget") >= 1);
        expander.set_label_widget(None).unwrap();
        assert!(expander.label_widget().is_none());

        let activations = Rc::new(Cell::new(0));
        let counter = activations.clone();
        expander.connect_activate(move |_| counter.set(counter.get() + 1));
        assert!(
            expander.activate().is_err(),
            "an unmapped expander is not interactive"
        );
        expander.emit_activate().unwrap();
        assert_eq!(activations.get(), 1);
        assert!(!expander.expanded(), "the class handler toggles expanded");
    });
}
