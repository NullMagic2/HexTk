//! Module: hex_toolkit.tests.verify_gtk.r06.values
//! Purpose: Check the lifecycles of the deprecated style value objects against GTK 3.24:
//! GtkSymbolicColor and GtkGradient expressions after their source handles are released,
//! named colours against GtkStyleProperties maps before and after clear, gradients resolved for
//! a label's context in every state of the label, GtkStyleProperties set/get/unset/merge/clear/
//! register sequences, and the rc colour and property parsers reused after successes and errors.
//! Created: 2026-11-28
//! Architecture: probes/values.out (V/probes/gtk2-r06/values.c). Reading a state GTK has unset
//! or cleared crashes GTK 3.24 (its initial value is no rgba): those probe rows are "crash" and
//! HexTk's answer (no explicit value) is named next to the table.

use crate::gtk_k07_support::rgba_string;
use crate::gtk_r06_support::{KEY_FIELDS, Subject};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::color::GdkRgba;
use hex_toolkit::css::CssProvider;
use hex_toolkit::settings::STYLE_PROVIDER_PRIORITY_USER;
use hex_toolkit::style_values::{
    Gradient, RcScanner, ResolvedGradient, StyleProperties, StylePropertyRegistry,
    StylePropertySpec, StyleValue, StyleValueError, SymbolicColor, rc_parse_color,
    rc_parse_color_full, rc_property_parse_border, rc_scanner_new,
};
use hex_toolkit::widget_path::WidgetPathState;
use std::collections::BTreeMap;

const TABLE: &str = include_str!("probes/values.out");
const RED: GdkRgba = GdkRgba::new(1.0, 0.0, 0.0, 1.0);
const BLUE: GdkRgba = GdkRgba::new(0.0, 0.0, 1.0, 0.5);
const GREEN: GdkRgba = GdkRgba::new(0.0, 1.0, 0.0, 1.0);
const CSS: &str = "@define-color k07_color #abcdef;\nlabel.k07r { color: #0000ff; }\n";
/// G_TOKEN_NONE, the rc parsers' success token.
const TOKEN_NONE: u32 = 256;
/// GTK crashes reading a state it has unset or cleared (probe rows "crash"); HexTk answers
/// that no explicit value is left.
const GTK_CRASH_ROWS: [&str; 2] = [
    "style_properties_unset_property|normal",
    "style_properties_clear|background",
];

fn rgba(color: GdkRgba) -> String {
    rgba_string([color.red, color.green, color.blue], color.alpha)
}

fn resolved(color: &SymbolicColor, props: Option<&StyleProperties>) -> String {
    color.resolve(props).map_or("unresolved".to_owned(), rgba)
}

fn described(color: &SymbolicColor) -> String {
    format!(
        "{} {}",
        color.to_css_string().unwrap_or_default(),
        resolved(color, None)
    )
}

fn pattern(gradient: Result<ResolvedGradient, StyleValueError>) -> String {
    let Ok(gradient) = gradient else {
        return "unresolved".to_owned();
    };
    let geometry = gradient.geometry;
    let linear = geometry.start_radius == 0.0 && geometry.end_radius == 0.0;
    let mut row = if linear { "linear" } else { "radial" }.to_owned();
    for (offset, c) in gradient.stops {
        row.push_str(&format!(
            " {offset:.2}:{:.3},{:.3},{:.3},{:.3}",
            c.red, c.green, c.blue, c.alpha
        ));
    }
    row
}

fn value_color(value: Result<StyleValue, StyleValueError>, props: &StyleProperties) -> String {
    match value {
        Ok(StyleValue::Color(color)) => resolved(&color, Some(props)),
        Ok(other) => format!("{other:?}"),
        Err(_) => "false".to_owned(),
    }
}

fn color(value: GdkRgba) -> StyleValue {
    StyleValue::Color(SymbolicColor::new_literal(value))
}

struct Rows<'a> {
    sweep: &'a mut Sweep,
    table: &'a ProbeTable,
}

impl Rows<'_> {
    fn check(&mut self, key: &str, got: impl Into<String>) {
        let want = self.table.want(key).to_owned();
        self.sweep.check(key, "probe", got.into(), want);
    }
}

