//! Module: hex_toolkit.tests.verify_gtk.r07.psetup
//! Purpose: Sweep GtkPageSetup and GtkPaperSize against GTK 3.24 at their limits (odd custom
//! papers in every orientation, default margins after odd margins, papers copied in, copies of
//! odd setups, paper frees) and through their value lifecycle (key files, GVariants and files
//! outliving or staying independent of their sources, equality across freed copies).
//! Created: 2026-11-28
//! Architecture: probes/psetup.out (V/probes/gtk2-r07/psetup.c), run in the C locale (A4).
//! PageSetup and PaperSize are Rust values: GTK's free or unref of a source is a drop here, and a
//! copy is a clone. Files go only to the runner's scratch directory.

use crate::fixture::on_scenario_stack;
use crate::gtk_k12_support::{ORIENTATIONS, a4_page_setup, d, scratch_dir};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::print_settings::{
    PageOrientation, PageSetup, PaperDefaults, PaperSize, PrintKeyFile, PrintUnit,
};

const TABLE: &str = include_str!("probes/psetup.out");
const KEY_FIELDS: usize = 2;
const PAPERS: [&str; 8] = [
    "zero",
    "tiny",
    "huge",
    "negative",
    "inch",
    "points",
    "empty name",
    "na_letter",
];
const MM: PrintUnit = PrintUnit::Millimeters;
const SETUP_GROUP: &str = "Page Setup";

fn c_defaults() -> PaperDefaults {
    PaperDefaults::from_locale(Some("C"), Some((210, 297)))
}

/// The probe's custom(): odd custom papers by case name, else a named paper.
fn custom(which: &str) -> PaperSize {
    match which {
        "zero" => PaperSize::new_custom("zero", "Zero", 0.0, 0.0, MM),
        "tiny" => PaperSize::new_custom("tiny", "Tiny", 0.001, 0.002, MM),
        "huge" => PaperSize::new_custom("huge", "Huge", 1e6, 2e6, MM),
        "negative" => PaperSize::new_custom("neg", "Neg", -10.0, 20.0, MM),
        "inch" => PaperSize::new_custom("inch", "Inch", 1.0, 2.0, PrintUnit::Inches),
        "points" => PaperSize::new_custom("pts", "Pts", 72.0, 144.0, PrintUnit::Points),
        "empty name" => PaperSize::new_custom("", "", 10.0, 20.0, MM),
        name => PaperSize::new_with_defaults(Some(name), &c_defaults()),
    }
}

fn number(orientation: PageOrientation) -> usize {
    ORIENTATIONS
        .iter()
        .position(|candidate| *candidate == orientation)
        .expect("every orientation is listed")
}

fn geo(s: &PageSetup) -> String {
    let paper = s.get_paper_size();
    let (inch, pt) = (PrintUnit::Inches, PrintUnit::Points);
    format!(
        "{} {} {} {} {}|{} {} {} {} {} {}|{} {}|{} {} {} {}",
        number(s.get_orientation()),
        paper.name(),
        paper.display_name(),
        d(paper.width(MM)),
        d(paper.height(MM)),
        d(s.get_paper_width(MM)),
        d(s.get_paper_height(MM)),
        d(s.get_paper_width(inch)),
        d(s.get_paper_height(inch)),
        d(s.get_paper_width(pt)),
        d(s.get_paper_height(pt)),
        d(s.get_page_width(MM)),
        d(s.get_page_height(MM)),
        d(s.get_top_margin(MM)),
        d(s.get_bottom_margin(MM)),
        d(s.get_left_margin(MM)),
        d(s.get_right_margin(MM))
    )
}

fn pinfo(p: &PaperSize) -> String {
    format!(
        "{} {} {} {} custom={}",
        p.name(),
        p.display_name(),
        d(p.width(MM)),
        d(p.height(MM)),
        u8::from(p.is_custom())
    )
}

fn kfdump(file: &PrintKeyFile, group: &str) -> String {
    let mut lines: Vec<String> = file
        .keys(group)
        .unwrap_or_default()
        .iter()
        .map(|key| format!("{key}={}", file.get_value(group, key).unwrap_or("")))
        .collect();
    lines.sort();
    lines.join(";")
}

