//! Module: hex_toolkit.tests.verify_gtk.k07.icon_set
//! Purpose: Sweep the deprecated icon sizes (lookup, names, register, aliases with invalid
//! inputs), GtkIconSource (defaults, setters, guarded filenames, copies), GtkIconSet (sizes,
//! rendering at every size, copy, ref), GtkIconFactory (add, lookup, default stack) and stock
//! items (lookup, add, replace, list, copy) against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: probes/icon_set.out (V/probes/gtk-k07/icon_set.c). HexTk keeps sizes,
//! factories and stock items in explicit registries; each test makes fresh ones (GTK's are
//! process globals, so the probe's registration order is replayed).

use crate::gtk_k07_support::{KEY_FIELDS, Rows, list};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::icon_set::{
    IconDirection, IconFactories, IconFactory, IconRenderServices, IconSet, IconSize, IconSizes,
    IconSource, IconState, StockItem, StockRegistry,
};
use hex_toolkit::image::ImagePixels;
use hex_toolkit::style_context::{StyleContext, StyleEnvironment};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use std::path::Path;
use std::sync::Arc;

const TABLE: &str = include_str!("probes/icon_set.out");
const NAMES: [&str; 8] = [
    "gtk-menu",
    "gtk-small-toolbar",
    "gtk-large-toolbar",
    "gtk-button",
    "gtk-dnd",
    "gtk-dialog",
    "k07-none",
    "",
];
const GDK_CONTROL_MASK: u32 = 1 << 2;
const KEY_K: u32 = 0x6b;
const OUT_OF_RANGE_SIZE: i32 = 99;
/// GTK warns that the target size does not exist, then registers the alias anyway; HexTk
/// refuses it (misuse GTK only warns about) and the name stays unknown.
const ALIAS_OF_UNKNOWN: &str = "icon_size_register_alias|unknown target";

fn pixels() -> Arc<ImagePixels> {
    let red = RgbaPixel {
        red: u8::MAX,
        green: 0,
        blue: 0,
        alpha: u8::MAX,
    };
    Arc::new(ImagePixels::new(
        CpuSurface::new(PixelDimensions::new(4, 3).unwrap(), red).unwrap(),
        RgbProfile::Srgb,
    ))
}

fn direction(value: IconDirection) -> i32 {
    match value {
        IconDirection::None => 0,
        IconDirection::LeftToRight => 1,
        IconDirection::RightToLeft => 2,
    }
}

fn state(value: IconState) -> i32 {
    value as i32
}

fn source_row(rows: &mut Rows, step: &str, s: &IconSource) {
    rows.push(
        "icon_source",
        step,
        format!(
            "dir={} dir_wild={} state={} state_wild={} size={} size_wild={} file={} icon={} pixbuf={}",
            direction(s.get_direction()),
            s.get_direction_wildcarded(),
            state(s.get_state()),
            s.get_state_wildcarded(),
            s.get_size().0,
            s.get_size_wildcarded(),
            s.get_filename()
                .map_or("null".to_owned(), |path| path.display().to_string()),
            s.get_icon_name().unwrap_or("null"),
            if s.get_pixbuf().is_some() { "set" } else { "null" }
        ),
    );
}

fn sizes(set: &IconSet, registry: &IconSizes) -> String {
    let sizes: Vec<String> = set
        .get_sizes(registry)
        .iter()
        .map(|size| size.0.to_string())
        .collect();
    list(&sizes)
}

