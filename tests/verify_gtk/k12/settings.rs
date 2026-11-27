//! Module: hex_toolkit.tests.verify_gtk.k12.settings
//! Purpose: Sweep GtkPrintSettings: typed defaults, the strings typed setters store, raw strings
//! read by typed getters, page ranges, paper formats, lengths, number formatting, set/unset,
//! foreach, copies and the key-file, file and GVariant round trips with their errors.
//! Created: 2026-11-24
//! Architecture: Rows come from probes/settings.out (V/probes/gtk-k12/settings.c). Each row
//! builds the same settings as the probe and prints the result in the probe's form; foreach and
//! key-file dumps are sorted because GTK's hash-table order is unspecified. PrintSettings is an
//! owned value: its lifecycle rows are a copy outliving and staying independent of its source.

use crate::gtk_k12_support::{
    KEY_FIELDS, LAYOUTS, ORIENTATIONS, d, duplex_number, flag, layout_number, orientation_number,
    page_set_number, print_pages_number, quality_number, s, scratch_dir, strescape,
};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::print_settings::{
    PaperSize, PrintDataError, PrintDuplex, PrintKeyFile, PrintPageRange, PrintPageSet, PrintPages,
    PrintQuality, PrintSettings, PrintUnit, PrintVariantDictionary, PrintVariantValue,
};
use std::path::Path;

const TABLE: &str = include_str!("probes/settings.out");
const GROUP: &str = "Print Settings";
const OTHER_GROUP: &str = "Other";
const MISSING_GROUP: &str = "Missing";
/// GLib's error domains and codes as the probe prints them.
const KEY_FILE_GROUP_NOT_FOUND: &str = "g-key-file-error-quark:4";
const KEY_FILE_PARSE: &str = "g-key-file-error-quark:1";
const FILE_NOENT: &str = "g-file-error-quark:4";

fn table() -> ProbeTable {
    ProbeTable::parse(TABLE, KEY_FIELDS)
}

/// GLib's error for HexTk's typed refusal, as the probe names it.
fn err_name(result: &Result<(), PrintDataError>) -> String {
    match result {
        Ok(()) => "ok".to_owned(),
        Err(PrintDataError::MissingGroup) => KEY_FILE_GROUP_NOT_FOUND.to_owned(),
        Err(PrintDataError::InvalidFormat { .. }) => KEY_FILE_PARSE.to_owned(),
        Err(PrintDataError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            FILE_NOENT.to_owned()
        }
        Err(other) => format!("{other:?}"),
    }
}

/// foreach as the probe dumps it: "count:k=v;k=v", sorted, values g_strescape'd.
fn dump(settings: &PrintSettings) -> String {
    let mut lines = Vec::new();
    settings.foreach(|key, value| lines.push(format!("{key}={}", strescape(value))));
    lines.sort();
    format!("{}:{}", lines.len(), lines.join(";"))
}

fn paper_text(paper: Option<PaperSize>) -> String {
    let Some(paper) = paper else {
        return "null".to_owned();
    };
    format!(
        "{}/{}/{}/{}/custom={}",
        paper.name(),
        paper.display_name(),
        d(paper.width(PrintUnit::Millimeters)),
        d(paper.height(PrintUnit::Millimeters)),
        flag(paper.is_custom())
    )
}

fn ranges_text(ranges: &[PrintPageRange]) -> String {
    let list: Vec<String> = ranges
        .iter()
        .map(|range| format!("{}..{}", range.start, range.end))
        .collect();
    format!("{}:{}", ranges.len(), list.join(","))
}

