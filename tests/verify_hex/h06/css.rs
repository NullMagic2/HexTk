//! Module: hex_toolkit.tests.verify_hex.h06.css
//! Purpose: Prove CSS resolution, gradients and style contexts down to rendered widget pixels.
//! Created: 2026-11-18
//! Architecture: Stylesheets resolve explicit node paths or StyleContext captures; computed
//! styles feed WidgetPaintStyle and background images of real Button paint, which renders on
//! the CPU so colors, borders and gradient stops are asserted per pixel.

use crate::hex_h06_support::{
    BLUE, GREEN, Log, RED, WHITE, dejavu, pixel, raster, rect, render, srgb, uniform_style,
};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::css::{
    CssError, CssGradientDirection, CssImage, CssNode, CssState, CssStylesheet,
    button_paint_css_node, resolve_css, resolve_css_scoped, widget_paint_css_node,
};
use hex_toolkit::geometry::LogicalRect;
use hex_toolkit::style_context::{StyleChangeCause, StyleContext, StyleContextError};
use hex_toolkit::surface::RgbaPixel;
use hex_toolkit::vector_path::FlattenOptions;
use hex_toolkit::vector_render::{VectorGradientSpread, VectorPaint};
use hex_toolkit::widget::{Button, ButtonRelief, ToggleButton, WidgetState};
use hex_toolkit::widget_paint::{WidgetIndicatorMetrics, WidgetPaintSnapshot};
use hex_toolkit::widget_path::WidgetPathState;
use std::sync::Arc;

const APPLICATION: u32 = 600;
const USER: u32 = 800;
const BOX: (u32, u32) = (20, 12);
const STRIP: (u32, u32) = (100, 4);
const CHANNEL_TOLERANCE: u8 = 1;

fn sheet(css: &str) -> CssStylesheet {
    CssStylesheet::parse(css, APPLICATION).expect("stylesheet parses")
}

fn node(name: &str, classes: &[&str]) -> CssNode {
    CssNode::new(name, None, classes, CssState::default()).unwrap()
}

fn byte(color: hex_toolkit::color::ProfiledColor) -> RgbaPixel {
    color.convert(RgbProfile::Srgb).color.to_pixel()
}

fn close(actual: RgbaPixel, expected: RgbaPixel) -> bool {
    actual.red.abs_diff(expected.red) <= CHANNEL_TOLERANCE
        && actual.green.abs_diff(expected.green) <= CHANNEL_TOLERANCE
        && actual.blue.abs_diff(expected.blue) <= CHANNEL_TOLERANCE
        && actual.alpha == expected.alpha
}

fn visible_button(label: &str) -> Button {
    let button = Button::new(label);
    button.widget().set_visible(true).unwrap();
    button
}

fn rendered_box(style: hex_toolkit::widget_paint::WidgetPaintStyle) -> Vec<Vec<RgbaPixel>> {
    let button = visible_button("");
    let snapshot = WidgetPaintSnapshot::capture_button(&button, rect(0, 0, BOX.0, BOX.1)).unwrap();
    let paint = snapshot
        .paint(dejavu(), style, FlattenOptions::default())
        .unwrap();
    let surface = raster(&paint, BOX.0, BOX.1);
    surface
        .pixels()
        .chunks(BOX.0 as usize)
        .map(<[RgbaPixel]>::to_vec)
        .collect()
}

fn gradient_paint(css: &str, width: f64) -> VectorPaint {
    let computed = resolve_css(&[&sheet(css)], &[node("button", &[])]).unwrap();
    let image = computed.background_image.expect("a background image layer");
    let CssImage::Linear(linear) = image.first_image().expect("first layer image") else {
        panic!("linear gradient")
    };
    linear
        .paint(LogicalRect {
            x: 0.0,
            y: 0.0,
            width,
            height: 4.0,
        })
        .unwrap()
}

/// Stop offsets rounded to micro units, without repeated identical stops.
fn offsets(paint: &VectorPaint) -> Vec<f64> {
    const MICRO: f64 = 1e6;
    let VectorPaint::LinearGradient(gradient) = paint else {
        panic!("expected a linear gradient, got {paint:?}")
    };
    let mut stops: Vec<(f64, RgbaPixel)> = Vec::new();
    for stop in gradient.stops() {
        let entry = ((stop.offset * MICRO).round() / MICRO, byte(stop.color));
        if stops.last() != Some(&entry) {
            stops.push(entry);
        }
    }
    stops.into_iter().map(|(offset, _)| offset).collect()
}

