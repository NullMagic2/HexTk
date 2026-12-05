//! Module: hex_toolkit.tests.verify_gtk.r06.theme
//! Purpose: Check GtkIconTheme/GtkIconInfo lifecycles against GTK 3.24 on the K07Theme fixture:
//! infos after a copy is freed, the path changes and the theme is released; queries with the
//! fixture, emptied and re-appended path; changed after disconnect; sync and async symbolic
//! loads of a "-symbolic.png", a regular icon and a pixbuf info.
//! Created: 2026-11-28
//! Architecture: probes/theme.out (V/probes/gtk2-r06/theme.c; xdgdata/icons copies K07Theme).
//! Async loads are awaited by polling the future (the Rust *_finish) while the context iterates.

use crate::gtk_r06_support::KEY_FIELDS;
use crate::sweep::{ProbeTable, SETTLE_DEADLINE, Scene, Sweep};
use hex_toolkit::color::{ProfiledColor, RgbProfile};
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::icon_theme::{
    IconInfo, IconLoadFuture, IconLookupFlags, IconTheme, IconThemeError,
};
use hex_toolkit::image::{ImageGicon, ImagePixels};
use hex_toolkit::legacy_style::LegacyStyleDefaults;
use hex_toolkit::style_context::{LegacyStyleState, StyleContext};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use std::cell::Cell;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};
use std::time::{Duration, Instant};

const TABLE: &str = include_str!("probes/theme.out");
const THEME: &str = "K07Theme";
const PUMP_STEP: Duration = Duration::from_millis(2);

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/verify_gtk/k07/icons")
}

fn flags() -> IconLookupFlags {
    IconLookupFlags::default()
}

fn dims(pixels: &ImagePixels) -> String {
    let side = pixels.dimensions();
    format!("{}x{}", side.width(), side.height())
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
    let load = info
        .load_icon()
        .map_or("-1x-1".to_owned(), |pixels| dims(&pixels));
    format!(
        "file={} size={} scale={} symbolic={} builtin={} load={load}",
        relative(info.get_filename()),
        info.get_base_size(),
        info.get_base_scale(),
        info.is_symbolic(),
        if info.get_builtin_pixbuf().is_some() {
            "set"
        } else {
            "null"
        },
    )
}

fn found(info: Result<Option<IconInfo>, IconThemeError>) -> String {
    info_row(info.ok().flatten())
}

fn loaded(result: Result<Arc<ImagePixels>, IconThemeError>) -> String {
    match result {
        Ok(pixels) => format!("{} none", dims(&pixels)),
        Err(_) => "-1x-1 error".to_owned(),
    }
}

fn centre(pixels: &ImagePixels) -> String {
    let surface = pixels.surface();
    let side = surface.dimensions();
    let p = surface.pixel(side.width() / 2, side.height() / 2).unwrap();
    format!("{:02x}{:02x}{:02x}{:02x}", p.red, p.green, p.blue, p.alpha)
}

struct Rows<'a> {
    sweep: &'a mut Sweep,
    table: &'a ProbeTable,
}

impl Rows<'_> {
    fn check(&mut self, member: &str, step: &str, got: impl Into<String>) {
        let key = format!("{member}|{step}");
        let want = self.table.want(&key).to_owned();
        self.sweep.check(&key, "probe", got.into(), want);
    }
}

