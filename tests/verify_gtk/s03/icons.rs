//! Module: hex_toolkit.tests.verify_gtk.s03.icons
//! Purpose: Check GtkIconInfo loads with edge inputs (corrupt and empty PNGs, a forced size, a
//! symbolic PNG, a pixbuf info; contexts and styles in other states), async loads finished after
//! the info, theme or context widget went away, set_raw_coordinates on an icon with .icon data,
//! the default and per-screen themes and search paths, set_screen, the changed class handler,
//! resource paths, builtin icons and GtkImage constructors with edge values, against GTK 3.24.
//! Created: 2026-12-01
//! Architecture: probes/icons3.out (V/probes/gtk3-s03/icons3.c), fixture theme s03/icons/S03Theme
//! (copied into the probe kit); every theme gets that search path before any lookup. An async
//! load ends through its first poll or, when pending, IconInfo::load_*_finish after its waker.

use crate::gtk_s03_support::{Closer, KEY_FIELDS, Rows, Styled};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::color::{ProfiledColor, RgbProfile};
use hex_toolkit::css::CssProvider;
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::icon_theme::{
    IconAssetDecoder, IconDecodeRequest, IconInfo, IconLoadFuture, IconLookupFlags,
    IconSymbolicColors, IconTheme, IconThemeClass, IconThemeError, IconThemeRegistry,
};
use hex_toolkit::image::{
    Image, ImageAnimation, ImageAnimationFrame, ImagePixels, ImageProperty, ImagePropertyValue,
    ImageStorageType,
};
use hex_toolkit::legacy_style::LegacyStyle;
use hex_toolkit::settings::STYLE_PROVIDER_PRIORITY_USER;
use hex_toolkit::style_context::{LegacyStyleState, StyleContext};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::widget_path::WidgetPathState;
use std::cell::RefCell;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll, Wake, Waker};

const TABLE: &str = include_str!("probes/icons3.out");
const THEME: &str = "S03Theme";
const CONTEXT_CSS: &str = "* { color: #0000ff; } *:disabled { color: rgba(255,0,0,0.5); }";
const BUILTIN_SIDE: u32 = 12;
const PIXBUF_SIDE: u32 = 10;
const FRAME_NS: u64 = 10_000_000;
/// The probe's fixture search path is its only XDG data dir's icons, printed "$DIR0/icons".
const FIXTURE_ROW: &str = "$DIR0/icons";

type Loaded = Result<(Arc<ImagePixels>, bool), IconThemeError>;

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/verify_gtk/s03/icons")
}

fn fixture_theme() -> IconTheme {
    let theme = IconTheme::new();
    theme.set_search_path(&[fixture()]).unwrap();
    theme.set_custom_theme(Some(THEME)).unwrap();
    theme
}

fn centre(pixels: &ImagePixels) -> String {
    let surface = pixels.surface();
    let side = surface.dimensions();
    let p = surface.pixel(side.width() / 2, side.height() / 2).unwrap();
    format!("{:02x}{:02x}{:02x}{:02x}", p.red, p.green, p.blue, p.alpha)
}

fn loaded(result: &Loaded) -> String {
    match result {
        Ok((pixels, symbolic)) => {
            let side = pixels.dimensions();
            format!(
                "{}x{} symbolic={} centre={}",
                side.width(),
                side.height(),
                i32::from(*symbolic),
                centre(pixels)
            )
        }
        Err(_) => "error".to_owned(),
    }
}

fn colors() -> IconSymbolicColors {
    IconSymbolicColors {
        foreground: ProfiledColor::new([0.0, 0.0, 1.0], 1.0, RgbProfile::Srgb).unwrap(),
        success: None,
        warning: None,
        error: None,
    }
}

#[derive(Default)]
struct Flag(AtomicBool);