#[test]
fn page_setups_take_odd_papers_and_orientations_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("page setup papers at their limits");
        let mut a = a4_page_setup();
        let b = a4_page_setup();
        sweep.check(
            "new",
            "default",
            geo(&a).as_str(),
            table.want("new|default"),
        );
        a.set_orientation(PageOrientation::Landscape);
        a.set_top_margin(1.0, MM);
        sweep.check(
            "new",
            "independent",
            geo(&b).as_str(),
            table.want("new|independent"),
        );
        for paper in PAPERS {
            for orientation in ORIENTATIONS {
                let mut s = a4_page_setup();
                s.set_paper_size(&custom(paper));
                s.set_orientation(orientation);
                let key = format!("paper|{paper} {}", number(orientation));
                sweep.check(&key, "geo", geo(&s).as_str(), table.want(&key));
            }
        }
        for paper in PAPERS {
            let mut s = a4_page_setup();
            s.set_top_margin(-5.0, MM);
            s.set_left_margin(1e4, MM);
            s.set_orientation(PageOrientation::ReverseLandscape);
            s.set_paper_size_and_default_margins(&custom(paper));
            let key = format!("defaults|{paper}");
            sweep.check(&key, "geo", geo(&s).as_str(), table.want(&key));
        }
        sweep.finish();
    });
}

#[test]
fn page_setups_copy_papers_in_and_copies_stay_independent_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("page setup copies at their limits");
        let mut row = |key: &str, got: String| {
            sweep.check(key, "copy", got.as_str(), table.want(key));
        };
        let mut s = a4_page_setup();
        let mut p = custom("inch");
        s.set_paper_size(&p);
        s.set_paper_size(&p);
        row("given|same twice", geo(&s));
        p.set_size(50.0, 60.0, MM).expect("a custom paper resizes");
        row("given|resized after", format!("{}|{}", geo(&s), pinfo(&p)));
        drop(p);
        row("given|freed after", geo(&s));
        let own = s.get_paper_size().clone();
        s.set_paper_size(&own);
        let equal = u8::from(own.is_equal(s.get_paper_size()));
        row("given|own copy back", format!("{}|equal={equal}", geo(&s)));

        let mut s = a4_page_setup();
        s.set_paper_size(&custom("negative"));
        s.set_top_margin(-3.0, MM);
        s.set_right_margin(1e5, PrintUnit::Inches);
        s.set_orientation(PageOrientation::ReversePortrait);
        let mut c = s.clone();
        row("copy|odd", geo(&c));
        c.set_orientation(PageOrientation::Portrait);
        c.set_bottom_margin(7.0, MM);
        row("copy|source after copy changed", geo(&s));
        let cc = c.clone();
        drop(c);
        row("copy|copy of freed copy", geo(&cc));

        let p = custom("iso_a5");
        drop(p.clone());
        row("free|copy freed", pinfo(&p));
        let kinds = [
            PaperSize::new_with_defaults(None, &c_defaults()),
            custom("zero"),
            PaperSize::new_from_ppd("A4", "A4", 595.0, 842.0),
            PaperSize::new_from_ipp("iso_a4_210x297mm", 595.0, 842.0).expect("ipp paper"),
        ];
        for (index, kind) in kinds.into_iter().enumerate() {
            row(&format!("free|kind {index}"), pinfo(&kind));
        }
        let first = PaperSize::known_sizes(&[]).len();
        let second = PaperSize::known_sizes(&[]).len();
        row("free|list freed twice", format!("{first} {second}"));
        sweep.finish();
    });
}