/// One typed getter in the probe's form.
fn typed(settings: &PrintSettings, getter: &str) -> String {
    let mm = PrintUnit::Millimeters;
    match getter {
        "printer" => s(settings.get_printer()),
        "orientation" => orientation_number(settings.get_orientation()).to_string(),
        "paper_width_mm" => d(settings.get_paper_width(mm)),
        "paper_height_mm" => d(settings.get_paper_height(mm)),
        "use_color" => flag(settings.get_use_color()),
        "collate" => flag(settings.get_collate()),
        "reverse" => flag(settings.get_reverse()),
        "duplex" => duplex_number(settings.get_duplex()).to_string(),
        "quality" => quality_number(settings.get_quality()).to_string(),
        "n_copies" => settings.get_n_copies().to_string(),
        "number_up" => settings.get_number_up().to_string(),
        "number_up_layout" => layout_number(settings.get_number_up_layout()).to_string(),
        "resolution" => settings.get_resolution().to_string(),
        "resolution_x" => settings.get_resolution_x().to_string(),
        "resolution_y" => settings.get_resolution_y().to_string(),
        "printer_lpi" => d(settings.get_printer_lpi()),
        "scale" => d(settings.get_scale()),
        "print_pages" => print_pages_number(settings.get_print_pages()).to_string(),
        "page_set" => page_set_number(settings.get_page_set()).to_string(),
        "default_source" => s(settings.get_default_source()),
        "media_type" => s(settings.get_media_type()),
        "dither" => s(settings.get_dither()),
        "finishings" => s(settings.get_finishings()),
        "output_bin" => s(settings.get_output_bin()),
        "paper_size" => paper_text(settings.get_paper_size()),
        "page_ranges" => ranges_text(&settings.get_page_ranges()),
        other => panic!("unknown getter {other}"),
    }
}

/// The settings key a probe raw group writes.
fn raw_key(group: &str) -> Option<&'static str> {
    Some(match group {
        "use_color" => "use-color",
        "collate" => "collate",
        "reverse" => "reverse",
        "n_copies" => "n-copies",
        "resolution" => "resolution",
        "scale" => "scale",
        "printer_lpi" => "printer-lpi",
        "orientation" => "orientation",
        "duplex" => "duplex",
        "quality" => "quality",
        "print_pages" => "print-pages",
        "page_set" => "page-set",
        "number_up_layout" => "number-up-layout",
        "page_ranges" => "page-ranges",
        _ => return None,
    })
}

fn split_case(key: &str) -> (&str, &str) {
    key.split_once('|').expect("group|case key")
}

