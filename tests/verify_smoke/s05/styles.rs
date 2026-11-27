//! Module: hex_toolkit.tests.verify_smoke.s05.styles
//! Purpose: Smoke StyleContext, StyleProperties, Gradient, SymbolicColor and the RcProperty
//! parsers.
//! Created: 2026-11-16
//! Architecture: Contexts are standalone or owned by a widget in the offscreen host; all CSS
//! comes from in-memory stylesheets on a private StyleEnvironment and an in-memory display
//! identity, so no theme or user file is read.

use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack};
use hex_toolkit::color::GdkRgba;
use hex_toolkit::css::CssStylesheet;
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::style_context::{
    LegacyStyleState, STYLE_PROVIDER_PRIORITY_APPLICATION, StyleChangeCause, StyleContext,
    StyleContextError, StyleDirection, StyleEnvironment, StyleJunctionSides, StylePropertyValue,
};
use hex_toolkit::style_values::{
    Gradient, RcEnumValue, RcFlagsValue, StyleProperties, StylePropertyRegistry, StylePropertySpec,
    StyleValue, StyleValueError, SymbolicColor, rc_property_parse_border, rc_property_parse_color,
    rc_property_parse_enum, rc_property_parse_flags, rc_property_parse_requisition,
};
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::widget_path::{
    WidgetPath, WidgetPathRegionFlags, WidgetPathState, WidgetPathTypes,
};
use std::sync::Arc;

const STYLED_CSS: &str = "@define-color accent #0000ff; \
    * { color: #ff0000; background-color: #00ff00; padding: 3px; margin: 2px; \
        border: 1px solid #0000ff; }";
const SCREEN_CSS: &str = "* { color: #00ff00; }";
const PADDING: i16 = 3;
const MARGIN: i16 = 2;
const CUSTOM_CLASS: &str = "smoke-class";
const REGION: &str = "row";
const SCALE: i32 = 2;
const MIX_FACTOR: f64 = 0.5;
const ALPHA_FACTOR: f64 = 0.25;
const NUMBER_PROPERTY: &str = "smoke-width";
const NUMBER_DEFAULT: f64 = 4.0;
const NUMBER_VALUE: f64 = 9.0;
const COLOR_EPSILON: f64 = 1e-9;
const PATH_TYPE: &str = "GtkWidget";

fn sheet(css: &str) -> Arc<CssStylesheet> {
    Arc::new(CssStylesheet::parse(css, STYLE_PROVIDER_PRIORITY_APPLICATION).unwrap())
}

fn screen() -> GdkScreen {
    let display = GdkDisplay::new(":smoke-s05-style").unwrap();
    GdkScreen::new(&display, 0, ":smoke-s05-style.0").unwrap()
}

fn color_of(value: StylePropertyValue) -> [f64; 4] {
    match value {
        StylePropertyValue::Color(color) => {
            let [red, green, blue] = color.channels();
            [red, green, blue, color.alpha()]
        }
        _ => panic!("expected a color"),
    }
}

fn rgba(color: GdkRgba) -> [f64; 4] {
    [color.red, color.green, color.blue, color.alpha]
}

fn close(left: [f64; 4], right: [f64; 4]) -> bool {
    left.iter()
        .zip(right)
        .all(|(left, right)| (left - right).abs() < COLOR_EPSILON)
}

fn change_log(context: &StyleContext) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    context.connect_changed(move |change| {
        sink.push(match change.cause {
            StyleChangeCause::Identity => "identity",
            StyleChangeCause::State => "state",
            StyleChangeCause::Provider => "provider",
            StyleChangeCause::Scale => "scale",
            StyleChangeCause::Parent => "parent",
            _ => "other",
        })
    });
    log
}

