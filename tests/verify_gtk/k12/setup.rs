//! Module: hex_toolkit.tests.verify_gtk.k12.setup
//! Purpose: Sweep GtkPageSetup: defaults, orientation-aware paper and page sizes for three papers
//! in every unit, margins, set_paper_size against set_paper_size_and_default_margins, odd
//! margins, copies, and the key-file, file and GVariant round trips with their errors.
//! Created: 2026-11-24
//! Architecture: Rows come from probes/setup.out (V/probes/gtk-k12/setup.c). Each row builds the
//! same setup and prints the probe's geo() line. Failed loads must keep the previous state, as
//! GTK assigns nothing before every value parsed. PageSetup is an owned value: its lifecycle
//! rows are copies outliving their source and papers copied in on set_paper_size.

use crate::gtk_k12_support::{KEY_FIELDS, ORIENTATIONS, d, orientation_number, scratch_dir};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::print_settings::{
    PageOrientation, PageSetup, PaperDefaults, PaperSize, PrintDataError, PrintKeyFile, PrintUnit,
    PrintVariantDictionary, PrintVariantValue,
};

const TABLE: &str = include_str!("probes/setup.out");
const GROUP: &str = "Page Setup";
const NAMED_GROUP: &str = "Mine";
const OTHER_GROUP: &str = "Other";
const PAPERS: [&str; 3] = ["iso_a4", "na_letter", "card"];
/// The probe's margins (top, bottom, left, right) in millimetres.
const MARGINS_MM: [f64; 4] = [10.0, 20.0, 5.0, 15.0];
const KEEP_MARGINS_MM: [f64; 4] = [1.0, 2.0, 3.0, 4.0];
const ORIENTATION_TOKENS: [&str; 16] = [
    "Landscape",
    "LANDSCAPE",
    "reverse_portrait",
    "REVERSE-PORTRAIT",
    "reverse-Portrait",
    " landscape",
    "landscape ",
    "",
    "1",
    "3",
    "7",
    "-1",
    "GTK_PAGE_ORIENTATION_LANDSCAPE",
    "gtk_page_orientation_landscape",
    "2x",
    "reverse--portrait",
];
const FULL: &str = "[Page Setup]\nName=iso_a4\nDisplayName=A4\nWidth=210\nHeight=297\nMarginTop=1\nMarginBottom=2\nMarginLeft=3\nMarginRight=4\n";
const BODY: &str = "Name=iso_a4\nWidth=210\nHeight=297\nMarginTop=1\nMarginBottom=2\nMarginLeft=3\nMarginRight=4\n";

fn table() -> ProbeTable {
    ProbeTable::parse(TABLE, KEY_FIELDS)
}

/// A fresh setup on A4, as gtk_page_setup_new in the probe's C locale.
fn a4_setup() -> PageSetup {
    PageSetup::new_with_defaults(&PaperDefaults::from_locale(Some("C"), Some((210, 297))))
}

fn geo(setup: &PageSetup) -> String {
    let (mm, inch, pt) = (PrintUnit::Millimeters, PrintUnit::Inches, PrintUnit::Points);
    [
        orientation_number(setup.get_orientation()).to_string(),
        setup.get_paper_size().name().to_owned(),
        d(setup.get_top_margin(mm)),
        d(setup.get_bottom_margin(mm)),
        d(setup.get_left_margin(mm)),
        d(setup.get_right_margin(mm)),
        d(setup.get_paper_width(mm)),
        d(setup.get_paper_height(mm)),
        d(setup.get_page_width(mm)),
        d(setup.get_page_height(mm)),
        d(setup.get_paper_width(inch)),
        d(setup.get_page_height(inch)),
        d(setup.get_paper_height(pt)),
        d(setup.get_page_width(pt)),
        d(setup.get_top_margin(inch)),
        d(setup.get_left_margin(pt)),
        d(setup.get_right_margin(pt)),
    ]
    .join("|")
}

fn set_margins(setup: &mut PageSetup, [top, bottom, left, right]: [f64; 4]) {
    let mm = PrintUnit::Millimeters;
    setup.set_top_margin(top, mm);
    setup.set_bottom_margin(bottom, mm);
    setup.set_left_margin(left, mm);
    setup.set_right_margin(right, mm);
}

fn paper(name: &str) -> PaperSize {
    if name == "card" {
        PaperSize::new_custom("card", "Card", 85.0, 55.0, PrintUnit::Millimeters)
    } else {
        PaperSize::new(Some(name))
    }
}