/// Renders a Button strip whose background comes from the CSS, returning its middle row.
fn gradient_row(css: &str) -> Vec<RgbaPixel> {
    let computed = resolve_css(&[&sheet(css)], &[node("button", &[])]).unwrap();
    let background = computed
        .apply_to_background_paint(uniform_style(WHITE, WHITE, WHITE, 0))
        .unwrap();
    assert!(background.background_image.is_some());
    let button = visible_button("");
    let snapshot =
        WidgetPaintSnapshot::capture_button(&button, rect(0, 0, STRIP.0, STRIP.1)).unwrap();
    let paint = snapshot
        .paint(dejavu(), background.style, FlattenOptions::default())
        .unwrap();
    let solid_fills = paint.fills().len();
    let mixed = paint.with_background_image(Some(&computed)).unwrap();
    assert_eq!(
        mixed.paints().len(),
        solid_fills + 1,
        "one image layer is inserted"
    );
    assert_eq!(mixed.image_fill, Some(1), "the image follows the box fill");
    assert_eq!(mixed.original_fill_indices[0], 0);
    let scene = mixed
        .prepare_scene(
            crate::hex_h06_support::dims(STRIP.0, STRIP.1),
            srgb(WHITE),
            crate::hex_h06_support::identity_scale(),
            RgbProfile::Srgb,
            crate::hex_h06_support::coverage(),
        )
        .unwrap();
    let surface = render(&scene);
    (0..STRIP.0)
        .map(|x| pixel(&surface, x, STRIP.1 / 2))
        .collect()
}

#[test]
fn css_rules_resolve_into_exact_button_border_and_background_pixels() {
    let css = "window button.suggested { background-color: #0000ff; color: #ffffff; \
               border: 2px solid #ff0000; padding: 3px 1px; font-size: 12px; }";
    let computed = resolve_css(
        &[&sheet(css)],
        &[node("window", &[]), node("button", &["suggested"])],
    )
    .unwrap();
    assert_eq!(byte(computed.background), BLUE);
    assert_eq!(byte(computed.border), RED);
    assert_eq!(computed.border_width, 2);
    assert_eq!(
        (
            computed.padding.top,
            computed.padding.right,
            computed.padding.bottom,
            computed.padding.left
        ),
        (3, 1, 3, 1)
    );
    let base = uniform_style(GREEN, GREEN, GREEN, 0);
    let style = computed.apply_to_paint(base).unwrap();
    assert_eq!(style.border_width, 2);
    assert_eq!(style.font_size, computed.font_size);
    assert_eq!(
        style.horizontal, base.horizontal,
        "font policy stays the caller's"
    );
    assert_eq!(
        byte(style.disabled.background),
        BLUE,
        "one palette for every state"
    );
    let rows = rendered_box(style);
    for (y, row) in rows.iter().enumerate() {
        for (x, color) in row.iter().enumerate() {
            let ring = x < 2 || y < 2 || x >= BOX.0 as usize - 2 || y >= BOX.1 as usize - 2;
            assert_eq!(*color, if ring { RED } else { BLUE }, "pixel {x},{y}");
        }
    }
    let unmatched = resolve_css(&[&sheet(css)], &[node("button", &["suggested"])]).unwrap();
    assert_ne!(
        byte(unmatched.background),
        BLUE,
        "the descendant chain must match"
    );
}

