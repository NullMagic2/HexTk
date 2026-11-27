//! Module: hex_toolkit.tests.verify_hex.h06b.css
//! Purpose: Prove CSS linear-gradient stop preparation (implicit positions, endpoint padding,
//! repeat periods, refusals and stop bounds), indicator and Button CSS state derivation, and
//! Button-bound style contexts through body expiry and destroy.
//! Created: 2026-11-24
//! Architecture: Stylesheets resolve computed styles whose gradients are painted over a fixed
//! box and read back as vector stops and CPU-rendered rows; style contexts are bound to real
//! Buttons whose relief and lifetime change between captures.

use crate::hex_h06b_support::{
    BLUE, GREEN, RED, WHITE, dejavu, pixel, raster, rect, srgb, uniform_style,
};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::css::{
    CssImage, CssNode, CssState, CssStylesheet, button_paint_css_node, resolve_css,
    widget_paint_css_node,
};
use hex_toolkit::geometry::LogicalRect;
use hex_toolkit::style_context::{StyleChangeCause, StyleContext};
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::vector_path::FlattenOptions;
use hex_toolkit::vector_render::{VectorGradientSpread, VectorPaint};
use hex_toolkit::widget::{Button, ButtonRelief};
use hex_toolkit::widget_paint::{WidgetIndicatorMetrics, WidgetPaintSnapshot};
use std::sync::Arc;

const APPLICATION: u32 = 600;
const MICRO: f64 = 1e6;

fn sheet(css: &str) -> CssStylesheet {
    CssStylesheet::parse(css, APPLICATION).expect("stylesheet parses")
}

fn button_node() -> CssNode {
    CssNode::new("button", None, &[], CssState::default()).unwrap()
}

fn byte(color: hex_toolkit::color::ProfiledColor) -> RgbaPixel {
    color.convert(RgbProfile::Srgb).color.to_pixel()
}

fn linear(css: &str) -> hex_toolkit::css_image::CssLinearGradient {
    let computed = resolve_css(&[&sheet(css)], &[button_node()]).unwrap();
    let image = computed.background_image.expect("background image");
    match image.first_image().expect("one layer").clone() {
        CssImage::Linear(linear) => linear,
        other => panic!("linear gradient expected: {other:?}"),
    }
}

fn strip() -> LogicalRect {
    LogicalRect {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 4.0,
    }
}

/// (offset rounded to micro units, color) pairs of a painted gradient.
fn stops(paint: &VectorPaint) -> Vec<(f64, RgbaPixel)> {
    let VectorPaint::LinearGradient(gradient) = paint else {
        panic!("linear gradient expected: {paint:?}")
    };
    gradient
        .stops()
        .iter()
        .map(|stop| ((stop.offset * MICRO).round() / MICRO, byte(stop.color)))
        .collect()
}