#[test]
fn symbolic_colors_and_gradients_outlive_their_sources_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("symbolic colour and gradient lifecycles");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let lit = SymbolicColor::new_literal(RED);
    let other = SymbolicColor::new_literal(BLUE);
    let shade = SymbolicColor::new_shade(&lit, 0.5);
    let alpha = SymbolicColor::new_alpha(&lit, 0.25);
    let mix = SymbolicColor::new_mix(&lit, &other, 0.5);
    let again = lit.reference();
    rows.check(
        "symbolic_color_ref|same",
        if again.to_css_string().ok() == lit.to_css_string().ok() {
            "same"
        } else {
            "other"
        },
    );
    again.unref();
    lit.unref();
    other.unref();
    rows.check(
        "symbolic_color_new_shade|source unreffed",
        described(&shade),
    );
    rows.check(
        "symbolic_color_new_alpha|source unreffed",
        described(&alpha),
    );
    rows.check("symbolic_color_new_mix|sources unreffed", described(&mix));
    let named = SymbolicColor::new_name("k07").unwrap();
    let named_shade = SymbolicColor::new_shade(&named, 1.5);
    let props = StyleProperties::new(StylePropertyRegistry::with_paint_properties());
    rows.check(
        "symbolic_color_new_name|unmapped",
        resolved(&named, Some(&props)),
    );
    let green = SymbolicColor::new_literal(GREEN);
    props.map_color("k07", &green).unwrap();
    green.unref();
    rows.check(
        "symbolic_color_new_name|mapped, colour unreffed",
        resolved(&named, Some(&props)),
    );
    rows.check(
        "symbolic_color_new_shade|of mapped name",
        resolved(&named_shade, Some(&props)),
    );
    let found = |props: &StyleProperties| {
        if props.lookup_color("k07").is_some() {
            "found"
        } else {
            "null"
        }
    };
    rows.check("style_properties_lookup_color|mapped", found(&props));
    props.clear();
    rows.check(
        "symbolic_color_new_name|after clear",
        resolved(&named, Some(&props)),
    );
    rows.check("style_properties_lookup_color|after clear", found(&props));
    let win32 = SymbolicColor::new_win32("button", 5).unwrap();
    rows.check("symbolic_color_new_win32|resolve", described(&win32));
    win32.unref();
    rows.check(
        "symbolic_color_to_string|name",
        named.to_css_string().unwrap_or_default(),
    );

    let linear = Gradient::new_linear(0.0, 0.0, 10.0, 0.0);
    let stop = SymbolicColor::new_literal(RED);
    linear.add_color_stop(0.0, &stop);
    stop.unref();
    linear.add_color_stop(1.0, &named);
    let shared = linear.reference();
    rows.check(
        "gradient_ref|same",
        if shared.to_css_string().ok() == linear.to_css_string().ok() {
            "same"
        } else {
            "other"
        },
    );
    shared.unref();
    rows.check(
        "gradient_to_string|stop unreffed",
        linear.to_css_string().unwrap_or_default(),
    );
    rows.check(
        "gradient_resolve|name unmapped",
        pattern(linear.resolve(&props)),
    );
    let green = SymbolicColor::new_literal(GREEN);
    props.map_color("k07", &green).unwrap();
    green.unref();
    rows.check(
        "gradient_resolve|name mapped",
        pattern(linear.resolve(&props)),
    );
    let radial = Gradient::new_radial(1.0, 2.0, 3.0, 4.0, 5.0, 6.0);
    radial.add_color_stop(0.5, &SymbolicColor::new_literal(BLUE));
    rows.check("gradient_resolve|radial", pattern(radial.resolve(&props)));
    sweep.finish();
}

