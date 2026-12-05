//! Module: hex_toolkit.tests.verify_smoke.s06.styling
//! Purpose: Smoke the widget class metadata (GtkWidgetClass style properties, CSS name,
//! accessible type and role, templates) and WidgetPath.
//! Created: 2026-11-16
//! Architecture: WidgetClass is reached through WidgetStyleClass on explicit WidgetPathTypes and
//! one Box instance built from it; WidgetPath runs standalone and against a label's own
//! style context.

use crate::fixture::on_scenario_stack;
use hex_toolkit::accessibility::{Accessible, AccessibleRole};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::builder::BuilderResources;
use hex_toolkit::style_values::{StylePropertySpec, StyleValue};
use hex_toolkit::widget::{
    Label, WidgetAccessibleError, WidgetClass, WidgetState, WidgetStyleClass, WidgetStyleError,
};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::widget_path::{
    WidgetPath, WidgetPathError, WidgetPathRegionFlags, WidgetPathState, WidgetPathTypes,
};
use std::rc::Rc;

const STYLE_WIDTH: f64 = 2.0;
const TEMPLATE_XML: &str = "<interface><template class=\"SmokeBox\" parent=\"GtkBox\">\
                            </template></interface>";
const TEMPLATE_RESOURCE: &str = "/smoke/box.ui";

/// A class with the base defaults, to instantiate a WidgetStyleClass.
struct SmokeInstance;

impl WidgetClass for SmokeInstance {}

fn width_spec(name: &str) -> StylePropertySpec {
    StylePropertySpec {
        name: name.to_owned(),
        default: StyleValue::Number(STYLE_WIDTH),
    }
}

#[test]
fn widget_class_css_name_and_style_properties() {
    let types = WidgetPathTypes::new();
    let class = WidgetStyleClass::new(&types, "SmokeWidget", "smoke", None).unwrap();
    assert_eq!(class.get_css_name(), "smoke");
    assert_eq!(class.get_type_name(), "SmokeWidget");
    class.set_css_name("smokebox").unwrap();
    assert_eq!(class.get_css_name(), "smokebox");
    // GTK stores an empty CSS name (probe gtk3-s01 classes3 "css|child empty name").
    class.set_css_name("").unwrap();
    assert_eq!(class.get_css_name(), "");
    class.set_css_name("smokebox").unwrap();
    assert_eq!(class.get_css_name(), "smokebox");

    let builtin = class.list_style_properties().len();
    assert!(class.find_style_property("smoke-width").is_none());
    class
        .install_style_property(width_spec("smoke-width"))
        .unwrap();
    let found = class.find_style_property("smoke-width").expect("installed");
    assert!(matches!(found.default, StyleValue::Number(width) if width == STYLE_WIDTH));
    assert_eq!(class.list_style_properties().len(), builtin + 1);
    assert!(
        class
            .install_style_property(width_spec("smoke-width"))
            .is_err(),
        "a class property name is installed once"
    );
    class
        .install_style_property_parser(width_spec("smoke-parsed"), None)
        .unwrap();
    assert!(class.find_style_property("smoke-parsed").is_some());
    assert!(class.install_style_property(width_spec("")).is_err());

    let child = WidgetStyleClass::new(&types, "SmokeChild", "smokechild", Some(&class)).unwrap();
    assert!(child.is_a(&class) && !class.is_a(&child));
    assert!(
        child.find_style_property("smoke-width").is_some(),
        "subclasses inherit style properties"
    );
    // GTK renames a class after a subclass exists (probe gtk3-s01 classes3); only a class with
    // instances keeps its name.
    class.set_css_name("late").unwrap();
    assert_eq!(class.get_css_name(), "late");
    assert_eq!(child.get_css_name(), "smokechild");
    let _instance = WidgetState::with_style_class(Rc::new(SmokeInstance), child.clone());
    assert!(matches!(
        child.set_css_name("later"),
        Err(WidgetStyleError::ClassFrozen)
    ));
    assert!(WidgetStyleClass::new(&types, "SmokeWidget", "dup", None).is_err());
}

