//! Module: hex_toolkit.tests.verify_gtk.r07.psettings
//! Purpose: Sweep GtkPrintSettings' typed setters and getters with edge inputs against GTK 3.24:
//! NULL, empty, separator, newline and non-ASCII strings, extreme ints, negative, NaN and
//! infinite doubles in every unit, every enum value, edge raw strings and empty or missing keys.
//! Created: 2026-11-28
//! Architecture: probes/psettings.out (V/probes/gtk2-r07/psettings.c). Rows "set|member case"
//! print the stored raw string (g_strescape'd, "unset" when absent) and the typed read back;
//! rows "get|member 'raw'" print the typed read of a raw stored string. Each row runs on a fresh
//! PrintSettings::new, the twin of gtk_print_settings_new.

use crate::fixture::on_scenario_stack;
use crate::gtk_k12_support::{
    LAYOUTS, ORIENTATIONS, d, duplex_number, layout_number, orientation_number, page_set_number,
    print_pages_number, quality_number, strescape,
};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::print_settings::{
    PrintDuplex, PrintPageSet, PrintPages, PrintQuality, PrintSettings, PrintUnit,
};

const TABLE: &str = include_str!("probes/psettings.out");
const KEY_FIELDS: usize = 2;
const DUPLEXES: [PrintDuplex; 3] = [
    PrintDuplex::Simplex,
    PrintDuplex::Horizontal,
    PrintDuplex::Vertical,
];
const QUALITIES: [PrintQuality; 4] = [
    PrintQuality::Low,
    PrintQuality::Normal,
    PrintQuality::High,
    PrintQuality::Draft,
];
const PAGES: [PrintPages; 4] = [
    PrintPages::All,
    PrintPages::Current,
    PrintPages::Ranges,
    PrintPages::Selection,
];
const PAGE_SETS: [PrintPageSet; 3] = [PrintPageSet::All, PrintPageSet::Even, PrintPageSet::Odd];
/// The probe's string cases (case name, text) fed to every string setter.
const TEXTS: [(&str, &str); 5] = [
    ("empty", ""),
    ("sep", "a=b;c#d"),
    ("newline", "x\ny"),
    ("utf8", "\u{e4}\u{f6}"),
    ("space", " pad "),
];
/// The probe's double cases (case name, value) fed to the double and length setters.
const DOUBLES: [(&str, f64); 8] = [
    ("0", 0.0),
    ("-1", -1.0),
    ("0.5", 0.5),
    ("1e20", 1e20),
    ("nan", f64::NAN),
    ("inf", f64::INFINITY),
    ("-inf", f64::NEG_INFINITY),
    ("-0", -0.0),
];

type StrSetter = fn(&mut PrintSettings, Option<&str>);