#[test]
fn gradients_resolve_for_a_label_context_in_every_state_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let mut sweep = Sweep::new("gradient resolve_for_context");
    let gradient = Gradient::new_linear(0.0, 0.0, 10.0, 0.0);
    gradient.add_color_stop(0.0, &SymbolicColor::new_name("k07_color").unwrap());
    gradient.add_color_stop(1.0, &SymbolicColor::new_literal(RED));
    let missing = Gradient::new_linear(0.0, 0.0, 10.0, 0.0);
    missing.add_color_stop(0.0, &SymbolicColor::new_name("k07_missing").unwrap());
    for phase in Phase::WITH_OWNER_DROP {
        let subject = Subject::new(&scene, phase);
        let provider = CssProvider::new();
        provider
            .load_from_data(CSS, STYLE_PROVIDER_PRIORITY_USER)
            .unwrap();
        subject
            .context
            .add_css_provider(&provider, STYLE_PROVIDER_PRIORITY_USER);
        let key = format!("gradient_resolve_for_context|{}", phase.label());
        sweep.check(
            &key,
            "probe",
            pattern(gradient.resolve_for_context(&subject.context)),
            table.want(&key).to_owned(),
        );
        if phase == Phase::Mapped {
            for (step, gradient) in [
                ("missing name", &missing),
                ("no stops", &Gradient::new_linear(0.0, 0.0, 10.0, 0.0)),
            ] {
                let key = format!("gradient_resolve_for_context|{step}");
                sweep.check(
                    &key,
                    "probe",
                    pattern(gradient.resolve_for_context(&subject.context)),
                    table.want(&key).to_owned(),
                );
            }
        }
    }
    sweep.finish();
}

#[test]
fn style_properties_sequences_follow_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("GtkStyleProperties sequences");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let normal = WidgetPathState::NORMAL;
    let prelight = WidgetPathState::PRELIGHT;
    let sp = StyleProperties::new(StylePropertyRegistry::with_paint_properties());
    sp.set(normal, &[("color", color(RED))]).unwrap();
    sp.set(prelight, &[("color", color(BLUE))]).unwrap();
    let first = |values: Result<Vec<StyleValue>, StyleValueError>| values.map(|mut v| v.remove(0));
    rows.check(
        "style_properties_set|prelight",
        value_color(first(sp.get(prelight, &["color"])), &sp),
    );
    rows.check(
        "style_properties_get|unset state",
        value_color(first(sp.get(WidgetPathState::ACTIVE, &["color"])), &sp),
    );
    rows.check(
        "style_properties_get_property|normal",
        value_color(sp.get_property("color", normal), &sp),
    );
    let _ = sp.unset_property("color", normal);
    let left = sp.explicit_property("color", normal).is_some();
    rows.sweep.check(
        GTK_CRASH_ROWS[0],
        "explicit value left",
        (left, table.want(GTK_CRASH_ROWS[0])),
        (false, "crash"),
    );
    let _ = sp.unset_property("color", normal);
    rows.check("style_properties_unset_property|again", "ok");
    rows.check(
        "style_properties_get_property|prelight kept",
        value_color(sp.get_property("color", prelight), &sp),
    );
    sp.set_property("background-color", normal, color(GREEN))
        .unwrap();
    rows.check(
        "style_properties_set_property|background",
        value_color(sp.get_property("background-color", normal), &sp),
    );
    let source = StyleProperties::new(StylePropertyRegistry::with_paint_properties());
    source
        .set(
            normal,
            &[("background-color", color(RED)), ("color", color(RED))],
        )
        .unwrap();
    sp.merge(&source, false).unwrap();
    drop(source);
    rows.check(
        "style_properties_merge|keep, source unreffed",
        value_color(sp.get_property("background-color", normal), &sp),
    );
    rows.check(
        "style_properties_merge|filled",
        value_color(sp.get_property("color", normal), &sp),
    );
    let source = StyleProperties::new(StylePropertyRegistry::with_paint_properties());
    source
        .set(normal, &[("background-color", color(BLUE))])
        .unwrap();
    sp.merge(&source, true).unwrap();
    drop(source);
    rows.check(
        "style_properties_merge|replace",
        value_color(sp.get_property("background-color", normal), &sp),
    );
    sp.clear();
    let left = sp.explicit_property("background-color", normal).is_some();
    rows.sweep.check(
        GTK_CRASH_ROWS[1],
        "explicit value left",
        (left, table.want(GTK_CRASH_ROWS[1])),
        (false, "crash"),
    );
    sp.set(normal, &[("color", color(GREEN))]).unwrap();
    rows.check(
        "style_properties_set|after clear",
        value_color(first(sp.get(normal, &["color"])), &sp),
    );
    rows.check(
        "style_properties_get_property|unknown",
        if sp.get_property("k07-unknown", normal).is_ok() {
            "true"
        } else {
            "false"
        },
    );
    // gtk_style_properties_lookup_property finds only properties registered through
    // gtk_style_properties_register_property: a fresh registry's lookups.
    let custom = StylePropertyRegistry::new();
    let lookup = |registry: &StylePropertyRegistry, name: &str| {
        registry
            .lookup_property(name)
            .map_or("false".to_owned(), |spec| format!("true {}", spec.name))
    };
    rows.check(
        "style_properties_lookup_property|color",
        lookup(&custom, "color"),
    );
    rows.check(
        "style_properties_lookup_property|unknown",
        lookup(&custom, "k07-unknown"),
    );
    custom
        .register_property(StylePropertySpec {
            name: "k07-glow".to_owned(),
            default: StyleValue::Number(3.0),
        })
        .unwrap();
    rows.check(
        "style_properties_register_property|lookup",
        lookup(&custom, "k07-glow"),
    );
    let glowing = StyleProperties::new(custom);
    let number = |value: Result<StyleValue, StyleValueError>| match value {
        Ok(StyleValue::Number(number)) => format!("{}", number as i32),
        other => format!("{other:?}"),
    };
    rows.check(
        "style_properties_register_property|default",
        number(glowing.get_property("k07-glow", normal)),
    );
    glowing
        .set(normal, &[("k07-glow", StyleValue::Number(7.0))])
        .unwrap();
    rows.check(
        "style_properties_register_property|set",
        number(first(glowing.get_valist(normal, &["k07-glow"]))),
    );
    sweep.finish();
}

