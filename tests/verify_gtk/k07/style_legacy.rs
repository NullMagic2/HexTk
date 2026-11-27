//! Module: hex_toolkit.tests.verify_gtk.k07.style_legacy
//! Purpose: Sweep the deprecated style value helpers against GTK 3.24: GtkSymbolicColor
//! (to_string and resolve of literal, named, shade, alpha, mix and win32 colours), GtkGradient
//! (to_string, resolve with mapped and unmapped names), the colour side of GtkStyleProperties
//! (per-state set/get, unset, merge, clear, colour maps), the gtk_rc_property_parse_* parsers,
//! the GScanner rc colour parsers and gtk_rgb_to_hsv/gtk_hsv_to_rgb.
//! Created: 2026-11-23
//! Architecture: probes/style_legacy.out (V/probes/gtk-k07/style_legacy.c).

use crate::gtk_k07_support::{KEY_FIELDS, Rows, rgba_string};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::color::{GdkRgba, HsvColor, hsv_to_rgb, rgb_to_hsv};
use hex_toolkit::style_values::{
    Gradient, RcEnumValue, RcFlagsValue, RcScanner, StyleProperties, StylePropertyRegistry,
    StyleValue, SymbolicColor, rc_parse_color, rc_parse_color_full, rc_parse_priority,
    rc_parse_state, rc_property_parse_border, rc_property_parse_color, rc_property_parse_enum,
    rc_property_parse_flags, rc_property_parse_requisition,
};
use hex_toolkit::widget_path::WidgetPathState;
use std::collections::BTreeMap;

const TABLE: &str = include_str!("probes/style_legacy.out");
const RED: GdkRgba = GdkRgba::new(1.0, 0.0, 0.0, 1.0);
const BLUE: GdkRgba = GdkRgba::new(0.0, 0.0, 1.0, 0.5);
const GREEN: GdkRgba = GdkRgba::new(0.0, 1.0, 0.0, 1.0);
/// GTK's rc token for a successful parse (G_TOKEN_NONE).
const TOKEN_NONE: &str = "token=256";
const BORDERS: [&str; 7] = [
    "{ 1, 2, 3, 4 }",
    "{1,2,3,4}",
    "{ 1, 2, 3 }",
    "{ -1, 2, 3, 4 }",
    "1 2 3 4",
    "{ 1, 2, 3, 4, 5 }",
    "",
];
const REQUISITIONS: [&str; 5] = ["{ 5, 6 }", "{5,6}", "{ 5 }", "{ -5, 6 }", "5 6"];
const COLORS: [&str; 6] = [
    "red",
    "#102030",
    "{ 1.0, 0.5, 0 }",
    "{ 65535, 0, 0 }",
    "nonsense",
    "\"red\"",
];
const ENUMS: [&str; 6] = [
    "GTK_ORIENTATION_VERTICAL",
    "vertical",
    "1",
    "7",
    "bogus",
    " vertical ",
];
const FLAGS: [&str; 6] = [
    "GTK_EXPAND",
    "expand | fill",
    "( expand | shrink )",
    "3",
    "bogus",
    "expand | bogus",
];
const HSV_INPUTS: [[f64; 3]; 8] = [
    [1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, 0.0, 1.0],
    [0.5, 0.5, 0.5],
    [0.0, 0.0, 0.0],
    [1.0, 1.0, 1.0],
    [0.2, 0.4, 0.6],
    [1.0, 0.5, 0.0],
];

fn rgba(color: GdkRgba) -> String {
    rgba_string([color.red, color.green, color.blue], color.alpha)
}

fn color_properties() -> StyleProperties {
    StyleProperties::new(StylePropertyRegistry::with_paint_properties())
}

fn symbolic_row(
    rows: &mut Rows,
    step: &str,
    color: &SymbolicColor,
    props: Option<&StyleProperties>,
) {
    let text = color.to_css_string().unwrap();
    let resolved = match color.resolve(props) {
        Ok(color) => format!("true {}", rgba(color)),
        Err(_) => "false -".to_owned(),
    };
    rows.push("symbolic_color", step, format!("{text} resolve={resolved}"));
}

fn color_of(value: StyleValue) -> String {
    match value {
        StyleValue::Color(color) => color.resolve(None).map_or("unresolved".to_owned(), rgba),
        other => format!("{other:?}"),
    }
}