impl Wake for Flag {
    fn wake(self: Arc<Self>) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// The future's result: its first poll's when ready, else the finish call's after its waker
/// fired; None when it never completed within the settle deadline.
fn complete(
    scene: &Scene,
    mut future: IconLoadFuture,
    finish: impl FnOnce(IconLoadFuture) -> Loaded,
) -> Option<Loaded> {
    let flag = Arc::new(Flag::default());
    let waker = Waker::from(flag.clone());
    let mut task = Context::from_waker(&waker);
    if let Poll::Ready(result) = Pin::new(&mut future).poll(&mut task) {
        return Some(result);
    }
    if !scene.settle_until(|| flag.0.load(Ordering::SeqCst)) {
        return None;
    }
    Some(finish(future))
}

fn shown(result: Option<Loaded>) -> String {
    result.map_or("pending".to_owned(), |result| loaded(&result))
}

fn context() -> StyleContext {
    let context = StyleContext::new_standalone().unwrap();
    let provider = CssProvider::new();
    provider
        .load_from_data(CONTEXT_CSS, STYLE_PROVIDER_PRIORITY_USER)
        .unwrap();
    context.add_css_provider(&provider, STYLE_PROVIDER_PRIORITY_USER);
    context
}

fn async_rows(rows: &mut Rows, scene: &Scene, info: &IconInfo, context: &StyleContext, step: &str) {
    let main = scene.runtime().context();
    let finish_info = info.clone();
    rows.check(
        "load_icon_finish",
        step,
        shown(complete(scene, info.load_icon_async(&main), |future| {
            finish_info.load_icon_finish(future)
        })),
    );
    let finish_info = info.clone();
    rows.check(
        "load_symbolic_finish",
        step,
        shown(complete(
            scene,
            info.load_symbolic_async(&main, &colors()),
            |future| finish_info.load_symbolic_finish(future),
        )),
    );
    context.set_state_flags(WidgetPathState::INSENSITIVE);
    let finish_info = info.clone();
    let got = match info.load_symbolic_for_context_async(&main, context) {
        Ok(future) => shown(complete(scene, future, |future| {
            finish_info.load_symbolic_for_context_finish(future)
        })),
        Err(_) => "error".to_owned(),
    };
    context.set_state_flags(WidgetPathState::NORMAL);
    rows.check("load_symbolic_for_context_finish", step, got);
}

fn sync_rows(rows: &mut Rows, info: &IconInfo, context: &StyleContext, step: &str) {
    rows.check(
        "load_surface",
        step,
        info.load_surface().map_or("error".to_owned(), |surface| {
            let side = surface.surface.dimensions();
            format!("{}x{}", side.width(), side.height())
        }),
    );
    rows.check(
        "load_symbolic",
        step,
        loaded(&info.load_symbolic(&colors())),
    );
    for (state, name) in [
        (WidgetPathState::NORMAL, "normal"),
        (WidgetPathState::INSENSITIVE, "insensitive"),
    ] {
        context.set_state_flags(state);
        rows.check(
            "load_symbolic_for_context",
            &format!("{step} {name}"),
            loaded(&info.load_symbolic_for_context(context)),
        );
    }
    context.set_state_flags(WidgetPathState::NORMAL);
    let style = LegacyStyle::with_context(context);
    for (state, name) in [
        (LegacyStyleState::Normal, "normal"),
        (LegacyStyleState::Active, "active"),
        (LegacyStyleState::Prelight, "prelight"),
        (LegacyStyleState::Selected, "selected"),
        (LegacyStyleState::Insensitive, "insensitive"),
    ] {
        rows.check(
            "load_symbolic_for_style",
            &format!("{step} {name}"),
            loaded(&info.load_symbolic_for_style(&style, state)),
        );
    }
}

fn lookup(theme: &IconTheme, name: &str, size: u32, force: bool) -> IconInfo {
    let flags = IconLookupFlags {
        force_size: force,
        ..IconLookupFlags::default()
    };
    theme.lookup_icon(name, size, flags).unwrap().unwrap()
}

#[test]
fn icon_infos_load_corrupt_forced_symbolic_and_pixbuf_icons_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let _closer = Closer::new(&scene);
    let theme = fixture_theme();
    let context = context();
    let mut sweep = Sweep::new("icon info loads");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    for (step, name, size, force) in [
        ("good", "s03-good", 16, false),
        ("corrupt", "s03-corrupt", 16, false),
        ("empty file", "s03-empty", 16, false),
        ("forced 32", "s03-good", 32, true),
        ("symbolic", "s03-arrow-symbolic", 24, false),
    ] {
        let info = lookup(&theme, name, size, force);
        sync_rows(&mut rows, &info, &context, step);
        async_rows(&mut rows, &scene, &info, &context, step);
    }
    let pixels = Arc::new(ImagePixels::new(
        CpuSurface::new(
            PixelDimensions::new(PIXBUF_SIDE, PIXBUF_SIDE).unwrap(),
            RgbaPixel {
                red: u8::MAX,
                green: 0,
                blue: 0,
                alpha: u8::MAX,
            },
        )
        .unwrap(),
        RgbProfile::Srgb,
    ));
    let info = IconInfo::new_for_pixbuf(&theme, pixels);
    rows.check(
        "load_surface",
        "pixbuf info",
        info.load_surface().map_or("error".to_owned(), |surface| {
            let side = surface.surface.dimensions();
            format!("{}x{}", side.width(), side.height())
        }),
    );
    let main = scene.runtime().context();
    let finish_info = info.clone();
    rows.check(
        "load_symbolic_finish",
        "pixbuf info",
        shown(complete(
            &scene,
            info.load_symbolic_async(&main, &colors()),
            |future| finish_info.load_symbolic_finish(future),
        )),
    );
    sweep.finish();
}