/// GLib's error for a page-setup refusal, as the probe names it.
fn setup_error(error: &PrintDataError) -> String {
    match error {
        PrintDataError::MissingGroup | PrintDataError::MissingValue("Name") => {
            "gtk-print-error-quark:3".to_owned()
        }
        PrintDataError::MissingValue(_) => "g-key-file-error-quark:3".to_owned(),
        PrintDataError::InvalidNumber => "g-key-file-error-quark:5".to_owned(),
        PrintDataError::Io(error) if error.kind() == std::io::ErrorKind::NotFound => {
            "g-file-error-quark:4".to_owned()
        }
        other => format!("{other:?}"),
    }
}

fn status(result: &Result<(), PrintDataError>) -> String {
    match result {
        Ok(()) => "1|ok".to_owned(),
        Err(error) => format!("0|{}", setup_error(error)),
    }
}

fn loaded(result: Result<PageSetup, PrintDataError>) -> String {
    match result {
        Ok(setup) => format!("ok|{}", geo(&setup)),
        Err(error) => format!("{}|null", setup_error(&error)),
    }
}

/// The landscape setup with KEEP margins that the probe loads into.
fn keeper() -> PageSetup {
    let mut keep = a4_setup();
    keep.set_orientation(PageOrientation::Landscape);
    set_margins(&mut keep, KEEP_MARGINS_MM);
    keep
}

#[test]
fn page_setup_geometry_in_every_orientation_matches_gtk() {
    let table = table();
    let mut sweep = Sweep::new("PageSetup geometry");
    sweep.check(
        "new",
        "default",
        geo(&a4_setup()),
        table.want("default|new").to_owned(),
    );
    for name in PAPERS {
        for (index, orientation) in ORIENTATIONS.iter().enumerate() {
            let mut setup = a4_setup();
            setup.set_paper_size(&paper(name));
            set_margins(&mut setup, MARGINS_MM);
            setup.set_orientation(*orientation);
            let case = format!("{name} {index}");
            sweep.check(
                "geometry",
                &case,
                geo(&setup),
                table.want(&format!("geometry|{case}")).to_owned(),
            );
        }
        let mut setup = a4_setup();
        set_margins(&mut setup, MARGINS_MM);
        setup.set_paper_size(&paper(name));
        let case = format!("{name} keeps margins");
        sweep.check(
            "set_paper_size",
            &case,
            geo(&setup),
            table.want(&format!("set_paper_size|{case}")).to_owned(),
        );
        setup.set_paper_size_and_default_margins(&paper(name));
        let case = format!("{name} default margins");
        sweep.check(
            "set_paper_size",
            &case,
            geo(&setup),
            table.want(&format!("set_paper_size|{case}")).to_owned(),
        );
    }
    let mut odd = a4_setup();
    set_margins(&mut odd, [-5.0, 0.0, 200.0, 50.0]);
    sweep.check(
        "margins",
        "odd portrait",
        geo(&odd),
        table.want("margins|odd portrait").to_owned(),
    );
    odd.set_orientation(PageOrientation::Landscape);
    sweep.check(
        "margins",
        "odd landscape",
        geo(&odd),
        table.want("margins|odd landscape").to_owned(),
    );
    odd.set_top_margin(1.0, PrintUnit::Inches);
    odd.set_left_margin(72.0, PrintUnit::Points);
    sweep.check(
        "margins",
        "units",
        geo(&odd),
        table.want("margins|units").to_owned(),
    );
    sweep.finish();
}

#[test]
fn page_setup_copies_outlive_their_source_and_copy_the_paper_in() {
    let table = table();
    let mut sweep = Sweep::new("PageSetup copies");
    let mut source = a4_setup();
    set_margins(&mut source, KEEP_MARGINS_MM);
    let copy = source.clone();
    source.set_orientation(PageOrientation::Landscape);
    source.set_paper_size(&PaperSize::new(Some("na_letter")));
    sweep.check(
        "copy",
        "source changed",
        geo(&source),
        table.want("copy|source changed").to_owned(),
    );
    sweep.check(
        "copy",
        "copy unchanged",
        geo(&copy),
        table.want("copy|copy unchanged").to_owned(),
    );
    drop(source);
    sweep.check(
        "copy",
        "after source dropped",
        geo(&copy),
        table.want("copy|copy after free").to_owned(),
    );
    let mut setup = a4_setup();
    let mut mine = PaperSize::new_custom("mine", "Mine", 50.0, 60.0, PrintUnit::Millimeters);
    setup.set_paper_size(&mine);
    mine.set_size(70.0, 80.0, PrintUnit::Millimeters).unwrap();
    drop(mine);
    sweep.check(
        "set_paper_size",
        "paper copied in",
        geo(&setup),
        table.want("copy|paper copied in").to_owned(),
    );
    sweep.finish();
}

