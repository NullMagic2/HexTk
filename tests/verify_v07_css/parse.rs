//! Module: hex_toolkit.tests.verify_v07_css.parse
//! Purpose: Verify CSS selectors, specificity, cascade, inheritance and value grammar.
//! Created: 2026-11-13
//! Architecture: Stylesheets are parsed through the public CssStylesheet and resolved over
//! explicit root-to-leaf CssNode paths with resolve_css, as GTK resolves a CSS node tree.

use crate::v07_support::{APPLICATION, FALLBACK, USER, assert_near, px};
use hex_toolkit::{CssBorderStyle, CssRadiusLength, resolve_css_scoped};
use hex_toolkit::{CssComputedStyle, CssError, CssNode, CssState, CssStylesheet, resolve_css};

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 128, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];
const BLACK: [u8; 4] = [0, 0, 0, 255];
const TRANSPARENT: [u8; 4] = [0, 0, 0, 0];

fn node(name: &str, id: Option<&str>, classes: &[&str]) -> CssNode {
    CssNode::new(name, id, classes, CssState::default()).unwrap()
}

fn state_node(name: &str, state: CssState) -> CssNode {
    CssNode::new(name, None, &[], state).unwrap()
}

fn resolve(css: &str, path: &[CssNode]) -> CssComputedStyle {
    let sheet = CssStylesheet::parse(css, APPLICATION).unwrap();
    resolve_css(&[&sheet], path).unwrap()
}

fn leaf_color(css: &str, path: &[CssNode]) -> [u8; 4] {
    px(resolve(css, path).color)
}

#[test]
fn specificity_orders_id_over_class_over_name_regardless_of_source_order() {
    let css = "#ok { color: blue; } .suggested { color: green; } button { color: red; }";
    let full = node("button", Some("ok"), &["suggested"]);
    assert_eq!(leaf_color(css, &[full]), BLUE);
    let classed = node("button", None, &["suggested"]);
    assert_eq!(leaf_color(css, &[classed]), GREEN);
    assert_eq!(leaf_color(css, &[node("button", None, &[])]), RED);
    // Two classes outrank one class even when written first.
    let css = "button.a.b { color: blue; } button.a { color: red; }";
    assert_eq!(leaf_color(css, &[node("button", None, &["a", "b"])]), BLUE);
    // A universal selector has zero specificity and loses to a type selector.
    let css = "button { color: red; } * { color: blue; }";
    assert_eq!(leaf_color(css, &[node("button", None, &[])]), RED);
}

#[test]
fn equal_specificity_uses_later_rule_and_later_declaration() {
    let css = "button { color: red; } button { color: blue; }";
    assert_eq!(leaf_color(css, &[node("button", None, &[])]), BLUE);
    let css = "button { color: red; color: green; }";
    assert_eq!(leaf_color(css, &[node("button", None, &[])]), GREEN);
}

#[test]
fn provider_priority_outranks_specificity_and_order_breaks_equal_priority() {
    let low = CssStylesheet::parse("#ok.x { color: blue; }", APPLICATION).unwrap();
    let high = CssStylesheet::parse("* { color: red; }", USER).unwrap();
    let leaf = [node("button", Some("ok"), &["x"])];
    assert_eq!(px(resolve_css(&[&low, &high], &leaf).unwrap().color), RED);
    assert_eq!(px(resolve_css(&[&high, &low], &leaf).unwrap().color), RED);
    let fallback = CssStylesheet::parse("#ok { color: green; }", FALLBACK).unwrap();
    assert_eq!(
        px(resolve_css(&[&fallback, &low], &leaf).unwrap().color),
        BLUE
    );
    let first = CssStylesheet::parse("button { color: red; }", APPLICATION).unwrap();
    let second = CssStylesheet::parse("button { color: green; }", APPLICATION).unwrap();
    let plain = [node("button", None, &[])];
    assert_eq!(
        px(resolve_css(&[&first, &second], &plain).unwrap().color),
        GREEN
    );
    assert_eq!(
        px(resolve_css(&[&second, &first], &plain).unwrap().color),
        RED
    );
}

