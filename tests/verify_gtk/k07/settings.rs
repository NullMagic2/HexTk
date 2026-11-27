//! Module: hex_toolkit.tests.verify_gtk.k07.settings
//! Purpose: Sweep every GtkSettings property (default, a write of another value with its read
//! back and notify count, an equal write, reset_property twice), the deprecated typed setters
//! and the settings of a closed display, against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: probes/settings.out (V/probes/gtk-k07/settings.c). The probe picks each write
//! value; the test parses that value into the HexTk domain, so both write the same value. The
//! HexTk settings belong to an in-memory screen of a private SettingsRegistry.

use crate::gtk_k07_support::{KEY_FIELDS, Rows};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::settings::{SettingDomain, SettingSpec, SettingValue, Settings, SettingsRegistry};
use std::cell::Cell;
use std::collections::BTreeSet;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/settings.out");
/// The probe's GTK reads /etc/gtk-3.0/settings.ini (theme, icon theme, sound theme, icon sizes);
/// HexTk's registry reads no file, so these compare with GTK's spec default and reset to it.
const SYSTEM_INI: [&str; 4] = [
    "gtk-theme-name",
    "gtk-icon-theme-name",
    "gtk-sound-theme-name",
    "gtk-icon-sizes",
];
/// GTK derives these from the X screen (Xft resources, resolution); HexTk's in-memory screen
/// has none, so the defaults are the spec's.
const SCREEN_DERIVED: [&str; 4] = [
    "gtk-xft-antialias",
    "gtk-xft-hinting",
    "gtk-xft-hintstyle",
    "gtk-xft-dpi",
];
const BOXED: [&str; 1] = ["color-hash"];

fn screen(name: &str) -> GdkScreen {
    let display = GdkDisplay::new(name).unwrap();
    GdkScreen::new(&display, 0, &format!("{name}.0")).unwrap()
}

fn show(spec: &SettingSpec, value: &SettingValue) -> String {
    match (value, &spec.domain) {
        (SettingValue::Boolean(value), _) => value.to_string(),
        (SettingValue::Integer(value), SettingDomain::Enumeration(values)) => values
            .iter()
            .find(|entry| i64::from(entry.value) == *value)
            .map_or_else(|| value.to_string(), |entry| entry.nickname.clone()),
        (SettingValue::Integer(value), SettingDomain::Flags(_)) => format!("0x{value:x}"),
        (SettingValue::Integer(value), _) => value.to_string(),
        (SettingValue::Unsigned(value), _) => value.to_string(),
        (SettingValue::Double(value), _) => format!("{value:.3}"),
        (SettingValue::Float(value), _) => format!("{value:.3}"),
        (SettingValue::Text(value) | SettingValue::Expression(value), _) => {
            value.clone().unwrap_or_else(|| "null".to_owned())
        }
        (SettingValue::Boxed(value), _) => {
            if value.is_null() { "null" } else { "boxed" }.to_owned()
        }
        (SettingValue::Colors(_), _) => "boxed".to_owned(),
    }
}

/// The probe's printed write value in the HexTk domain of the property.
fn parse(spec: &SettingSpec, text: &str) -> SettingValue {
    match &spec.domain {
        SettingDomain::Boolean => SettingValue::Boolean(text == "true"),
        SettingDomain::Enumeration(values) => SettingValue::Integer(i64::from(
            values
                .iter()
                .find(|entry| entry.nickname == text)
                .unwrap_or_else(|| panic!("{} has no value {text}", spec.name))
                .value,
        )),
        SettingDomain::Double { .. } | SettingDomain::Float { .. } => {
            SettingValue::Double(text.parse().unwrap())
        }
        SettingDomain::Text => SettingValue::Text((text != "null").then(|| text.to_owned())),
        _ => SettingValue::Integer(text.parse().unwrap()),
    }
}

/// Counts every change notification of the settings.
fn counter(settings: &Settings) -> Rc<Cell<usize>> {
    let count = Rc::new(Cell::new(0));
    let sink = count.clone();
    settings.connect_changed(move |_| sink.set(sink.get() + 1));
    count
}

fn property_rows(
    settings: &Settings,
    spec: &SettingSpec,
    table: &ProbeTable,
    rows: &mut Rows,
    count: &Cell<usize>,
) {
    let name = spec.name.as_str();
    let value = || show(spec, &settings.get(name).unwrap());
    if SYSTEM_INI.contains(&name) || SCREEN_DERIVED.contains(&name) {
        rows.push(name, "spec default", value());
    } else {
        rows.push(name, "default", value());
    }
    let Some(written) = table.values(&format!("{name}|set")).first().copied() else {
        return;
    };
    let (text, _) = written.rsplit_once(" [").unwrap();
    let next = parse(spec, text);
    count.set(0);
    let result = settings.set_property(name, next.clone());
    rows.push(name, "set", format!("{} [{}]", value(), count.get()));
    assert!(result.is_ok(), "{name}: {result:?}");
    count.set(0);
    let _ = settings.set_property(name, next);
    rows.push(name, "same", format!("[{}]", count.get()));
    count.set(0);
    settings.reset_property(name).unwrap();
    let named = SYSTEM_INI.contains(&name) || SCREEN_DERIVED.contains(&name);
    let reset = if named { "reset to spec" } else { "reset" };
    rows.push(name, reset, format!("{} [{}]", value(), count.get()));
    count.set(0);
    settings.reset_property(name).unwrap();
    rows.push(name, "reset again", format!("[{}]", count.get()));
}

