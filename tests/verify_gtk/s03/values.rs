//! Module: hex_toolkit.tests.verify_gtk.s03.values
//! Purpose: Check GtkStyleProperties get/get_valist/set_valist with guarded and edge inputs
//! (state combinations, every state flag, unknown and empty names, merges and a released
//! source), the gtk_rc_property_parse_* parsers reused through successes and failures, and
//! gtk_rc_parse_state/gtk_rc_parse_priority on a scanner holding the rc symbols, against GTK 3.24.
//! Created: 2026-12-01
//! Architecture: probes/values3.out (V/probes/gtk3-s03/values3.c). GTK's gtk_rc_scanner_new
//! registers no rc symbols (gtk-k07 question, ignored there); the probe registers the GTK rc
//! state and priority symbols in scope 0, which HexTk's RcScanner always knows. Scope rows
//! read the scanner's scope after each parse (restored on success, left at 0 on failure).

use crate::gtk_k07_support::rgba_string;
use crate::gtk_s03_support::{KEY_FIELDS, Rows};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::color::GdkRgba;
use hex_toolkit::style_context::LegacyStyleState;
use hex_toolkit::style_values::{
    RcEnumValue, RcFlagsValue, RcScanner, StyleProperties, StylePropertyRegistry, StyleValue,
    StyleValueError, SymbolicColor, rc_parse_priority, rc_parse_state, rc_property_parse_color,
    rc_property_parse_enum, rc_property_parse_flags, rc_property_parse_requisition,
};
use hex_toolkit::widget_path::WidgetPathState;

const TABLE: &str = include_str!("probes/values3.out");
const RED: GdkRgba = GdkRgba::new(1.0, 0.0, 0.0, 1.0);
const BLUE: GdkRgba = GdkRgba::new(0.0, 0.0, 1.0, 0.5);
const GREEN: GdkRgba = GdkRgba::new(0.0, 1.0, 0.0, 1.0);
const YELLOW: GdkRgba = GdkRgba::new(1.0, 1.0, 0.0, 1.0);
const CYAN: GdkRgba = GdkRgba::new(0.0, 1.0, 1.0, 1.0);
const ALL_STATES: u32 = 0x1fff;
const PROBE_SCOPE: u32 = 5;
/// GTK writes the values before an unknown name, then warns and stops; HexTk refuses the whole
/// read (k04 misuse rule) and the known name alone reads the same.
const PARTIAL_READ: &str = "style_properties_get|unknown second";
/// GTK answers NULL for a property never set on the object; HexTk answers the registered
/// default (the read is the registry's), so the row compares only that a value exists.
const NEVER_SET: &str = "style_properties_get|never set";

fn color(value: GdkRgba) -> StyleValue {
    StyleValue::Color(SymbolicColor::new_literal(value))
}

fn shown(value: Result<StyleValue, StyleValueError>, props: &StyleProperties) -> String {
    match value {
        Ok(StyleValue::Color(color)) => color
            .resolve(Some(props))
            .map_or("unresolved".to_owned(), |c| {
                rgba_string([c.red, c.green, c.blue], c.alpha)
            }),
        Ok(other) => format!("{other:?}"),
        Err(_) => "-9".to_owned(),
    }
}

fn first(values: Result<Vec<StyleValue>, StyleValueError>) -> Result<StyleValue, StyleValueError> {
    values.map(|mut values| values.remove(0))
}

fn filled() -> StyleProperties {
    let sp = StyleProperties::new(StylePropertyRegistry::with_paint_properties());
    sp.set(
        WidgetPathState::NORMAL,
        &[("color", color(RED)), ("background-color", color(GREEN))],
    )
    .unwrap();
    sp.set(WidgetPathState::PRELIGHT, &[("color", color(BLUE))])
        .unwrap();
    sp
}

fn color_rows(rows: &mut Rows, sp: &StyleProperties, state: WidgetPathState, step: &str) {
    rows.check(
        "style_properties_get",
        step,
        shown(first(sp.get(state, &["color"])), sp),
    );
    rows.check(
        "style_properties_get_valist",
        step,
        shown(first(sp.get_valist(state, &["color"])), sp),
    );
}

fn pair(sp: &StyleProperties, names: [&str; 2]) -> String {
    match sp.get(WidgetPathState::NORMAL, &names) {
        Ok(values) => format!(
            "{} {}",
            shown(Ok(values[0].clone()), sp),
            shown(Ok(values[1].clone()), sp)
        ),
        Err(_) => "-9 -9".to_owned(),
    }
}