#[test]
fn state_pseudo_classes_match_only_their_flags() {
    let css = "button { color: red; } button:hover { color: blue; } \
               button:active { color: green; } button:disabled { color: white; } \
               button:checked { background-color: blue; } button:backdrop { color: black; }";
    let hover = CssState {
        hover: true,
        ..CssState::default()
    };
    assert_eq!(leaf_color(css, &[state_node("button", hover)]), BLUE);
    let active = CssState {
        active: true,
        hover: true,
        ..CssState::default()
    };
    assert_eq!(leaf_color(css, &[state_node("button", active)]), GREEN);
    let disabled = CssState {
        disabled: true,
        ..CssState::default()
    };
    assert_eq!(leaf_color(css, &[state_node("button", disabled)]), WHITE);
    let backdrop = CssState {
        backdrop: true,
        ..CssState::default()
    };
    assert_eq!(leaf_color(css, &[state_node("button", backdrop)]), BLACK);
    let checked = CssState {
        checked: true,
        ..CssState::default()
    };
    let style = resolve(css, &[state_node("button", checked)]);
    assert_eq!(px(style.color), RED);
    assert_eq!(px(style.background), BLUE);
    // A pseudo-class adds class-level specificity.
    let css = "button:hover { color: blue; } button.x { color: red; }";
    let both = CssNode::new("button", None, &["x"], hover).unwrap();
    assert_eq!(leaf_color(css, &[both]), RED);
}

#[test]
fn descendant_and_child_combinators_match_ancestors() {
    let path = [
        node("window", None, &[]),
        node("box", None, &[]),
        node("button", None, &[]),
    ];
    assert_eq!(leaf_color("window button { color: blue; }", &path), BLUE);
    assert_eq!(leaf_color("box > button { color: blue; }", &path), BLUE);
    let css = "button { color: green; } window > button { color: blue; }";
    assert_eq!(leaf_color(css, &path), GREEN);
    let css = "button { color: green; } window > box > button { color: red; }";
    assert_eq!(leaf_color(css, &path), RED);
    // Descendant rules add their ancestors' specificity.
    let css = "box button { color: red; } button { color: blue; }";
    assert_eq!(leaf_color(css, &path), RED);
}

#[test]
fn sibling_and_structural_selectors_use_captured_siblings() {
    let siblings = [
        node("label", None, &[]),
        node("button", None, &[]),
        node("entry", None, &[]),
    ];
    let mut middle = siblings[1].clone();
    middle.set_siblings(&siblings, 1).unwrap();
    let path = [node("box", None, &[]), middle];
    assert_eq!(leaf_color("label + button { color: blue; }", &path), BLUE);
    assert_eq!(leaf_color("label ~ button { color: blue; }", &path), BLUE);
    let css = "button { color: green; } entry + button { color: red; }";
    assert_eq!(leaf_color(css, &path), GREEN);
    let css = "button { color: green; } button:first-child { color: red; }";
    assert_eq!(leaf_color(css, &path), GREEN);
    assert_eq!(
        leaf_color("button:nth-child(2) { color: blue; }", &path),
        BLUE
    );
    assert_eq!(
        leaf_color("button:not(.flat) { color: blue; }", &path),
        BLUE
    );
    let mut first = siblings[0].clone();
    first.set_siblings(&siblings, 0).unwrap();
    let path = [node("box", None, &[]), first];
    assert_eq!(
        leaf_color("label:first-child { color: blue; }", &path),
        BLUE
    );
    assert_eq!(
        middle_error(&siblings),
        Err(CssError::InvalidContext),
        "sibling index outside the list is refused"
    );
}

fn middle_error(siblings: &[CssNode]) -> Result<(), CssError> {
    let mut node = siblings[0].clone();
    node.set_siblings(siblings, siblings.len())
}