#[test]
fn style_context_identity_state_and_save() {
    let context = StyleContext::new_standalone().unwrap();
    assert_eq!(
        context.get_state(),
        WidgetPathState::DIR_LTR,
        "gtk_style_context_init starts left-to-right"
    );
    assert_eq!(context.get_direction(), StyleDirection::LeftToRight);
    assert_eq!(context.get_scale(), 1);
    assert_eq!(context.get_junction_sides(), StyleJunctionSides::NONE);
    assert!(context.get_parent().is_none() && context.list_regions().is_empty());
    assert!(context.get_screen().is_none() && context.get_frame_clock().is_none());

    let log = change_log(&context);
    context.add_class(CUSTOM_CLASS).unwrap();
    context.add_class(CUSTOM_CLASS).unwrap();
    assert!(context.has_class(CUSTOM_CLASS));
    assert!(
        context
            .list_classes()
            .iter()
            .any(|class| class == CUSTOM_CLASS)
    );
    assert_eq!(
        log.count("identity"),
        1,
        "changed once per real class change"
    );
    context.remove_class(CUSTOM_CLASS);
    context.remove_class(CUSTOM_CLASS);
    assert!(!context.has_class(CUSTOM_CLASS));
    assert_eq!(log.count("identity"), 2);

    context.set_state_flags(WidgetPathState::PRELIGHT);
    assert_eq!(context.get_state(), WidgetPathState::PRELIGHT);
    context.set_direction(StyleDirection::RightToLeft).unwrap();
    assert_eq!(context.get_direction(), StyleDirection::RightToLeft);
    assert!(context.get_state().contains(WidgetPathState::PRELIGHT));
    context.set_junction_sides(StyleJunctionSides::TOP);
    assert_eq!(context.get_junction_sides(), StyleJunctionSides::TOP);
    context.set_scale(SCALE).unwrap();
    assert_eq!(context.get_scale(), SCALE);
    // GTK stores any scale, zero included (k07 probe style_context.c).
    context.set_scale(0).unwrap();
    assert_eq!(context.get_scale(), 0);
    context.set_scale(SCALE).unwrap();
    context
        .add_region(REGION, WidgetPathRegionFlags::EVEN)
        .unwrap();
    assert_eq!(
        context.has_region(REGION),
        Some(WidgetPathRegionFlags::EVEN)
    );
    assert!(matches!(
        context.add_region("Bad Region", WidgetPathRegionFlags::EVEN),
        Err(StyleContextError::InvalidRegion)
    ));
    context.remove_region(REGION);
    assert!(context.has_region(REGION).is_none());

    context.save();
    context.add_class(CUSTOM_CLASS).unwrap();
    assert!(context.has_class(CUSTOM_CLASS));
    context.restore().unwrap();
    assert!(
        !context.has_class(CUSTOM_CLASS),
        "restore drops the saved changes"
    );
    assert!(matches!(
        context.restore(),
        Err(StyleContextError::UnpairedRestore)
    ));

    let parent = StyleContext::new_standalone().unwrap();
    context.set_parent(Some(&parent)).unwrap();
    assert!(context.get_parent().is_some());
    assert!(log.count("parent") >= 1);
    context.set_parent(None).unwrap();
    assert!(context.get_parent().is_none());
    assert!(!context.to_string(false).is_empty());
    assert!(
        !context.state_is_running(LegacyStyleState::Prelight),
        "GTK 3.24 runs no animations"
    );
    context.cancel_animations(None);
    context.invalidate();
}