#[test]
fn paint_conversion_refuses_images_rounded_corners_and_shadows_without_side_effects() {
    let path = [node("button", &[])];
    for (css, expected) in [
        (
            "button { background-image: linear-gradient(red, blue); }",
            CssError::BackgroundImageRequiresMixedPaint,
        ),
        (
            "button { border-radius: 3px; }",
            CssError::RoundedCornersRequireRoundedPaint,
        ),
        (
            "button { box-shadow: 1px 1px red; }",
            CssError::BoxShadowsRequireShadowPaint,
        ),
    ] {
        let computed = resolve_css(&[&sheet(css)], &path).unwrap();
        let base = uniform_style(GREEN, GREEN, GREEN, 1);
        assert_eq!(computed.apply_to_paint(base), Err(expected), "{css}");
    }
    let shared = Arc::new(sheet("button { color: #00ff00; }"));
    let first = resolve_css(&[&shared], &path).unwrap();
    let raised = shared.with_priority(USER);
    let blue = sheet("button { color: #0000ff; }").with_priority(APPLICATION);
    assert_eq!(
        byte(resolve_css(&[&raised, &blue], &path).unwrap().color),
        GREEN
    );
    assert_eq!(
        byte(resolve_css(&[&shared, &blue], &path).unwrap().color),
        BLUE
    );
    assert!(CssStylesheet::parse("button { color: nope; }", APPLICATION).is_err());
    let again = resolve_css(&[&shared], &path).unwrap();
    assert_eq!(first, again, "resolution is pure and repeatable");
    drop(shared);
    assert_eq!(byte(first.color), GREEN, "computed styles own their values");
}

#[test]
fn numeric_colors_keep_fractional_components_through_the_cascade() {
    let computed = resolve_css(
        &[&sheet(
            "button { color: rgba(255, 0, 0, 0.5); background-color: rgb(10%, 20%, 30%); \
             border: 1px solid rgba(0, 0, 255, 0.25); }",
        )],
        &[node("button", &[])],
    )
    .unwrap();
    assert_eq!(computed.color.alpha(), 0.5);
    let [red, green, blue] = computed.background.channels();
    assert!((red - 0.1).abs() < 1e-9 && (green - 0.2).abs() < 1e-9 && (blue - 0.3).abs() < 1e-9);
    assert_eq!(computed.border.alpha(), 0.25);
    let child = resolve_css(
        &[&sheet(
            "box { color: rgba(0, 255, 0, 0.75); } label { border-color: currentColor; }",
        )],
        &[node("box", &[]), node("label", &[])],
    )
    .unwrap();
    assert_eq!(
        child.color.alpha(),
        0.75,
        "foreground inherits with its fraction"
    );
    assert_eq!(
        child.border, child.color,
        "currentColor follows the inherited foreground"
    );
    for bad in [
        "button { color: rgb(1, 2); }",
        "button { color: rgba(1, 2, 3); }",
        "button { color: #12345; }",
        "button { background-color: rgb(1, 2, 3, 4, 5); }",
    ] {
        assert!(
            CssStylesheet::parse(bad, APPLICATION).is_err(),
            "{bad} refuses"
        );
    }
}

#[test]
fn scoped_providers_keep_ancestor_values_and_child_scopes_cannot_recascade_parents() {
    let parent_sheet = sheet("box { color: #ff0000; padding: 4px; }");
    let child_sheet = sheet("box { color: #0000ff; } label { background-color: #00ff00; }");
    let path = [node("box", &[]), node("label", &[])];
    let scoped =
        resolve_css_scoped(&[&[&parent_sheet], &[&parent_sheet, &child_sheet]], &path).unwrap();
    assert_eq!(
        byte(scoped.color),
        RED,
        "the child scope cannot rewrite its ancestor"
    );
    assert_eq!(byte(scoped.background), GREEN);
    assert_eq!(scoped.padding.left, 0, "padding resets on the child");
    let flat = resolve_css(&[&parent_sheet, &child_sheet], &path).unwrap();
    assert_eq!(
        byte(flat.color),
        BLUE,
        "an unscoped cascade recascades the ancestor"
    );
    assert_eq!(
        resolve_css_scoped(&[&[&parent_sheet]], &path),
        Err(CssError::InvalidContext),
        "one scope per node"
    );
    let reused =
        resolve_css_scoped(&[&[&parent_sheet], &[&parent_sheet, &child_sheet]], &path).unwrap();
    assert_eq!(reused, scoped, "scopes are reusable inputs");
}