#[test]
fn async_icon_loads_finish_after_their_sources_go_away_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let _closer = Closer::new(&scene);
    let main = scene.runtime().context();
    let context = context();
    let mut sweep = Sweep::new("icon info finishes");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let theme = fixture_theme();
    let (a, b) = (
        lookup(&theme, "s03-good", 16, false),
        lookup(&theme, "s03-arrow-symbolic", 24, false),
    );
    // load_icon_finish validates the result's source (g_task_is_valid): a foreign one fails.
    let foreign = complete(&scene, a.load_icon_async(&main), |future| {
        b.load_icon_finish(future)
    });
    rows.sweep.check(
        "load_icon_finish|foreign result",
        "fails",
        foreign.is_some_and(|result| result.is_err()),
        table
            .want("load_icon_finish|foreign result")
            .starts_with("error"),
    );
    for kind in ["icon", "symbolic", "symbolic_for_context"] {
        let theme = fixture_theme();
        let info = lookup(&theme, "s03-arrow-symbolic", 24, false);
        context.set_state_flags(WidgetPathState::INSENSITIVE);
        let future = match kind {
            "icon" => info.load_icon_async(&main),
            "symbolic" => info.load_symbolic_async(&main, &colors()),
            _ => info
                .load_symbolic_for_context_async(&main, &context)
                .unwrap(),
        };
        context.set_state_flags(WidgetPathState::NORMAL);
        let finisher = info.clone();
        drop(info);
        drop(theme);
        let got = complete(&scene, future, move |future| match kind {
            "icon" => finisher.load_icon_finish(future),
            "symbolic" => finisher.load_symbolic_finish(future),
            _ => finisher.load_symbolic_for_context_finish(future),
        });
        rows.check(
            &format!("load_{kind}_finish"),
            "info and theme released",
            shown(got),
        );
    }
    let styled = Styled::new(&scene, Phase::Mapped, CONTEXT_CSS, "k07r");
    let future = b
        .load_symbolic_for_context_async(&main, &styled.context)
        .unwrap();
    styled.placed.window().unwrap().widget().destroy();
    rows.check(
        "load_symbolic_for_context_finish",
        "context widget destroyed",
        shown(complete(&scene, future, |future| {
            b.load_symbolic_for_context_finish(future)
        })),
    );
    let data = [
        ("base size", lookup(&theme, "s03-good", 16, false)),
        ("forced 32", lookup(&theme, "s03-good", 32, true)),
    ];
    for (step, info) in data {
        for raw in [false, true] {
            info.set_raw_coordinates(raw);
            rows.check(
                "set_raw_coordinates",
                &format!("{step} raw={}", i32::from(raw)),
                format!(
                    "rect={} points={} name={}",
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
                    info.get_display_name().unwrap_or_else(|| "null".to_owned())
                ),
            );
        }
    }
    sweep.finish();
}