#[test]
fn icon_sizes_lookup_register_and_alias_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("icon sizes");
    let mut rows = Rows::default();
    let registry = IconSizes::new();
    for size in -1..=7 {
        let value = match registry.lookup(IconSize(size)) {
            Some((w, h)) => format!("true {w}x{h}"),
            None => "false -7x-7".to_owned(),
        };
        let name = registry
            .get_name(IconSize(size))
            .unwrap_or_else(|| "null".to_owned());
        rows.push(
            "icon_size_lookup",
            &size.to_string(),
            format!("{value} name={name}"),
        );
    }
    for name in NAMES {
        let step = if name.is_empty() { "empty" } else { name };
        rows.push(
            "icon_size_from_name",
            step,
            registry.from_name(name).0.to_string(),
        );
    }
    let k07 = registry.register("k07-size", 40, 30).unwrap();
    rows.push("icon_size_register", "new", k07.0.to_string());
    let (w, h) = registry.lookup(k07).unwrap();
    rows.push(
        "icon_size_lookup",
        "registered",
        format!("{w}x{h} name={}", registry.get_name(k07).unwrap()),
    );
    let again = registry
        .register("k07-size", 50, 20)
        .map_or(0, |size| size.0);
    let (w, h) = registry.lookup(k07).unwrap();
    rows.push(
        "icon_size_register",
        "same name",
        format!(
            "{again} {} lookup={w}x{h}",
            if again == k07.0 { "same" } else { "new" }
        ),
    );
    let zero = registry
        .register("k07-zero", 0, 10)
        .map_or(0, |size| size.0);
    rows.push("icon_size_register", "zero width", zero.to_string());
    let second = registry.register("k07-second", 12, 12).unwrap();
    rows.push("icon_size_register", "second", second.0.to_string());
    let _ = registry.register_alias("k07-alias", k07);
    rows.push(
        "icon_size_register_alias",
        "alias",
        registry.from_name("k07-alias").0.to_string(),
    );
    let refused = registry.register_alias("k07-alias2", IconSize(OUT_OF_RANGE_SIZE));
    sweep.check(
        ALIAS_OF_UNKNOWN,
        "gtk registers",
        table.want(ALIAS_OF_UNKNOWN),
        "99",
    );
    sweep.check(ALIAS_OF_UNKNOWN, "hextk refuses", refused.is_err(), true);
    sweep.check(
        ALIAS_OF_UNKNOWN,
        "unknown name",
        registry.from_name("k07-alias2").0,
        0,
    );
    let _ = registry.register_alias("gtk-menu", k07);
    rows.push(
        "icon_size_register_alias",
        "builtin name",
        registry.from_name("gtk-menu").0.to_string(),
    );
    let dialog = registry.lookup_for_settings(IconSize::DIALOG).unwrap();
    rows.push(
        "icon_size_lookup_for_settings",
        "dialog",
        format!("true {}x{}", dialog.0, dialog.1),
    );
    rows.push(
        "icon_size_lookup_for_settings",
        "unknown",
        registry
            .lookup_for_settings(IconSize(OUT_OF_RANGE_SIZE))
            .is_some()
            .to_string(),
    );
    rows.compare(&mut sweep, &table);
    rows.covers(
        &mut sweep,
        &table,
        &[
            "icon_size_lookup",
            "icon_size_from_name",
            "icon_size_register",
            "icon_size_register_alias",
            "icon_size_lookup_for_settings",
        ],
        &[ALIAS_OF_UNKNOWN],
    );
    sweep.finish();
}

#[test]
fn icon_source_setters_guards_and_copies_follow_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("IconSource");
    let mut rows = Rows::default();
    let mut s = IconSource::new();
    source_row(&mut rows, "new", &s);
    s.set_direction(IconDirection::RightToLeft);
    s.set_state(IconState::Prelight);
    s.set_size(IconSize::DIALOG);
    source_row(&mut rows, "set values", &s);
    s.set_direction_wildcarded(false);
    s.set_state_wildcarded(false);
    s.set_size_wildcarded(false);
    source_row(&mut rows, "unwildcarded", &s);
    s.set_filename(Some(Path::new("/k07/icon.png"))).unwrap();
    source_row(&mut rows, "filename", &s);
    s.set_icon_name(Some("k07-icon")).unwrap();
    source_row(&mut rows, "icon name", &s);
    s.set_pixbuf(Some(pixels()));
    source_row(&mut rows, "pixbuf", &s);
    let refused = s.set_filename(Some(Path::new("relative.png")));
    sweep.check("set_filename", "relative refused", refused.is_err(), true);
    source_row(&mut rows, "relative filename", &s);
    s.set_icon_name(None).unwrap();
    source_row(&mut rows, "icon name null", &s);
    s.set_pixbuf(None);
    source_row(&mut rows, "pixbuf null", &s);
    s.set_filename(None).unwrap();
    source_row(&mut rows, "filename null", &s);
    s.set_size(IconSize(OUT_OF_RANGE_SIZE));
    source_row(&mut rows, "out of range", &s);
    let mut c = s.copy();
    c.set_icon_name(Some("k07-copy")).unwrap();
    c.set_size(IconSize::MENU);
    source_row(&mut rows, "copy edited", &c);
    source_row(&mut rows, "original after copy edit", &s);
    c.free();
    rows.compare(&mut sweep, &table);
    rows.covers(&mut sweep, &table, &["icon_source"], &[]);
    sweep.finish();
}