fn color_token(parsed: Result<hex_toolkit::gdk_values::GdkColor, impl std::fmt::Debug>) -> String {
    match parsed {
        Ok(c) => format!("token={TOKEN_NONE} {},{},{}", c.red, c.green, c.blue),
        Err(_) => "error".to_owned(),
    }
}

/// The probe's token row reduced to success or error (the expected-token numbers are GScanner's).
fn token_want(want: &str) -> String {
    if want.starts_with(&format!("token={TOKEN_NONE} ")) {
        want.to_owned()
    } else {
        "error".to_owned()
    }
}

#[test]
fn rc_parsers_continue_after_successes_and_errors_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("rc parser sequences");
    let mut scanner = rc_scanner_new();
    scanner
        .input_text("\"#102030\" \"k07-bad\" { 1.0, 0.0, 0.0 }")
        .unwrap();
    for index in 0..3 {
        let key = format!("rc_parse_color|sequence {index}");
        sweep.check(
            &key,
            "probe",
            color_token(rc_parse_color(&mut scanner)),
            token_want(table.want(&key)),
        );
    }
    sweep.check(
        "rc_parse_color|exhausted",
        "probe",
        color_token(rc_parse_color(&mut scanner)),
        token_want(table.want("rc_parse_color|exhausted")),
    );
    let mut scanner = RcScanner::new();
    scanner
        .input_text("shade (0.5, \"#ffffff\") lighter (\"#808080\")")
        .unwrap();
    for index in 0..2 {
        let key = format!("rc_parse_color_full|sequence {index}");
        sweep.check(
            &key,
            "probe",
            color_token(rc_parse_color_full(&mut scanner, &BTreeMap::new())),
            token_want(table.want(&key)),
        );
    }
    let mut first = rc_scanner_new();
    let mut second = rc_scanner_new();
    first.input_text("\"#ff0000\"").unwrap();
    second.input_text("\"#0000ff\"").unwrap();
    let independent =
        color_token(rc_parse_color(&mut first)) != color_token(rc_parse_color(&mut second));
    sweep.check(
        "rc_scanner_new|distinct",
        "probe",
        if independent { "distinct" } else { "same" },
        table.want("rc_scanner_new|distinct"),
    );
    let failed = rc_property_parse_border("{ 1, 2 }").is_ok();
    let border = rc_property_parse_border("{ 1, 2, 3, 4 }");
    let shown = border.as_ref().map_or("null".to_owned(), |b| {
        format!("{},{},{},{}", b.left, b.right, b.top, b.bottom)
    });
    sweep.check(
        "rc_property_parse_border|error then ok",
        "probe",
        format!(
            "{} {} {shown}",
            i32::from(failed),
            i32::from(border.is_ok())
        ),
        table
            .want("rc_property_parse_border|error then ok")
            .to_owned(),
    );
    sweep.finish();
}
