//! Module: hex_toolkit.tests.verify_gtk.k11.filters
//! Purpose: Sweep GtkFileFilter and GtkRecentFilter: names, needed flags, pattern, MIME, pixbuf,
//! application, group, age and custom rules, rule order and the GVariant round trip.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/filters.out (V/probes/gtk-k11/filters.c). Each row builds
//! the same filter as the probe and filters one info record; MIME rules use the host
//! shared-mime-info database, as GIO does. Rows where GTK misbehaves on misuse are named below.

use crate::gtk_k11_support::{KEY_FIELDS, flag, system_mime};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::file_filter::{
    FileFilter, FileFilterFlags, FileFilterInfo, FileFilterVariant, FileFilterVariantRule,
    FilterMimeDatabase, RecentFilter, RecentFilterFlags, RecentFilterInfo,
};
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/filters.out");
/// gtk_recent_filter_set_name(NULL) frees the name without clearing it (GTK prints a dangling
/// pointer as "set"); HexTk clears it, as gtk_file_filter_set_name(NULL) does.
const RECENT_NULL_NAME: (&str, &str) = ("set_name null", "null");
/// gtk_file_filter_to_gvariant on an unnamed filter fails g_variant_new_string's guard (CRITICAL);
/// HexTk refuses it with a typed error instead of building a broken variant.
const UNNAMED_VARIANT: (&str, &str) = ("to_gvariant unnamed", "refused");
/// add_pixbuf_formats lists the loaders of the host: gdk-pixbuf's include BMP, HexTk's decoders
/// do not (ImageFormat::is_loadable), so neither filter kind offers BMP files (loader inventory).
const LOADER_INVENTORY: (&str, &str, &str) = ("pixbuf image/bmp", "1", "0");
const MIMES: [&str; 6] = [
    "text/plain",
    "text/x-csrc",
    "image/png",
    "text/html",
    "application/x-zerosize",
    "inode/directory",
];
const PIXBUF_MIMES: [&str; 6] = [
    "image/png",
    "image/jpeg",
    "image/gif",
    "image/bmp",
    "text/plain",
    "application/pdf",
];

/// GTK's row, or HexTk's for the named loader-inventory row (GTK's value asserted as recorded).
fn expected<'a>(table: &'a ProbeTable, group: &str, case: &str) -> &'a str {
    let want = table.want(&format!("{group}|{case}"));
    if case != LOADER_INVENTORY.0 {
        return want;
    }
    assert_eq!(
        want, LOADER_INVENTORY.1,
        "GTK's {group} {case} row as recorded"
    );
    LOADER_INVENTORY.2
}

fn hex(bits: u32) -> String {
    format!("0x{bits:x}")
}

fn file(
    filter: &FileFilter,
    display: Option<&str>,
    mime: Option<&str>,
    db: &FilterMimeDatabase,
) -> String {
    let info = FileFilterInfo {
        display_name: display,
        mime_type: mime,
        ..FileFilterInfo::default()
    };
    flag(filter.filter(&info, db))
}

struct Recent<'a> {
    display: Option<&'a str>,
    mime: Option<&'a str>,
    app: Option<&'a str>,
    group: Option<&'a str>,
    age: Option<i32>,
}

const NONE: Recent<'static> = Recent {
    display: None,
    mime: None,
    app: None,
    group: None,
    age: None,
};

fn recent(filter: &RecentFilter, record: Recent<'_>, db: &FilterMimeDatabase) -> String {
    let apps: Vec<String> = record.app.iter().map(|app| (*app).to_owned()).collect();
    let groups: Vec<String> = record
        .group
        .iter()
        .map(|group| (*group).to_owned())
        .collect();
    let info = RecentFilterInfo {
        uri: None,
        display_name: record.display,
        mime_type: record.mime,
        applications: record.app.map(|_| apps.as_slice()),
        groups: record.group.map(|_| groups.as_slice()),
        age: record.age,
    };
    flag(filter.filter(&info, db))
}

fn name(value: Option<String>) -> String {
    value.unwrap_or_else(|| "null".to_owned())
}