/// The string setters with the key they store and the getter name the probe reads.
fn string_setters() -> [(&'static str, &'static str, &'static str, StrSetter); 6] {
    [
        (
            "set_printer",
            "printer",
            "printer",
            PrintSettings::set_printer,
        ),
        (
            "set_default_source",
            "default-source",
            "default_source",
            PrintSettings::set_default_source,
        ),
        (
            "set_media_type",
            "media-type",
            "media_type",
            PrintSettings::set_media_type,
        ),
        ("set_dither", "dither", "dither", PrintSettings::set_dither),
        (
            "set_finishings",
            "finishings",
            "finishings",
            PrintSettings::set_finishings,
        ),
        (
            "set_output_bin",
            "output-bin",
            "output_bin",
            PrintSettings::set_output_bin,
        ),
    ]
}

fn escaped(value: Option<&str>) -> String {
    value.map_or_else(|| "null".to_owned(), strescape)
}

fn raw(settings: &PrintSettings, key: &str) -> String {
    settings
        .get(key)
        .map_or_else(|| "unset".to_owned(), strescape)
}

/// The typed read the probe's typed() prints for a getter name.
fn typed(s: &PrintSettings, getter: &str) -> String {
    match getter {
        "printer" => escaped(s.get_printer()),
        "default_source" => escaped(s.get_default_source()),
        "media_type" => escaped(s.get_media_type()),
        "dither" => escaped(s.get_dither()),
        "finishings" => escaped(s.get_finishings()),
        "output_bin" => escaped(s.get_output_bin()),
        "orientation" => orientation_number(s.get_orientation()).to_string(),
        "paper_height_mm" => d(s.get_paper_height(PrintUnit::Millimeters)),
        "paper_height_in" => d(s.get_paper_height(PrintUnit::Inches)),
        "paper_height_pt" => d(s.get_paper_height(PrintUnit::Points)),
        "use_color" => u8::from(s.get_use_color()).to_string(),
        "collate" => u8::from(s.get_collate()).to_string(),
        "reverse" => u8::from(s.get_reverse()).to_string(),
        "duplex" => duplex_number(s.get_duplex()).to_string(),
        "quality" => quality_number(s.get_quality()).to_string(),
        "number_up" => s.get_number_up().to_string(),
        "number_up_layout" => layout_number(s.get_number_up_layout()).to_string(),
        "resolution" => s.get_resolution().to_string(),
        "resolution_x" => s.get_resolution_x().to_string(),
        "resolution_y" => s.get_resolution_y().to_string(),
        "printer_lpi" => d(s.get_printer_lpi()),
        "print_pages" => print_pages_number(s.get_print_pages()).to_string(),
        "page_set" => page_set_number(s.get_page_set()).to_string(),
        other => panic!("no typed getter {other}"),
    }
}

fn set_row(s: &PrintSettings, key: &str, getter: &str) -> String {
    format!("{}|{}", raw(s, key), typed(s, getter))
}

/// Every "set|..." row the Rust side computes, keyed as the probe keys them.
fn setter_rows() -> Vec<(String, String)> {
    let mut rows = Vec::new();
    for (member, key, getter, set) in string_setters() {
        for (case, text) in TEXTS {
            let mut s = PrintSettings::new();
            set(&mut s, Some(text));
            rows.push((format!("{member} {case}"), set_row(&s, key, getter)));
        }
        let mut s = PrintSettings::new();
        set(&mut s, Some("x"));
        set(&mut s, None);
        rows.push((format!("{member} null"), set_row(&s, key, getter)));
    }
    type BoolSetter = fn(&mut PrintSettings, bool);
    let bools: [(&str, &str, BoolSetter); 3] = [
        ("set_collate", "collate", PrintSettings::set_collate),
        ("set_reverse", "reverse", PrintSettings::set_reverse),
        ("set_use_color", "use-color", PrintSettings::set_use_color),
    ];
    for (member, key, set) in bools {
        for value in [false, true] {
            let mut s = PrintSettings::new();
            s.set(key, Some("TRUE"));
            set(&mut s, value);
            let case = if value {
                "true over TRUE"
            } else {
                "false over TRUE"
            };
            let getter = key.replace('-', "_");
            rows.push((format!("{member} {case}"), set_row(&s, key, &getter)));
            // C passes 7 as a gboolean: any nonzero value is TRUE.
            set(&mut s, true);
            rows.push((format!("{member} 7"), set_row(&s, key, &getter)));
        }
    }
    for value in [0, -1, 1, i32::MAX, i32::MIN] {
        let mut s = PrintSettings::new();
        s.set_number_up(value);
        rows.push((
            format!("set_number_up {value}"),
            set_row(&s, "number-up", "number_up"),
        ));
    }
    for (x, y) in [(0, 0), (-1, 5), (300, 600), (i32::MAX, i32::MIN)] {
        let mut s = PrintSettings::new();
        s.set_resolution_xy(x, y);
        let got = format!(
            "{} {} {}|{} {} {}",
            raw(&s, "resolution"),
            raw(&s, "resolution-x"),
            raw(&s, "resolution-y"),
            typed(&s, "resolution"),
            typed(&s, "resolution_x"),
            typed(&s, "resolution_y")
        );
        rows.push((format!("set_resolution_xy {x} {y}"), got));
    }
    for (case, value) in DOUBLES {
        let mut s = PrintSettings::new();
        s.set_printer_lpi(value);
        rows.push((
            format!("set_printer_lpi {case}"),
            set_row(&s, "printer-lpi", "printer_lpi"),
        ));
    }
    for (unit_name, unit) in [
        ("mm", PrintUnit::Millimeters),
        ("in", PrintUnit::Inches),
        ("pt", PrintUnit::Points),
    ] {
        for (case, value) in DOUBLES {
            let mut s = PrintSettings::new();
            s.set_paper_height(value, unit);
            let got = format!(
                "{}|{} {} {}",
                raw(&s, "paper-height"),
                typed(&s, "paper_height_mm"),
                typed(&s, "paper_height_in"),
                typed(&s, "paper_height_pt")
            );
            rows.push((format!("set_paper_height {case} {unit_name}"), got));
        }
    }
    for (index, layout) in LAYOUTS.iter().enumerate() {
        let mut s = PrintSettings::new();
        s.set_number_up_layout(*layout);
        rows.push((
            format!("set_number_up_layout {index}"),
            set_row(&s, "number-up-layout", "number_up_layout"),
        ));
    }
    for index in 0..ORIENTATIONS.len() {
        let mut s = PrintSettings::new();
        s.set_orientation(ORIENTATIONS[index]);
        rows.push((
            format!("set_orientation {index}"),
            set_row(&s, "orientation", "orientation"),
        ));
        s.set_quality(QUALITIES[index]);
        rows.push((
            format!("set_quality {index}"),
            set_row(&s, "quality", "quality"),
        ));
        s.set_print_pages(PAGES[index]);
        rows.push((
            format!("set_print_pages {index}"),
            set_row(&s, "print-pages", "print_pages"),
        ));
    }
    for index in 0..PAGE_SETS.len() {
        let mut s = PrintSettings::new();
        s.set_page_set(PAGE_SETS[index]);
        rows.push((
            format!("set_page_set {index}"),
            set_row(&s, "page-set", "page_set"),
        ));
        s.set_duplex(DUPLEXES[index]);
        rows.push((
            format!("set_duplex {index}"),
            set_row(&s, "duplex", "duplex"),
        ));
    }
    rows
}

#[test]
fn print_settings_typed_setters_store_edge_inputs_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("print settings setters at their limits");
        for (key, got) in setter_rows() {
            sweep.check(&key, "set", got.as_str(), table.want(&format!("set|{key}")));
        }
        assert_eq!(
            table
                .rows()
                .filter(|(key, _)| key.starts_with("set|"))
                .count(),
            sweep.rows(),
            "every probe setter row is swept"
        );
        sweep.finish();
    });
}

