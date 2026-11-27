//! Module: hex_toolkit.tests.verify_gtk.k12.paper
//! Purpose: Sweep GtkPaperSize: the name, full PWG name, custom, PPD and IPP constructors, names,
//! sizes in every unit, flags, default margins, equality, set_size, copies, the default size,
//! the paper lists and the key-file and GVariant round trips with their errors; also the
//! GKeyFile value escaping every print key file shares.
//! Created: 2026-11-24
//! Architecture: Rows come from probes/paper.out and probes/keyfile.out (V/probes/gtk-k12). The
//! custom paper list reads a copy of the probe fixture's custom-papers file through explicit
//! CustomPaperFiles, never the process HOME. Display names use the C translation context.

use crate::gtk_k12_support::{KEY_FIELDS, c_translations, d, flag, s, scratch_dir, strescape};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::localization::TranslationContext;
use hex_toolkit::print_settings::{
    CustomPaperFiles, PaperDefaults, PaperSize, PrintDataError, PrintKeyFile, PrintSettings,
    PrintUnit, PrintVariantDictionary, PrintVariantValue,
};

const TABLE: &str = include_str!("probes/paper.out");
const KEY_FILE_TABLE: &str = include_str!("probes/keyfile.out");
const GROUP: &str = "Paper";
/// GTK returns paper_names + -1 (the byte before its name table, an empty string) as the PPD
/// name of catalogue papers without one; HexTk reports no PPD name for them.
const NO_PPD_GTK: &str = "";
const NO_PPD_HEX: &str = "null";
/// The custom-papers file of V/probes/gtk-k12/fixture.sh: one valid page, one broken group.
const CUSTOM_PAPERS: &str = "[Custom 1]\nName=custom_card\nDisplayName=Card\nWidth=85\nHeight=55\n\
MarginTop=1\nMarginBottom=2\nMarginLeft=3\nMarginRight=4\n\n[Broken]\nName=broken\nWidth=x\n";
/// The GKeyFile probe's inputs, in row order.
const ESCAPE_CASES: [&str; 15] = [
    "  spaced",
    "\tlead tab",
    "a\tb",
    "\n x",
    "\r\tz",
    "a  b ",
    "\\ x",
    " \\",
    "x\ny\n",
    "",
    " ",
    "\t",
    "semi;colon",
    "a=b",
    "#hash",
];

fn table() -> ProbeTable {
    ProbeTable::parse(TABLE, KEY_FIELDS)
}

/// The probe's info() line for one paper.
fn info(paper: Option<&PaperSize>, translations: &TranslationContext) -> String {
    let Some(paper) = paper else {
        return "null".to_owned();
    };
    let (mm, inch, pt) = (PrintUnit::Millimeters, PrintUnit::Inches, PrintUnit::Points);
    let display = paper
        .get_display_name_with_context(translations)
        .expect("display name");
    [
        paper.name().to_owned(),
        display,
        s(paper.ppd_name()),
        d(paper.width(mm)),
        d(paper.height(mm)),
        d(paper.width(inch)),
        d(paper.height(inch)),
        d(paper.width(pt)),
        d(paper.height(pt)),
        format!("custom={}", flag(paper.is_custom())),
        format!("ipp={}", flag(paper.is_ipp())),
        d(paper.default_top_margin(mm)),
        d(paper.default_bottom_margin(mm)),
        d(paper.default_left_margin(mm)),
        d(paper.default_right_margin(mm)),
    ]
    .join("|")
}

/// GTK's row with its UB empty PPD name replaced by HexTk's absent one (see NO_PPD_GTK).
fn expected(want: &str) -> String {
    let mut fields: Vec<&str> = want.split('|').collect();
    if fields.len() > 2 && fields[2] == NO_PPD_GTK {
        fields[2] = NO_PPD_HEX;
    }
    fields.join("|")
}

fn split_case(key: &str) -> (&str, &str) {
    key.split_once('|').expect("group|case key")
}

/// GLib's error for a paper key-file refusal, as the probe names it.
fn paper_error(error: &PrintDataError) -> String {
    match error {
        PrintDataError::MissingGroup | PrintDataError::MissingValue("Name") => {
            "gtk-print-error-quark:3".to_owned()
        }
        PrintDataError::MissingValue(_) => "g-key-file-error-quark:3".to_owned(),
        PrintDataError::InvalidNumber => "g-key-file-error-quark:5".to_owned(),
        other => format!("{other:?}"),
    }
}