#[test]
fn file_filter_rules_names_and_needed_flags_match_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let db = system_mime();
    let mut sweep = Sweep::new("FileFilter rules");
    let mut row = |case: &str, got: String| {
        let want = expected(&table, "file", case);
        sweep.check("FileFilter", case, got.as_str(), want);
    };
    let filter = FileFilter::new();
    row("new name", name(filter.get_name()));
    row("new needed", hex(filter.get_needed().bits()));
    row(
        "empty filter a.txt",
        file(&filter, Some("a.txt"), Some("text/plain"), &db),
    );
    filter.set_name(Some("Text"));
    row("set_name Text", name(filter.get_name()));
    filter.set_name(Some(""));
    row("set_name empty", format!("[{}]", name(filter.get_name())));
    filter.set_name(None);
    row("set_name null", name(filter.get_name()));
    filter.add_pattern("*.txt");
    row("pattern needed", hex(filter.get_needed().bits()));
    for candidate in [
        "a.txt",
        "A.TXT",
        "b.png",
        "txt",
        ".txt",
        "dir/a.txt",
        "a.txt.bak",
    ] {
        row(
            &format!("pattern *.txt {candidate}"),
            file(&filter, Some(candidate), None, &db),
        );
    }
    row(
        "pattern without display",
        file(&filter, None, Some("text/plain"), &db),
    );
    let class = FileFilter::new();
    class.add_pattern("[ab]?.c");
    for candidate in ["ax.c", "bz.c", "cx.c", "a.c", "axx.c"] {
        row(
            &format!("pattern [ab]?.c {candidate}"),
            file(&class, Some(candidate), None, &db),
        );
    }
    let mime = FileFilter::new();
    mime.add_mime_type("text/plain");
    row("mime needed", hex(mime.get_needed().bits()));
    for candidate in MIMES {
        let got = file(&mime, Some("x"), Some(candidate), &db);
        row(&format!("mime text/plain {candidate}"), got);
    }
    row("mime without mime", file(&mime, Some("a.txt"), None, &db));
    let wildcard = FileFilter::new();
    wildcard.add_mime_type("image/*");
    for candidate in ["image/png", "image/svg+xml", "text/plain"] {
        let got = file(&wildcard, Some("x"), Some(candidate), &db);
        row(&format!("mime image/* {candidate}"), got);
    }
    let pixbuf = FileFilter::new();
    pixbuf.add_pixbuf_formats();
    row("pixbuf needed", hex(pixbuf.get_needed().bits()));
    for candidate in PIXBUF_MIMES {
        row(
            &format!("pixbuf {candidate}"),
            file(&pixbuf, Some("x"), Some(candidate), &db),
        );
    }
    sweep.finish();
}