#[test]
fn page_setup_and_paper_files_variants_and_equality_outlive_their_sources_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("page setup and paper value lifecycle");
        let mut row = |key: &str, got: String| {
            sweep.check(
                key,
                "life",
                got.as_str(),
                table.want(&format!("life|{key}")),
            );
        };
        let mut s = a4_page_setup();
        s.set_paper_size_and_default_margins(&custom("inch"));
        let mut kf = PrintKeyFile::new();
        s.to_key_file(&mut kf, None).expect("setup to key file");
        s.set_orientation(PageOrientation::Landscape);
        row(
            "setup to_key_file then setup changed",
            kfdump(&kf, SETUP_GROUP),
        );
        drop(s);
        row(
            "setup to_key_file then setup freed",
            kfdump(&kf, SETUP_GROUP),
        );
        let back = PageSetup::new_from_key_file(&kf, None).expect("setup from key file");
        kf.set(SETUP_GROUP, "Orientation", "reverse_landscape")
            .expect("key file write");
        kf.set(SETUP_GROUP, "Width", "99").expect("key file write");
        row("setup new_from_key_file then file changed", geo(&back));
        drop(kf);
        row("setup new_from_key_file then file freed", geo(&back));
        let mut kf2 = PrintKeyFile::new();
        back.to_key_file(&mut kf2, Some("Again"))
            .expect("first write");
        back.to_key_file(&mut kf2, Some("Again"))
            .expect("second write");
        let groups = String::from_utf8_lossy(&kf2.to_bytes())
            .lines()
            .filter_map(|line| Some(line.strip_prefix('[')?.strip_suffix(']')?.to_owned()))
            .collect::<Vec<_>>()
            .join(";");
        row(
            "setup to_key_file twice",
            format!("{groups}|{}", kfdump(&kf2, "Again")),
        );

        let mut s = a4_page_setup();
        s.set_paper_size(&custom("points"));
        s.set_orientation(PageOrientation::Landscape);
        let variant = s.to_gvariant().expect("setup variant");
        drop(s);
        let back = PageSetup::new_from_gvariant(&variant);
        drop(variant);
        row("setup gvariant after source and variant freed", geo(&back));
        let mut c = back.clone();
        drop(back);
        let variant = c.to_gvariant().expect("copy variant");
        let again = PageSetup::new_from_gvariant(&variant);
        c.set_orientation(PageOrientation::Portrait);
        row("setup gvariant of copy, copy changed after", geo(&again));
        let path = scratch_dir("gtk2-r07-psetup").join("psetup.ini");
        let ok = u8::from(c.to_file(&path).is_ok());
        drop(c);
        let loaded = PageSetup::new_from_file(&path).expect("setup file loads");
        row(
            "setup to_file then source freed",
            format!("{ok}|{}", geo(&loaded)),
        );
        let ok = u8::from(loaded.to_file(&path).is_ok());
        let reloaded = PageSetup::new_from_file(&path).expect("setup file reloads");
        row(
            "setup to_file over its own source file",
            format!("{ok}|{}", geo(&reloaded)),
        );

        let mut p = custom("tiny");
        let mut kf = PrintKeyFile::new();
        p.to_key_file(&mut kf, "P").expect("paper to key file");
        p.set_size(5.0, 6.0, MM).expect("custom paper resizes");
        row("paper to_key_file then paper resized", kfdump(&kf, "P"));
        drop(p);
        let back = PaperSize::new_from_key_file(&kf, Some("P")).expect("paper from key file");
        kf.set("P", "Width", "77").expect("key file write");
        drop(kf);
        row(
            "paper new_from_key_file then file changed and freed",
            pinfo(&back),
        );
        let variant = back.to_gvariant().expect("paper variant");
        let c = back.clone();
        drop(back);
        let fromv = PaperSize::new_from_gvariant(&variant).expect("paper from variant");
        drop(variant);
        row(
            "paper gvariant after source and variant freed",
            format!(
                "{}|equal copy={}",
                pinfo(&fromv),
                u8::from(fromv.is_equal(&c))
            ),
        );
        let mut kf2 = PrintKeyFile::new();
        c.to_key_file(&mut kf2, "Q").expect("copy to key file");
        drop(c);
        row(
            "paper to_key_file of copy then copy freed",
            kfdump(&kf2, "Q"),
        );
        let named = custom("iso_a4");
        let named2 = custom("iso_a4");
        let ncopy = named.clone();
        drop(named);
        row(
            "is_equal copy of freed vs fresh",
            format!(
                "{} {} {}",
                u8::from(ncopy.is_equal(&named2)),
                u8::from(ncopy.is_equal(&fromv)),
                u8::from(ncopy.is_equal(&ncopy))
            ),
        );
        let mut s = a4_page_setup();
        s.set_paper_size(&ncopy);
        drop(ncopy);
        row(
            "is_equal setup paper vs fresh after given freed",
            u8::from(s.get_paper_size().is_equal(&named2)).to_string(),
        );
        let variant = named2.to_gvariant().expect("named paper variant");
        drop(named2);
        let nv = PaperSize::new_from_gvariant(&variant).expect("named paper from variant");
        drop(variant);
        row("paper gvariant of named after source freed", pinfo(&nv));
        // Names from the probe's C locale; the runner's own default is only compared with itself.
        let (first, current) = (
            c_defaults().name().to_owned(),
            PaperSize::get_default_current(),
        );
        drop(PaperSize::new_with_defaults(None, &c_defaults()));
        let second = c_defaults().name().to_owned();
        let same = u8::from(first == second && current == PaperSize::get_default_current());
        row("get_default repeated", format!("{first} {second} {same}"));
        sweep.finish();
    });
}