/// The probe's raw strings ("unset" = key absent) and the getters fed with them.
const RAWS: [&str; 12] = [
    "unset",
    "",
    " 7",
    "7 ",
    "12abc",
    "-3",
    "0",
    "99999999999",
    "1e3",
    "0x10",
    "abc",
    "2.9",
];
const RAW_GETTERS: [(&str, &str); 11] = [
    ("number_up", "number-up"),
    ("resolution_x", "resolution-x"),
    ("resolution_y", "resolution-y"),
    ("paper_height_mm", "paper-height"),
    ("printer_lpi", "printer-lpi"),
    ("printer", "printer"),
    ("default_source", "default-source"),
    ("media_type", "media-type"),
    ("dither", "dither"),
    ("finishings", "finishings"),
    ("output_bin", "output-bin"),
];

#[test]
fn print_settings_typed_getters_and_key_lookups_read_edge_values_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("print settings getters at their limits");
        for (getter, key) in RAW_GETTERS {
            for value in RAWS {
                let mut s = PrintSettings::new();
                if value != "unset" {
                    s.set(key, Some(value));
                }
                let row = format!("get|get_{getter} '{value}'");
                sweep.check(&row, "get", typed(&s, getter).as_str(), table.want(&row));
            }
        }
        let mut s = PrintSettings::new();
        s.set("empty-value", Some(""));
        s.set("", Some("blank-key"));
        for key in ["missing", "empty-value", "", "EMPTY-VALUE"] {
            let row = format!("get|has_key '{key}'");
            let got = format!("{} {}", u8::from(s.has_key(key)), escaped(s.get(key)));
            sweep.check(&row, "get", got.as_str(), table.want(&row));
        }
        s.unset("");
        let got = format!("{} {}", u8::from(s.has_key("")), escaped(s.get("")));
        let row = "get|has_key after unset ''";
        sweep.check(row, "get", got.as_str(), table.want(row));
        let mut a = PrintSettings::new();
        let b = PrintSettings::new();
        a.set_printer(Some("p"));
        let mut count = 0;
        b.foreach(|_, _| count += 1);
        let got = format!(
            "{} {}|{count}",
            escaped(a.get_printer()),
            escaped(b.get_printer())
        );
        sweep.check(
            "new",
            "independent",
            got.as_str(),
            table.want("new|independent"),
        );
        sweep.finish();
    });
}