/// The probe table plus, for the settings.ini and screen-derived properties, a "reset to spec"
/// row: GTK's reset notify count with the spec default HexTk resets to.
fn table_with_spec_resets(table: &ProbeTable) -> ProbeTable {
    let mut text = String::new();
    for (key, value) in table.rows() {
        text.push_str(&format!("{key}|{value}\n"));
        let (name, step) = key.split_once('|').unwrap();
        if step == "reset" && (SYSTEM_INI.contains(&name) || SCREEN_DERIVED.contains(&name)) {
            let (_, count) = value.rsplit_once(" [").unwrap();
            let spec = table.values(&format!("{name}|spec default"));
            let spec = spec.first().copied().unwrap_or("null");
            text.push_str(&format!("{name}|reset to spec|{spec} [{count}\n"));
        }
    }
    ProbeTable::parse(&text, KEY_FIELDS)
}

fn sweep_group(title: &str, filter: impl Fn(&SettingSpec) -> bool) {
    let probe = ProbeTable::parse(TABLE, KEY_FIELDS);
    let table = table_with_spec_resets(&probe);
    let registry = SettingsRegistry::new();
    let settings = registry
        .get_for_screen(&screen(":gtk-k07-settings"))
        .unwrap();
    let count = counter(&settings);
    let mut sweep = Sweep::new(title);
    let mut rows = Rows::default();
    let mut names = Vec::new();
    for spec in registry.list_properties() {
        if !filter(&spec) || BOXED.contains(&spec.name.as_str()) {
            continue;
        }
        property_rows(&settings, &spec, &table, &mut rows, &count);
        names.push(spec.name.clone());
    }
    rows.compare(&mut sweep, &table);
    let members: Vec<&str> = names.iter().map(String::as_str).collect();
    let skip: Vec<String> = members
        .iter()
        .flat_map(|name| {
            // After-close rows belong to every_setting_reads_after_its_display_closes.
            let after = format!("{name}|after close");
            if SYSTEM_INI.contains(name) || SCREEN_DERIVED.contains(name) {
                [format!("{name}|default"), format!("{name}|reset"), after]
            } else {
                [
                    format!("{name}|spec default"),
                    format!("{name}|spec default"),
                    after,
                ]
            }
        })
        .collect();
    let skip: Vec<&str> = skip.iter().map(String::as_str).collect();
    rows.covers(&mut sweep, &table, &members, &skip);
    sweep.finish();
}

fn is_text(spec: &SettingSpec) -> bool {
    matches!(spec.domain, SettingDomain::Text)
}

fn is_boolean(spec: &SettingSpec) -> bool {
    matches!(spec.domain, SettingDomain::Boolean)
}

#[test]
fn every_gtk_setting_exists_in_hextk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let registry = SettingsRegistry::new();
    let ours: BTreeSet<String> = registry
        .list_properties()
        .into_iter()
        .map(|spec| spec.name)
        .collect();
    let gtk: BTreeSet<String> = table
        .rows()
        .filter(|(key, _)| key.ends_with("|default"))
        .map(|(key, _)| key.split('|').next().unwrap().to_owned())
        .collect();
    let mut sweep = Sweep::new("Settings property names");
    for name in gtk.union(&ours) {
        sweep.check(name, "registered", ours.contains(name), gtk.contains(name));
    }
    sweep.finish();
}

#[test]
fn boolean_settings_round_trip_notify_and_reset_like_gtk() {
    sweep_group("Settings booleans", is_boolean);
}

#[test]
fn text_settings_round_trip_notify_and_reset_like_gtk() {
    sweep_group("Settings strings", is_text);
}

#[test]
fn numeric_and_enum_settings_round_trip_notify_and_reset_like_gtk() {
    sweep_group("Settings numbers and enums", |spec| {
        !is_text(spec) && !is_boolean(spec)
    });
}