fn loaded(result: Result<PaperSize, PrintDataError>, translations: &TranslationContext) -> String {
    match result {
        Ok(paper) => format!("ok|{}", info(Some(&paper), translations)),
        Err(error) => format!("{}|null", paper_error(&error)),
    }
}

fn custom(name: &str) -> PaperSize {
    let (display, width, height, unit) = match name {
        "card" => ("Card", 85.0, 55.0, PrintUnit::Millimeters),
        "inch" => ("Inch", 4.0, 6.0, PrintUnit::Inches),
        "pts" => ("Points", 144.0, 288.0, PrintUnit::Points),
        "zero" => ("Zero", 0.0, 0.0, PrintUnit::Millimeters),
        "neg" => ("Negative", -10.0, 20.0, PrintUnit::Millimeters),
        "iso_a4" => ("Looks standard", 210.0, 297.0, PrintUnit::Millimeters),
        "empty" => ("", 10.0, 10.0, PrintUnit::Millimeters),
        other => panic!("unknown custom row {other}"),
    };
    PaperSize::new_custom(name, display, width, height, unit)
}

fn ppd(name: &str) -> PaperSize {
    let (display, width, height) = match name {
        "A4" => ("A4", 595.0, 842.0),
        "Letter" => ("Letter", 612.0, 792.0),
        "A4.Transverse" => ("A4 T", 842.0, 595.0),
        "Comm10" => ("Env 10", 297.0, 684.0),
        "DL" => ("DL", 312.0, 624.0),
        "Monarch" => ("M", 279.0, 540.0),
        "EnvC5" => ("C5", 459.0, 649.0),
        "Odd" => ("Odd 3x5", 216.0, 360.0),
        "Weird" => ("Weird", 100.0, 200.0),
        "Odd2" => ("12x18", 864.0, 1296.0),
        "Postcard" => ("Post", 283.0, 420.0),
        other => panic!("unknown ppd row {other}"),
    };
    PaperSize::new_from_ppd(name, display, width, height)
}

/// The probe's IPP rows: "<index> <name>" with the sizes it passed.
fn ipp(case: &str) -> PaperSize {
    let (_, name) = case.split_once(' ').expect("index name");
    let (width, height) = match case {
        "0 iso_a4" => (595.28, 841.89),
        "1 na_letter" | "6 Letter" => (612.0, 792.0),
        "2 iso_a4_210x297mm" | "3 oddname" => (595.0, 842.0),
        "4 oddname2" | "5 iso_a4" => (100.0, 100.0),
        other => panic!("unknown ipp row {other}"),
    };
    PaperSize::new_from_ipp_with_context(name, width, height, &c_translations()).expect("ipp")
}

/// The constructor rows of the listed probe groups: names, sizes, flags and default margins.
fn constructor_sweep(title: &str, groups: &[&str]) {
    let table = table();
    let c = c_translations();
    let a4_locale = PaperDefaults::from_locale(Some("C"), Some((210, 297)));
    let mut sweep = Sweep::new(title);
    for (key, want) in table.rows() {
        let (group, case) = split_case(key);
        if !groups.contains(&group) {
            continue;
        }
        let paper = match group {
            "new" if case == "NULL" => PaperSize::new_with_defaults(None, &a4_locale),
            "new" => PaperSize::new(Some(case)),
            "custom" => custom(case),
            "ppd" => ppd(case),
            "ipp" => ipp(case),
            _ => continue,
        };
        sweep.check(group, case, info(Some(&paper), &c), expected(want));
    }
    if groups.contains(&"new") {
        sweep.check(
            "get_default",
            "C locale (A4 paper)",
            PaperSize::new_with_defaults(None, &a4_locale)
                .name()
                .to_owned(),
            table.want("get_default|default").to_owned(),
        );
    }
    sweep.finish();
}

#[test]
fn paper_size_new_by_name_matches_gtk() {
    constructor_sweep("PaperSize::new", &["new"]);
}