#[test]
fn style_context_providers_and_computed_values() {
    let context = StyleContext::new_standalone().unwrap();
    let state = context.get_state();
    context.add_provider(sheet(STYLED_CSS));
    assert_eq!(
        context.get_padding(state).unwrap().left,
        0,
        "a standalone context without a path matches no rule, as in GTK"
    );
    let context = StyleContext::new_standalone().unwrap();
    let types = WidgetPathTypes::new();
    let widget_type = types.register(PATH_TYPE, None).unwrap();
    let path = WidgetPath::new();
    path.append_type(&widget_type).unwrap();
    context.set_path(&path).unwrap();
    assert_eq!(context.get_path().map(|path| path.length()), Some(1));
    let log = change_log(&context);
    let id = context.add_provider(sheet(STYLED_CSS));
    assert_eq!(log.count("provider"), 1);
    assert!(close(
        color_of(context.get_property("color", state).unwrap()),
        [1.0, 0.0, 0.0, 1.0]
    ));
    let color = context.get_color(state).unwrap();
    assert_eq!(color.channels(), [1.0, 0.0, 0.0]);
    assert_eq!(
        context.get_background_color(state).unwrap().channels(),
        [0.0, 1.0, 0.0]
    );
    assert_eq!(
        context.get_border_color(state).unwrap().channels(),
        [0.0, 0.0, 1.0]
    );
    let border = context.get_border(state).unwrap();
    assert_eq!(
        (border.left, border.right, border.top, border.bottom),
        (1, 1, 1, 1)
    );
    let padding = context.get_padding(state).unwrap();
    assert_eq!((padding.left, padding.top), (PADDING, PADDING));
    let margin = context.get_margin(state).unwrap();
    assert_eq!((margin.right, margin.bottom), (MARGIN, MARGIN));
    let values = context.get(state, &["padding-left", "color"]).unwrap();
    assert_eq!(values.len(), 2);
    let accent = context
        .lookup_color("accent")
        .unwrap()
        .expect("defined color");
    assert_eq!(accent.channels(), [0.0, 0.0, 1.0]);
    assert!(context.lookup_color("missing").unwrap().is_none());
    assert!(
        context.get_section("color").unwrap().is_some(),
        "the rule has a section"
    );
    let _ = context.get_font(state).unwrap();

    context.remove_provider(id).unwrap();
    assert!(
        context.remove_provider(id).is_err(),
        "a provider is removed once"
    );
    assert_eq!(context.get_padding(state).unwrap().left, 0);

    let environment = StyleEnvironment::new();
    let target = screen();
    let screen_context = StyleContext::new_for_screen(&target, &environment).unwrap();
    screen_context.set_path(&path).unwrap();
    assert_eq!(screen_context.get_direction(), StyleDirection::LeftToRight);
    assert!(
        screen_context
            .get_screen()
            .is_some_and(|bound| bound == target)
    );
    let screen_log = change_log(&screen_context);
    let screen_id = environment.add_provider_for_screen(&target, sheet(SCREEN_CSS));
    let flags = screen_context.get_state();
    assert_eq!(
        screen_context.get_color(flags).unwrap().channels(),
        [0.0, 1.0, 0.0]
    );
    environment.reset_widgets(&target);
    environment
        .remove_provider_for_screen(&target, screen_id)
        .unwrap();
    assert!(
        environment
            .remove_provider_for_screen(&target, screen_id)
            .is_err()
    );
    assert_ne!(
        screen_context.get_color(flags).unwrap().channels(),
        [0.0, 1.0, 0.0]
    );
    assert!(
        screen_log.len() >= 2,
        "screen providers invalidate the context"
    );
}

#[test]
fn style_context_of_a_widget_follows_its_lifecycle() {
    on_scenario_stack(|| {
        let label = Label::new("Styled");
        let context = label.widget().get_style_context().unwrap();
        assert!(context.widget().is_some());
        assert!(context.get_path().is_some(), "a widget context has a path");
        context.add_class(CUSTOM_CLASS).unwrap();
        context.add_provider(sheet(STYLED_CSS));
        label.widget().show().unwrap();
        let owned = OwnedWidget::new(label.clone());
        let host = OffscreenHost::new();
        host.map(&owned);
        assert_eq!(
            context.get_color(context.get_state()).unwrap().channels(),
            [1.0, 0.0, 0.0]
        );
        assert!(context.get_scale() >= 1);
        host.unmap_and_destroy(&owned);
        let _ = (context.has_class(CUSTOM_CLASS), context.get_state());
    });
}