/// The typed setter call the probe names, with the getter it reads back.
fn apply_typed(settings: &mut PrintSettings, name: &str) -> &'static str {
    let custom = PaperSize::new_custom("card", "Card", 85.0, 55.0, PrintUnit::Millimeters);
    let a4 = PaperSize::new(Some("iso_a4"));
    if let Some(index) = name.strip_prefix("number_up_layout_") {
        let index: usize = index.parse().expect("layout index");
        settings.set_number_up_layout(LAYOUTS[index]);
        return "number_up_layout";
    }
    match name {
        "printer" => settings.set_printer(Some("Print to File")),
        "printer_null" => {
            settings.set_printer(Some("x"));
            settings.set_printer(None);
        }
        "orientation_portrait" => settings.set_orientation(ORIENTATIONS[0]),
        "orientation_landscape" => settings.set_orientation(ORIENTATIONS[1]),
        "orientation_rportrait" => settings.set_orientation(ORIENTATIONS[2]),
        "orientation_rlandscape" => settings.set_orientation(ORIENTATIONS[3]),
        "paper_width_in" => {
            settings.set_paper_width(8.5, PrintUnit::Inches);
            return "paper_width_mm";
        }
        "paper_height_pt" => {
            settings.set_paper_height(72.0, PrintUnit::Points);
            return "paper_height_mm";
        }
        "use_color_false" => settings.set_use_color(false),
        "use_color_true" => settings.set_use_color(true),
        "collate_false" => settings.set_collate(false),
        "reverse_true" => settings.set_reverse(true),
        "duplex_simplex" => settings.set_duplex(PrintDuplex::Simplex),
        "duplex_horizontal" => settings.set_duplex(PrintDuplex::Horizontal),
        "duplex_vertical" => settings.set_duplex(PrintDuplex::Vertical),
        "quality_low" => settings.set_quality(PrintQuality::Low),
        "quality_normal" => settings.set_quality(PrintQuality::Normal),
        "quality_high" => settings.set_quality(PrintQuality::High),
        "quality_draft" => settings.set_quality(PrintQuality::Draft),
        "n_copies" => settings.set_n_copies(3),
        "n_copies_zero" => settings.set_n_copies(0),
        "n_copies_negative" => settings.set_n_copies(-2),
        "number_up" => settings.set_number_up(4),
        "resolution" => settings.set_resolution(600),
        "resolution_xy" => settings.set_resolution_xy(300, 1200),
        "resolution_xy_x" => {
            settings.set_resolution_xy(300, 1200);
            return "resolution_x";
        }
        "resolution_xy_y" => {
            settings.set_resolution_xy(300, 1200);
            return "resolution_y";
        }
        "resolution_zero" => {
            settings.set_resolution(0);
            return "resolution_x";
        }
        "printer_lpi" => settings.set_printer_lpi(133.5),
        "scale" => settings.set_scale(50.0),
        "scale_negative" => settings.set_scale(-25.5),
        "print_pages_all" => settings.set_print_pages(PrintPages::All),
        "print_pages_current" => settings.set_print_pages(PrintPages::Current),
        "print_pages_ranges" => settings.set_print_pages(PrintPages::Ranges),
        "print_pages_selection" => settings.set_print_pages(PrintPages::Selection),
        "page_set_all" => settings.set_page_set(PrintPageSet::All),
        "page_set_even" => settings.set_page_set(PrintPageSet::Even),
        "page_set_odd" => settings.set_page_set(PrintPageSet::Odd),
        "default_source" => settings.set_default_source(Some("tray-1")),
        "media_type" => settings.set_media_type(Some("stationery")),
        "dither" => settings.set_dither(Some("fine")),
        "finishings" => settings.set_finishings(Some("staple")),
        "output_bin" => settings.set_output_bin(Some("top")),
        "output_bin_empty" => settings.set_output_bin(Some("")),
        "page_ranges_single" => settings.set_page_ranges(&[PrintPageRange { start: 0, end: 0 }]),
        "page_ranges_three" => settings.set_page_ranges(&[
            PrintPageRange { start: 1, end: 3 },
            PrintPageRange { start: 5, end: 5 },
            PrintPageRange { start: 7, end: 9 },
        ]),
        "page_ranges_none" => settings.set_page_ranges(&[]),
        "page_ranges_odd" => settings.set_page_ranges(&[
            PrintPageRange { start: -1, end: 2 },
            PrintPageRange { start: 4, end: 2 },
        ]),
        "paper_size_a4" => settings.set_paper_size(Some(&a4)),
        "paper_size_letter" => settings.set_paper_size(Some(&PaperSize::new(Some("na_letter")))),
        "paper_size_custom" => settings.set_paper_size(Some(&custom)),
        "paper_size_ppd" => settings.set_paper_size(Some(&PaperSize::new_from_ppd(
            "Odd", "Odd 3x5", 216.0, 360.0,
        ))),
        "paper_size_null" => {
            settings.set_paper_size(Some(&custom));
            settings.set_paper_size(None);
        }
        "paper_size_custom_then_a4" => {
            settings.set_paper_size(Some(&custom));
            settings.set_paper_size(Some(&a4));
        }
        "length_in" => settings.set_length("my-len", 2.0, PrintUnit::Inches),
        "double_tenth" => settings.set_double("d", 0.1),
        "double_big" => settings.set_double("d", 1e20),
        "double_small" => settings.set_double("d", 1e-5),
        "double_mixed" => settings.set_double("d", 123_456_789.125),
        "double_negzero" => settings.set_double("d", -0.0),
        "double_margin" => settings.set_double("d", 6.35),
        "double_inf" => settings.set_double("d", f64::INFINITY),
        "int_min" => settings.set_int("i", i32::MIN),
        "bool_true" => settings.set_bool("b", true),
        "bool_false" => settings.set_bool("b", false),
        "set_empty_value" => settings.set("k", Some("")),
        "set_null_unsets" => {
            settings.set("k", Some("v"));
            settings.set("k", None);
        }
        "unset" => {
            settings.set("k", Some("v"));
            settings.unset("k");
        }
        "unset_absent" => {
            settings.unset("absent");
        }
        "replace" => {
            settings.set("k", Some("v"));
            settings.set("k", Some("w"));
        }
        other => panic!("unknown typed row {other}"),
    }
    match name {
        n if n.starts_with("orientation") => "orientation",
        n if n.starts_with("use_color") => "use_color",
        n if n.starts_with("collate") => "collate",
        n if n.starts_with("reverse") => "reverse",
        n if n.starts_with("duplex") => "duplex",
        n if n.starts_with("quality") => "quality",
        n if n.starts_with("n_copies") => "n_copies",
        n if n.starts_with("number_up") => "number_up",
        n if n.starts_with("resolution") => "resolution",
        n if n.starts_with("printer_lpi") => "printer_lpi",
        n if n.starts_with("scale") => "scale",
        n if n.starts_with("print_pages") => "print_pages",
        n if n.starts_with("page_set") => "page_set",
        n if n.starts_with("default_source") => "default_source",
        n if n.starts_with("media_type") => "media_type",
        n if n.starts_with("dither") => "dither",
        n if n.starts_with("finishings") => "finishings",
        n if n.starts_with("output_bin") => "output_bin",
        n if n.starts_with("page_ranges") => "page_ranges",
        n if n.starts_with("paper_size") => "paper_size",
        _ => "printer",
    }
}