#[test]
fn paper_size_new_custom_matches_gtk() {
    constructor_sweep("PaperSize::new_custom", &["custom"]);
}

#[test]
fn paper_size_new_from_ppd_matches_gtk() {
    constructor_sweep("PaperSize::new_from_ppd", &["ppd"]);
}

#[test]
fn paper_size_new_from_ipp_matches_gtk() {
    constructor_sweep("PaperSize::new_from_ipp", &["ipp"]);
}

#[test]
fn paper_size_equality_set_size_and_copies_match_gtk() {
    let table = table();
    let c = c_translations();
    let mut sweep = Sweep::new("PaperSize equality, set_size and copies");
    let want = |key: &str| expected(table.want(key));
    let mut a4 = PaperSize::new(Some("iso_a4"));
    let letter = PaperSize::new(Some("na_letter"));
    let mut c1 = PaperSize::new_custom("same", "One", 10.0, 10.0, PrintUnit::Millimeters);
    let c2 = PaperSize::new_custom("same", "Two", 20.0, 30.0, PrintUnit::Millimeters);
    let mut pa4 = ppd("A4");
    let mut ia4 = PaperSize::new_from_ipp_with_context("iso_a4", 595.0, 842.0, &c).unwrap();
    let pairs = [
        ("a4 a4", a4.is_equal(&a4)),
        (
            "a4 full name",
            a4.is_equal(&PaperSize::new(Some("iso_a4_210x297mm"))),
        ),
        ("a4 letter", a4.is_equal(&letter)),
        ("custom same name", c1.is_equal(&c2)),
        ("custom named a4", a4.is_equal(&custom("iso_a4"))),
        ("ppd a4", a4.is_equal(&pa4)),
        ("ipp a4", a4.is_equal(&ia4)),
    ];
    for (case, got) in pairs {
        sweep.check(
            "is_equal",
            case,
            flag(got),
            want(&format!("is_equal|{case}")),
        );
    }
    let accepted = c1.set_size(2.0, 3.0, PrintUnit::Inches).is_ok();
    sweep.check("set_size", "custom accepted", accepted, true);
    sweep.check(
        "set_size",
        "custom",
        info(Some(&c1), &c),
        want("set_size|custom"),
    );
    let _ = c1.set_size(-5.0, 0.0, PrintUnit::Millimeters);
    sweep.check(
        "set_size",
        "custom negative",
        info(Some(&c1), &c),
        want("set_size|custom negative"),
    );
    for (case, paper) in [
        ("standard", &mut a4),
        ("ppd standard", &mut pa4),
        ("ipp", &mut ia4),
    ] {
        let refused = matches!(
            paper.set_size(100.0, 100.0, PrintUnit::Millimeters),
            Err(PrintDataError::NotCustom)
        );
        sweep.check("set_size", case, refused, true);
        sweep.check(
            "set_size",
            case,
            info(Some(paper), &c),
            want(&format!("set_size|{case}")),
        );
    }
    let mut source = PaperSize::new_custom("src", "Source", 50.0, 60.0, PrintUnit::Millimeters);
    let copy = source.clone();
    source.set_size(70.0, 80.0, PrintUnit::Millimeters).unwrap();
    sweep.check(
        "copy",
        "source changed",
        info(Some(&source), &c),
        want("copy|source changed"),
    );
    sweep.check(
        "copy",
        "copy unchanged",
        info(Some(&copy), &c),
        want("copy|copy unchanged"),
    );
    drop(source);
    sweep.check(
        "copy",
        "after source dropped",
        info(Some(&copy), &c),
        want("copy|copy after free"),
    );
    sweep.check(
        "copy",
        "ppd copy",
        info(Some(&pa4.clone()), &c),
        want("copy|ppd copy"),
    );
    sweep.finish();
}