#[test]
fn symbolic_colors_resolve_and_print() {
    let red = SymbolicColor::new_literal(GdkRgba::new(1.0, 0.0, 0.0, 1.0));
    let blue = SymbolicColor::new_literal(GdkRgba::new(0.0, 0.0, 1.0, 1.0));
    assert_eq!(rgba(red.resolve(None).unwrap()), [1.0, 0.0, 0.0, 1.0]);
    let mixed = SymbolicColor::new_mix(&red, &blue, MIX_FACTOR);
    assert!(close(
        rgba(mixed.resolve(None).unwrap()),
        [0.5, 0.0, 0.5, 1.0]
    ));
    let faded = SymbolicColor::new_alpha(&red, ALPHA_FACTOR);
    assert_eq!(faded.resolve(None).unwrap().alpha, ALPHA_FACTOR);
    let shaded = SymbolicColor::new_shade(&red, 1.0);
    assert!(close(
        rgba(shaded.resolve(None).unwrap()),
        [1.0, 0.0, 0.0, 1.0]
    ));
    let darker = SymbolicColor::new_shade(&red, MIX_FACTOR);
    assert!(
        darker.resolve(None).unwrap().red < 1.0,
        "shade below one darkens"
    );

    let named = SymbolicColor::new_name("accent").unwrap();
    assert!(matches!(
        named.resolve(None),
        Err(StyleValueError::MissingColor(name)) if name == "accent"
    ));
    let properties = StyleProperties::new(StylePropertyRegistry::new());
    properties.map_color("accent", &blue).unwrap();
    assert_eq!(
        rgba(named.resolve(Some(&properties)).unwrap()),
        [0.0, 0.0, 1.0, 1.0]
    );
    let looping = SymbolicColor::new_name("loop").unwrap();
    properties.map_color("loop", &looping).unwrap();
    assert!(matches!(
        looping.resolve(Some(&properties)),
        Err(StyleValueError::ColorCycle(_))
    ));
    assert!(SymbolicColor::new_win32("button", 1).is_ok());

    assert_eq!(named.to_css_string().unwrap(), "@accent");
    assert!(red.to_css_string().unwrap().starts_with("rgb"));
    assert!(mixed.to_css_string().unwrap().starts_with("mix("));
    let copy = red.reference();
    copy.unref();
}

#[test]
fn gradients_and_style_properties() {
    let red = SymbolicColor::new_literal(GdkRgba::new(1.0, 0.0, 0.0, 1.0));
    let named = SymbolicColor::new_name("accent").unwrap();
    let linear = Gradient::new_linear(0.0, 0.0, 1.0, 1.0);
    linear.add_color_stop(0.0, &red);
    linear.add_color_stop(1.0, &named);
    let registry = StylePropertyRegistry::new();
    let properties = StyleProperties::new(registry.clone());
    assert!(
        linear.resolve(&properties).is_err(),
        "an unmapped stop fails"
    );
    properties
        .map_color(
            "accent",
            &SymbolicColor::new_literal(GdkRgba::new(0.0, 1.0, 0.0, 1.0)),
        )
        .unwrap();
    let resolved = linear.resolve(&properties).unwrap();
    assert_eq!(resolved.stops.len(), 2);
    assert_eq!(rgba(resolved.stops[1].1), [0.0, 1.0, 0.0, 1.0]);
    assert_eq!(resolved.geometry.end, [1.0, 1.0]);
    assert!(
        linear
            .to_css_string()
            .unwrap()
            .starts_with("-gtk-gradient (linear")
    );
    let radial = Gradient::new_radial(0.0, 0.0, 0.0, 0.0, 0.0, 1.0);
    radial.add_color_stop(0.5, &red);
    assert!(
        radial
            .to_css_string()
            .unwrap()
            .starts_with("-gtk-gradient (radial")
    );
    assert_eq!(
        radial.resolve(&properties).unwrap().geometry.end_radius,
        1.0
    );
    let context = StyleContext::new_standalone().unwrap();
    let for_context = linear.resolve_for_context(&context).unwrap();
    assert_eq!(
        for_context.stops.len(),
        2,
        "unresolved stops become transparent"
    );
    radial.reference().unref();

    registry
        .register_property(StylePropertySpec {
            name: NUMBER_PROPERTY.to_owned(),
            default: StyleValue::Number(NUMBER_DEFAULT),
        })
        .unwrap();
    assert!(
        StylePropertyRegistry::new()
            .lookup_property(NUMBER_PROPERTY)
            .is_none()
    );
    assert!(registry.lookup_property(NUMBER_PROPERTY).is_some());
    assert!(matches!(
        registry.register_property(StylePropertySpec {
            name: NUMBER_PROPERTY.to_owned(),
            default: StyleValue::Number(0.0),
        }),
        Err(StyleValueError::DuplicateProperty(_))
    ));
    let normal = WidgetPathState::NORMAL;
    assert!(matches!(
        properties.get_property(NUMBER_PROPERTY, normal),
        Ok(StyleValue::Number(value)) if value == NUMBER_DEFAULT
    ));
    properties
        .set_property(NUMBER_PROPERTY, normal, StyleValue::Number(NUMBER_VALUE))
        .unwrap();
    assert!(matches!(
        properties.get(normal, &[NUMBER_PROPERTY]).unwrap().as_slice(),
        [StyleValue::Number(value)] if *value == NUMBER_VALUE
    ));
    assert!(matches!(
        properties.set_property(NUMBER_PROPERTY, normal, StyleValue::Bool(true)),
        Err(StyleValueError::TypeMismatch(_))
    ));
    assert!(matches!(
        properties.get_property("missing", normal),
        Err(StyleValueError::UnknownProperty(_))
    ));
    properties
        .set(normal, &[(NUMBER_PROPERTY, StyleValue::Number(1.0))])
        .unwrap();
    let merged = StyleProperties::new(registry.clone());
    merged.merge(&properties, true).unwrap();
    assert!(matches!(
        merged.get_property(NUMBER_PROPERTY, normal),
        Ok(StyleValue::Number(value)) if value == 1.0
    ));
    assert!(
        merged.lookup_color("accent").is_some(),
        "merge copies named colors"
    );
    properties.unset_property(NUMBER_PROPERTY, normal).unwrap();
    assert!(matches!(
        properties.get_property(NUMBER_PROPERTY, normal),
        Ok(StyleValue::Number(value)) if value == NUMBER_DEFAULT
    ));
    merged.clear();
    assert!(matches!(
        merged.get_property(NUMBER_PROPERTY, normal),
        Ok(StyleValue::Number(value)) if value == NUMBER_DEFAULT
    ));
}