#[test]
#[ignore = "question (icon_theme.rs, other job's file): GTK's load_symbolic_finish and load_symbolic_for_context_finish return another info's result without validating its source (no warning, probe rows foreign result); HexTk refuses it with ForeignResult"]
fn symbolic_finishes_accept_another_infos_result_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let _closer = Closer::new(&scene);
    let main = scene.runtime().context();
    let context = context();
    let theme = fixture_theme();
    let (a, b) = (
        lookup(&theme, "s03-good", 16, false),
        lookup(&theme, "s03-arrow-symbolic", 24, false),
    );
    let mut sweep = Sweep::new("foreign symbolic finishes");
    let got = complete(&scene, a.load_symbolic_async(&main, &colors()), |future| {
        b.load_symbolic_finish(future)
    });
    sweep.check(
        "load_symbolic_finish|foreign result",
        "probe",
        shown(got),
        table.want("load_symbolic_finish|foreign result").to_owned(),
    );
    let future = a.load_symbolic_for_context_async(&main, &context).unwrap();
    let got = complete(&scene, future, |future| {
        b.load_symbolic_for_context_finish(future)
    });
    sweep.check(
        "load_symbolic_for_context_finish|foreign result",
        "probe",
        shown(got),
        table
            .want("load_symbolic_for_context_finish|foreign result")
            .to_owned(),
    );
    sweep.finish();
}

/// The search path with the environment's directories replaced by GTK's placeholders, each
/// system data directory collapsed to "$DIR" (the probe has one, the runner two).
fn symbolic_path(paths: &[PathBuf]) -> String {
    let env = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    let home = env("HOME").map(PathBuf::from).unwrap_or_default();
    let data = env("XDG_DATA_HOME").map_or_else(|| home.join(".local/share"), PathBuf::from);
    let dirs: Vec<PathBuf> = env("XDG_DATA_DIRS").map_or_else(
        || {
            vec![
                PathBuf::from("/usr/local/share"),
                PathBuf::from("/usr/share"),
            ]
        },
        |value| std::env::split_paths(&value).collect(),
    );
    let mut shown: Vec<String> = paths
        .iter()
        .map(|path| {
            if let Ok(rest) = path.strip_prefix(&data) {
                format!("$DATA/{}", rest.display())
            } else if let Ok(rest) = path.strip_prefix(&home) {
                format!("$HOME/{}", rest.display())
            } else if let Some(rest) = dirs.iter().find_map(|dir| path.strip_prefix(dir).ok()) {
                format!("$DIR/{}", rest.display())
            } else {
                path.display().to_string()
            }
        })
        .collect();
    shown.dedup();
    shown.join(",")
}

fn collapsed(row: &str) -> String {
    row.replace("$DIR0", "$DIR")
}