#[test]
fn widget_class_accessible_metadata_and_templates() {
    on_scenario_stack(|| {
        let types = WidgetPathTypes::new();
        let class = WidgetStyleClass::new(&types, "SmokeBox", "box", None).unwrap();
        let base = class.accessible_type();
        let derived = base.derive(|| Ok(Accessible::default()));
        class.set_accessible_type(&derived).unwrap();
        assert!(class.accessible_type().is_a(&derived));
        let unrelated = WidgetStyleClass::new(&types, "SmokeOther", "other", None)
            .unwrap()
            .accessible_type();
        assert!(matches!(
            class.set_accessible_type(&unrelated),
            Err(WidgetAccessibleError::InvalidSubtype)
        ));
        class.set_accessible_role(AccessibleRole::PANEL);

        let resources =
            BuilderResources::new([(TEMPLATE_RESOURCE.to_owned(), TEMPLATE_XML.to_owned())])
                .unwrap();
        let callback: hex_toolkit::widget::WidgetTemplateCallback = Rc::new(|_, _| {});
        assert!(
            class
                .bind_template_callback_full("on_clicked", callback.clone())
                .is_err(),
            "bindings need a template"
        );
        assert!(
            class
                .set_template_from_resource("/smoke/missing.ui", &resources)
                .is_err()
        );
        class
            .set_template_from_resource(TEMPLATE_RESOURCE, &resources)
            .unwrap();
        assert!(class.set_template(TEMPLATE_XML).is_err(), "one template");
        class
            .bind_template_callback_full("on_clicked", callback)
            .unwrap();
        class
            .bind_template_child_full("content", false, None)
            .unwrap();
        class.set_connect_func(None).unwrap();

        let instance = WidgetBox::with_style_class(BoxOrientation::Horizontal, 0, class.clone());
        let accessible = instance.widget().get_accessible().unwrap();
        assert_eq!(accessible.get_role(), AccessibleRole::PANEL);
        assert_eq!(instance.widget().style_class().get_css_name(), "box");
        assert!(
            class.set_template("<interface/>").is_err(),
            "a class with instances is frozen"
        );
        assert!(class.set_connect_func(None).is_err());
        assert!(class.bind_template_child_full("late", true, None).is_err());
        instance.widget().destroy();
    });
}

#[test]
fn widget_path_elements_classes_regions_and_string() {
    let types = WidgetPathTypes::new();
    let widget = types.register("GtkWidget", None).unwrap();
    let window = types.register("GtkWindow", Some(&widget)).unwrap();
    let container = types.register("GtkBox", Some(&widget)).unwrap();
    let label = types.register("GtkLabel", Some(&widget)).unwrap();

    let path = WidgetPath::new();
    assert_eq!(path.length(), 0);
    assert!(path.get_object_type().is_none());
    assert_eq!(path.to_string(), "");
    assert!(matches!(
        path.iter_get_state(0),
        Err(WidgetPathError::InvalidPosition)
    ));
    assert_eq!(path.append_type(&container).unwrap(), 0);
    assert_eq!(path.append_type(&label).unwrap(), 1);
    path.prepend_type(&window).unwrap();
    assert_eq!(path.length(), 3);
    assert_eq!(path.get_object_type(), Some(label.clone()));
    assert!(path.is_type(&label) && path.is_type(&widget) && !path.is_type(&container));
    assert!(path.has_parent(&container) && path.has_parent(&window));
    assert!(!path.has_parent(&label), "the head is not its own parent");
    assert_eq!(path.iter_get_object_type(0).unwrap(), window);
    assert_eq!(
        path.iter_get_object_type(i32::MAX).unwrap(),
        label,
        "out-of-range positions address the head"
    );

    assert!(path.iter_get_name(-1).unwrap().is_none());
    path.iter_set_name(-1, "title").unwrap();
    let name = path.iter_get_name(-1).unwrap().expect("name set");
    assert_eq!(name.as_str(), "title");
    assert!(path.iter_has_name(-1, "title").unwrap());
    assert!(path.iter_has_qname(-1, &name).unwrap());
    assert!(!path.iter_has_name(0, "title").unwrap());
    path.iter_set_object_name(-1, Some("label")).unwrap();
    assert_eq!(
        path.iter_get_object_name(-1).unwrap().unwrap().as_str(),
        "label"
    );
    path.iter_set_object_type(1, &label).unwrap();
    assert_eq!(path.iter_get_object_type(1).unwrap(), label);
    path.iter_set_object_type(1, &container).unwrap();

    path.iter_add_class(-1, "dim").unwrap();
    path.iter_add_class(-1, "dim").unwrap();
    path.iter_add_class(-1, "title").unwrap();
    let classes = path.iter_list_classes(-1).unwrap();
    assert_eq!(classes.len(), 2, "a class is added once");
    assert!(path.iter_has_class(-1, "dim").unwrap());
    assert!(path.iter_has_qclass(-1, &classes[0]).unwrap());
    path.iter_remove_class(-1, "title").unwrap();
    assert!(!path.iter_has_class(-1, "title").unwrap());

    path.iter_add_region(-1, "row", WidgetPathRegionFlags::EVEN)
        .unwrap();
    assert_eq!(
        path.iter_has_region(-1, "row").unwrap(),
        Some(WidgetPathRegionFlags::EVEN)
    );
    let regions = path.iter_list_regions(-1).unwrap();
    assert_eq!(regions.len(), 1);
    assert_eq!(
        path.iter_has_qregion(-1, &regions[0]).unwrap(),
        Some(WidgetPathRegionFlags::EVEN)
    );
    assert!(matches!(
        path.iter_add_region(-1, "Row", WidgetPathRegionFlags::ODD),
        Err(WidgetPathError::InvalidName)
    ));
    path.iter_remove_region(-1, "row").unwrap();
    assert!(path.iter_has_region(-1, "row").unwrap().is_none());
    path.iter_add_region(-1, "column", WidgetPathRegionFlags::FIRST)
        .unwrap();
    path.iter_clear_regions(-1).unwrap();
    assert!(path.iter_list_regions(-1).unwrap().is_empty());

    assert_eq!(path.iter_get_state(-1).unwrap(), WidgetPathState::NORMAL);
    path.iter_set_state(-1, WidgetPathState::ACTIVE).unwrap();
    assert_eq!(path.iter_get_state(-1).unwrap(), WidgetPathState::ACTIVE);
    assert_eq!(path.to_string(), "GtkWindow GtkBox label(title):active.dim");

    let copy = path.copy();
    copy.iter_clear_classes(-1).unwrap();
    assert!(copy.iter_list_classes(-1).unwrap().is_empty());
    assert!(path.iter_has_class(-1, "dim").unwrap(), "copies are deep");
    let shared = path.r#ref();
    assert_eq!(shared.length(), path.length());
    shared.unref();
    copy.free();
}