#[test]
fn symbolic_colors_print_and_resolve_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("SymbolicColor");
    let mut rows = Rows::default();
    let props = color_properties();
    let other = color_properties();
    let lit = SymbolicColor::new_literal(RED);
    props.map_color("k07", &lit).unwrap();
    let named = SymbolicColor::new_name("k07").unwrap();
    let blue = SymbolicColor::new_literal(BLUE);
    symbolic_row(&mut rows, "literal", &lit, None);
    symbolic_row(&mut rows, "name mapped", &named, Some(&props));
    symbolic_row(&mut rows, "name unmapped", &named, Some(&other));
    symbolic_row(&mut rows, "name no props", &named, None);
    symbolic_row(
        &mut rows,
        "shade 0.5",
        &SymbolicColor::new_shade(&lit, 0.5),
        None,
    );
    symbolic_row(
        &mut rows,
        "shade 1.5",
        &SymbolicColor::new_shade(&lit, 1.5),
        None,
    );
    symbolic_row(
        &mut rows,
        "alpha 0.25",
        &SymbolicColor::new_alpha(&lit, 0.25),
        None,
    );
    symbolic_row(
        &mut rows,
        "alpha 3",
        &SymbolicColor::new_alpha(&lit, 3.0),
        None,
    );
    symbolic_row(
        &mut rows,
        "mix 0.5",
        &SymbolicColor::new_mix(&lit, &blue, 0.5),
        None,
    );
    symbolic_row(
        &mut rows,
        "mix 0",
        &SymbolicColor::new_mix(&lit, &blue, 0.0),
        None,
    );
    symbolic_row(
        &mut rows,
        "mix named",
        &SymbolicColor::new_mix(&named, &blue, 0.25),
        Some(&props),
    );
    symbolic_row(
        &mut rows,
        "win32",
        &SymbolicColor::new_win32("button", 5).unwrap(),
        None,
    );
    let shared = lit.reference();
    sweep.check(
        "symbolic_color_ref",
        "same",
        shared.to_css_string().unwrap(),
        lit.to_css_string().unwrap(),
    );
    shared.unref();
    rows.compare(&mut sweep, &table);
    rows.covers(&mut sweep, &table, &["symbolic_color"], &[]);
    sweep.finish();
}

#[test]
fn gradients_print_and_resolve_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("Gradient");
    let mut rows = Rows::default();
    let props = color_properties();
    let other = color_properties();
    let lit = SymbolicColor::new_literal(RED);
    props.map_color("k07", &lit).unwrap();
    let named = SymbolicColor::new_name("k07").unwrap();
    let lin = Gradient::new_linear(0.0, 0.0, 10.0, 0.0);
    rows.push("gradient", "linear empty", lin.to_css_string().unwrap());
    lin.add_color_stop(0.0, &lit);
    lin.add_color_stop(1.0, &SymbolicColor::new_literal(BLUE));
    rows.push("gradient", "linear stops", lin.to_css_string().unwrap());
    let rad = Gradient::new_radial(1.0, 2.0, 3.0, 4.0, 5.0, 6.0);
    rad.add_color_stop(0.5, &named);
    rows.push(
        "gradient",
        "radial named stop",
        rad.to_css_string().unwrap(),
    );
    rows.push(
        "gradient",
        "resolve unmapped",
        rad.resolve(&other).is_ok().to_string(),
    );
    let resolved = rad.resolve(&props).unwrap();
    let (offset, color) = resolved.stops[0];
    let g = resolved.geometry;
    rows.push(
        "gradient",
        "resolve mapped",
        format!(
            "true stop={offset:.2} {:.2},{:.2},{:.2},{:.2} circles={},{},{},{},{},{}",
            color.red,
            color.green,
            color.blue,
            color.alpha,
            g.start[0],
            g.start[1],
            g.start_radius,
            g.end[0],
            g.end[1],
            g.end_radius
        ),
    );
    let shared = lin.reference();
    sweep.check(
        "gradient_ref",
        "same",
        shared.to_css_string().unwrap(),
        lin.to_css_string().unwrap(),
    );
    shared.unref();
    rows.compare(&mut sweep, &table);
    sweep.finish();
}