#[test]
fn print_settings_defaults_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("PrintSettings defaults");
    let fresh = PrintSettings::new();
    for (key, want) in table.rows() {
        let (group, case) = split_case(key);
        let got = match group {
            "default" => typed(&fresh, case),
            "default_has" => flag(fresh.has_key(case)),
            "default_dump" => dump(&fresh),
            _ => continue,
        };
        sweep.check(case, group, got, want.to_owned());
    }
    sweep.finish();
}

/// The typed-setter rows whose name the filter accepts.
fn typed_sweep(title: &str, accept: impl Fn(&str) -> bool) {
    let table = table();
    let mut sweep = Sweep::new(title);
    for (key, want) in table.rows() {
        let (group, case) = split_case(key);
        if group != "typed" || !accept(case) {
            continue;
        }
        let mut settings = PrintSettings::new();
        let getter = apply_typed(&mut settings, case);
        let got = format!("{}|{}", dump(&settings), typed(&settings, getter));
        sweep.check(case, "typed setter", got, want.to_owned());
    }
    sweep.finish();
}

const TEXT_AND_FLAG_PREFIXES: [&str; 9] = [
    "printer",
    "default_source",
    "media_type",
    "dither",
    "finishings",
    "output_bin",
    "use_color",
    "collate",
    "reverse",
];
const ENUM_PREFIXES: [&str; 6] = [
    "orientation",
    "duplex",
    "quality",
    "print_pages",
    "page_set",
    "number_up_layout",
];
const NUMBER_PREFIXES: [&str; 7] = [
    "n_copies",
    "resolution",
    "printer_lpi",
    "scale",
    "paper_width",
    "paper_height",
    "number_up",
];
const GENERIC_PREFIXES: [&str; 7] = [
    "length", "double", "int_", "bool_", "set_", "unset", "replace",
];

fn starts_with_any(case: &str, prefixes: &[&str]) -> bool {
    prefixes.iter().any(|prefix| case.starts_with(prefix))
}

#[test]
fn print_settings_text_and_flag_setters_store_gtk_strings() {
    typed_sweep("PrintSettings text and flag setters", |case| {
        starts_with_any(case, &TEXT_AND_FLAG_PREFIXES) && !case.starts_with("printer_lpi")
    });
}

#[test]
fn print_settings_enum_setters_store_gtk_tokens() {
    typed_sweep("PrintSettings enum setters", |case| {
        starts_with_any(case, &ENUM_PREFIXES)
    });
}

#[test]
fn print_settings_number_setters_store_gtk_numbers() {
    typed_sweep("PrintSettings number setters", |case| {
        starts_with_any(case, &NUMBER_PREFIXES) && !case.starts_with("number_up_layout")
    });
}