#[test]
fn nonrepeating_interior_endpoints_pad_with_edge_colors_only_when_needed() {
    let padded =
        linear("button { background-image: linear-gradient(to right, #ff0000 20%, #0000ff 80%); }");
    assert_eq!(
        stops(&padded.paint(strip()).unwrap()),
        [(0.0, RED), (0.2, RED), (0.8, BLUE), (1.0, BLUE)],
        "same-color padding at zero and one around interior endpoints"
    );
    let plain = linear("button { background-image: linear-gradient(to right, #ff0000, #0000ff); }");
    assert_eq!(
        stops(&plain.paint(strip()).unwrap()),
        [(0.0, RED), (1.0, BLUE)],
        "omitted endpoints resolve to zero and one with no padding"
    );
    let end_only =
        linear("button { background-image: linear-gradient(to right, #ff0000 0%, #0000ff 50%); }");
    assert_eq!(
        stops(&end_only.paint(strip()).unwrap()),
        [(0.0, RED), (0.5, BLUE), (1.0, BLUE)],
        "only the missing side is padded"
    );
    let nested = linear(
        "button { background-image: linear-gradient(to right, rgba(255, 0, 0, 1) 25%, rgb( 0 , 0 , 255 ) 75%); }",
    );
    assert_eq!(
        nested.stops().len(),
        2,
        "commas inside colors belong to the color"
    );
    let source = Arc::new(sheet(
        "button { background-image: linear-gradient(to right, #ff0000 20%, #0000ff 80%); }",
    ));
    let computed = resolve_css(&[&*source], &[button_node()]).unwrap();
    drop(source);
    let image = computed.background_image.clone().unwrap();
    let CssImage::Linear(owned) = image.first_image().unwrap().clone() else {
        panic!("linear")
    };
    assert_eq!(
        stops(&owned.paint(strip()).unwrap()),
        stops(&padded.paint(strip()).unwrap()),
        "computed styles own their stops after the stylesheet drops"
    );
    let button = Button::new("");
    button.widget().set_visible(true).unwrap();
    let background = computed
        .apply_to_background_paint(uniform_style(WHITE, WHITE, WHITE, 0))
        .unwrap();
    let mixed = WidgetPaintSnapshot::capture_button(&button, rect(0, 0, 100, 4))
        .unwrap()
        .paint(dejavu(), background.style, FlattenOptions::default())
        .unwrap()
        .with_background_image(Some(&computed))
        .unwrap();
    let surface = crate::hex_h06b_support::render(
        &mixed
            .prepare_scene(
                crate::hex_h06b_support::dims(100, 4),
                srgb(WHITE),
                crate::hex_h06b_support::identity_scale(),
                RgbProfile::Srgb,
                crate::hex_h06b_support::coverage(),
            )
            .unwrap(),
    );
    assert_eq!(
        pixel(&surface, 5, 2),
        RED,
        "padding keeps the first color before 20%"
    );
    assert_eq!(pixel(&surface, 95, 2), BLUE, "and the last color after 80%");
    let many: Vec<String> = (0..5000).map(|_| "#ff0000".to_owned()).collect();
    let too_many = format!(
        "button {{ background-image: linear-gradient({}); }}",
        many.join(", ")
    );
    assert!(
        CssStylesheet::parse(&too_many, APPLICATION).is_err(),
        "stop counts beyond the vector limit refuse"
    );
    for bad in [
        "button { background-image: linear-gradient(to right, #ff0000 10px 20px 30px, #0000ff); }",
        "button { background-image: linear-gradient(370turn, #ff0000, #0000ff) extra; }",
        "button { background-image: linear-gradient(to right, , #0000ff); }",
    ] {
        assert!(CssStylesheet::parse(bad, APPLICATION).is_err(), "{bad}");
    }
}

#[test]
fn repeating_gradients_repeat_their_stop_span_and_degenerate_periods_paint_the_last_stop() {
    let repeating = linear(
        "button { background-image: repeating-linear-gradient(to right, #ff0000 10%, #0000ff 30%); }",
    );
    assert!(repeating.is_repeating());
    let paint = repeating.paint(strip()).unwrap();
    let VectorPaint::LinearGradient(gradient) = &paint else {
        panic!("gradient")
    };
    assert_eq!(gradient.spread(), VectorGradientSpread::Repeat);
    assert_eq!(
        stops(&paint),
        [(0.0, RED), (1.0, BLUE)],
        "stops span exactly one 10%..30% period with no synthetic padding"
    );
    let button = Button::new("");
    button.widget().set_visible(true).unwrap();
    let css = "button { background-image: repeating-linear-gradient(to right, #ff0000 10%, #0000ff 30%); }";
    let computed = resolve_css(&[&sheet(css)], &[button_node()]).unwrap();
    let mixed = WidgetPaintSnapshot::capture_button(&button, rect(0, 0, 100, 4))
        .unwrap()
        .paint(
            dejavu(),
            uniform_style(WHITE, WHITE, WHITE, 0),
            FlattenOptions::default(),
        )
        .unwrap()
        .with_background_image(Some(&computed))
        .unwrap();
    let surface = crate::hex_h06b_support::render(
        &mixed
            .prepare_scene(
                crate::hex_h06b_support::dims(100, 4),
                srgb(WHITE),
                crate::hex_h06b_support::identity_scale(),
                RgbProfile::Srgb,
                crate::hex_h06b_support::coverage(),
            )
            .unwrap(),
    );
    assert_eq!(
        pixel(&surface, 15, 2),
        pixel(&surface, 35, 2),
        "one 20 px period apart"
    );
    assert_eq!(pixel(&surface, 35, 2), pixel(&surface, 55, 2));
    for zero in [
        "button { background-image: repeating-linear-gradient(to right, #ff0000 40%, #0000ff 40%); }",
        "button { background-image: repeating-linear-gradient(to right, #ff0000 40%, #0000ff 20%); }",
    ] {
        assert!(
            matches!(linear(zero).paint(strip()).unwrap(), VectorPaint::Solid(color) if byte(color) == BLUE),
            "a zero period paints the last stop, as GTK: {zero}"
        );
    }
    let flat_box = LogicalRect {
        width: 0.0,
        ..strip()
    };
    assert!(
        matches!(repeating.paint(flat_box).unwrap(), VectorPaint::Solid(_)),
        "a zero-length gradient line paints solid"
    );
}

