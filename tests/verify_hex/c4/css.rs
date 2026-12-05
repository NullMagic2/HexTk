//! Module: hex_toolkit.tests.verify_hex.c4.css
//! Purpose: Prove that resolved gradient stops, repeating gradients, numeric colors and mixed
//! CSS backgrounds outlive their stylesheets, providers and widgets, and that refused sheets
//! leave nothing behind.
//! Created: 2026-11-30
//! Architecture: Stylesheets are parsed, resolved for a button node and dropped; the computed
//! values and prepared mixed paints are then reused and compared pixel for pixel.

use crate::hex_h06b_support::{
    WHITE, coverage, dejavu, dims, identity_scale, rect, render, srgb, uniform_style,
};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::css::{CssImage, CssNode, CssState, CssStylesheet, resolve_css};
use hex_toolkit::geometry::LogicalRect;
use hex_toolkit::style_context::StyleContext;
use hex_toolkit::vector_path::FlattenOptions;
use hex_toolkit::vector_render::VectorPaint;
use hex_toolkit::widget::{Button, WidgetState};
use hex_toolkit::widget_paint::WidgetPaintSnapshot;
use std::sync::Arc;

const APPLICATION: u32 = 600;

fn button_node() -> CssNode {
    CssNode::new("button", None, &[], CssState::default()).unwrap()
}

fn stops_of(css: &str) -> Vec<f64> {
    let sheet = CssStylesheet::parse(css, APPLICATION).unwrap();
    let computed = resolve_css(&[&sheet], &[button_node()]).unwrap();
    drop(sheet);
    let image = computed.background_image.unwrap();
    let CssImage::Linear(linear) = image.first_image().unwrap().clone() else {
        panic!("linear gradient")
    };
    let paint = linear
        .paint(LogicalRect {
            x: 0.0,
            y: 0.0,
            width: 100.0,
            height: 4.0,
        })
        .unwrap();
    let VectorPaint::LinearGradient(gradient) = paint else {
        panic!("gradient paint")
    };
    gradient
        .stops()
        .iter()
        .map(|stop| (stop.offset * 1e6).round() / 1e6)
        .collect()
}

#[test]
fn resolved_gradients_and_numeric_colors_outlive_sheets_and_refused_sheets_leave_nothing() {
    // Implicit interior stops resolve once and stay identical after the sheet is gone.
    let css = "button { background-image: linear-gradient(red, yellow 30%, lime, blue); }";
    let first = stops_of(css);
    assert_eq!(first, stops_of(css), "resolution is deterministic");
    assert!(
        first.contains(&0.65),
        "the missing stop sits midway: {first:?}"
    );

    // Refused gradients publish no stylesheet; the next valid parse is unaffected.
    for bad in [
        "button { background-image: repeating-linear-gradient(to right, red 10%); }",
        "button { background-image: linear-gradient(to right, red); }",
    ] {
        assert!(CssStylesheet::parse(bad, APPLICATION).is_err(), "{bad}");
    }
    let repeating = stops_of(
        "button { background-image: repeating-linear-gradient(to right, red 10%, blue 30%); }",
    );
    assert_eq!(repeating.first(), Some(&0.0));
    assert_eq!(repeating.last(), Some(&1.0));

    // Numeric colors through a context's providers: replacing and removing a provider
    // recomputes, while an earlier capture keeps its fractional values.
    let widget = WidgetState::new();
    let context = StyleContext::new(&widget, "button", None, &[], CssState::default()).unwrap();
    let half = context.add_provider(Arc::new(
        CssStylesheet::parse("button { color: rgba(255, 0, 0, 0.5); }", APPLICATION).unwrap(),
    ));
    let before = context.capture().unwrap();
    assert_eq!(before.computed().color.alpha(), 0.5);
    context.add_provider(Arc::new(
        CssStylesheet::parse("button { color: rgba(0, 0, 255, 0.25); }", APPLICATION).unwrap(),
    ));
    assert_eq!(context.capture().unwrap().computed().color.alpha(), 0.25);
    context.remove_provider(half).unwrap();
    assert_eq!(context.capture().unwrap().computed().color.alpha(), 0.25);
    assert_eq!(before.computed().color.alpha(), 0.5, "captures are frozen");
    context.destroy();
    drop(context);
    assert_eq!(before.computed().color.alpha(), 0.5);
}

#[test]
fn mixed_css_backgrounds_outlive_their_button_and_style_and_prepare_identically() {
    let button = Button::new("");
    button.widget().set_visible(true).unwrap();
    let sheet = CssStylesheet::parse(
        "button { background-image: linear-gradient(to right, #ff0000, #0000ff); }",
        APPLICATION,
    )
    .unwrap();
    let computed = resolve_css(&[&sheet], &[button_node()]).unwrap();
    let mixed = WidgetPaintSnapshot::capture_button(&button, rect(0, 0, 40, 4))
        .unwrap()
        .paint(
            dejavu(),
            uniform_style(WHITE, WHITE, WHITE, 0),
            FlattenOptions::default(),
        )
        .unwrap()
        .with_background_image(Some(&computed))
        .unwrap();
    assert_eq!(mixed.image_fill, Some(1));
    let prepare = || {
        render(
            &mixed
                .prepare_scene(
                    dims(40, 4),
                    srgb(WHITE),
                    identity_scale(),
                    RgbProfile::Srgb,
                    coverage(),
                )
                .unwrap(),
        )
    };
    let first = prepare().pixels().to_vec();
    drop((sheet, computed));
    button.widget().destroy();
    assert_eq!(prepare().pixels(), first.as_slice());
    assert_eq!(
        prepare().pixels(),
        first.as_slice(),
        "preparing again is stable"
    );
    // The destroyed button captures nothing new while the old mixed paint stays usable.
    let dead = WidgetPaintSnapshot::capture_button(&button, rect(0, 0, 40, 4))
        .unwrap()
        .paint(
            dejavu(),
            uniform_style(WHITE, WHITE, WHITE, 0),
            FlattenOptions::default(),
        )
        .unwrap();
    assert!(dead.fills().is_empty());
}