#[test]
fn paper_size_lists_with_and_without_custom_papers_match_gtk() {
    let table = table();
    let c = c_translations();
    let mut sweep = Sweep::new("PaperSize lists");
    let root = scratch_dir("paper-lists");
    let (config, home) = (root.join("config"), root.join("home"));
    std::fs::create_dir_all(config.join("gtk-3.0")).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(config.join("gtk-3.0").join("custom-papers"), CUSTOM_PAPERS).unwrap();
    let files = CustomPaperFiles::new(&config, &home);
    let standard = PaperSize::get_paper_sizes_from_files(false, &files);
    sweep.check(
        "standard",
        "count",
        standard.len().to_string(),
        table.want("list|standard count").to_owned(),
    );
    for (index, paper) in standard.iter().enumerate() {
        let got = format!(
            "{}|{}",
            paper.name(),
            paper.get_display_name_with_context(&c).unwrap()
        );
        let key = format!("list_standard|{index}");
        let want = table
            .values(&key)
            .first()
            .map_or("<missing>", |row| row)
            .to_owned();
        sweep.check("standard", &index.to_string(), got, want);
    }
    let with_custom = PaperSize::get_paper_sizes_from_files(true, &files);
    sweep.check(
        "with custom",
        "count",
        with_custom.len().to_string(),
        table.want("list|with custom count").to_owned(),
    );
    sweep.check(
        "with custom",
        "first",
        info(with_custom.first(), &c),
        table.want("list|with custom first").to_owned(),
    );
    sweep.finish();
}

/// The probe's key-file and GVariant samples in row order.
fn samples(c: &TranslationContext) -> Vec<(&'static str, PaperSize)> {
    vec![
        ("standard", PaperSize::new(Some("iso_a4"))),
        ("custom", custom("card")),
        ("ppd custom", ppd("Odd")),
        ("ppd standard", ppd("Letter")),
        (
            "ipp",
            PaperSize::new_from_ipp_with_context("na_letter", 612.0, 792.0, c).unwrap(),
        ),
        ("unknown", PaperSize::new(Some("unknown"))),
    ]
}

fn group_dump(file: &PrintKeyFile, group: &str) -> String {
    let mut lines: Vec<String> = file
        .keys(group)
        .unwrap_or_default()
        .iter()
        .map(|key| format!("{key}={}", file.get_value(group, key).unwrap_or("")))
        .collect();
    lines.sort();
    lines.join(";")
}

/// GVariant's text of the paper dictionary, entries sorted ("'Key': <value>").
fn variant_text(dictionary: &PrintVariantDictionary) -> Vec<String> {
    let mut entries: Vec<String> = dictionary
        .entries()
        .map(|(key, value)| match value {
            PrintVariantValue::String(text) => format!("'{key}': <'{text}'>"),
            PrintVariantValue::Double(number) => format!("'{key}': <{}>", gvariant_double(*number)),
            other => format!("'{key}': {other:?}"),
        })
        .collect();
    entries.sort();
    entries
}

/// g_variant_print of a double: g_ascii_dtostr's 17 digits, with ".0" added to integral values.
fn gvariant_double(value: f64) -> String {
    let mut settings = PrintSettings::new();
    settings.set_double("v", value);
    let text = settings.get("v").unwrap_or("").to_owned();
    if text.contains(['.', 'e']) {
        text
    } else {
        format!("{text}.0")
    }
}

fn probe_variant(text: &str) -> Vec<String> {
    let inner = text
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
        .expect("a dictionary");
    let mut entries: Vec<String> = inner.split(", ").map(str::to_owned).collect();
    entries.sort();
    entries
}