#[test]
fn file_filter_custom_rules_or_in_order_and_round_trip_through_gvariant_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let db = system_mime();
    let mut sweep = Sweep::new("FileFilter custom and variant");
    let mut row = |case: &str, got: String| {
        let want = expected(&table, "file", case);
        sweep.check("FileFilter", case, got.as_str(), want);
    };
    let seen = Rc::new(RefCell::new("none".to_owned()));
    let custom = |result: bool| {
        let seen = seen.clone();
        move |info: &FileFilterInfo<'_>| {
            *seen.borrow_mut() = hex(info.contains().bits());
            result
        }
    };
    let filter = FileFilter::new();
    filter.add_custom(
        FileFilterFlags::URI | FileFilterFlags::DISPLAY_NAME,
        custom(true),
    );
    row("custom needed", hex(filter.get_needed().bits()));
    let got = file(&filter, Some("a"), None, &db);
    row(
        "custom display only",
        format!("{got} {}", seen.replace("none".to_owned())),
    );
    let full = FileFilterInfo {
        filename: None,
        uri: Some("file:///a"),
        display_name: Some("a"),
        mime_type: Some("text/plain"),
    };
    let got = flag(filter.filter(&full, &db));
    row(
        "custom full",
        format!("{got} {}", seen.replace("none".to_owned())),
    );
    let ordered = FileFilter::new();
    ordered.add_custom(FileFilterFlags::DISPLAY_NAME, custom(false));
    ordered.add_pattern("a*");
    ordered.add_mime_type("image/png");
    row("or needed", hex(ordered.get_needed().bits()));
    row(
        "or a.txt",
        file(&ordered, Some("a.txt"), Some("text/plain"), &db),
    );
    row(
        "or b.png image",
        file(&ordered, Some("b.png"), Some("image/png"), &db),
    );
    row(
        "or b.txt",
        file(&ordered, Some("b.txt"), Some("text/plain"), &db),
    );
    let mixed = FileFilter::new();
    mixed.set_name(Some("Mixed"));
    mixed.add_pattern("*.txt");
    mixed.add_mime_type("text/x-csrc");
    mixed.add_custom(FileFilterFlags::URI, custom(true));
    let variant = mixed.to_gvariant().unwrap();
    row("to_gvariant", print_variant(&variant));
    let back = FileFilter::new_from_gvariant(&variant);
    row("from_gvariant name", name(back.get_name()));
    row("from_gvariant needed", hex(back.get_needed().bits()));
    row(
        "from_gvariant a.txt",
        file(&back, Some("a.txt"), Some("image/png"), &db),
    );
    row(
        "from_gvariant notes.c csrc",
        file(&back, Some("notes.c"), Some("text/x-csrc"), &db),
    );
    let rule = |kind: u32, value: &str| FileFilterVariantRule {
        kind,
        value: value.to_owned(),
    };
    let odd = FileFilter::new_from_gvariant(&FileFilterVariant {
        name: "Odd".to_owned(),
        rules: vec![rule(7, "*.x"), rule(0, "*.y")],
    });
    row(
        "from_gvariant unknown kind needed",
        hex(odd.get_needed().bits()),
    );
    row(
        "from_gvariant unknown kind a.x",
        file(&odd, Some("a.x"), None, &db),
    );
    row(
        "from_gvariant unknown kind a.y",
        file(&odd, Some("a.y"), None, &db),
    );
    row(
        "to_gvariant unknown kind",
        print_variant(&odd.to_gvariant().unwrap()),
    );
    let empty = FileFilter::new_from_gvariant(&FileFilterVariant {
        name: String::new(),
        rules: Vec::new(),
    });
    let got = file(&empty, Some("a"), Some("text/plain"), &db);
    let needed = hex(empty.get_needed().bits());
    row(
        "from_gvariant empty name",
        format!("[{}] {needed} {got}", name(empty.get_name())),
    );
    let pixbuf = FileFilter::new();
    pixbuf.set_name(Some("Pix"));
    pixbuf.add_pixbuf_formats();
    let rules = pixbuf.to_gvariant().unwrap().rules;
    assert!(
        rules.iter().all(|rule| rule.kind == 1),
        "pixbuf rules flatten to MIME rules"
    );
    let png = rules.iter().any(|rule| rule.value == "image/png");
    row("pixbuf to_gvariant has image/png", flag(png));
    let unnamed = FileFilter::new();
    unnamed.add_pattern("*.txt");
    let got = if unnamed.to_gvariant().is_err() {
        "refused"
    } else {
        "variant"
    };
    sweep.check("FileFilter", UNNAMED_VARIANT.0, got, UNNAMED_VARIANT.1);
    assert_eq!(
        table.want("file|to_gvariant unnamed"),
        "variant",
        "GTK row as recorded"
    );
    sweep.finish();
}

fn print_variant(variant: &FileFilterVariant) -> String {
    let rules: Vec<String> = variant
        .rules
        .iter()
        .map(|rule| format!("({}, '{}')", rule.kind, rule.value))
        .collect();
    format!("('{}', [{}])", variant.name, rules.join(", "))
}