#[test]
fn selectors_keep_every_matching_ancestor_candidate_and_reject_bad_syntax() {
    let css =
        sheet("box > box label { color: #ff0000; } box.outer label { background-color: #0000ff; }");
    let deep = [
        node("box", &["outer"]),
        node("box", &[]),
        node("frame", &[]),
        node("box", &[]),
        node("label", &[]),
    ];
    let style = resolve_css(&[&css], &deep).unwrap();
    assert_eq!(
        byte(style.color),
        RED,
        "an earlier box pair still satisfies the chain"
    );
    assert_eq!(byte(style.background), BLUE);
    let shallow = [node("frame", &[]), node("box", &[]), node("label", &[])];
    let style = resolve_css(&[&css], &shallow).unwrap();
    assert_ne!(byte(style.color), RED);
    for bad in [
        "box > { color: red; }",
        "> box { color: red; }",
        "box,, label { color: red; }",
    ] {
        assert!(CssStylesheet::parse(bad, APPLICATION).is_err(), "{bad}");
    }
    assert!(CssNode::new("bad name", None, &[], CssState::default()).is_err());
    let mut owned = node("label", &["a"]);
    let copy = owned.clone();
    assert!(owned.add_class("b").unwrap());
    assert!(
        !owned.add_class("b").unwrap(),
        "duplicate classes are dropped"
    );
    assert_eq!(copy.classes(), ["a"], "snapshots are independent");
}

#[test]
fn toggle_and_check_snapshots_derive_disabled_checked_and_indeterminate_states() {
    let css = sheet(
        "button:checked { color: #ff0000; } button:disabled { background-color: #0000ff; } \
         check:indeterminate { color: #00ff00; } check:checked { background-color: #ffff00; }",
    );
    let toggle = ToggleButton::new("t");
    toggle.widget().set_visible(true).unwrap();
    toggle.set_active(true).unwrap();
    toggle.widget().set_sensitive(false).unwrap();
    let snapshot = WidgetPaintSnapshot::capture_toggle(&toggle, rect(0, 0, 10, 10)).unwrap();
    toggle.widget().destroy();
    let state = CssState {
        checked: false,
        disabled: false,
        ..CssState::default()
    };
    let derived = widget_paint_css_node(&snapshot, "button", None, &[], state).unwrap();
    assert!(derived.state().checked && derived.state().disabled);
    let style = resolve_css(&[&css], &[derived]).unwrap();
    assert_eq!(byte(style.color), RED);
    assert_eq!(byte(style.background), BLUE);
    let check = hex_toolkit::check_button::CheckButton::new("c");
    check.widget().set_visible(true).unwrap();
    check.set_inconsistent(true).unwrap();
    let mixed = WidgetPaintSnapshot::capture_check(
        &check,
        rect(0, 0, 40, 16),
        WidgetIndicatorMetrics::default(),
    )
    .unwrap();
    let node = widget_paint_css_node(&mixed, "check", None, &[], CssState::default()).unwrap();
    assert!(node.state().indeterminate && !node.state().checked);
    assert_eq!(byte(resolve_css(&[&css], &[node]).unwrap().color), GREEN);
    check.set_active(true).unwrap();
    let both = WidgetPaintSnapshot::capture_check(
        &check,
        rect(0, 0, 40, 16),
        WidgetIndicatorMetrics::default(),
    )
    .unwrap();
    let node = widget_paint_css_node(&both, "check", None, &[], CssState::default()).unwrap();
    let style = resolve_css(&[&css], &[node]).unwrap();
    assert_eq!(
        byte(style.color),
        GREEN,
        "indeterminate stays independent of checked"
    );
    assert_eq!(byte(style.background), RgbaPixel::new(255, 255, 0, 255));
}

#[test]
fn linear_gradient_stops_resolve_implicit_positions_and_directions() {
    assert_eq!(
        offsets(&gradient_paint(
            "button { background-image: linear-gradient(red, yellow 30%, lime, blue); }",
            100.0
        )),
        [0.0, 0.3, 0.65, 1.0]
    );
    assert_eq!(
        offsets(&gradient_paint(
            "button { background-image: linear-gradient(red, lime, blue, white, black); }",
            100.0
        )),
        [0.0, 0.25, 0.5, 0.75, 1.0]
    );
    let descending = gradient_paint(
        "button { background-image: linear-gradient(to right, red 50%, blue 20%); }",
        100.0,
    );
    let positions = offsets(&descending);
    assert!(
        positions.windows(2).all(|pair| pair[0] <= pair[1]),
        "{positions:?}"
    );
    assert!(positions.contains(&0.5));
    let row =
        gradient_row("button { background-image: linear-gradient(to right, red 50%, blue 20%); }");
    assert_eq!(row[10], RED, "before the clamped anchor");
    assert_eq!(row[90], BLUE, "after the clamped anchor");
    let direction = |css: &str| {
        let computed = resolve_css(&[&sheet(css)], &[node("button", &[])]).unwrap();
        let image = computed.background_image.unwrap();
        let CssImage::Linear(linear) = image.first_image().unwrap().clone() else {
            panic!("linear")
        };
        linear.direction()
    };
    assert_eq!(
        direction("button { background-image: linear-gradient(red, blue); }").degrees(10.0, 10.0),
        180.0,
        "the omitted direction points down"
    );
    assert_eq!(
        direction("button { background-image: linear-gradient(45deg, red, blue); }"),
        CssGradientDirection::Angle(45.0)
    );
    assert_eq!(
        direction("button { background-image: linear-gradient(to right, red, blue); }")
            .degrees(10.0, 10.0),
        90.0
    );
    for bad in [
        "button { background-image: linear-gradient(); }",
        "button { background-image: linear-gradient(red); }",
        "button { background-image: linear-gradient(to nowhere, red, blue); }",
        "button { background-image: linear-gradient(red, blue 5q); }",
    ] {
        assert!(CssStylesheet::parse(bad, APPLICATION).is_err(), "{bad}");
    }
}