#[test]
fn paper_size_key_file_and_gvariant_round_trips_match_gtk() {
    let table = table();
    let c = c_translations();
    let mut sweep = Sweep::new("PaperSize key file and GVariant");
    for (label, paper) in samples(&c) {
        let mut file = PrintKeyFile::new();
        paper
            .to_key_file_with_context(&mut file, GROUP, &c)
            .unwrap();
        sweep.check(
            label,
            "to_key_file",
            group_dump(&file, GROUP),
            table.want(&format!("to_key_file|{label}")).to_owned(),
        );
        let back = PaperSize::new_from_key_file(&file, Some(GROUP));
        sweep.check(
            label,
            "key round trip",
            loaded(back, &c),
            expected(table.want(&format!("key_round_trip|{label}"))),
        );
        let back = PaperSize::new_from_key_file(&file, None);
        sweep.check(
            label,
            "key first group",
            loaded(back, &c),
            expected(table.want(&format!("key_first_group|{label}"))),
        );
        let dictionary = paper.to_gvariant_with_context(&c).unwrap();
        sweep.check(
            label,
            "to_gvariant",
            variant_text(&dictionary),
            probe_variant(table.want(&format!("to_gvariant|{label}"))),
        );
        let back = PaperSize::new_from_gvariant(&dictionary).ok();
        sweep.check(
            label,
            "variant round trip",
            info(back.as_ref(), &c),
            expected(table.want(&format!("variant_round_trip|{label}"))),
        );
    }
    let key_cases: [(&str, &str, Option<&str>); 10] = [
        (
            "missing group",
            "[Other]\nName=iso_a4\nWidth=210\nHeight=297\n",
            Some(GROUP),
        ),
        (
            "missing width",
            "[Paper]\nName=iso_a4\nHeight=297\n",
            Some(GROUP),
        ),
        (
            "bad width",
            "[Paper]\nName=iso_a4\nWidth=x\nHeight=297\n",
            Some(GROUP),
        ),
        (
            "width suffix",
            "[Paper]\nName=iso_a4\nWidth=210mm\nHeight=297\n",
            Some(GROUP),
        ),
        (
            "missing name",
            "[Paper]\nDisplayName=D\nWidth=10\nHeight=20\n",
            Some(GROUP),
        ),
        (
            "no display",
            "[Paper]\nName=thing\nWidth=10\nHeight=20\n",
            Some(GROUP),
        ),
        (
            "standard name other size",
            "[Paper]\nName=iso_a4\nDisplayName=Mine\nWidth=10\nHeight=20\n",
            Some(GROUP),
        ),
        (
            "ppd wins",
            "[Paper]\nPPDName=A4\nName=na_letter\nDisplayName=X\nWidth=210\nHeight=297\n",
            Some(GROUP),
        ),
        (
            "first group",
            "[First]\nName=x\nWidth=1\nHeight=2\n[Second]\nName=y\nWidth=3\nHeight=4\n",
            None,
        ),
        ("empty file", "", None),
    ];
    for (case, data, group) in key_cases {
        let file = PrintKeyFile::from_bytes(data.as_bytes()).unwrap();
        let got = loaded(PaperSize::new_from_key_file(&file, group), &c);
        sweep.check(
            "new_from_key_file",
            case,
            got,
            expected(table.want(&format!("from_key_file|{case}"))),
        );
    }
    let variant = |entries: &[(&str, PrintVariantValue)]| {
        let mut dictionary = PrintVariantDictionary::new();
        for (key, value) in entries {
            dictionary.insert(key, value.clone());
        }
        PaperSize::new_from_gvariant(&dictionary).ok()
    };
    let name = || PrintVariantValue::String("thing".to_owned());
    let cases = [
        (
            "missing width",
            variant(&[
                ("Name", name()),
                ("Height", PrintVariantValue::Double(20.0)),
            ]),
        ),
        (
            "missing name",
            variant(&[
                ("Width", PrintVariantValue::Double(10.0)),
                ("Height", PrintVariantValue::Double(20.0)),
            ]),
        ),
        (
            "no display",
            variant(&[
                ("Name", name()),
                ("Width", PrintVariantValue::Double(10.0)),
                ("Height", PrintVariantValue::Double(20.0)),
            ]),
        ),
    ];
    for (case, paper) in cases {
        sweep.check(
            "new_from_gvariant",
            case,
            info(paper.as_ref(), &c),
            expected(table.want(&format!("from_gvariant|{case}"))),
        );
    }
    sweep.finish();
}

#[test]
fn key_file_values_escape_like_gkeyfile() {
    let table = ProbeTable::parse(KEY_FILE_TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("GKeyFile escaping");
    for (index, case) in ESCAPE_CASES.iter().enumerate() {
        let mut file = PrintKeyFile::new();
        file.set("G", "k", case).unwrap();
        let raw = file.get_value("G", "k").unwrap_or("");
        let back = PrintKeyFile::from_bytes(&file.to_bytes()).unwrap();
        let got = format!(
            "{}|{}",
            strescape(raw),
            strescape(back.get("G", "k").unwrap_or(""))
        );
        sweep.check(
            "set",
            &strescape(case),
            got,
            table.want(&format!("escape|{index}")).to_owned(),
        );
    }
    sweep.finish();
}