#[test]
fn icon_sets_report_sizes_and_render_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("IconSet");
    let mut rows = Rows::default();
    let registry = IconSizes::new();
    let k07 = registry.register("k07-size", 40, 30).unwrap();
    registry.register("k07-second", 12, 12).unwrap();
    let set = IconSet::new();
    rows.push("get_sizes", "new", sizes(&set, &registry));
    let mut a = IconSource::new();
    a.set_pixbuf(Some(pixels()));
    a.set_size(IconSize::MENU);
    a.set_size_wildcarded(false);
    set.add_source(&a).unwrap();
    rows.push("get_sizes", "menu source", sizes(&set, &registry));
    a.set_size(IconSize::DIALOG);
    set.add_source(&a).unwrap();
    rows.push("get_sizes", "menu and dialog", sizes(&set, &registry));
    a.set_size_wildcarded(true);
    set.add_source(&a).unwrap();
    rows.push("get_sizes", "with wildcard", sizes(&set, &registry));
    let from_pb = IconSet::new_from_pixbuf(pixels());
    rows.push("get_sizes", "from pixbuf", sizes(&from_pb, &registry));
    let display = GdkDisplay::new(":gtk-k07-iconset").unwrap();
    let screen = GdkScreen::new(&display, 0, ":gtk-k07-iconset.0").unwrap();
    let context = StyleContext::new_for_screen(&screen, &StyleEnvironment::new()).unwrap();
    let services = IconRenderServices::new(&registry, None);
    for size in [
        IconSize::MENU,
        IconSize::BUTTON,
        IconSize::DIALOG,
        IconSize(-1),
        k07,
    ] {
        let rendered = from_pb
            .render_icon_pixbuf(&context, size, &services)
            .unwrap();
        let dimensions = rendered.dimensions();
        let step = format!("size {}", size.0);
        rows.push(
            "render_icon_pixbuf",
            &step,
            format!("{}x{}", dimensions.width(), dimensions.height()),
        );
        let p = rendered.surface().pixel(0, 0).unwrap();
        rows.push(
            "render_icon_pixbuf",
            &format!("{step} pixel"),
            format!("{},{},{},{}", p.red, p.green, p.blue, p.alpha),
        );
    }
    let rendered = set
        .render_icon_pixbuf(&context, IconSize::DIALOG, &services)
        .unwrap();
    let dimensions = rendered.dimensions();
    rows.push(
        "render_icon_pixbuf",
        "sized set dialog",
        format!("{}x{}", dimensions.width(), dimensions.height()),
    );
    let copy = set.copy();
    copy.add_source(&a).unwrap();
    rows.push("get_sizes", "copy", sizes(&copy, &registry));
    rows.push("get_sizes", "original after copy", sizes(&set, &registry));
    let shared = set.r#ref();
    sweep.check(
        "icon_set_ref",
        "same sources",
        shared.sources().len(),
        set.sources().len(),
    );
    shared.unref();
    rows.compare(&mut sweep, &table);
    sweep.finish();
}