#[test]
fn default_and_screen_themes_keep_their_search_paths_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("icon theme registries and search paths");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let registry = IconThemeRegistry::default();
    let default = registry.get_default();
    rows.sweep.check(
        "get_search_path|default",
        "symbolic",
        symbolic_path(&default.get_search_path()),
        collapsed(table.want("get_search_path|default")),
    );
    let marker = vec![PathBuf::from("/k07/marker")];
    default.set_search_path(&marker).unwrap();
    let extra = default.clone();
    drop(extra);
    rows.check(
        "get_default",
        "after extra ref released",
        if registry.get_default().get_search_path() == marker {
            "same"
        } else {
            "other"
        },
    );
    let display = GdkDisplay::new(":gtk3-s03-icons").unwrap();
    let screen = GdkScreen::new(&display, 0, ":gtk3-s03-icons.0").unwrap();
    let second = registry.get_for_screen(&screen);
    let other = second.get_search_path() != marker;
    second
        .set_search_path(&[PathBuf::from("/k07/second")])
        .unwrap();
    let again = registry.get_for_screen(&screen).get_search_path() == second.get_search_path();
    rows.check(
        "get_for_screen",
        "second display",
        format!(
            "{} again={}",
            if other { "other" } else { "same" },
            if again { "same" } else { "other" }
        ),
    );
    let fresh = IconThemeRegistry::default().get_for_screen(&screen);
    rows.sweep.check(
        "get_search_path|second display",
        "symbolic",
        symbolic_path(&fresh.get_search_path()),
        collapsed(table.want("get_search_path|second display")),
    );
    second.set_search_path(&[fixture()]).unwrap();
    display.close();
    let path = if second.get_search_path() == [fixture()] {
        FIXTURE_ROW.to_owned()
    } else {
        symbolic_path(&second.get_search_path())
    };
    rows.check(
        "get_for_screen",
        "reffed theme after display closed",
        format!("alive=true path={path}"),
    );
    let theme = IconTheme::new();
    rows.sweep.check(
        "get_search_path|new",
        "symbolic",
        symbolic_path(&theme.get_search_path()),
        collapsed(table.want("get_search_path|new")),
    );
    theme.set_search_path(&[fixture()]).unwrap();
    rows.check(
        "get_search_path",
        "set",
        u8::from(!theme.get_search_path().is_empty()).to_string(),
    );
    theme.append_search_path(Path::new("/k07/a")).unwrap();
    theme.prepend_search_path(Path::new("/k07/b")).unwrap();
    let mut got = theme.get_search_path();
    rows.check(
        "get_search_path",
        "appended prepended",
        format!(
            "{} first={} last={}",
            got.len(),
            got[0].display(),
            got[got.len() - 1].display()
        ),
    );
    got[0] = PathBuf::from("/k07/edited");
    rows.check(
        "get_search_path",
        "returned copy edited",
        format!("first={}", theme.get_search_path()[0].display()),
    );
    theme.set_search_path(&[]).unwrap();
    rows.check(
        "get_search_path",
        "emptied",
        theme.get_search_path().len().to_string(),
    );
    sweep.finish();
}

#[test]
#[ignore = "question (icon_theme.rs, other job's file; no ambient default screen, as the r06 style-context question): GTK's gtk_icon_theme_get_default is the default screen's theme; HexTk's IconThemeRegistry::get_default is a separate screenless theme"]
fn default_theme_is_the_default_screens_theme_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let _closer = Closer::new(&scene);
    let styled = Styled::new(&scene, Phase::Mapped, CONTEXT_CSS, "k07r");
    let screen = styled.context.get_screen().unwrap();
    let registry = IconThemeRegistry::default();
    let marker = vec![PathBuf::from("/k07/marker")];
    registry.get_default().set_search_path(&marker).unwrap();
    let same = registry.get_for_screen(&screen).get_search_path() == marker;
    let mut sweep = Sweep::new("default icon theme");
    sweep.check(
        "get_default|for default screen",
        "probe",
        if same { "same" } else { "other" },
        table.want("get_default|for default screen"),
    );
    sweep.finish();
}

#[test]
fn set_screen_keeps_a_custom_theme_on_every_screen_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let _closer = Closer::new(&scene);
    let styled = Styled::new(&scene, Phase::Mapped, CONTEXT_CSS, "k07r");
    let screen = styled.context.get_screen().unwrap();
    let mut sweep = Sweep::new("icon theme set_screen");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let theme = fixture_theme();
    assert!(theme.has_icon("s03-good"));
    let changed = Rc::new(std::cell::Cell::new(0));
    let sink = changed.clone();
    theme.connect_changed(move |_| sink.set(sink.get() + 1));
    let check = |rows: &mut Rows, step: &str, with_has: bool| {
        let got = if with_has {
            format!(
                "changed={} has={}",
                changed.get(),
                theme.has_icon("s03-good")
            )
        } else {
            format!("changed={}", changed.get())
        };
        changed.set(0);
        rows.check("set_screen", step, got);
    };
    theme.set_screen(Some(&screen)).unwrap();
    check(&mut rows, "screen custom theme", true);
    theme.set_screen(Some(&screen)).unwrap();
    check(&mut rows, "same screen", false);
    let display = GdkDisplay::new(":gtk3-s03-third").unwrap();
    let third = GdkScreen::new(&display, 0, ":gtk3-s03-third.0").unwrap();
    theme.set_screen(Some(&third)).unwrap();
    check(&mut rows, "other screen custom theme", true);
    display.close();
    check(&mut rows, "display closed", true);
    theme.set_screen(None).unwrap();
    check(&mut rows, "null custom theme", true);
    sweep.finish();
}