fn theme_rows(rows: &mut Rows, theme: &IconTheme, step: &str) {
    rows.check("has_icon", step, theme.has_icon("k07-copy").to_string());
    let fixture_icons = theme
        .list_icons(Some("Actions"))
        .iter()
        .filter(|name| name.starts_with("k07-"))
        .count();
    rows.check("list_icons", step, fixture_icons.to_string());
    let actions = theme
        .list_contexts()
        .iter()
        .any(|context| context == "Actions");
    rows.check(
        "list_contexts",
        step,
        format!("actions={}", i32::from(actions)),
    );
    let sizes: Vec<String> = theme
        .get_icon_sizes("k07-copy")
        .iter()
        .map(i32::to_string)
        .collect();
    rows.check("get_icon_sizes", step, format!("[{}]", sizes.join(",")));
    rows.check(
        "get_example_icon_name",
        step,
        theme
            .get_example_icon_name()
            .unwrap_or_else(|| "null".to_owned()),
    );
    rows.check(
        "lookup_icon",
        step,
        found(theme.lookup_icon("k07-copy", 24, flags())),
    );
    rows.check(
        "lookup_icon_for_scale",
        step,
        found(theme.lookup_icon_for_scale("k07-copy", 16, 2, flags())),
    );
    let names = ["k07-missing", "k07-only16"];
    rows.check(
        "choose_icon",
        step,
        found(theme.choose_icon(&names, 16, flags())),
    );
    rows.check(
        "choose_icon_for_scale",
        step,
        found(theme.choose_icon_for_scale(&names, 16, 2, flags())),
    );
    let gicon = ImageGicon::Themed(Arc::from(vec![Arc::from("k07-copy")]));
    rows.check(
        "lookup_by_gicon",
        step,
        found(theme.lookup_by_gicon(&gicon, 16, flags())),
    );
    rows.check(
        "lookup_by_gicon_for_scale",
        step,
        found(theme.lookup_by_gicon_for_scale(&gicon, 16, 2, flags())),
    );
    rows.check(
        "load_icon",
        step,
        loaded(theme.load_icon("k07-copy", 24, flags())),
    );
    rows.check(
        "load_icon_for_scale",
        step,
        loaded(theme.load_icon_for_scale("k07-copy", 16, 2, flags())),
    );
    let surface = theme.load_surface("k07-copy", 16, 2, flags());
    rows.check(
        "load_surface",
        step,
        surface.map_or("null error".to_owned(), |surface| {
            let side = surface.surface.dimensions();
            format!("{}x{} none", side.width(), side.height())
        }),
    );
}

fn changes(theme: &IconTheme) -> (Rc<Cell<usize>>, hex_toolkit::signal::HandlerId) {
    let count = Rc::new(Cell::new(0));
    let sink = count.clone();
    let id = theme.connect_changed(move |_| sink.set(sink.get() + 1));
    (count, id)
}

#[test]
fn icon_infos_and_theme_queries_follow_the_theme_lifecycle_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("icon theme lifecycle");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let theme = IconTheme::new();
    theme.set_search_path(&[fixture()]).unwrap();
    theme.set_custom_theme(Some(THEME)).unwrap();
    let (changed, handler) = changes(&theme);
    theme_rows(&mut rows, &theme, "fixture");
    let info = theme.lookup_icon("k07-copy", 16, flags()).unwrap().unwrap();
    let copy = info.copy();
    info.free();
    rows.check("icon_info", "copy after free", info_row(Some(copy.clone())));
    changed.set(0);
    theme
        .set_search_path(&[PathBuf::from("/nonexistent/k07")])
        .unwrap();
    rows.check(
        "changed",
        "path emptied",
        i32::from(changed.get() > 0).to_string(),
    );
    rows.check(
        "icon_info",
        "theme path emptied",
        info_row(Some(copy.clone())),
    );
    theme_rows(&mut rows, &theme, "path emptied");
    theme.append_search_path(&fixture()).unwrap();
    let _ = theme.rescan_if_needed();
    theme_rows(&mut rows, &theme, "path appended");
    theme.disconnect_changed(handler);
    changed.set(0);
    theme
        .prepend_search_path(Path::new("/nonexistent/k07b"))
        .unwrap();
    rows.check(
        "changed",
        "after disconnect",
        i32::from(changed.get() > 0).to_string(),
    );
    drop(theme);
    rows.check("icon_info", "theme released", info_row(Some(copy)));
    sweep.finish();
}

fn colors() -> hex_toolkit::icon_theme::IconSymbolicColors {
    let color = |rgb: [f64; 3]| ProfiledColor::new(rgb, 1.0, RgbProfile::Srgb).unwrap();
    hex_toolkit::icon_theme::IconSymbolicColors {
        foreground: color([0.0, 0.0, 1.0]),
        success: Some(color([0.0, 1.0, 0.0])),
        warning: None,
        error: None,
    }
}

/// Polls an async load while the runtime context iterates (the Rust *_finish).
fn wait(
    scene: &Scene,
    mut future: IconLoadFuture,
) -> Option<Result<(Arc<ImagePixels>, bool), IconThemeError>> {
    let context = scene.runtime().context();
    let mut task = Context::from_waker(Waker::noop());
    let start = Instant::now();
    while start.elapsed() < SETTLE_DEADLINE {
        if let Poll::Ready(result) = Pin::new(&mut future).poll(&mut task) {
            return Some(result);
        }
        let _ = context.iteration();
        std::thread::sleep(PUMP_STEP);
    }
    None
}