#[test]
fn widget_path_siblings_and_widget_declarations() {
    on_scenario_stack(|| {
        let types = WidgetPathTypes::new();
        let widget = types.register("GtkWidget", None).unwrap();
        let button = types.register("GtkButton", Some(&widget)).unwrap();
        let siblings = WidgetPath::new();
        siblings.append_type(&button).unwrap();
        siblings.append_type(&widget).unwrap();

        let path = WidgetPath::new();
        assert_eq!(path.append_with_siblings(&siblings, 1).unwrap(), 0);
        assert_eq!(path.iter_get_sibling_index(0).unwrap(), 1);
        assert_eq!(
            path.iter_get_siblings(0).unwrap().map(|path| path.length()),
            Some(2)
        );
        assert_eq!(path.get_object_type(), Some(widget.clone()));
        assert!(matches!(
            path.append_with_siblings(&siblings, 2),
            Err(WidgetPathError::InvalidPosition)
        ));
        assert!(matches!(
            path.append_with_siblings(&path, 0),
            Err(WidgetPathError::NestedSiblings)
        ));
        assert!(path.to_string().ends_with("[2/2]"));

        let label = Label::new("Declared");
        label.widget().set_name(Some("declared")).unwrap();
        let owned = OwnedWidget::new(label.clone());
        let context = label.widget().get_style_context().unwrap();
        let declared = WidgetPath::new();
        assert_eq!(
            declared
                .append_for_widget(&owned, &context, &types)
                .unwrap(),
            0
        );
        assert_eq!(
            declared.iter_get_object_name(0).unwrap().unwrap().as_str(),
            "label"
        );
        assert!(declared.iter_has_name(0, "declared").unwrap());
        let other = Label::new("Other");
        let foreign = other.widget().get_style_context().unwrap();
        assert!(matches!(
            declared.append_for_widget(&owned, &foreign, &types),
            Err(WidgetPathError::ForeignStyle)
        ));
        label.widget().destroy();
        assert!(matches!(
            declared.append_for_widget(&owned, &context, &types),
            Err(WidgetPathError::DestroyedWidget)
        ));
        assert_eq!(declared.length(), 1);
    });
}