#[test]
fn linear_backgrounds_project_across_the_box_and_render_above_the_color() {
    let row = gradient_row(
        "button { background-color: #00ff00; background-image: linear-gradient(to right, #ff0000, #0000ff); }",
    );
    assert!(
        close(row[0], RgbaPixel::new(254, 0, 1, 255)),
        "{:?}",
        row[0]
    );
    assert!(
        close(row[49], RgbaPixel::new(129, 0, 126, 255)),
        "{:?}",
        row[49]
    );
    assert!(
        close(row[99], RgbaPixel::new(1, 0, 254, 255)),
        "{:?}",
        row[99]
    );
    assert!(
        row.iter().all(|color| color.green == 0),
        "the image covers the color"
    );
    let reversed =
        gradient_row("button { background-image: linear-gradient(270deg, #ff0000, #0000ff); }");
    assert!(
        close(reversed[0], RgbaPixel::new(1, 0, 254, 255)),
        "{:?}",
        reversed[0]
    );
    let button = visible_button("");
    let snapshot = WidgetPaintSnapshot::capture_button(&button, rect(0, 0, 10, 10)).unwrap();
    let plain = snapshot
        .paint(
            dejavu(),
            uniform_style(RED, RED, RED, 0),
            FlattenOptions::default(),
        )
        .unwrap();
    let fills = plain.fills().len();
    let unchanged = plain.with_background_image(None).unwrap();
    assert_eq!(
        unchanged.paints().len(),
        fills,
        "no image keeps the original paint"
    );
    assert_eq!(unchanged.image_fill, None);
    let label = hex_toolkit::widget::Label::new("x");
    label.widget().set_visible(true).unwrap();
    let computed = resolve_css(
        &[&sheet(
            "label { background-image: linear-gradient(red, blue); }",
        )],
        &[node("label", &[])],
    )
    .unwrap();
    let text = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 20, 20))
        .unwrap()
        .paint(
            dejavu(),
            uniform_style(RED, RED, RED, 0),
            FlattenOptions::default(),
        )
        .unwrap();
    assert!(
        text.with_background_image(Some(&computed)).is_err(),
        "labels refuse images"
    );
}

#[test]
fn repeating_gradients_repeat_over_the_first_to_last_stop_span() {
    let paint = gradient_paint(
        "button { background-image: repeating-linear-gradient(to right, #ff0000 0%, #0000ff 25%); }",
        100.0,
    );
    let VectorPaint::LinearGradient(gradient) = &paint else {
        panic!("linear gradient")
    };
    assert_eq!(gradient.spread(), VectorGradientSpread::Repeat);
    assert_eq!(offsets(&paint), [0.0, 1.0], "stops span one period");
    let row = gradient_row(
        "button { background-image: repeating-linear-gradient(to right, #ff0000 0%, #0000ff 25%); }",
    );
    assert!(close(row[0], row[25]) && close(row[25], row[50]) && close(row[50], row[75]));
    assert!(
        close(row[12], RgbaPixel::new(128, 0, 128, 255)),
        "{:?}",
        row[12]
    );
    let flat = gradient_paint(
        "button { background-image: repeating-linear-gradient(#ff0000 10%, #0000ff 10%); }",
        100.0,
    );
    assert!(
        matches!(flat, VectorPaint::Solid(color) if byte(color) == BLUE),
        "a zero period paints the last stop as GTK does"
    );
}