/// The probe's saved setup: US Letter, odd margins, reverse landscape.
fn sample() -> PageSetup {
    let mut setup = a4_setup();
    setup.set_paper_size(&PaperSize::new(Some("na_letter")));
    set_margins(&mut setup, [6.35, 14.224, 3.175, 0.0]);
    setup.set_orientation(PageOrientation::ReverseLandscape);
    setup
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

fn groups_of(file: &PrintKeyFile) -> String {
    let bytes = file.to_bytes();
    let text = String::from_utf8_lossy(&bytes);
    let groups: Vec<&str> = text
        .lines()
        .filter_map(|line| line.strip_prefix('[')?.strip_suffix(']'))
        .collect();
    groups.join(";")
}

#[test]
fn page_setup_key_files_and_files_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("PageSetup key files and files");
    let want = |key: &str| table.want(key).to_owned();
    let mut setup = sample();
    let mut file = PrintKeyFile::new();
    setup.to_key_file(&mut file, None).unwrap();
    let got = format!("{}|{}", groups_of(&file), group_dump(&file, GROUP));
    sweep.check(
        "to_key_file",
        "default group",
        got,
        want("to_key_file|default group"),
    );
    setup.to_key_file(&mut file, Some(NAMED_GROUP)).unwrap();
    let got = format!("{}|{}", groups_of(&file), group_dump(&file, NAMED_GROUP));
    sweep.check(
        "to_key_file",
        "named group",
        got,
        want("to_key_file|named group"),
    );
    sweep.check(
        "new_from_key_file",
        "default group",
        loaded(PageSetup::new_from_key_file(&file, None)),
        want("key_round_trip|default group"),
    );
    sweep.check(
        "new_from_key_file",
        "named group",
        loaded(PageSetup::new_from_key_file(&file, Some(NAMED_GROUP))),
        want("key_round_trip|named group"),
    );
    for (index, orientation) in ORIENTATIONS.iter().enumerate() {
        setup.set_orientation(*orientation);
        let mut file = PrintKeyFile::new();
        setup.to_key_file(&mut file, None).unwrap();
        let token = file
            .get_value(GROUP, "Orientation")
            .unwrap_or("")
            .to_owned();
        sweep.check(
            "Orientation",
            &index.to_string(),
            token,
            want(&format!("orientation_token|{index}")),
        );
    }
    for (index, token) in ORIENTATION_TOKENS.iter().enumerate() {
        let data = format!("[Page Setup]\n{BODY}Orientation={token}\n");
        let file = PrintKeyFile::from_bytes(data.as_bytes()).unwrap();
        let got = PageSetup::new_from_key_file(&file, None)
            .map_or(-1, |setup| orientation_number(setup.get_orientation()));
        sweep.check(
            "Orientation read",
            token,
            got.to_string(),
            want(&format!("orientation_read|{index}")),
        );
    }
    let with_body = |extra: &str| format!("[Page Setup]\n{BODY}{extra}");
    let cases: Vec<(&str, String, Option<&str>)> = vec![
        ("missing group", FULL.to_owned(), Some(OTHER_GROUP)),
        ("complete", FULL.to_owned(), None),
        ("missing margin", FULL.replace("MarginRight=4\n", ""), None),
        ("bad margin", FULL.replace("MarginTop=1", "MarginTop=x"), None),
        ("missing paper width", FULL.replace("Width=210\n", ""), None),
        ("missing paper name", FULL.replace("Name=iso_a4\nDisplayName=A4\n", ""), None),
        ("orientation landscape", with_body("Orientation=landscape\n"), None),
        ("orientation reverse-portrait", with_body("Orientation=reverse-portrait\n"), None),
        ("orientation underscore", with_body("Orientation=reverse_landscape\n"), None),
        ("orientation bogus", with_body("Orientation=sideways\n"), None),
        (
            "ppd paper",
            "[Page Setup]\nPPDName=Letter\nDisplayName=L\nWidth=215.9\nHeight=279.4\nMarginTop=1\nMarginBottom=2\nMarginLeft=3\nMarginRight=4\n".to_owned(),
            None,
        ),
    ];
    for (case, data, group) in cases {
        let file = PrintKeyFile::from_bytes(data.as_bytes()).unwrap();
        sweep.check(
            "new_from_key_file",
            case,
            loaded(PageSetup::new_from_key_file(&file, group)),
            want(&format!("from_key_file|{case}")),
        );
        let mut keep = keeper();
        let result = keep.load_key_file(&file, group);
        let got = format!("{}|{}", status(&result), geo(&keep));
        sweep.check(
            "load_key_file",
            case,
            got,
            want(&format!("load_key_file|{case}")),
        );
    }

    let directory = scratch_dir("setup-files");
    let path = directory.join("setup.ini");
    setup.set_orientation(PageOrientation::Landscape);
    let result = setup.to_file(&path);
    sweep.check("to_file", "written", status(&result), want("file|to_file"));
    let disk = PrintKeyFile::from_file(&path).unwrap();
    let got = format!("{}|{}", groups_of(&disk), group_dump(&disk, GROUP));
    sweep.check("to_file", "contents", got, want("file|written"));
    sweep.check(
        "new_from_file",
        "round trip",
        loaded(PageSetup::new_from_file(&path)),
        want("file|new_from_file"),
    );
    let absent = directory.join("absent.ini");
    let missing = match PageSetup::new_from_file(&absent) {
        Ok(_) => "ok|obj".to_owned(),
        Err(error) => format!("{}|null", setup_error(&error)),
    };
    sweep.check(
        "new_from_file",
        "missing file",
        missing,
        want("file|missing file"),
    );
    let mut keep = a4_setup();
    set_margins(&mut keep, KEEP_MARGINS_MM);
    let result = keep.load_file(&absent);
    sweep.check(
        "load_file",
        "missing",
        format!("{}|{}", status(&result), geo(&keep)),
        want("file|load missing"),
    );
    let result = keep.load_file(&path);
    sweep.check(
        "load_file",
        "saved",
        format!("{}|{}", status(&result), geo(&keep)),
        want("file|load"),
    );
    let result = setup.to_file(directory.join("no/dir/s.ini"));
    let got = match result {
        Ok(()) => "1|ok".to_owned(),
        Err(error) => format!("0|{}", setup_error(&error)),
    };
    sweep.check(
        "to_file",
        "bad directory",
        got,
        want("file|to_file bad dir"),
    );
    sweep.finish();
}