type Log = Rc<RefCell<Vec<&'static str>>>;

fn take(log: &Log) -> String {
    let names = log.borrow().join(",");
    log.borrow_mut().clear();
    if names.is_empty() {
        "-".to_owned()
    } else {
        names
    }
}

/// icons3.c's ProbeTheme: logs its changed class handler.
struct Logged(Log);

impl IconThemeClass for Logged {
    fn changed(&self, _theme: &IconTheme) -> Result<(), IconThemeError> {
        self.0.borrow_mut().push("class");
        Ok(())
    }
}

/// The changed rows never decode pixels.
struct NoDecoder;

impl IconAssetDecoder for NoDecoder {
    fn decode(&self, _request: &IconDecodeRequest<'_>) -> Result<Arc<ImagePixels>, IconThemeError> {
        Err(IconThemeError::UnsupportedFormat)
    }
}

#[test]
fn changed_class_handler_follows_loaded_theme_edits_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("icon theme changed class handler");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let log: Log = Rc::default();
    let theme = IconTheme::with_services(Rc::new(NoDecoder), Rc::new(Logged(log.clone())));
    theme.set_search_path(&[fixture()]).unwrap();
    theme.set_custom_theme(Some(THEME)).unwrap();
    rows.check("changed", "edits before any lookup", take(&log));
    let sink = log.clone();
    let id = theme.connect_changed(move |_| sink.borrow_mut().push("handler"));
    theme.has_icon("s03-good");
    theme.append_search_path(Path::new("/k07/a")).unwrap();
    rows.check("changed", "path appended after lookup", take(&log));
    theme.has_icon("s03-good");
    theme.set_custom_theme(Some(THEME)).unwrap();
    rows.check("changed", "same custom theme", take(&log));
    theme.rescan_if_needed().unwrap();
    rows.check("changed", "rescan unchanged", take(&log));
    theme.add_resource_path("/org/s03/icons").unwrap();
    rows.check("changed", "resource path after lookup", take(&log));
    theme.has_icon("s03-good");
    theme.add_resource_path("/org/s03/icons").unwrap();
    rows.check(
        "add_resource_path",
        "same path again",
        format!("{} has={}", take(&log), theme.has_icon("s03-good")),
    );
    theme.disconnect_changed(id);
    theme.prepend_search_path(Path::new("/k07/b")).unwrap();
    rows.check("changed", "handler disconnected", take(&log));
    theme.has_icon("s03-good");
    theme.set_search_path(&[]).unwrap();
    rows.check(
        "changed",
        "path emptied",
        format!("{} has={}", take(&log), theme.has_icon("s03-good")),
    );
    drop(theme);
    rows.check("changed", "theme released", take(&log));
    sweep.finish();
}

fn square(side: u32, pixel: RgbaPixel) -> Arc<ImagePixels> {
    Arc::new(ImagePixels::new(
        CpuSurface::new(PixelDimensions::new(side, side).unwrap(), pixel).unwrap(),
        RgbProfile::Srgb,
    ))
}

const GREEN: RgbaPixel = RgbaPixel {
    red: 0,
    green: u8::MAX,
    blue: 0,
    alpha: u8::MAX,
};