#[test]
fn rc_property_parsers() {
    let border = rc_property_parse_border("{ 1, 2, 3, 4 }").unwrap();
    assert_eq!(
        (border.left, border.right, border.top, border.bottom),
        (1, 2, 3, 4)
    );
    assert!(rc_property_parse_border("{ 1, 2 }").is_err());
    let requisition = rc_property_parse_requisition("{ 5, 6 }").unwrap();
    assert_eq!((requisition.width, requisition.height), (5, 6));
    assert!(rc_property_parse_requisition("5").is_err());
    let enums = [
        RcEnumValue {
            value: 0,
            name: "GTK_SHADOW_NONE".to_owned(),
            nickname: "none".to_owned(),
        },
        RcEnumValue {
            value: 1,
            name: "GTK_SHADOW_IN".to_owned(),
            nickname: "in".to_owned(),
        },
    ];
    assert_eq!(rc_property_parse_enum("in", &enums).unwrap(), 1);
    assert_eq!(
        rc_property_parse_enum("GTK_SHADOW_NONE", &enums).unwrap(),
        0
    );
    assert_eq!(rc_property_parse_enum("7", &enums).unwrap(), 7);
    assert!(rc_property_parse_enum("sideways", &enums).is_err());
    let flags = [
        RcFlagsValue {
            value: 1,
            name: "SMOKE_FIRST".to_owned(),
            nickname: "first".to_owned(),
        },
        RcFlagsValue {
            value: 4,
            name: "SMOKE_THIRD".to_owned(),
            nickname: "third".to_owned(),
        },
    ];
    assert_eq!(
        rc_property_parse_flags("( first | third )", &flags).unwrap(),
        5
    );
    assert_eq!(rc_property_parse_flags("first", &flags).unwrap(), 1);
    assert!(rc_property_parse_flags("first | third", &flags).is_err());
    let color = rc_property_parse_color("\"#ff0000\"").unwrap();
    assert_eq!((color.red, color.green, color.blue), (u16::MAX, 0, 0));
    assert!(rc_property_parse_color("{ 1.0, 0.0, 0.0 } extra").is_err());
}