#[test]
fn style_properties_read_and_write_every_state_and_name_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("GtkStyleProperties edge inputs");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let all = WidgetPathState::from_bits(ALL_STATES).unwrap();
    let sp = filled();
    color_rows(&mut rows, &sp, WidgetPathState::NORMAL, "normal");
    color_rows(&mut rows, &sp, WidgetPathState::PRELIGHT, "prelight");
    color_rows(
        &mut rows,
        &sp,
        WidgetPathState::PRELIGHT.union(WidgetPathState::ACTIVE),
        "prelight active",
    );
    color_rows(&mut rows, &sp, WidgetPathState::ACTIVE, "active");
    color_rows(&mut rows, &sp, all, "all flags");
    rows.check(
        "style_properties_get",
        "pair",
        pair(&sp, ["background-color", "color"]),
    );
    for (name, step) in [("k07-unknown", "unknown"), ("", "empty")] {
        rows.check(
            "style_properties_get",
            step,
            shown(first(sp.get(WidgetPathState::NORMAL, &[name])), &sp),
        );
    }
    rows.check(
        "style_properties_get_valist",
        "unknown",
        shown(
            first(sp.get_valist(WidgetPathState::NORMAL, &["k07-unknown"])),
            &sp,
        ),
    );
    let want = table.want(PARTIAL_READ).to_owned();
    rows.sweep.check(
        PARTIAL_READ,
        "refused",
        sp.get(WidgetPathState::NORMAL, &["color", "k07-unknown"])
            .is_err(),
        true,
    );
    rows.sweep.check(
        PARTIAL_READ,
        "known name alone",
        shown(first(sp.get(WidgetPathState::NORMAL, &["color"])), &sp),
        want.split(' ').next().unwrap_or_default().to_owned(),
    );
    let empty = StyleProperties::new(StylePropertyRegistry::with_paint_properties());
    rows.sweep.check(
        NEVER_SET,
        "answers a default",
        (
            empty.get(WidgetPathState::NORMAL, &["color"]).is_ok(),
            table.want(NEVER_SET),
        ),
        (true, "null"),
    );

    let dst = StyleProperties::new(StylePropertyRegistry::with_paint_properties());
    dst.set_valist(
        WidgetPathState::NORMAL,
        &[("color", color(YELLOW)), ("background-color", color(CYAN))],
    )
    .unwrap();
    rows.check(
        "style_properties_set_valist",
        "pair",
        pair(&dst, ["color", "background-color"]),
    );
    dst.set_valist(all, &[("color", color(CYAN))]).unwrap();
    color_rows(&mut rows, &dst, all, "after all-flags set");
    color_rows(
        &mut rows,
        &dst,
        WidgetPathState::NORMAL,
        "normal after all-flags set",
    );
    let refused = dst
        .set_valist(
            WidgetPathState::NORMAL,
            &[
                ("color", color(CYAN)),
                ("k07-unknown", color(YELLOW)),
                ("background-color", color(YELLOW)),
            ],
        )
        .is_err();
    rows.sweep
        .check("set_valist|unknown between", "refused", refused, true);
    rows.check(
        "style_properties_set_valist",
        "unknown between",
        pair(&dst, ["color", "background-color"]),
    );
    let copy = StyleProperties::new(StylePropertyRegistry::with_paint_properties());
    copy.merge(&dst, true).unwrap();
    dst.set_valist(WidgetPathState::NORMAL, &[("color", color(YELLOW))])
        .unwrap();
    color_rows(
        &mut rows,
        &copy,
        WidgetPathState::NORMAL,
        "merged copy after source set",
    );
    drop(dst);
    copy.set_valist(
        WidgetPathState::NORMAL,
        &[("background-color", color(YELLOW))],
    )
    .unwrap();
    rows.check(
        "style_properties_set_valist",
        "after source released",
        shown(
            first(copy.get(WidgetPathState::NORMAL, &["background-color"])),
            &copy,
        ),
    );
    sweep.finish();
}

fn sequence(
    rows: &mut Rows,
    member: &str,
    inputs: &[&str],
    parse: impl Fn(&str) -> Option<String>,
) {
    for (index, input) in inputs.iter().enumerate() {
        let got = parse(input).map_or("error".to_owned(), |value| format!("ok {value}"));
        rows.check(member, &format!("sequence {index}"), got);
    }
}

fn named<T>(value: T, name: &str, nickname: &str) -> (T, String, String) {
    (value, name.to_owned(), nickname.to_owned())
}