#[test]
fn print_settings_paper_and_range_setters_store_gtk_keys() {
    typed_sweep("PrintSettings paper and range setters", |case| {
        case.starts_with("paper_size") || case.starts_with("page_ranges")
    });
}

#[test]
fn print_settings_generic_setters_format_and_unset_like_gtk() {
    typed_sweep("PrintSettings generic setters", |case| {
        starts_with_any(case, &GENERIC_PREFIXES)
    });
}

/// Raw strings of the probe groups listed, read by their getters.
fn raw_sweep(title: &str, groups: &[&str]) {
    let table = table();
    let mut sweep = Sweep::new(title);
    for (key, want) in table.rows() {
        let (group, value) = split_case(key);
        if !groups.contains(&group) {
            continue;
        }
        let mut settings = PrintSettings::new();
        let got = match group {
            "get_bool" => {
                settings.set("b", Some(value));
                flag(settings.get_bool("b"))
            }
            "get_int" => {
                settings.set("i", Some(value));
                format!(
                    "{}|{}",
                    settings.get_int("i"),
                    settings.get_int_with_default("i", 42)
                )
            }
            "get_double" => {
                settings.set("d", Some(value));
                format!(
                    "{}|{}|{}",
                    d(settings.get_double("d")),
                    d(settings.get_double_with_default("d", 4.5)),
                    d(settings.get_length("d", PrintUnit::Inches))
                )
            }
            group => match raw_key(group) {
                Some(raw) => {
                    settings.set(raw, Some(value));
                    typed(&settings, group)
                }
                None => continue,
            },
        };
        sweep.check(group, value, got, want.to_owned());
    }
    sweep.finish();
}

#[test]
fn print_settings_bool_getters_accept_only_exact_tokens() {
    raw_sweep(
        "PrintSettings bool getters",
        &["get_bool", "use_color", "collate", "reverse"],
    );
}

#[test]
fn print_settings_int_getters_wrap_like_atoi() {
    raw_sweep(
        "PrintSettings int getters",
        &["get_int", "n_copies", "resolution"],
    );
}

#[test]
fn print_settings_double_getters_parse_like_g_ascii_strtod() {
    raw_sweep(
        "PrintSettings double getters",
        &["get_double", "scale", "printer_lpi"],
    );
}

#[test]
fn print_settings_enum_getters_accept_only_gtk_tokens() {
    raw_sweep(
        "PrintSettings enum getters",
        &[
            "orientation",
            "duplex",
            "quality",
            "print_pages",
            "page_set",
            "number_up_layout",
        ],
    );
}

#[test]
fn print_settings_page_ranges_parse_like_gtk() {
    raw_sweep("PrintSettings page ranges", &["page_ranges"]);
}

#[test]
fn print_settings_paper_formats_and_lengths_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("PrintSettings paper formats and lengths");
    for (key, want) in table.rows() {
        let (group, case) = split_case(key);
        if group != "paper_format" {
            continue;
        }
        let mut settings = PrintSettings::new();
        match case.strip_suffix(" no size") {
            Some(format) => settings.set("paper-format", Some(format)),
            None => {
                settings.set("paper-format", Some(case));
                settings.set("paper-width", Some("85"));
                settings.set("paper-height", Some("55"));
            }
        }
        sweep.check(
            case,
            "get_paper_size",
            typed(&settings, "paper_size"),
            want.to_owned(),
        );
    }
    let mut settings = PrintSettings::new();
    settings.set_length("l", 25.4, PrintUnit::Millimeters);
    let mut lengths = vec![
        ("mm->in", d(settings.get_length("l", PrintUnit::Inches))),
        ("mm->pt", d(settings.get_length("l", PrintUnit::Points))),
    ];
    settings.set_length("l", 144.0, PrintUnit::Points);
    lengths.push(("pt raw", s(settings.get("l"))));
    lengths.push((
        "pt->mm",
        d(settings.get_length("l", PrintUnit::Millimeters)),
    ));
    lengths.push((
        "absent",
        d(settings.get_length("absent", PrintUnit::Inches)),
    ));
    settings.set_paper_width(100.0, PrintUnit::Millimeters);
    lengths.push((
        "paper_width in",
        d(settings.get_paper_width(PrintUnit::Inches)),
    ));
    lengths.push((
        "paper_width pt",
        d(settings.get_paper_width(PrintUnit::Points)),
    ));
    for (case, got) in lengths {
        sweep.check(
            case,
            "length",
            got,
            table.want(&format!("length|{case}")).to_owned(),
        );
    }
    sweep.finish();
}