fn context_for(widget: &WidgetState, classes: &[&str]) -> StyleContext {
    StyleContext::new(widget, "button", None, classes, CssState::default()).unwrap()
}

#[test]
fn style_contexts_observe_weak_widgets_and_destroy_terminally() {
    let widget = WidgetState::new();
    let context = context_for(&widget, &["primary"]);
    let changes = Log::default();
    let sink = changes.clone();
    context.connect_changed(move |change| sink.push(format!("{:?}", change.cause)));
    context.add_provider(Arc::new(sheet("button.primary { color: #ff0000; }")));
    assert_eq!(byte(context.capture().unwrap().computed().color), RED);
    context.add_class("extra").unwrap();
    context.set_state(CssState {
        hover: true,
        ..CssState::default()
    });
    assert_eq!(changes.take(), ["Provider", "Identity", "State"]);
    assert!(context.widget().is_some());
    let weak = context.downgrade();
    drop(widget);
    assert!(
        context.widget().is_none(),
        "the context holds no widget body"
    );
    context.destroy();
    context.destroy();
    assert_eq!(
        changes
            .take()
            .iter()
            .filter(|cause| *cause == "Destroyed")
            .count(),
        1,
        "observers see Destroyed once"
    );
    drop(context);
    assert!(weak.upgrade().is_none(), "nothing else retains the context");
    let standalone = StyleContext::new_standalone().unwrap();
    assert!(standalone.widget().is_some());
}

#[test]
fn provider_admissions_are_exact_and_ancestor_scopes_accumulate() {
    let widget = WidgetState::new();
    let parent_widget = WidgetState::new();
    let parent = StyleContext::new(&parent_widget, "box", None, &[], CssState::default()).unwrap();
    let child = context_for(&widget, &[]);
    let shared = Arc::new(sheet(
        "box { color: #0000ff; } button { background-color: #ff0000; }",
    ));
    let first = child.add_provider(shared.clone());
    let second = child.add_provider(Arc::new(sheet("button { background-color: #00ff00; }")));
    assert_ne!(first, second);
    assert_eq!(
        byte(child.capture().unwrap().computed().background),
        GREEN,
        "later admission wins"
    );
    child.remove_provider(second).unwrap();
    assert_eq!(
        child.remove_provider(second),
        Err(StyleContextError::MissingProvider)
    );
    let foreign = parent.add_provider(shared.clone());
    assert_eq!(
        child.remove_provider(foreign),
        Err(StyleContextError::MissingProvider)
    );
    assert_eq!(byte(child.capture().unwrap().computed().background), RED);
    child.set_parent(Some(&parent)).unwrap();
    assert_eq!(
        byte(child.capture().unwrap().computed().color),
        BLUE,
        "the parent's provider styles the ancestor and inherits"
    );
    assert_eq!(
        parent.set_parent(Some(&child)),
        Err(StyleContextError::ParentCycle)
    );
    assert_eq!(
        child.set_parent(Some(&child)),
        Err(StyleContextError::ParentCycle)
    );
    assert!(
        parent.get_parent().is_none(),
        "a refused parent changes nothing"
    );
    let readmitted = child.add_provider(shared);
    assert_ne!(readmitted, first, "readmission never revives an id");
}