#[test]
fn rc_property_parsers_keep_working_through_failures_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("rc property parser sequences");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    sequence(
        &mut rows,
        "rc_property_parse_color",
        &["#ff0000", "k07-bad", "{ 0.0, 0.0, 1.0 }", "", "red"],
        |input| {
            rc_property_parse_color(input)
                .ok()
                .map(|c| format!("{},{},{}", c.red, c.green, c.blue))
        },
    );
    let directions: Vec<RcEnumValue> = [
        named(0, "GTK_TEXT_DIR_NONE", "none"),
        named(1, "GTK_TEXT_DIR_LTR", "ltr"),
        named(2, "GTK_TEXT_DIR_RTL", "rtl"),
    ]
    .into_iter()
    .map(|(value, name, nickname)| RcEnumValue {
        value,
        name,
        nickname,
    })
    .collect();
    sequence(
        &mut rows,
        "rc_property_parse_enum",
        &["ltr", "k07-bad", "GTK_TEXT_DIR_RTL", "2", "(none)", ""],
        |input| {
            rc_property_parse_enum(input, &directions)
                .ok()
                .map(|value| value.to_string())
        },
    );
    let attach: Vec<RcFlagsValue> = [
        named(1, "GTK_EXPAND", "expand"),
        named(2, "GTK_SHRINK", "shrink"),
        named(4, "GTK_FILL", "fill"),
    ]
    .into_iter()
    .map(|(value, name, nickname)| RcFlagsValue {
        value,
        name,
        nickname,
    })
    .collect();
    sequence(
        &mut rows,
        "rc_property_parse_flags",
        &[
            "expand",
            "k07-bad",
            "(expand | fill)",
            "( shrink | 8 )",
            "expand | fill",
            "()",
        ],
        |input| {
            rc_property_parse_flags(input, &attach)
                .ok()
                .map(|value| value.to_string())
        },
    );
    sequence(
        &mut rows,
        "rc_property_parse_requisition",
        &["{ 5, 6 }", "{ 5 }", "{7,8}", "{ -1, -2 }", "5 6"],
        |input| {
            rc_property_parse_requisition(input)
                .ok()
                .map(|r| format!("{},{}", r.width, r.height))
        },
    );
    sweep.finish();
}

fn state_number(state: LegacyStyleState) -> i32 {
    match state {
        LegacyStyleState::Normal => 0,
        LegacyStyleState::Active => 1,
        LegacyStyleState::Prelight => 2,
        LegacyStyleState::Selected => 3,
        LegacyStyleState::Insensitive => 4,
        LegacyStyleState::Inconsistent => 5,
        LegacyStyleState::Focused => 6,
    }
}

fn state_parse(scanner: &mut RcScanner) -> String {
    scanner.set_scope(PROBE_SCOPE);
    let parsed = rc_parse_state(scanner);
    let scope = scanner.scope();
    match parsed {
        Ok(state) => format!("ok {} scope={scope}", state_number(state)),
        Err(_) => format!("error scope={scope}"),
    }
}

fn priority_parse(scanner: &mut RcScanner) -> String {
    scanner.set_scope(PROBE_SCOPE);
    let parsed = rc_parse_priority(scanner);
    let scope = scanner.scope();
    match parsed {
        Ok(priority) => format!("ok {} scope={scope}", priority as i32),
        Err(_) => format!("error scope={scope}"),
    }
}

fn scanner(input: &str) -> RcScanner {
    let mut scanner = RcScanner::new();
    scanner.input_text(input).unwrap();
    scanner
}

#[test]
fn rc_state_and_priority_parsers_follow_gtk_with_rc_symbols() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("rc state and priority parsers with symbols");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    for input in [
        "[NORMAL]",
        "[PRELIGHT]",
        "[INSENSITIVE]",
        "[BOGUS]",
        "NORMAL",
        "[NORMAL",
        "[]",
        "",
        "[normal]",
    ] {
        rows.check("rc_parse_state", input, state_parse(&mut scanner(input)));
    }
    let mut sequence = scanner("[ACTIVE] [SELECTED] [BOGUS] [NORMAL]");
    for index in 0..4 {
        rows.check(
            "rc_parse_state",
            &format!("sequence {index}"),
            state_parse(&mut sequence),
        );
    }
    for input in [
        ":lowest",
        ":gtk",
        ":application",
        ":theme",
        ":rc",
        ":highest",
        ":bogus",
        "highest",
        ":",
        "",
        ":HIGHEST",
    ] {
        rows.check(
            "rc_parse_priority",
            input,
            priority_parse(&mut scanner(input)),
        );
    }
    let mut sequence = scanner(":rc :theme :bogus :gtk");
    for index in 0..4 {
        rows.check(
            "rc_parse_priority",
            &format!("sequence {index}"),
            priority_parse(&mut sequence),
        );
    }
    sweep.finish();
}