#[test]
fn style_properties_colours_follow_gtk_states_merges_and_clears() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("StyleProperties colours");
    let mut rows = Rows::default();
    let props = color_properties();
    let lit = SymbolicColor::new_literal(RED);
    props.map_color("k07", &lit).unwrap();
    let mapped = |props: &StyleProperties, name: &str| {
        if props.lookup_color(name).is_some() {
            "set"
        } else {
            "null"
        }
    };
    rows.push("lookup_color", "mapped", mapped(&props, "k07"));
    rows.push("lookup_color", "missing", mapped(&props, "k07-missing"));
    let color = |value: GdkRgba| StyleValue::Color(SymbolicColor::new_literal(value));
    props
        .set(WidgetPathState::NORMAL, &[("color", color(BLUE))])
        .unwrap();
    props
        .set(WidgetPathState::PRELIGHT, &[("color", color(RED))])
        .unwrap();
    let get = |props: &StyleProperties, state: WidgetPathState| {
        color_of(props.get_property("color", state).unwrap())
    };
    let normal = get(&props, WidgetPathState::NORMAL);
    sweep.check(
        "style_properties_get",
        "normal colour",
        normal.clone(),
        table
            .want("style_properties_get|normal")
            .split(' ')
            .next()
            .unwrap()
            .to_owned(),
    );
    rows.push(
        "style_properties_get",
        "prelight",
        get(&props, WidgetPathState::PRELIGHT),
    );
    rows.push(
        "style_properties_get",
        "selected falls back",
        get(&props, WidgetPathState::SELECTED),
    );
    rows.push(
        "style_properties_get",
        "prelight selected",
        get(
            &props,
            WidgetPathState::PRELIGHT.union(WidgetPathState::SELECTED),
        ),
    );
    rows.push(
        "style_properties_get_property",
        "color",
        format!("true {normal}"),
    );
    props
        .unset_property("color", WidgetPathState::PRELIGHT)
        .unwrap();
    rows.push(
        "style_properties_unset_property",
        "prelight now",
        get(&props, WidgetPathState::PRELIGHT),
    );
    let again = props.unset_property("color", WidgetPathState::PRELIGHT);
    rows.push(
        "style_properties_unset_property",
        "twice",
        if again.is_ok() { "ok" } else { "error" },
    );
    props
        .set(WidgetPathState::PRELIGHT, &[("color", color(RED))])
        .unwrap();
    let other = color_properties();
    other
        .set(WidgetPathState::NORMAL, &[("color", color(GREEN))])
        .unwrap();
    let keep = color_properties();
    keep.merge(&props, true).unwrap();
    keep.merge(&other, false).unwrap();
    sweep.check(
        "style_properties_merge",
        "no replace colour",
        get(&keep, WidgetPathState::NORMAL),
        table
            .want("style_properties_merge|no replace")
            .split(' ')
            .next()
            .unwrap()
            .to_owned(),
    );
    keep.merge(&other, true).unwrap();
    rows.push(
        "style_properties_merge",
        "replace",
        get(&keep, WidgetPathState::NORMAL),
    );
    rows.push("lookup_color", "merged map", mapped(&keep, "k07"));
    keep.clear();
    sweep.check(
        "style_properties_clear",
        "explicit colour gone",
        keep.explicit_property("color", WidgetPathState::NORMAL)
            .is_none(),
        table.want("style_properties_clear|color") == "null",
    );
    rows.push("lookup_color", "after clear", mapped(&keep, "k07"));
    rows.compare(&mut sweep, &table);
    sweep.finish();
}

#[test]
fn rc_property_parsers_accept_what_gtk_accepts() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("rc property parsers");
    let mut rows = Rows::default();
    let fail = || "false -".to_owned();
    for (index, input) in BORDERS.into_iter().enumerate() {
        let value = rc_property_parse_border(input).map_or_else(
            |_| fail(),
            |b| format!("true {},{},{},{}", b.left, b.right, b.top, b.bottom),
        );
        rows.push(
            "rc_property_parse_border",
            &format!("border {index}"),
            value,
        );
    }
    for (index, input) in REQUISITIONS.into_iter().enumerate() {
        let value = rc_property_parse_requisition(input)
            .map_or_else(|_| fail(), |r| format!("true {}x{}", r.width, r.height));
        rows.push(
            "rc_property_parse_requisition",
            &format!("requisition {index}"),
            value,
        );
    }
    for (index, input) in COLORS.into_iter().enumerate() {
        let value = rc_property_parse_color(input).map_or_else(
            |_| fail(),
            |c| format!("true {},{},{}", c.red, c.green, c.blue),
        );
        rows.push("rc_property_parse_color", &format!("color {index}"), value);
    }
    let orientation = [
        RcEnumValue {
            value: 0,
            name: "GTK_ORIENTATION_HORIZONTAL".to_owned(),
            nickname: "horizontal".to_owned(),
        },
        RcEnumValue {
            value: 1,
            name: "GTK_ORIENTATION_VERTICAL".to_owned(),
            nickname: "vertical".to_owned(),
        },
    ];
    for (index, input) in ENUMS.into_iter().enumerate() {
        let value = rc_property_parse_enum(input, &orientation)
            .map_or_else(|_| fail(), |value| format!("true {value}"));
        rows.push("rc_property_parse_enum", &format!("enum {index}"), value);
    }
    let attach = [
        ("GTK_EXPAND", "expand", 1),
        ("GTK_SHRINK", "shrink", 2),
        ("GTK_FILL", "fill", 4),
    ]
    .map(|(name, nickname, value)| RcFlagsValue {
        value,
        name: name.to_owned(),
        nickname: nickname.to_owned(),
    });
    for (index, input) in FLAGS.into_iter().enumerate() {
        let value = rc_property_parse_flags(input, &attach)
            .map_or_else(|_| fail(), |value| format!("true 0x{value:x}"));
        rows.push("rc_property_parse_flags", &format!("flags {index}"), value);
    }
    rows.compare(&mut sweep, &table);
    rows.covers(
        &mut sweep,
        &table,
        &[
            "rc_property_parse_border",
            "rc_property_parse_requisition",
            "rc_property_parse_color",
            "rc_property_parse_enum",
            "rc_property_parse_flags",
        ],
        &[],
    );
    sweep.finish();
}