#[test]
fn color_and_font_size_inherit_while_box_properties_reset() {
    let css = "box { color: blue; background-color: red; padding: 4px; font-size: 20px; \
               border: 2px solid green; }";
    let style = resolve(css, &[node("box", None, &[]), node("label", None, &[])]);
    assert_eq!(px(style.color), BLUE);
    assert_eq!(style.font_size, 20.0);
    assert_eq!(px(style.background), TRANSPARENT);
    assert_eq!(style.padding.left, 0);
    assert_eq!(style.border_widths.top, 0.0);
    // Border colors default to currentColor, which is the inherited foreground.
    assert_eq!(px(style.border), BLUE);
    // A child's own value wins over the inherited one and grandchildren inherit it.
    let css = "box { color: blue; font-size: 20px; } label { color: red; font-size: 0.5em; }";
    let path = [
        node("box", None, &[]),
        node("label", None, &[]),
        node("image", None, &[]),
    ];
    let style = resolve(css, &path);
    assert_eq!(px(style.color), RED);
    assert_eq!(style.font_size, 10.0);
}

// Open bug: the strict paint parser refuses the CSS-wide keywords on color properties, and its
// initial foreground is opaque black where GTK3 registers opaque white.
#[test]
#[ignore = "CSS-wide keywords on color/background-color and GTK's white initial color unsupported"]
fn css_wide_keywords_apply_to_color_properties() {
    // Explicit inherit copies a non-inherited parent value; initial resets an inherited one.
    let css = "box { color: blue; background-color: red; } \
               label { background-color: inherit; color: initial; }";
    let style = resolve(css, &[node("box", None, &[]), node("label", None, &[])]);
    assert_eq!(px(style.background), RED);
    assert_eq!(px(style.color), WHITE, "GTK3 initial color is opaque white");
    let css = "box { color: blue; background-color: red; } \
               label { background-color: unset; color: unset; }";
    let style = resolve(css, &[node("box", None, &[]), node("label", None, &[])]);
    assert_eq!(px(style.background), TRANSPARENT);
    assert_eq!(px(style.color), BLUE);
}

#[test]
fn current_color_resolves_after_the_winning_foreground() {
    let css = "button { border-color: currentColor; background-color: currentColor; \
               color: red; } button.x { color: blue; }";
    let style = resolve(css, &[node("button", None, &["x"])]);
    assert_eq!(px(style.border), BLUE);
    assert_eq!(px(style.background), BLUE);
    assert_eq!(px(style.border_left), BLUE);
}

#[test]
fn define_color_and_color_expressions_compute_like_gtk() {
    let css = "@define-color base #808080; @define-color accent @base; \
               a { color: @accent; } \
               b { color: shade(#808080, 2.0); } \
               c { color: alpha(#ff0000, 0.5); } \
               d { color: mix(#ff0000, #0000ff, 0.5); } \
               e { color: lighter(#000000); } \
               f { color: darker(#ffffff); } \
               g { color: shade(@base, 0.0); } \
               h { color: rgba(255, 0, 0, 0.25); } \
               i { color: rgb(0%, 100%, 0%); } \
               j { color: #f00; } \
               k { color: transparent; }";
    let colors = |name: &str| leaf_color(css, &[node(name, None, &[])]);
    assert_eq!(colors("a"), [128, 128, 128, 255]);
    assert_eq!(colors("b"), WHITE);
    assert_near(colors("c"), [255, 0, 0, 128], 1);
    assert_near(colors("d"), [128, 0, 128, 255], 1);
    // lighter() is shade(1.3): black has zero lightness and stays black.
    assert_eq!(colors("e"), BLACK);
    // darker() is shade(0.7): white lightness 1.0 becomes 0.7.
    assert_near(colors("f"), [179, 179, 179, 255], 1);
    assert_eq!(colors("g"), BLACK);
    assert_near(colors("h"), [255, 0, 0, 64], 1);
    assert_eq!(colors("i"), [0, 255, 0, 255]);
    assert_eq!(colors("j"), RED);
    assert_eq!(colors("k"), TRANSPARENT);
    let sheet = CssStylesheet::parse(css, APPLICATION).unwrap();
    assert_eq!(sheet.defined_color_names(), vec!["base", "accent"]);
}

