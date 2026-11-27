//! Module: hex_toolkit.tests.verify_gtk.k07.icon_theme
//! Purpose: Sweep GtkIconTheme and GtkIconInfo over the K07Theme fixture: search path edits
//! and "changed" (before and after the theme loads), has_icon, list_icons, list_contexts,
//! get_icon_sizes, the example icon, lookups and loads at several sizes, scales and flags with
//! every IconInfo getter, choose and gicon lookups, builtin icons and pixbuf infos (GTK 3.24).
//! Created: 2026-11-23
//! Architecture: probes/icon_theme.out (V/probes/gtk-k07/icon_theme.c) and the fixture theme
//! tests/verify_gtk/k07/icons/K07Theme (index.theme with 16 and 24 px fixed Actions and a 32 px
//! threshold Applications directory). GTK emits "changed" from an idle; rows compare whether it
//! was emitted at all.

use crate::gtk_k07_support::{KEY_FIELDS, Rows, list};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::color::{ProfiledColor, RgbProfile};
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::icon_theme::{IconInfo, IconLookupFlags, IconSymbolicColors, IconTheme};
use hex_toolkit::image::{ImageGicon, ImagePixels};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

const TABLE: &str = include_str!("probes/icon_theme.out");
const THEME: &str = "K07Theme";
const BUILTIN_SIDE: u32 = 10;
/// GTK's list includes the icons of its own resource bundle (/org/gtk/libgtk/icons); HexTk
/// ships no such bundle, so the full list compares on the fixture's names.
const FIXTURE_PREFIX: &str = "k07-";
const LOOKUP_SIZES: [u32; 6] = [16, 20, 24, 48, 8, 32];

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/verify_gtk/k07/icons")
}

fn theme() -> IconTheme {
    let theme = IconTheme::new();
    theme.set_search_path(&[fixture()]).unwrap();
    theme.set_custom_theme(Some(THEME)).unwrap();
    theme
}

fn red(side: u32) -> Arc<ImagePixels> {
    let red = RgbaPixel {
        red: u8::MAX,
        green: 0,
        blue: 0,
        alpha: u8::MAX,
    };
    let dimensions = PixelDimensions::new(side, side).unwrap();
    Arc::new(ImagePixels::new(
        CpuSurface::new(dimensions, red).unwrap(),
        RgbProfile::Srgb,
    ))
}

fn dims(pixels: &ImagePixels) -> String {
    let dimensions = pixels.dimensions();
    format!("{}x{}", dimensions.width(), dimensions.height())
}

fn relative(path: Option<PathBuf>) -> String {
    path.map_or("null".to_owned(), |path| {
        let text = path.to_string_lossy().into_owned();
        text.find("K07Theme/")
            .map_or(text.clone(), |at| text[at..].to_owned())
    })
}

fn info_row(info: Option<IconInfo>) -> String {
    let Some(info) = info else {
        return "null".to_owned();
    };
    let loaded = info
        .load_icon()
        .map_or("-1x-1".to_owned(), |pixels| dims(&pixels));
    format!(
        "file={} size={} scale={} symbolic={} builtin={} display={} rect={} points={} load={}",
        relative(info.get_filename()),
        info.get_base_size(),
        info.get_base_scale(),
        info.is_symbolic(),
        if info.get_builtin_pixbuf().is_some() {
            "set"
        } else {
            "null"
        },
        info.get_display_name().unwrap_or_else(|| "null".to_owned()),
        if info.get_embedded_rect().is_some() {
            "set"
        } else {
            "none"
        },
        if info.get_attach_points().is_some() {
            "set"
        } else {
            "none"
        },
        loaded
    )
}

fn changes(theme: &IconTheme) -> Rc<Cell<usize>> {
    let count = Rc::new(Cell::new(0));
    let sink = count.clone();
    theme.connect_changed(move |_| sink.set(sink.get() + 1));
    count
}

fn changed_row(rows: &mut Rows, step: &str, count: &Cell<usize>) {
    rows.push("changed", step, format!("emitted={}", count.replace(0) > 0));
}

/// The probe's changed rows as whether the idle or the call emitted at all.
fn table() -> ProbeTable {
    let text: String = ProbeTable::parse(TABLE, KEY_FIELDS)
        .rows()
        .map(|(key, value)| {
            if key.starts_with("changed|") {
                let counts: u32 = value
                    .split(' ')
                    .filter_map(|part| part.split_once('=').map(|(_, n)| n.parse::<u32>().unwrap()))
                    .sum();
                format!("{key}|emitted={}\n", counts > 0)
            } else {
                format!("{key}|{value}\n")
            }
        })
        .collect();
    ProbeTable::parse(&text, KEY_FIELDS)
}