#[test]
fn typed_setters_and_closed_displays_follow_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let registry = SettingsRegistry::new();
    let display_screen = screen(":gtk-k07-typed");
    let settings = registry.get_for_screen(&display_screen).unwrap();
    let count = counter(&settings);
    let spec = |name: &str| {
        registry
            .list_properties()
            .into_iter()
            .find(|spec| spec.name == name)
            .unwrap()
    };
    let mut sweep = Sweep::new("Settings typed setters");
    let mut rows = Rows::default();
    let row = |rows: &mut Rows, member: &str, step: &str, name: &str| {
        let value = show(&spec(name), &settings.get(name).unwrap());
        rows.push(member, step, format!("{value} [{}]", count.get()));
        count.set(0);
    };
    let origin = Some("k07");
    count.set(0);
    let _ = settings.set_long_property("gtk-double-click-time", 777, origin);
    row(
        &mut rows,
        "set_long_property",
        "int",
        "gtk-double-click-time",
    );
    let _ = settings.set_double_property("gtk-cursor-aspect-ratio", 0.125, origin);
    row(
        &mut rows,
        "set_double_property",
        "float",
        "gtk-cursor-aspect-ratio",
    );
    let _ = settings.set_string_property("gtk-decoration-layout", Some("close:"), origin);
    row(
        &mut rows,
        "set_string_property",
        "string",
        "gtk-decoration-layout",
    );
    let _ = settings.set_long_property("gtk-enable-animations", 0, origin);
    row(
        &mut rows,
        "set_long_property",
        "bool",
        "gtk-enable-animations",
    );
    let _ = settings.set_string_property("gtk-double-click-time", Some("333"), origin);
    row(
        &mut rows,
        "set_string_property",
        "int from text",
        "gtk-double-click-time",
    );
    let _ = settings.set_string_property("gtk-toolbar-style", Some("icons"), origin);
    row(
        &mut rows,
        "set_string_property",
        "enum from text",
        "gtk-toolbar-style",
    );
    let _ = settings.set_property_value("gtk-dnd-drag-threshold", SettingValue::Integer(9), origin);
    row(
        &mut rows,
        "set_property_value",
        "long",
        "gtk-dnd-drag-threshold",
    );
    let _ = settings.set_long_property("gtk-dnd-drag-threshold", -5, origin);
    row(
        &mut rows,
        "set_long_property",
        "below minimum",
        "gtk-dnd-drag-threshold",
    );
    settings.reset_property("gtk-double-click-time").unwrap();
    row(
        &mut rows,
        "reset_property",
        "after set_long",
        "gtk-double-click-time",
    );
    let again = registry.get_for_screen(&display_screen).unwrap();
    rows.push(
        "get_default",
        "twice",
        if again.shares_settings_with(&settings) {
            "same"
        } else {
            "different"
        },
    );

    let other_screen = screen(":gtk-k07-closed");
    let other = registry.get_for_screen(&other_screen).unwrap();
    rows.push(
        "closed",
        "other screen",
        if other.shares_settings_with(&settings) {
            "same"
        } else {
            "distinct"
        },
    );
    other
        .set_property("gtk-double-click-time", SettingValue::Integer(555))
        .unwrap();
    other_screen.display().close();
    let read = match other.get("gtk-double-click-time").unwrap() {
        SettingValue::Integer(value) => value,
        other => panic!("{other:?}"),
    };
    rows.push("closed", "read after close", read.to_string());
    rows.compare(&mut sweep, &table);
    // GTK crashes writing the settings of a closed display; HexTk keeps accepting
    // application writes there (no native propagation).
    sweep.check(
        "closed|row",
        "gtk",
        table.values("closed|row").contains(&"crash"),
        true,
    );
    let written = other.set_property("gtk-double-click-time", SettingValue::Integer(556));
    sweep.check("closed", "write after close", written.is_ok(), true);
    sweep.check(
        "closed",
        "new settings after close",
        registry.get_for_screen(&other_screen).is_err(),
        true,
    );
    sweep.finish();
}

#[test]
fn every_setting_reads_after_its_display_closes() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let registry = SettingsRegistry::new();
    let closed = screen(":gtk-k07-after-close");
    let settings = registry.get_for_screen(&closed).unwrap();
    settings
        .set_property("gtk-double-click-time", SettingValue::Integer(555))
        .unwrap();
    closed.display().close();
    let mut sweep = Sweep::new("Settings after display close");
    let mut rows = Rows::default();
    for spec in registry.list_properties() {
        let name = spec.name.as_str();
        if BOXED.contains(&name) {
            continue;
        }
        let value = show(&spec, &settings.get(name).unwrap());
        if SYSTEM_INI.contains(&name) || SCREEN_DERIVED.contains(&name) {
            // GTK reads these from /etc/gtk-3.0/settings.ini and the X screen.
            let spec_default = table.want(&format!("{name}|spec default")).to_owned();
            sweep.check(name, "after close (spec default)", value, spec_default);
        } else {
            rows.push(name, "after close", value);
        }
    }
    rows.compare(&mut sweep, &table);
    sweep.finish();
}