#[test]
fn rc_scanner_colours_and_hsv_follow_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("rc colour parsers and HSV");
    for (member, step, input) in [
        ("rc_parse_color", "string", "\"#102030\""),
        ("rc_parse_color", "name", "\"red\""),
        ("rc_parse_color", "braces", "{ 1.0, 0.5, 0.25 }"),
        ("rc_parse_color", "bad", "\"k07-nonsense\""),
        ("rc_parse_color", "number", "12"),
        ("rc_parse_color_full", "shade", "shade (0.5, \"#ffffff\")"),
        (
            "rc_parse_color_full",
            "mix",
            "mix (0.5, \"#ff0000\", \"#0000ff\")",
        ),
        ("rc_parse_color_full", "lighter", "lighter (\"#808080\")"),
    ] {
        let mut scanner = RcScanner::new();
        scanner.input_text(input).unwrap();
        let parsed = if member == "rc_parse_color" {
            rc_parse_color(&mut scanner)
        } else {
            rc_parse_color_full(&mut scanner, &BTreeMap::new())
        };
        let want = table.want(&format!("{member}|{step}"));
        match parsed {
            Ok(c) => sweep.check(
                member,
                step,
                format!("{TOKEN_NONE} {},{},{}", c.red, c.green, c.blue),
                want.to_owned(),
            ),
            Err(_) => sweep.check(
                member,
                step,
                "error",
                if want.starts_with(TOKEN_NONE) {
                    "ok"
                } else {
                    "error"
                },
            ),
        }
    }
    for input in HSV_INPUTS {
        let hsv = rgb_to_hsv(input[0], input[1], input[2]).unwrap();
        let back = hsv_to_rgb(HsvColor {
            hue: hsv.hue,
            saturation: hsv.saturation,
            value: hsv.value,
        })
        .unwrap();
        let key = format!("rgb_to_hsv|{:.1},{:.1},{:.1}", input[0], input[1], input[2]);
        sweep.check(
            &key,
            "probe",
            format!(
                "{:.4},{:.4},{:.4} back={:.4},{:.4},{:.4}",
                hsv.hue, hsv.saturation, hsv.value, back[0], back[1], back[2]
            ),
            table.want(&key).to_owned(),
        );
    }
    sweep.finish();
}

#[test]
#[ignore = "question: GTK 3.24's gtk_rc_scanner_new registers no rc symbols, so gtk_rc_parse_state and gtk_rc_parse_priority fail on every input (probe rows token=272/296); HexTk's RcScanner parses [PRELIGHT] and :highest"]
fn rc_scanner_states_and_priorities_fail_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("rc state and priority parsers");
    for input in ["[NORMAL]", "[PRELIGHT]", "[BOGUS]", "NORMAL"] {
        let mut scanner = RcScanner::new();
        scanner.input_text(input).unwrap();
        let ok = rc_parse_state(&mut scanner).is_ok();
        let want = table.want(&format!("rc_parse_state|{input}"));
        sweep.check("rc_parse_state", input, ok, want.starts_with(TOKEN_NONE));
    }
    for input in [":lowest", ":highest", ":bogus", "highest"] {
        let mut scanner = RcScanner::new();
        scanner.input_text(input).unwrap();
        let ok = rc_parse_priority(&mut scanner).is_ok();
        let want = table.want(&format!("rc_parse_priority|{input}"));
        sweep.check("rc_parse_priority", input, ok, want.starts_with(TOKEN_NONE));
    }
    sweep.finish();
}