#[test]
fn search_path_edits_emit_changed_only_once_loaded() {
    let table = table();
    let mut sweep = Sweep::new("IconTheme search path and changed");
    let mut rows = Rows::default();
    let t = IconTheme::new();
    let count = changes(&t);
    let fixture = fixture();
    t.set_search_path(std::slice::from_ref(&fixture)).unwrap();
    changed_row(&mut rows, "set_search_path", &count);
    t.set_custom_theme(Some(THEME)).unwrap();
    changed_row(&mut rows, "set_custom_theme", &count);
    t.set_custom_theme(Some(THEME)).unwrap();
    changed_row(&mut rows, "set_custom_theme same", &count);
    t.append_search_path(&fixture.join("none-appended"))
        .unwrap();
    changed_row(&mut rows, "append_search_path", &count);
    t.prepend_search_path(&fixture.join("none-prepended"))
        .unwrap();
    changed_row(&mut rows, "prepend_search_path", &count);
    let path = t.get_search_path();
    let last = |path: &PathBuf| path.file_name().unwrap().to_string_lossy().into_owned();
    rows.push(
        "get_search_path",
        "edited",
        format!(
            "{} first={} last={}",
            path.len(),
            last(&path[0]),
            last(&path[path.len() - 1])
        ),
    );
    t.set_search_path(std::slice::from_ref(&fixture)).unwrap();
    changed_row(&mut rows, "set_search_path again", &count);
    rows.push(
        "rescan_if_needed",
        "unchanged",
        t.rescan_if_needed().unwrap().to_string(),
    );
    changed_row(&mut rows, "rescan", &count);
    assert!(t.has_icon("k07-copy"));
    count.set(0);
    t.append_search_path(&fixture.join("none-appended"))
        .unwrap();
    changed_row(&mut rows, "append after lookups", &count);
    t.has_icon("k07-copy");
    t.set_custom_theme(Some("K07Other")).unwrap();
    changed_row(&mut rows, "set_custom_theme other after lookups", &count);
    t.has_icon("k07-copy");
    t.set_custom_theme(Some("K07Other")).unwrap();
    changed_row(&mut rows, "set_custom_theme same after lookups", &count);
    rows.push(
        "has_icon",
        "other theme",
        t.has_icon("k07-copy").to_string(),
    );
    t.set_search_path(std::slice::from_ref(&fixture)).unwrap();
    changed_row(&mut rows, "set_search_path after lookups", &count);
    t.add_resource_path("/org/k07/icons").unwrap();
    changed_row(&mut rows, "add_resource_path after lookups", &count);
    rows.compare(&mut sweep, &table);
    rows.covers(
        &mut sweep,
        &table,
        &["changed"],
        &["changed|add_builtin_icon"],
    );
    sweep.finish();
}

#[test]
fn queries_list_the_fixture_like_gtk() {
    let table = table();
    let mut sweep = Sweep::new("IconTheme queries");
    let mut rows = Rows::default();
    let t = theme();
    for (step, name) in [("k07-copy", "k07-copy"), ("k07-missing", "k07-missing")] {
        rows.push("has_icon", step, t.has_icon(name).to_string());
    }
    sweep.check(
        "has_icon",
        "empty name",
        t.has_icon(""),
        table.want("has_icon|empty") == "true",
    );
    let fixture_names: Vec<String> = t
        .list_icons(None)
        .into_iter()
        .filter(|name| name.starts_with(FIXTURE_PREFIX))
        .collect();
    let want: Vec<String> = table
        .want("list_icons|all")
        .trim_matches(|c| c == '[' || c == ']')
        .split(',')
        .filter(|name| name.starts_with(FIXTURE_PREFIX))
        .map(str::to_owned)
        .collect();
    sweep.check("list_icons", "all (fixture names)", fixture_names, want);
    for context in ["Actions", "Unknown"] {
        let mut names = t.list_icons(Some(context));
        names.sort();
        rows.push("list_icons", context, list(&names));
    }
    let mut contexts = t.list_contexts();
    contexts.sort();
    rows.push("list_contexts", "all", list(&contexts));
    let sizes: Vec<String> = t
        .get_icon_sizes("k07-copy")
        .iter()
        .map(i32::to_string)
        .collect();
    rows.push("get_icon_sizes", "k07-copy", list(&sizes));
    rows.push(
        "get_icon_sizes",
        "k07-missing",
        if t.get_icon_sizes("k07-missing").is_empty() {
            "[]"
        } else {
            "nonempty"
        },
    );
    rows.push(
        "get_example_icon_name",
        "fixture",
        t.get_example_icon_name()
            .unwrap_or_else(|| "null".to_owned()),
    );
    rows.compare(&mut sweep, &table);
    sweep.finish();
}