fn symbolic_row(
    result: Result<(Arc<ImagePixels>, bool), IconThemeError>,
    with_centre: bool,
) -> String {
    match result {
        Ok((pixels, was)) if with_centre => format!(
            "{} symbolic={} none centre={}",
            dims(&pixels),
            i32::from(was),
            centre(&pixels)
        ),
        Ok((pixels, was)) => format!("{} symbolic={} none", dims(&pixels), i32::from(was)),
        Err(_) if with_centre => "-1x-1 symbolic=0 error centre=none".to_owned(),
        Err(_) => "-1x-1 symbolic=0 error".to_owned(),
    }
}

fn symbolic_rows(rows: &mut Rows, scene: &Scene, info: &IconInfo, step: &str) {
    let context = StyleContext::new_standalone().unwrap();
    let style = LegacyStyleDefaults::new().style_new().unwrap();
    rows.check(
        "load_symbolic",
        step,
        symbolic_row(info.load_symbolic(&colors()), true),
    );
    rows.check(
        "load_symbolic_for_context",
        step,
        symbolic_row(info.load_symbolic_for_context(&context), true),
    );
    rows.check(
        "load_symbolic_for_style",
        step,
        symbolic_row(
            info.load_symbolic_for_style(&style, LegacyStyleState::Normal),
            false,
        ),
    );
    let main = scene.runtime().context();
    let pending =
        |result: Option<_>| result.map_or("pending".to_owned(), |r| symbolic_row(r, false));
    rows.check(
        "load_icon_async",
        step,
        pending(wait(scene, info.load_icon_async(&main))),
    );
    rows.check(
        "load_symbolic_async",
        step,
        pending(wait(scene, info.load_symbolic_async(&main, &colors()))),
    );
    let future = info.load_symbolic_for_context_async(&main, &context);
    rows.check(
        "load_symbolic_for_context_async",
        step,
        match future {
            Ok(future) => pending(wait(scene, future)),
            Err(_) => "-1x-1 symbolic=0 error".to_owned(),
        },
    );
}

#[test]
fn symbolic_and_async_loads_outlive_the_theme_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let mut sweep = Sweep::new("icon info loads");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let theme = IconTheme::new();
    theme.set_search_path(&[fixture()]).unwrap();
    theme.set_custom_theme(Some(THEME)).unwrap();
    let symbolic = theme
        .lookup_icon("k07-arrow-symbolic", 24, flags())
        .unwrap()
        .unwrap();
    let plain = theme.lookup_icon("k07-copy", 24, flags()).unwrap().unwrap();
    drop(theme);
    symbolic_rows(&mut rows, &scene, &symbolic, "symbolic, theme released");
    symbolic_rows(&mut rows, &scene, &plain, "regular, theme released");
    plain.set_raw_coordinates(true);
    rows.check(
        "set_raw_coordinates",
        "regular",
        format!(
            "rect={} points={}",
            if plain.get_embedded_rect().is_some() {
                "set"
            } else {
                "none"
            },
            if plain.get_attach_points().is_some() {
                "set"
            } else {
                "none"
            }
        ),
    );
    rows.check(
        "get_display_name",
        "regular",
        plain
            .get_display_name()
            .unwrap_or_else(|| "null".to_owned()),
    );
    rows.check(
        "load_surface",
        "regular",
        plain.load_surface().map_or("null".to_owned(), |surface| {
            let side = surface.surface.dimensions();
            format!("{}x{}", side.width(), side.height())
        }),
    );
    let theme = IconTheme::new();
    let red = RgbaPixel {
        red: u8::MAX,
        green: 0,
        blue: 0,
        alpha: u8::MAX,
    };
    let pixels = Arc::new(ImagePixels::new(
        CpuSurface::new(PixelDimensions::new(10, 10).unwrap(), red).unwrap(),
        RgbProfile::Srgb,
    ));
    let info = IconInfo::new_for_pixbuf(&theme, pixels.clone());
    drop(pixels);
    drop(theme);
    rows.check(
        "icon_info_new_for_pixbuf",
        "theme and pixbuf released",
        info_row(Some(info.clone())),
    );
    symbolic_rows(&mut rows, &scene, &info, "pixbuf info");
    sweep.finish();
}