#[test]
fn builtin_icons_outlive_their_pixels_and_search_path_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("builtin icons");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let theme = fixture_theme();
    assert!(theme.has_icon("s03-good"));
    let changed = Rc::new(std::cell::Cell::new(0));
    let sink = changed.clone();
    theme.connect_changed(move |_| sink.set(sink.get() + 1));
    let pixels = square(BUILTIN_SIDE, GREEN);
    theme
        .add_builtin_icon("s03-builtin", BUILTIN_SIDE, pixels)
        .unwrap();
    let flags = IconLookupFlags {
        allow_builtin: true,
        ..IconLookupFlags::default()
    };
    let info = theme
        .lookup_icon("s03-builtin", BUILTIN_SIDE, flags)
        .ok()
        .flatten();
    let load =
        info.as_ref()
            .and_then(|info| info.load_icon().ok())
            .map_or("null".to_owned(), |pixels| {
                let side = pixels.dimensions();
                format!("{}x{}", side.width(), side.height())
            });
    rows.check(
        "add_builtin_icon",
        "pixbuf released",
        format!(
            "changed={} info={} builtin={} load={load}",
            changed.get(),
            if info.is_some() { "set" } else { "null" },
            if info
                .as_ref()
                .is_some_and(|info| info.get_builtin_pixbuf().is_some())
            {
                "set"
            } else {
                "null"
            }
        ),
    );
    theme.set_search_path(&[]).unwrap();
    let found = theme
        .lookup_icon("s03-builtin", BUILTIN_SIDE, flags)
        .ok()
        .flatten();
    rows.check(
        "add_builtin_icon",
        "search path emptied",
        if found.is_some() { "set" } else { "null" },
    );
    let other = theme.lookup_icon("s03-builtin", 48, flags).ok().flatten();
    rows.check(
        "add_builtin_icon",
        "other size",
        other.map_or("null".to_owned(), |info| {
            format!("size={}", info.get_base_size())
        }),
    );
    sweep.finish();
}

fn image_row(image: &Image) -> String {
    let storage = match image.property(ImageProperty::StorageType) {
        ImagePropertyValue::Storage(value) => match value {
            ImageStorageType::Empty => 0,
            ImageStorageType::Pixels => 1,
            ImageStorageType::Stock => 2,
            ImageStorageType::IconSet => 3,
            ImageStorageType::Animation => 4,
            ImageStorageType::IconName => 5,
            ImageStorageType::Gicon => 6,
            ImageStorageType::Surface => 7,
        },
        _ => -1,
    };
    let size = match image.property(ImageProperty::IconSize) {
        ImagePropertyValue::IconSize(size) => size.0,
        _ => -9,
    };
    format!("storage={storage} size={size}")
}

#[test]
fn image_constructors_take_single_pixel_surfaces_and_frames_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("image constructor edge values");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let one = CpuSurface::new(PixelDimensions::new(1, 1).unwrap(), RgbaPixel::TRANSPARENT).unwrap();
    rows.check(
        "new_from_surface",
        "1x1",
        image_row(&Image::new_from_surface(one, RgbProfile::Srgb)),
    );
    let animation = ImageAnimation::new(
        vec![ImageAnimationFrame {
            pixels: square(3, GREEN),
            duration_ns: FRAME_NS,
        }],
        true,
    )
    .unwrap();
    let frames = animation.frames().len();
    let image = Image::new_from_animation(Arc::new(animation)).unwrap();
    rows.check(
        "new_from_animation",
        "one frame",
        format!("{} static={}", image_row(&image), frames == 1),
    );
    sweep.finish();
}

#[test]
fn image_from_an_animation_without_frames_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("image from an empty animation");
    let got = ImageAnimation::new(Vec::new(), true)
        .ok()
        .and_then(|animation| Image::new_from_animation(Arc::new(animation)).ok())
        .map_or("null".to_owned(), |image| image_row(&image));
    sweep.check(
        "new_from_animation|no frames",
        "probe",
        got,
        table.want("new_from_animation|no frames").to_owned(),
    );
    sweep.finish();
}

#[test]
fn builtin_icons_reach_themes_created_later_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("global builtin icons");
    let theme = fixture_theme();
    theme
        .add_builtin_icon("s03-builtin", BUILTIN_SIDE, square(BUILTIN_SIDE, GREEN))
        .unwrap();
    let later = IconTheme::new();
    later
        .set_search_path(&[PathBuf::from("/k07/none")])
        .unwrap();
    let flags = IconLookupFlags {
        allow_builtin: true,
        ..IconLookupFlags::default()
    };
    let found = later
        .lookup_icon("s03-builtin", BUILTIN_SIDE, flags)
        .ok()
        .flatten()
        .is_some();
    sweep.check(
        "add_builtin_icon|theme made later",
        "probe",
        if found { "set" } else { "null" },
        table.want("add_builtin_icon|theme made later"),
    );
    sweep.finish();
}