#[test]
fn undefined_color_reference_falls_back_to_the_initial_value() {
    // GTK reports an unresolvable @name at compute time and uses the property's initial value,
    // not the parent's foreground; an unstyled node shows that initial value.
    let initial = px(resolve("", &[node("a", None, &[])]).color);
    let path = [node("box", None, &[]), node("a", None, &[])];
    let style = resolve("box { color: blue; } a { color: @missing; }", &path);
    assert_eq!(px(style.color), initial);
    assert_ne!(px(style.color), BLUE);
    let css = "@define-color loop @loop; box { color: blue; } a { color: @loop; }";
    assert_eq!(
        px(resolve(css, &path).color),
        initial,
        "self-references do not hang"
    );
    // Unresolvable background colors fall back to transparent, borders to currentColor.
    let css = "box { color: blue; background-color: red; } \
               a { color: green; background-color: @missing; border-color: @missing; }";
    let style = resolve(css, &path);
    assert_eq!(px(style.background), TRANSPARENT);
    assert_eq!(px(style.border), GREEN);
}

#[test]
fn padding_margin_and_border_shorthands_expand_like_css() {
    let style = resolve(
        "a { padding: 1px 2px 3px 4px; margin: 5px 6px; }",
        &[node("a", None, &[])],
    );
    assert_eq!(
        [
            style.padding.top,
            style.padding.right,
            style.padding.bottom,
            style.padding.left
        ],
        [1, 2, 3, 4]
    );
    assert_eq!(
        [
            style.margin.top,
            style.margin.right,
            style.margin.bottom,
            style.margin.left
        ],
        [5, 6, 5, 6]
    );
    let style = resolve(
        "a { padding: 1px 2px 3px; margin: -2px; }",
        &[node("a", None, &[])],
    );
    assert_eq!(
        [
            style.padding.top,
            style.padding.right,
            style.padding.bottom,
            style.padding.left
        ],
        [1, 2, 3, 2]
    );
    assert_eq!(style.margin.left, -2);
    // Longhands after the shorthand override one side.
    let style = resolve(
        "a { padding: 1px; padding-left: 9px; }",
        &[node("a", None, &[])],
    );
    assert_eq!([style.padding.top, style.padding.left], [1, 9]);
    let style = resolve("a { border: 2px solid #0000ff; }", &[node("a", None, &[])]);
    assert_eq!(style.border_widths.sides(), [2.0; 4]);
    assert_eq!(style.border_styles.sides(), [CssBorderStyle::Solid; 4]);
    assert_eq!(px(style.border_bottom), BLUE);
    let style = resolve(
        "a { border-style: solid; border-width: 1px 2px; border-color: red green blue; }",
        &[node("a", None, &[])],
    );
    assert_eq!(style.border_widths.sides(), [1.0, 2.0, 1.0, 2.0]);
    assert_eq!(
        [
            px(style.border),
            px(style.border_right),
            px(style.border_bottom),
            px(style.border_left)
        ],
        [RED, GREEN, BLUE, GREEN]
    );
}

#[test]
fn border_width_computes_to_zero_without_a_visible_style() {
    let style = resolve("a { border-width: 3px; }", &[node("a", None, &[])]);
    assert_eq!(style.border_widths.sides(), [0.0; 4]);
    let style = resolve(
        "a { border-width: 3px; border-style: none solid hidden solid; }",
        &[node("a", None, &[])],
    );
    assert_eq!(style.border_widths.sides(), [0.0, 3.0, 0.0, 3.0]);
    let style = resolve("a { outline-width: 4px; }", &[node("a", None, &[])]);
    assert_eq!(style.outline.width, 0.0);
    let style = resolve("a { outline: 4px solid red; }", &[node("a", None, &[])]);
    assert_eq!(style.outline.width, 4.0);
    assert_eq!(px(style.outline.color), RED);
}