#[test]
fn factories_and_stock_items_follow_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("IconFactory and stock");
    let mut rows = Rows::default();
    let defaults = IconFactories::new();
    let from_pb = IconSet::new_from_pixbuf(pixels());
    let set = IconSet::new();
    let same = |found: Option<IconSet>, wanted: &IconSet| {
        found.is_some_and(|found| found.sources().len() == wanted.sources().len())
    };
    let f = IconFactory::new(&defaults);
    rows.push(
        "factory_lookup",
        "empty",
        if f.lookup("k07-stock").is_some() {
            "set"
        } else {
            "null"
        },
    );
    f.add("k07-stock", &from_pb).unwrap();
    rows.push(
        "factory_lookup",
        "added",
        if same(f.lookup("k07-stock"), &from_pb) {
            "same"
        } else {
            "other"
        },
    );
    f.add("k07-stock", &set).unwrap();
    rows.push(
        "factory_lookup",
        "replaced",
        if same(f.lookup("k07-stock"), &set) {
            "same"
        } else {
            "other"
        },
    );
    rows.push(
        "lookup_default",
        "before add_default",
        if defaults.lookup_default("k07-stock").is_some() {
            "set"
        } else {
            "null"
        },
    );
    f.add_default(&defaults);
    rows.push(
        "lookup_default",
        "after add_default",
        if same(defaults.lookup_default("k07-stock"), &set) {
            "same"
        } else {
            "other"
        },
    );
    let g2 = IconFactory::new(&defaults);
    g2.add("k07-stock", &from_pb).unwrap();
    g2.add_default(&defaults);
    rows.push(
        "lookup_default",
        "newest factory",
        if same(defaults.lookup_default("k07-stock"), &from_pb) {
            "newest"
        } else {
            "older"
        },
    );
    g2.remove_default(&defaults);
    rows.push(
        "lookup_default",
        "after remove",
        if same(defaults.lookup_default("k07-stock"), &set) {
            "older"
        } else {
            "other"
        },
    );
    f.remove_default(&defaults);
    rows.push(
        "lookup_default",
        "all removed",
        if defaults.lookup_default("k07-stock").is_some() {
            "set"
        } else {
            "null"
        },
    );
    rows.push(
        "lookup_default",
        "builtin gtk-ok",
        if defaults.lookup_default("gtk-ok").is_some() {
            "set"
        } else {
            "null"
        },
    );

    let stock = StockRegistry::new();
    let item_row = |item: Option<StockItem>, domain: bool| match item {
        Some(item) => {
            let mut text = format!(
                "true label={} modifier={} keyval={}",
                item.label.clone().unwrap_or_default(),
                item.modifier,
                item.keyval
            );
            if domain {
                text.push_str(&format!(
                    " domain={}",
                    item.translation_domain.unwrap_or_else(|| "null".to_owned())
                ));
            }
            text
        }
        None => "false".to_owned(),
    };
    rows.push(
        "stock_lookup",
        "gtk-ok",
        item_row(stock.lookup("gtk-ok"), true),
    );
    rows.push(
        "stock_lookup",
        "gtk-quit",
        item_row(stock.lookup("gtk-quit"), false),
    );
    rows.push(
        "stock_lookup",
        "missing",
        item_row(stock.lookup("k07-missing"), false),
    );
    let mine = StockItem {
        stock_id: "k07-item".to_owned(),
        label: Some("_K07".to_owned()),
        modifier: GDK_CONTROL_MASK,
        keyval: KEY_K,
        translation_domain: None,
    };
    stock.add(std::slice::from_ref(&mine)).unwrap();
    rows.push(
        "stock_lookup",
        "added",
        item_row(stock.lookup("k07-item"), false),
    );
    let replaced = StockItem {
        label: Some("_Replaced".to_owned()),
        modifier: 0,
        keyval: 0,
        ..mine.clone()
    };
    stock.add(&[replaced]).unwrap();
    let label = stock.lookup("k07-item").and_then(|item| item.label);
    rows.push(
        "stock_lookup",
        "replaced",
        format!("true label={}", label.unwrap_or_default()),
    );
    let ids = stock.list_ids();
    rows.push(
        "stock_list_ids",
        "contents",
        format!(
            "mine={} gtk-ok={}",
            i32::from(ids.iter().any(|id| id == "k07-item")),
            i32::from(ids.iter().any(|id| id == "gtk-ok"))
        ),
    );
    let copy = mine.copy();
    rows.push(
        "stock_item_copy",
        "fields",
        format!(
            "{} {} {} {}",
            copy.stock_id,
            copy.label.clone().unwrap_or_default(),
            copy.modifier,
            copy.keyval
        ),
    );
    copy.free();
    rows.compare(&mut sweep, &table);
    rows.covers(
        &mut sweep,
        &table,
        &[
            "factory_lookup",
            "lookup_default",
            "stock_lookup",
            "stock_list_ids",
            "stock_item_copy",
        ],
        &[],
    );
    sweep.finish();
}