/// GVariant's text of an a{sv} of strings and doubles, entries sorted.
fn variant_text(dictionary: &PrintVariantDictionary) -> Vec<String> {
    let mut entries: Vec<String> = dictionary
        .entries()
        .map(|(key, value)| match value {
            PrintVariantValue::String(text) => format!("'{key}': <'{text}'>"),
            PrintVariantValue::Double(number) => {
                let mut settings = hex_toolkit::print_settings::PrintSettings::new();
                settings.set_double("v", *number);
                let text = settings.get("v").unwrap_or("").to_owned();
                let text = if text.contains(['.', 'e']) {
                    text
                } else {
                    format!("{text}.0")
                };
                format!("'{key}': <{text}>")
            }
            other => format!("'{key}': {other:?}"),
        })
        .collect();
    entries.sort();
    entries
}

#[test]
fn page_setup_gvariant_round_trips_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("PageSetup GVariant");
    let mut setup = sample();
    setup.set_orientation(PageOrientation::Landscape);
    let dictionary = setup.to_gvariant().unwrap();
    let want = table.want("gvariant|to");
    let mut probe: Vec<String> = want
        .strip_prefix('{')
        .and_then(|rest| rest.strip_suffix('}'))
        .expect("a dictionary")
        .split(", ")
        .map(str::to_owned)
        .collect();
    probe.sort();
    sweep.check("to_gvariant", "entries", variant_text(&dictionary), probe);
    let back = PageSetup::new_from_gvariant(&dictionary);
    sweep.check(
        "new_from_gvariant",
        "round trip",
        geo(&back),
        table.want("gvariant|round trip").to_owned(),
    );
    let mut partial = PrintVariantDictionary::new();
    partial.insert("MarginTop", PrintVariantValue::Double(9.0));
    partial.insert(
        "Orientation",
        PrintVariantValue::String("landscape".to_owned()),
    );
    let back = PageSetup::new_from_gvariant(&partial);
    sweep.check(
        "new_from_gvariant",
        "partial",
        geo(&back),
        table.want("gvariant|partial").to_owned(),
    );
    let back = PageSetup::new_from_gvariant(&PrintVariantDictionary::new());
    sweep.check(
        "new_from_gvariant",
        "empty",
        geo(&back),
        table.want("gvariant|empty").to_owned(),
    );
    sweep.finish();
}