#[test]
fn border_radius_shorthand_assigns_corners() {
    let style = resolve(
        "a { border-radius: 1px 2px 3px 4px; }",
        &[node("a", None, &[])],
    );
    let radii = style.border_radii;
    assert_eq!(radii.top_left.x, CssRadiusLength::Pixels(1.0));
    assert_eq!(radii.top_right.x, CssRadiusLength::Pixels(2.0));
    assert_eq!(radii.bottom_right.x, CssRadiusLength::Pixels(3.0));
    assert_eq!(radii.bottom_left.x, CssRadiusLength::Pixels(4.0));
    let style = resolve("a { border-radius: 5px / 10px; }", &[node("a", None, &[])]);
    assert_eq!(style.border_radii.top_left.x, CssRadiusLength::Pixels(5.0));
    assert_eq!(style.border_radii.top_left.y, CssRadiusLength::Pixels(10.0));
    let style = resolve("a { border-radius: 50%; }", &[node("a", None, &[])]);
    assert_eq!(
        style.border_radii.bottom_left.y,
        CssRadiusLength::Percent(50.0)
    );
    assert!(!style.border_radii.is_right_angled());
    let style = resolve("a { }", &[node("a", None, &[])]);
    assert!(style.border_radii.is_right_angled());
}

#[test]
fn calc_and_units_compute_to_pixels() {
    let style = resolve(
        "a { padding-left: calc(2px + 3px); padding-top: calc(10px - 4px); \
         min-width: calc(2 * 6px); min-height: calc(30px / 3); font-size: 12pt; }",
        &[node("a", None, &[])],
    );
    assert_eq!(style.padding.left, 5);
    assert_eq!(style.padding.top, 6);
    assert_eq!(style.minimum_width, 12);
    assert_eq!(style.minimum_height, 10);
    // 12pt at 96 dpi is 16px.
    assert!(
        (style.font_size - 16.0).abs() < 1e-9,
        "font-size {}",
        style.font_size
    );
    let style = resolve(
        "box { font-size: 10px; } label { font-size: 2em; padding-left: 1.5em; }",
        &[node("box", None, &[]), node("label", None, &[])],
    );
    assert_eq!(style.font_size, 20.0);
    assert_eq!(style.padding.left, 30);
    let style = resolve(
        "a { padding-left: calc(1px - 5px); }",
        &[node("a", None, &[])],
    );
    assert_eq!(
        style.padding.left, 0,
        "negative calc clamps for nonnegative properties"
    );
}

#[test]
fn opacity_min_size_and_shadow_values_parse() {
    let style = resolve(
        "a { opacity: 0.25; min-width: 16px; min-height: 8px; \
         box-shadow: 1px 2px 3px 4px red, inset 0 0 2px blue; }",
        &[node("a", None, &[])],
    );
    assert_eq!(style.opacity, 0.25);
    assert_eq!((style.minimum_width, style.minimum_height), (16, 8));
    let shadows = style.box_shadows.shadows();
    assert_eq!(shadows.len(), 2);
    assert_eq!(
        (
            shadows[0].horizontal_offset,
            shadows[0].vertical_offset,
            shadows[0].blur_radius
        ),
        (1.0, 2.0, 3.0)
    );
    assert_eq!(shadows[0].spread, 4.0);
    assert!(!shadows[0].inset && shadows[1].inset);
    assert_eq!(px(shadows[1].color), BLUE);
    // GTK keeps the computed number and clamps opacity only where it is applied.
    let style = resolve("a { opacity: 2; }", &[node("a", None, &[])]);
    assert_eq!(style.opacity, 2.0);
}