#[test]
fn print_settings_copy_outlives_and_stays_independent_of_its_source() {
    let table = table();
    let mut sweep = Sweep::new("PrintSettings copy");
    let mut source = PrintSettings::new();
    source.set("a", Some("1"));
    source.set_n_copies(2);
    let mut copy = source.clone();
    source.set("a", Some("changed"));
    source.set("b", Some("added"));
    let want = |case: &str| table.want(&format!("copy|{case}")).to_owned();
    sweep.check(
        "source",
        "after change",
        dump(&source),
        want("source after change"),
    );
    sweep.check(
        "copy",
        "after source change",
        dump(&copy),
        want("copy after source change"),
    );
    drop(source);
    let survived = format!("{}|{}", dump(&copy), copy.get_n_copies());
    sweep.check(
        "copy",
        "after source dropped",
        survived,
        want("copy after source freed"),
    );
    copy.set("c", Some("3"));
    sweep.check("copy", "writable", dump(&copy), want("copy writable"));
    survivor_members(&table, &mut sweep, &copy);
    sweep.finish();
}

/// Every typed getter and setter, the generic accessors and the serializers on a copy whose
/// source is gone, against GTK's rows (its extra keys only change get_n_copies).
fn survivor_members(table: &ProbeTable, sweep: &mut Sweep, survivor: &PrintSettings) {
    for (key, want) in table.rows() {
        let (group, case) = split_case(key);
        match group {
            "default" if case != "n_copies" => {
                sweep.check(
                    case,
                    "survivor default",
                    typed(survivor, case),
                    want.to_owned(),
                );
            }
            "typed" => {
                let mut settings = survivor.clone();
                let getter = apply_typed(&mut settings, case);
                let want_value = want.rsplit_once('|').map_or(want, |(_, value)| value);
                sweep.check(
                    case,
                    "survivor setter",
                    typed(&settings, getter),
                    want_value.to_owned(),
                );
            }
            _ => {}
        }
    }
    let mut settings = survivor.clone();
    settings.set_int("i", -7);
    settings.set_double("d", 2.5);
    settings.set_bool("b", true);
    settings.set_length("l", 1.0, PrintUnit::Inches);
    let generic = format!(
        "{}|{}|{}|{}|{}|{}",
        settings.get_int("i"),
        settings.get_int_with_default("absent", 9),
        d(settings.get_double("d")),
        d(settings.get_double_with_default("absent", 1.5)),
        flag(settings.get_bool("b")),
        d(settings.get_length("l", PrintUnit::Millimeters))
    );
    sweep.check(
        "generic",
        "survivor",
        generic,
        "-7|9|2.500000|1.500000|1|25.400000".to_owned(),
    );
    sweep.check(
        "has_key",
        "survivor",
        flag(settings.has_key("a")),
        "1".to_owned(),
    );
    sweep.check(
        "unset",
        "survivor",
        flag(settings.unset("a") && !settings.has_key("a")),
        "1".to_owned(),
    );
    let mut file = PrintKeyFile::new();
    survivor.to_key_file(&mut file, None).unwrap();
    sweep.check(
        "to_key_file",
        "survivor",
        file.get(GROUP, "a").unwrap_or("").to_owned(),
        "1".to_owned(),
    );
    let variant = survivor.to_gvariant();
    sweep.check(
        "to_gvariant",
        "survivor",
        PrintSettings::new_from_gvariant(&variant),
        survivor.clone(),
    );
    let path = scratch_dir("settings-survivor").join("survivor.ini");
    survivor.to_file(&path).unwrap();
    sweep.check(
        "to_file",
        "survivor",
        PrintSettings::new_from_file(&path).unwrap(),
        survivor.clone(),
    );
}