#[test]
fn lookups_pick_sizes_scales_and_fallbacks_like_gtk() {
    let table = table();
    let mut sweep = Sweep::new("IconTheme lookups");
    let mut rows = Rows::default();
    let t = theme();
    let plain = IconLookupFlags::default();
    for size in LOOKUP_SIZES {
        rows.push(
            "lookup_icon",
            &format!("k07-copy {size}"),
            info_row(t.lookup_icon("k07-copy", size, plain).unwrap()),
        );
    }
    let force = IconLookupFlags {
        force_size: true,
        ..plain
    };
    let generic = IconLookupFlags {
        generic_fallback: true,
        ..plain
    };
    let cases: [(&str, Option<IconInfo>); 11] = [
        (
            "k07-copy 20 force",
            t.lookup_icon("k07-copy", 20, force).unwrap(),
        ),
        (
            "k07-copy 16 scale 2",
            t.lookup_icon_for_scale("k07-copy", 16, 2, plain).unwrap(),
        ),
        (
            "k07-only16 24",
            t.lookup_icon("k07-only16", 24, plain).unwrap(),
        ),
        ("k07-app 30", t.lookup_icon("k07-app", 30, plain).unwrap()),
        ("k07-app 16", t.lookup_icon("k07-app", 16, plain).unwrap()),
        (
            "k07-arrow-symbolic 24",
            t.lookup_icon("k07-arrow-symbolic", 24, plain).unwrap(),
        ),
        (
            "k07-missing 16",
            t.lookup_icon("k07-missing", 16, plain).unwrap(),
        ),
        (
            "k07-copy-extra fallbacks",
            t.lookup_icon("k07-copy-extra", 16, generic).unwrap(),
        ),
        (
            "k07-copy-extra plain",
            t.lookup_icon("k07-copy-extra", 16, plain).unwrap(),
        ),
        (
            "choose missing then copy",
            t.choose_icon(&["k07-missing", "k07-copy"], 24, plain)
                .unwrap(),
        ),
        (
            "choose scale 2",
            t.choose_icon_for_scale(&["k07-missing", "k07-copy"], 12, 2, plain)
                .unwrap(),
        ),
    ];
    for (step, info) in cases {
        rows.push("lookup_icon", step, info_row(info));
    }
    // g_themed_icon_new_with_default_fallbacks splits the name at each dash.
    let names: Vec<Arc<str>> = ["k07-copy-extra-more", "k07-copy-extra", "k07-copy", "k07"]
        .into_iter()
        .map(Arc::from)
        .collect();
    let themed = ImageGicon::Themed(Arc::from(names));
    rows.push(
        "lookup_icon",
        "gicon fallbacks",
        info_row(t.lookup_by_gicon(&themed, 16, plain).unwrap()),
    );
    rows.push(
        "lookup_icon",
        "gicon scale 2",
        info_row(t.lookup_by_gicon_for_scale(&themed, 12, 2, plain).unwrap()),
    );
    let loaded = |result: Result<Arc<ImagePixels>, _>| {
        result.map_or("-1x-1".to_owned(), |pixels| dims(&pixels))
    };
    rows.push(
        "load_icon",
        "forced 20",
        loaded(t.load_icon("k07-copy", 20, force)),
    );
    rows.push(
        "load_icon",
        "unforced 20",
        loaded(t.load_icon("k07-copy", 20, plain)),
    );
    let missing = t.load_icon("k07-missing", 16, plain);
    rows.push(
        "load_icon",
        "missing",
        if missing.is_ok() {
            "pixbuf".to_owned()
        } else {
            "null code=0 domain=gtk-icon-theme-error-quark".to_owned()
        },
    );
    rows.push(
        "load_icon_for_scale",
        "16 at 2",
        loaded(t.load_icon_for_scale("k07-copy", 16, 2, plain)),
    );
    let surface = t.load_surface("k07-copy", 16, 2, plain).unwrap();
    let size = surface.surface.dimensions();
    rows.push(
        "load_surface",
        "16 at 2",
        format!("{}x{}", size.width(), size.height()),
    );
    rows.compare(&mut sweep, &table);
    rows.covers(
        &mut sweep,
        &table,
        &["load_icon", "load_icon_for_scale", "load_surface"],
        &[],
    );
    sweep.finish();
}