#[test]
fn strict_parse_refuses_unknown_properties_bad_values_and_comments() {
    for css in [
        "a { colour: red; }",
        "a { color: notacolor; }",
        "a { padding: 1px 2px 3px 4px 5px; }",
        "a { color: red; /* never closed",
        "a { padding-left: -1px; }",
        "a:unknown-state { color: red; }",
        "@unknown-rule foo;",
        "a { color: red ",
    ] {
        assert!(
            CssStylesheet::parse(css, APPLICATION).is_err(),
            "{css} should be refused"
        );
    }
    // Comments, empty input and whitespace-only input are valid documents.
    for css in [
        "",
        "   \n\t",
        "/* only */",
        "a { /* inner */ color: red; }",
        "a {}",
    ] {
        assert!(
            CssStylesheet::parse(css, APPLICATION).is_ok(),
            "{css} should parse"
        );
    }
}

#[test]
fn unknown_property_error_points_at_the_declaration() {
    let css = "a { color: red; }\nb { colour: red; }";
    match CssStylesheet::parse(css, APPLICATION) {
        Err(CssError::UnknownProperty { offset }) => {
            assert_eq!(&css[offset..offset + "colour".len()], "colour");
        }
        other => panic!("expected an unknown-property error, got {other:?}"),
    }
}

#[test]
fn scoped_resolution_keeps_ancestor_values_and_inheritance() {
    let parent = CssStylesheet::parse("box { color: blue; }", APPLICATION).unwrap();
    let child = CssStylesheet::parse(
        "box { color: red; } label { background-color: green; }",
        APPLICATION,
    )
    .unwrap();
    let path = [node("box", None, &[]), node("label", None, &[])];
    let parent_scope: &[&CssStylesheet] = &[&parent];
    let child_scope: &[&CssStylesheet] = &[&parent, &child];
    let style = resolve_css_scoped(&[parent_scope, child_scope], &path).unwrap();
    // The child-only provider cannot recascade the ancestor's inherited foreground.
    assert_eq!(px(style.color), BLUE);
    assert_eq!(px(style.background), GREEN);
    assert_eq!(
        resolve_css_scoped(&[parent_scope], &path).unwrap_err(),
        CssError::InvalidContext
    );
    assert_eq!(
        resolve_css(&[&parent], &[]).unwrap_err(),
        CssError::InvalidContext
    );
}

#[test]
fn node_identity_validation_and_class_bookkeeping() {
    let mut node =
        CssNode::new("button", Some("ok"), &["a", "a", "b"], CssState::default()).unwrap();
    assert_eq!(node.classes(), ["a", "b"]);
    assert_eq!(node.add_class("a"), Ok(false));
    assert_eq!(node.add_class("c"), Ok(true));
    assert!(node.remove_class("a"));
    assert!(!node.remove_class("a"));
    assert_eq!(node.id(), Some("ok"));
    assert_eq!(node.name(), "button");
    assert!(node.add_class("bad\0class").is_err());
    assert!(CssNode::new("", None, &[], CssState::default()).is_err());
    assert!(CssNode::new("bad name", None, &[], CssState::default()).is_err());
}

#[test]
fn linear_gradient_background_parses_stops_and_directions() {
    for css in [
        "a { background-image: linear-gradient(red, blue); }",
        "a { background-image: linear-gradient(to right, red, blue); }",
        "a { background-image: linear-gradient(45deg, red 10%, green, blue 90%); }",
        "a { background-image: repeating-linear-gradient(red 0%, blue 20%); }",
        "a { background-image: linear-gradient(rgba(255, 0, 0, 0.5), blue), none; }",
        "a { background: red linear-gradient(red, blue); }",
    ] {
        let style = resolve(css, &[node("a", None, &[])]);
        assert!(style.background_image.is_some(), "{css} keeps an image");
    }
    let style = resolve("a { background: blue; }", &[node("a", None, &[])]);
    assert_eq!(px(style.background), BLUE);
    assert!(style.background_image.is_none());
    for css in [
        "a { background-image: linear-gradient(red); }",
        "a { background-image: linear-gradient(to nowhere, red, blue); }",
    ] {
        let result = CssStylesheet::parse(css, APPLICATION);
        assert!(result.is_err(), "{css} should be refused");
    }
}