/// The probe's settings for the key-file, file and GVariant rows.
fn sample() -> PrintSettings {
    let mut settings = PrintSettings::new();
    settings.set("printer", Some("Print to File"));
    settings.set("lead", Some("  spaced"));
    settings.set("multi", Some("a\nb\tc\\d"));
    settings.set_scale(75.0);
    settings
}

/// One key-file group as the probe dumps it: sorted "key=raw value" lines.
fn group_dump(file: &PrintKeyFile, group: &str) -> String {
    let Some(keys) = file.keys(group) else {
        return "nogroup".to_owned();
    };
    let mut lines: Vec<String> = keys
        .iter()
        .map(|key| format!("{key}={}", file.get_value(group, key).unwrap_or("")))
        .collect();
    lines.sort();
    lines.join(";")
}

/// The groups of a key file in order, read back from its serialized form.
fn groups_of(file: &PrintKeyFile) -> String {
    let bytes = file.to_bytes();
    let text = String::from_utf8_lossy(&bytes);
    let groups: Vec<&str> = text
        .lines()
        .filter_map(|line| line.strip_prefix('[')?.strip_suffix(']'))
        .collect();
    groups.join(";")
}

fn loaded(result: Result<PrintSettings, PrintDataError>) -> (String, String) {
    match result {
        Ok(settings) => ("ok".to_owned(), dump(&settings)),
        Err(error) => (err_name(&Err(error)), "null".to_owned()),
    }
}

#[test]
fn print_settings_key_file_and_file_round_trips_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("PrintSettings key file and file");
    let want = |case: &str| table.want(case).to_owned();
    let settings = sample();
    let mut file = PrintKeyFile::new();
    settings.to_key_file(&mut file, None).unwrap();
    let got = format!("{}|{}", groups_of(&file), group_dump(&file, GROUP));
    sweep.check(
        "to_key_file",
        "default group",
        got,
        want("keyfile|to default group"),
    );
    settings.to_key_file(&mut file, Some(OTHER_GROUP)).unwrap();
    let got = format!("{}|{}", groups_of(&file), group_dump(&file, OTHER_GROUP));
    sweep.check(
        "to_key_file",
        "named group",
        got,
        want("keyfile|to named group"),
    );
    let (status, values) = loaded(PrintSettings::new_from_key_file(&file, None));
    sweep.check(
        "new_from_key_file",
        "round trip",
        format!("{status}|{values}"),
        want("keyfile|round trip"),
    );
    let (status, values) = loaded(PrintSettings::new_from_key_file(&file, Some(MISSING_GROUP)));
    sweep.check(
        "new_from_key_file",
        "missing group",
        format!("{status}|{values}"),
        want("keyfile|missing group"),
    );
    let mut merge = PrintSettings::new();
    merge.set("kept", Some("yes"));
    merge.set("printer", Some("old"));
    let result = merge.load_key_file(&file, Some(OTHER_GROUP));
    let got = format!(
        "{}|{}|{}",
        flag(result.is_ok()),
        err_name(&result),
        dump(&merge)
    );
    sweep.check("load_key_file", "merges", got, want("keyfile|load merges"));
    let result = merge.load_key_file(&file, Some(MISSING_GROUP));
    let got = format!(
        "{}|{}|{}",
        flag(result.is_ok()),
        err_name(&result),
        dump(&merge)
    );
    sweep.check(
        "load_key_file",
        "missing group",
        got,
        want("keyfile|load missing group"),
    );
    let hand = PrintKeyFile::from_bytes(
        b"[Print Settings]\nescaped=\\sone\\ttwo\nbad=x\\qy\nplain= pad \n",
    )
    .unwrap();
    let (status, values) = loaded(PrintSettings::new_from_key_file(&hand, None));
    sweep.check(
        "new_from_key_file",
        "escapes",
        format!("{status}|{values}"),
        want("keyfile|escapes"),
    );

    let directory = scratch_dir("settings-files");
    let path = directory.join("settings.ini");
    let result = settings.to_file(&path);
    sweep.check(
        "to_file",
        "written",
        format!("{}|{}", flag(result.is_ok()), err_name(&result)),
        want("file|to_file"),
    );
    let disk = PrintKeyFile::from_file(&path).unwrap();
    let got = format!("{}|{}", groups_of(&disk), group_dump(&disk, GROUP));
    sweep.check("to_file", "contents", got, want("file|written groups"));
    let (status, values) = loaded(PrintSettings::new_from_file(&path));
    sweep.check(
        "new_from_file",
        "round trip",
        format!("{status}|{values}"),
        want("file|new_from_file"),
    );
    let missing = match PrintSettings::new_from_file(directory.join("absent.ini")) {
        Ok(_) => "ok|obj".to_owned(),
        Err(error) => format!("{}|null", err_name(&Err(error))),
    };
    sweep.check(
        "new_from_file",
        "missing file",
        missing,
        want("file|missing file"),
    );
    let other = directory.join("nogroup.ini");
    let mut keep = PrintSettings::new();
    keep.set("x", Some("1"));
    for (case, contents) in [
        ("load without group", "[Something]\na=1\n"),
        ("load malformed", "not a key file\n"),
    ] {
        std::fs::write(&other, contents).unwrap();
        let result = keep.load_file(&other);
        let got = format!(
            "{}|{}|{}",
            flag(result.is_ok()),
            err_name(&result),
            dump(&keep)
        );
        sweep.check("load_file", case, got, want(&format!("file|{case}")));
    }
    let result = settings.to_file(directory.join("no/such/dir/s.ini"));
    let got = format!("{}|{}", flag(result.is_ok()), err_name(&result));
    sweep.check(
        "to_file",
        "bad directory",
        got,
        want("file|to_file bad dir"),
    );
    assert!(
        !Path::new(&directory.join("no")).exists(),
        "a failed write creates nothing"
    );
    sweep.finish();
}