#[test]
fn captures_freeze_inputs_and_derive_disabled_from_widget_sensitivity() {
    let widget = WidgetState::new();
    let context = widget.get_style_context().unwrap();
    context.add_provider(Arc::new(sheet(
        "widget { color: #ff0000; border: 1px solid #00ff00; } widget:disabled { color: #0000ff; }",
    )));
    let before = context.capture().unwrap();
    assert_eq!(byte(before.computed().color), RED);
    widget.set_sensitive(false).unwrap();
    let after = context.capture().unwrap();
    assert_eq!(
        byte(after.computed().color),
        BLUE,
        "disabled follows sensitivity"
    );
    assert_eq!(
        byte(before.computed().color),
        RED,
        "older captures keep their values"
    );
    let style = after
        .paint_style(uniform_style(WHITE, WHITE, WHITE, 0))
        .unwrap();
    assert_eq!(byte(style.normal.text), BLUE);
    assert_eq!(style.border_width, 1);
    let rows = rendered_box(style);
    assert_eq!(rows[0][0], GREEN, "captured border color paints the ring");
    let reentrant = Log::default();
    let sink = reentrant.clone();
    let weak = context.downgrade();
    context.connect_changed(move |change| {
        sink.push(format!("{:?}", change.cause));
        if change.cause == StyleChangeCause::Explicit {
            if let Some(context) = weak.upgrade() {
                context.add_class("from-callback").unwrap();
            }
        }
    });
    context.invalidate();
    assert_eq!(
        reentrant.take(),
        ["Explicit"],
        "reentrant commits are not redelivered"
    );
    assert!(
        context.has_class("from-callback"),
        "the reentrant commit is kept"
    );
    context.remove_class("from-callback");
    assert_eq!(
        reentrant.take(),
        ["Identity"],
        "delivery resumes after the callback"
    );
    let parent =
        StyleContext::new(&WidgetState::new(), "box", None, &[], CssState::default()).unwrap();
    context.set_parent(Some(&parent)).unwrap();
    let watched = Log::default();
    let sink = watched.clone();
    let watch = context.watch_path(move |change| sink.push(format!("{:?}", change.cause)));
    parent.invalidate();
    assert_eq!(
        watched.take(),
        ["Explicit"],
        "the watch observes the ancestor directly"
    );
    drop(watch);
    parent.invalidate();
    assert!(
        watched.take().is_empty(),
        "dropping the watch disconnects it"
    );
}

#[test]
fn button_contexts_derive_flat_from_relief_and_paint_from_captures() {
    let button = visible_button("");
    let context =
        StyleContext::new_button(&button, None, &["flat", "raw"], CssState::default()).unwrap();
    context.add_provider(Arc::new(sheet(
        "button { background-color: #ff0000; } button.flat { background-color: #0000ff; }",
    )));
    let causes = Log::default();
    let sink = causes.clone();
    context.connect_changed(move |change| sink.push(format!("{:?}", change.cause)));
    assert_eq!(button.relief(), ButtonRelief::Normal);
    assert_eq!(
        byte(context.capture().unwrap().computed().background),
        RED,
        "relief, not the raw class, decides flat"
    );
    button.set_relief(ButtonRelief::None).unwrap();
    assert!(causes.take().contains(&"ButtonRelief".to_owned()));
    let capture = context.capture().unwrap();
    assert_eq!(byte(capture.computed().background), BLUE);
    let style = capture
        .paint_style(uniform_style(WHITE, WHITE, WHITE, 0))
        .unwrap();
    assert_eq!(rendered_box(style)[5][5], BLUE);
    let snapshot = WidgetPaintSnapshot::capture_button(&button, rect(0, 0, 10, 10)).unwrap();
    assert_eq!(snapshot.button().unwrap().relief, ButtonRelief::None);
    let historical = button_paint_css_node(&snapshot, None, &["raw"], CssState::default()).unwrap();
    assert!(historical.classes().iter().any(|class| class == "flat"));
    button.set_relief(ButtonRelief::Half).unwrap();
    assert_eq!(
        button.relief(),
        ButtonRelief::Normal,
        "Half resolves to Normal"
    );
    assert_eq!(
        snapshot.button().unwrap().relief,
        ButtonRelief::None,
        "captures keep history"
    );
    let generic =
        widget_paint_css_node(&snapshot, "button", None, &["raw"], CssState::default()).unwrap();
    assert_eq!(
        generic.classes(),
        ["raw"],
        "the generic helper keeps caller classes"
    );
    let normal = WidgetPaintSnapshot::capture_button(&button, rect(0, 0, 10, 10)).unwrap();
    let node = button_paint_css_node(&normal, None, &["flat"], CssState::default()).unwrap();
    assert!(
        !node.classes().iter().any(|class| class == "flat"),
        "Normal removes flat"
    );
    let label = hex_toolkit::widget::Label::new("x");
    let text = WidgetPaintSnapshot::capture_label(&label, rect(0, 0, 4, 4)).unwrap();
    assert_eq!(
        button_paint_css_node(&text, None, &[], CssState::default()),
        Err(CssError::InvalidContext)
    );
    let flags = WidgetPathState::NORMAL;
    assert!(context.capture_named("label", flags).is_ok());
    drop(button);
    assert!(
        context.widget().is_none(),
        "the context keeps no Button body"
    );
}