#[test]
fn recent_filter_rules_names_and_needed_flags_match_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let db = system_mime();
    let mut sweep = Sweep::new("RecentFilter rules");
    let mut row = |case: &str, got: String| {
        let want = expected(&table, "recent", case);
        sweep.check("RecentFilter", case, got.as_str(), want);
    };
    let all = Recent {
        display: Some("a.txt"),
        mime: Some("text/plain"),
        app: Some("app"),
        group: Some("g"),
        age: Some(1),
    };
    let filter = RecentFilter::new();
    row("new name", name(filter.get_name()));
    row("new needed", hex(filter.get_needed().bits()));
    row("empty filter", recent(&filter, all, &db));
    filter.set_name(Some("Recent"));
    row("set_name", name(filter.get_name()));
    filter.set_name(None);
    let null_name = name(filter.get_name());
    let pattern = RecentFilter::new();
    pattern.add_pattern("*.txt");
    row("pattern needed", hex(pattern.get_needed().bits()));
    for candidate in ["a.txt", "A.TXT", "b.png"] {
        let record = Recent {
            display: Some(candidate),
            ..NONE
        };
        row(
            &format!("pattern {candidate}"),
            recent(&pattern, record, &db),
        );
    }
    let record = Recent {
        mime: Some("text/plain"),
        ..NONE
    };
    row("pattern without display", recent(&pattern, record, &db));
    let mime = RecentFilter::new();
    mime.add_mime_type("text/plain");
    row("mime needed", hex(mime.get_needed().bits()));
    for candidate in MIMES {
        let record = Recent {
            mime: Some(candidate),
            ..NONE
        };
        row(
            &format!("mime text/plain {candidate}"),
            recent(&mime, record, &db),
        );
    }
    let pixbuf = RecentFilter::new();
    pixbuf.add_pixbuf_formats();
    row("pixbuf needed", hex(pixbuf.get_needed().bits()));
    for candidate in PIXBUF_MIMES {
        let record = Recent {
            mime: Some(candidate),
            ..NONE
        };
        row(&format!("pixbuf {candidate}"), recent(&pixbuf, record, &db));
    }
    let app = RecentFilter::new();
    app.add_application("gedit");
    row("application needed", hex(app.get_needed().bits()));
    for (case, candidate) in [("gedit", "gedit"), ("Gedit", "Gedit")] {
        let record = Recent {
            app: Some(candidate),
            ..NONE
        };
        row(&format!("application {case}"), recent(&app, record, &db));
    }
    let record = Recent {
        display: Some("a"),
        ..NONE
    };
    row("application absent", recent(&app, record, &db));
    let group = RecentFilter::new();
    group.add_group("Work");
    row("group needed", hex(group.get_needed().bits()));
    for candidate in ["Work", "work"] {
        let record = Recent {
            group: Some(candidate),
            ..NONE
        };
        row(&format!("group {candidate}"), recent(&group, record, &db));
    }
    sweep.check(
        "RecentFilter",
        RECENT_NULL_NAME.0,
        null_name.as_str(),
        RECENT_NULL_NAME.1,
    );
    sweep.finish();
}

#[test]
fn recent_filter_age_custom_and_or_rules_match_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let db = system_mime();
    let mut sweep = Sweep::new("RecentFilter age and custom");
    let mut row = |case: &str, got: String| {
        let want = expected(&table, "recent", case);
        sweep.check("RecentFilter", case, got.as_str(), want);
    };
    let age = RecentFilter::new();
    age.add_age(5);
    row("age needed", hex(age.get_needed().bits()));
    for days in [0, 4, 5, 6, -1] {
        let record = Recent {
            age: Some(days),
            ..NONE
        };
        row(&format!("age 5 at {days}"), recent(&age, record, &db));
    }
    let record = Recent {
        display: Some("a"),
        ..NONE
    };
    row("age without age", recent(&age, record, &db));
    let zero = RecentFilter::new();
    zero.add_age(0);
    for days in [0, -1] {
        let record = Recent {
            age: Some(days),
            ..NONE
        };
        row(&format!("age 0 at {days}"), recent(&zero, record, &db));
    }
    let seen = Rc::new(RefCell::new("none".to_owned()));
    let sink = seen.clone();
    let custom = RecentFilter::new();
    custom.add_custom(
        RecentFilterFlags::URI | RecentFilterFlags::GROUP,
        move |info| {
            *sink.borrow_mut() = hex(info.contains().bits());
            true
        },
    );
    row("custom needed", hex(custom.get_needed().bits()));
    let record = Recent {
        group: Some("g"),
        ..NONE
    };
    let got = recent(&custom, record, &db);
    row(
        "custom group only",
        format!("{got} {}", seen.replace("none".to_owned())),
    );
    let groups = ["g".to_owned()];
    let full = RecentFilterInfo {
        uri: Some("file:///a"),
        groups: Some(&groups),
        age: Some(3),
        ..RecentFilterInfo::default()
    };
    let got = flag(custom.filter(&full, &db));
    row(
        "custom full",
        format!("{got} {}", seen.replace("none".to_owned())),
    );
    let ordered = RecentFilter::new();
    ordered.add_group("Work");
    ordered.add_application("gedit");
    ordered.add_age(2);
    row("or needed", hex(ordered.get_needed().bits()));
    for (case, app, days) in [
        ("app only", "gedit", 9),
        ("none", "vim", 9),
        ("age", "vim", 1),
    ] {
        let record = Recent {
            app: Some(app),
            group: Some("Home"),
            age: Some(days),
            ..NONE
        };
        row(&format!("or {case}"), recent(&ordered, record, &db));
    }
    sweep.finish();
}