/// GVariant's text form of an a{sv} of strings, entries sorted.
fn variant_entries(text: &str) -> Vec<String> {
    let inner = text
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
        .expect("an a{sv} dictionary");
    let mut entries: Vec<String> = inner.split(", ").map(str::to_owned).collect();
    entries.sort();
    entries
}

#[test]
fn print_settings_gvariant_round_trip_matches_gtk() {
    let table = table();
    let mut sweep = Sweep::new("PrintSettings GVariant");
    let settings = sample();
    let dictionary = settings.to_gvariant();
    let mut got: Vec<String> = dictionary
        .entries()
        .map(|(key, value)| match value {
            PrintVariantValue::String(text) => format!("'{key}': <'{}'>", strescape(text)),
            other => format!("'{key}': {other:?}"),
        })
        .collect();
    got.sort();
    let want = table.want("gvariant|to");
    let (kind, text) = want.split_once('|').expect("type|text");
    sweep.check("to_gvariant", "type", "a{sv}", kind);
    sweep.check("to_gvariant", "entries", got, variant_entries(text));
    let back = PrintSettings::new_from_gvariant(&dictionary);
    sweep.check(
        "new_from_gvariant",
        "round trip",
        dump(&back),
        table.want("gvariant|round trip").to_owned(),
    );
    let mut mixed = PrintVariantDictionary::new();
    mixed.insert("text", PrintVariantValue::String("s".to_owned()));
    mixed.insert("number", PrintVariantValue::Integer(5));
    mixed.insert("real", PrintVariantValue::Double(1.5));
    mixed.insert("flag", PrintVariantValue::Bool(true));
    let back = PrintSettings::new_from_gvariant(&mixed);
    sweep.check(
        "new_from_gvariant",
        "mixed types",
        dump(&back),
        table.want("gvariant|mixed types").to_owned(),
    );
    let back = PrintSettings::new_from_gvariant(&PrintVariantDictionary::new());
    sweep.check(
        "new_from_gvariant",
        "empty",
        dump(&back),
        table.want("gvariant|empty").to_owned(),
    );
    let empty = PrintSettings::new().to_gvariant().entries().count();
    sweep.check(
        "to_gvariant",
        "empty",
        empty.to_string(),
        table.want("gvariant|to empty").to_owned(),
    );
    sweep.finish();
}