#[test]
fn builtin_and_pixbuf_infos_follow_gtk() {
    let table = table();
    let mut sweep = Sweep::new("IconTheme builtin and pixbuf infos");
    let mut rows = Rows::default();
    let t = theme();
    let count = changes(&t);
    assert!(t.has_icon("k07-copy"));
    let pixels = red(BUILTIN_SIDE);
    t.add_builtin_icon("k07-builtin", BUILTIN_SIDE, pixels.clone())
        .unwrap();
    rows.push("has_icon", "builtin", t.has_icon("k07-builtin").to_string());
    let plain = IconLookupFlags::default();
    let builtin = IconLookupFlags {
        allow_builtin: true,
        ..plain
    };
    rows.push(
        "lookup_icon",
        "builtin no flag",
        info_row(t.lookup_icon("k07-builtin", BUILTIN_SIDE, plain).unwrap()),
    );
    rows.push(
        "lookup_icon",
        "builtin use flag",
        info_row(t.lookup_icon("k07-builtin", BUILTIN_SIDE, builtin).unwrap()),
    );
    changed_row(&mut rows, "add_builtin_icon", &count);

    let info = IconInfo::new_for_pixbuf(&t, pixels);
    rows.push("new_for_pixbuf", "filename", relative(info.get_filename()));
    rows.push(
        "new_for_pixbuf",
        "base size",
        info.get_base_size().to_string(),
    );
    rows.push(
        "new_for_pixbuf",
        "base scale",
        info.get_base_scale().to_string(),
    );
    rows.push(
        "new_for_pixbuf",
        "builtin",
        if info.get_builtin_pixbuf().is_some() {
            "set"
        } else {
            "null"
        },
    );
    rows.push("new_for_pixbuf", "symbolic", info.is_symbolic().to_string());
    let blue = ProfiledColor::new([0.0, 0.0, 1.0], 1.0, RgbProfile::Srgb).unwrap();
    let colors = IconSymbolicColors {
        foreground: blue,
        success: None,
        warning: None,
        error: None,
    };
    let (loaded, was) = info.load_symbolic(&colors).unwrap();
    sweep.check("new_for_pixbuf", "load", dims(&loaded), "10x10".to_owned());
    sweep.check(
        "new_for_pixbuf|load",
        "probe size",
        table.want("new_for_pixbuf|load").ends_with("10x10"),
        true,
    );
    rows.push("load_symbolic", "pixbuf info", format!("pixbuf was={was}"));
    let pixel = |pixels: &ImagePixels| {
        let p = pixels.surface().pixel(0, 0).unwrap();
        format!("{},{},{},{}", p.red, p.green, p.blue, p.alpha)
    };
    let arrow = t
        .lookup_icon("k07-arrow-symbolic", 24, plain)
        .unwrap()
        .unwrap();
    let (loaded, was) = arrow.load_symbolic(&colors).unwrap();
    rows.push(
        "load_symbolic",
        "png symbolic",
        format!("pixbuf was={was} {}", dims(&loaded)),
    );
    rows.push("load_symbolic", "png symbolic pixel", pixel(&loaded));
    let copy = t.lookup_icon("k07-copy", 16, plain).unwrap().unwrap();
    let (loaded, was) = copy.load_symbolic(&colors).unwrap();
    rows.push("load_symbolic", "plain png", format!("pixbuf was={was}"));
    rows.push("load_symbolic", "plain png pixel", pixel(&loaded));
    let duplicate = copy.copy();
    sweep.check(
        "copy",
        "same",
        relative(duplicate.get_filename()),
        relative(copy.get_filename()),
    );
    duplicate.free();
    rows.compare(&mut sweep, &table);
    rows.covers(
        &mut sweep,
        &table,
        &["load_symbolic", "new_for_pixbuf"],
        &["new_for_pixbuf|load"],
    );
    sweep.finish();
}