#[test]
fn indicator_and_button_css_nodes_derive_states_from_frozen_captures() {
    let check = hex_toolkit::check_button::CheckButton::new("c");
    check.widget().set_visible(true).unwrap();
    check.set_inconsistent(true).unwrap();
    let mixed = WidgetPaintSnapshot::capture_check(
        &check,
        rect(0, 0, 40, 16),
        WidgetIndicatorMetrics::default(),
    )
    .unwrap();
    check.set_inconsistent(false).unwrap();
    check.set_active(true).unwrap();
    check.widget().destroy();
    let node = widget_paint_css_node(&mixed, "check", None, &[], CssState::default()).unwrap();
    assert!(
        node.state().indeterminate && !node.state().checked,
        "the capture keeps its mixed state after the source changed and died"
    );
    let caller = CssState {
        checked: true,
        indeterminate: false,
        ..CssState::default()
    };
    let forced = widget_paint_css_node(&mixed, "check", None, &[], caller).unwrap();
    assert!(
        forced.state().indeterminate,
        "captured mixed state is added to caller state"
    );
    assert!(
        CssStylesheet::parse("check:indeterminated { color: red; }", APPLICATION).is_err(),
        "unknown pseudo classes refuse"
    );
    let button = Button::new("");
    button.widget().set_visible(true).unwrap();
    button.set_relief(ButtonRelief::None).unwrap();
    let flat = WidgetPaintSnapshot::capture_button(&button, rect(0, 0, 10, 10)).unwrap();
    button.set_relief(ButtonRelief::Normal).unwrap();
    button.widget().destroy();
    let historical = button_paint_css_node(&flat, None, &["raw"], CssState::default()).unwrap();
    assert!(historical.classes().iter().any(|class| class == "flat"));
    assert!(
        historical.classes().iter().any(|class| class == "raw"),
        "raw classes are kept"
    );
    let style = resolve_css(
        &[&sheet(
            "button { color: #ff0000; } button.flat { color: #00ff00; }",
        )],
        &[historical],
    )
    .unwrap();
    assert_eq!(
        byte(style.color),
        GREEN,
        "flat membership from the captured relief"
    );
    let named = button_paint_css_node(&flat, Some("primary"), &[], CssState::default()).unwrap();
    assert_eq!(named.id(), Some("primary"));
}

#[test]
fn button_bound_contexts_track_relief_and_refuse_after_the_body_expires() {
    let button = Button::new("");
    button.widget().set_visible(true).unwrap();
    let context = StyleContext::new_button(&button, None, &["flat"], CssState::default()).unwrap();
    context.add_provider(Arc::new(sheet(
        "button { background-color: #ff0000; background-image: linear-gradient(to right, #ff0000, #0000ff); } \
         button.flat { background-color: #0000ff; background-image: none; }",
    )));
    let causes = crate::hex_h06b_support::Log::default();
    let sink = causes.clone();
    context.connect_changed(move |change| sink.push(format!("{:?}", change.cause)));
    let normal = context.capture().unwrap();
    assert!(
        normal.computed().background_image.is_some(),
        "Normal relief ignores the raw flat class"
    );
    let background = normal
        .paint_style_with_background(uniform_style(WHITE, WHITE, WHITE, 0))
        .unwrap();
    assert!(background.background_image.is_some());
    assert!(
        normal
            .paint_style(uniform_style(WHITE, WHITE, WHITE, 0))
            .is_err(),
        "an image requires the background-aware style"
    );
    button.set_relief(ButtonRelief::None).unwrap();
    assert!(causes.take().iter().any(|cause| cause == "ButtonRelief"));
    let flat = context.capture().unwrap();
    assert!(flat.computed().background_image.is_none());
    assert_eq!(byte(flat.computed().background), BLUE);
    assert!(
        normal.computed().background_image.is_some(),
        "older captures keep their relief history"
    );
    let style = flat
        .paint_style(uniform_style(WHITE, WHITE, WHITE, 0))
        .unwrap();
    let paint = WidgetPaintSnapshot::capture_button(&button, rect(0, 0, 4, 4))
        .unwrap()
        .paint(dejavu(), style, FlattenOptions::default())
        .unwrap();
    assert_eq!(pixel(&raster(&paint, 4, 4), 1, 1), BLUE);
    button.widget().destroy();
    assert!(
        matches!(
            context.capture(),
            Err(hex_toolkit::style_context::StyleContextError::Destroyed)
        ),
        "a destroyed button's context refuses new captures"
    );
    assert!(
        flat.computed().background_image.is_none(),
        "earlier captures stay usable"
    );
    drop(button);
    assert!(
        context.widget().is_none(),
        "the context held no Button body"
    );
    let _ = (RED, StyleChangeCause::ButtonRelief);
}
