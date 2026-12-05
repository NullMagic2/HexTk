//! Module: hex_toolkit.tests.verify_gtk.s03.engine
//! Purpose: Sweep the guarded and edge inputs of the GtkThemingEngine getters (which forward to
//! their style context) and of the matching GtkStyleContext queries against GTK 3.24: other and
//! all state flags, unknown/empty/shorthand properties, defined-colour aliases and loops, case
//! and spacing of class and region names, every GtkStateType, the widget style properties and
//! render_icon_pixbuf sizes, on a mapped label's context.
//! Created: 2026-12-01
//! Architecture: probes/engine3.out (V/probes/gtk3-s03/engine3.c). GTK 3.24 binds no context to
//! a theming engine outside its private render path, so each engine row is GTK's context row
//! (the gtk2-r06 interpretation); the context answers the same rows itself.

use crate::gtk_k07_support::{show_border, show_color};
use crate::gtk_s03_support::{KEY_FIELDS, Rows, Styled, found_color, shown};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::icon_set::{IconSize, IconSizes, IconSource};
use hex_toolkit::image::ImagePixels;
use hex_toolkit::legacy_style::{StyleIconPixbufRequest, ThemingEngine, ThemingEngineClass};
use hex_toolkit::style_context::{
    LegacyStyleState, StyleContext, StyleDirection, StyleJunctionSides, StylePropertyValue,
};
use hex_toolkit::style_values::StyleValue;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::widget_path::{
    WidgetPath, WidgetPathRegionFlags, WidgetPathState, WidgetPathTypes,
};
use std::rc::Rc;
use std::sync::Arc;

const TABLE: &str = include_str!("probes/engine3.out");
/// engine3.c's provider: the k07r label of gtk2-r06 plus hover and backdrop:disabled rules, a
/// defined-colour alias and loop, and a widget style property override.
pub const ENGINE_CSS: &str = "@define-color k07_color #abcdef;\n\
    @define-color k07_alias @k07_color;\n\
    @define-color k07_loop @k07_loop;\n\
    label.k07r { background-color: #ff0000; background-image: none; border: 2px solid #00ff00; \
    border-radius: 0; box-shadow: none; outline: none; color: #0000ff; padding: 1px 2px 3px 4px; \
    margin: 5px 6px 7px 8px; font: 13px \"DejaVu Sans\"; -gtk-icon-shadow: none; \
    -GtkWidget-focus-padding: 7; }\n\
    label.k07r:hover { color: #00ff00; background-color: #0000ff; border-color: #ff00ff; \
    border-width: 4px; padding: 9px; margin: 3px; font: 17px \"DejaVu Sans\"; }\n\
    label.k07r:backdrop:disabled { color: #ffff00; }\n\
    label.k07t { background-color: rgba(0,0,255,0.5); }\n\
    label.k07u { background-color: #00ff00; border-radius: 3px; }\n\
    label.k07v { background-color: #00ff00; \
    background-image: linear-gradient(#ff0000, #0000ff); }\n";
pub const ENGINE_CLASS: &str = "k07r";
/// The lookup_color sentinel GTK leaves untouched on a miss.
const SENTINEL: &str = "rgba(64,64,64,0.25)";
const ALL_STATES: u32 = 0x1fff;
/// Pango units per point; GTK reports CSS pixel font sizes in points at 96 DPI.
const PANGO_SCALE: i32 = 1024;
const POINTS_PER_INCH: i32 = 72;
const PIXELS_PER_INCH: i32 = 96;
const ICON_SIDE: u32 = 8;
const UNREGISTERED: IconSize = IconSize(100);
/// GTK crashes reading an unknown property through gtk_style_context_get (G_VALUE_LCOPY of an
/// unset GValue, isolated probe row); HexTk refuses the whole query.
const GTK_CRASHES: [&str; 1] = ["get|unknown"];

struct Chain;

impl ThemingEngineClass for Chain {}

fn font_points(font: Option<hex_toolkit::text_attributes::TextFontDescription>) -> String {
    let Some(font) = font else {
        return "null".to_owned();
    };
    let points = if font.absolute_size {
        font.size * POINTS_PER_INCH / PIXELS_PER_INCH
    } else {
        font.size
    };
    (points / PANGO_SCALE).to_string()
}

fn value(value: &StylePropertyValue) -> String {
    match value {
        StylePropertyValue::Length(length) | StylePropertyValue::Number(length) => {
            format!("{}", *length as i32)
        }
        StylePropertyValue::Color(color) => show_color(color),
        StylePropertyValue::Insets(border) => show_border(border),
        other => format!("<{other:?}>"),
    }
}

fn style_value(value: &StyleValue) -> String {
    match value {
        StyleValue::Number(number) => format!("{}", *number as i32),
        StyleValue::Bool(flag) => flag.to_string(),
        other => format!("<{other:?}>"),
    }
}

fn pair(values: Vec<StylePropertyValue>) -> String {
    format!("{} {}", value(&values[0]), value(&values[1]))
}

/// The state-taking rows of one requested state, through the engine and the context.
fn state_rows(rows: &mut Rows, engine: &ThemingEngine, state: WidgetPathState, step: &str) {
    let context = engine.context();
    let mut both = |member: &str, engine_row: String, context_row: String| {
        rows.check_as(member, step, "engine", engine_row);
        rows.check_as(member, step, "context", context_row);
    };
    both(
        "get_color",
        shown(engine.get_color(state), |c| show_color(&c)),
        shown(context.get_color(state), |c| show_color(&c)),
    );
    both(
        "get_background_color",
        shown(engine.get_background_color(state), |c| show_color(&c)),
        shown(context.get_background_color(state), |c| show_color(&c)),
    );
    both(
        "get_border_color",
        shown(engine.get_border_color(state), |c| show_color(&c)),
        shown(context.get_border_color(state), |c| show_color(&c)),
    );
    both(
        "get_border",
        shown(engine.get_border(state), |b| show_border(&b)),
        shown(context.get_border(state), |b| show_border(&b)),
    );
    both(
        "get_padding",
        shown(engine.get_padding(state), |b| show_border(&b)),
        shown(context.get_padding(state), |b| show_border(&b)),
    );
    both(
        "get_margin",
        shown(engine.get_margin(state), |b| show_border(&b)),
        shown(context.get_margin(state), |b| show_border(&b)),
    );
    both(
        "get_font",
        shown(engine.get_font(state), font_points),
        shown(context.get_font(state), font_points),
    );
    both(
        "get_property",
        shown(engine.get_property("border-top-width", state), |v| {
            value(&v)
        }),
        shown(context.get_property("border-top-width", state), |v| {
            value(&v)
        }),
    );
    let names = ["border-left-width", "color"];
    both(
        "get",
        shown(engine.get(state, &names), pair),
        shown(context.get(state, &names), pair),
    );
    rows.check_as(
        "get",
        step,
        "engine valist",
        shown(engine.get_valist(state, &names), pair),
    );
    rows.check_as(
        "get",
        step,
        "context valist",
        shown(context.get_valist(state, &names), pair),
    );
    rows.check(
        "get_state",
        &format!("after {step}"),
        format!("0x{:x}", engine.get_state().bits()),
    );
}

fn property_rows(rows: &mut Rows, engine: &ThemingEngine) {
    let state = engine.get_state();
    for (name, step) in [
        ("", "empty"),
        ("k07-unknown", "unknown"),
        ("padding", "shorthand padding"),
        ("border", "shorthand border"),
        ("-GtkWidget-focus-padding", "style property name"),
    ] {
        let got = engine
            .get_property(name, state)
            .map_or("unset".to_owned(), |v| value(&v));
        rows.check_as("get_property", step, "engine", got);
        let got = engine
            .context()
            .get_property(name, state)
            .map_or("unset".to_owned(), |v| value(&v));
        rows.check_as("get_property", step, "context", got);
    }
}

fn name_rows(rows: &mut Rows, engine: &ThemingEngine) {
    let context = engine.context();
    for (name, step) in [
        ("k07_alias", "alias"),
        ("k07_loop", "loop"),
        ("K07_COLOR", "case"),
    ] {
        rows.check_as(
            "lookup_color",
            step,
            "engine",
            found_color(engine.lookup_color(name), SENTINEL),
        );
        rows.check_as(
            "lookup_color",
            step,
            "context",
            found_color(context.lookup_color(name), SENTINEL),
        );
    }
    for (name, step) in [("K07R", "case"), ("k07r ", "trailing space")] {
        rows.check_as(
            "has_class",
            step,
            "engine",
            engine.has_class(name).to_string(),
        );
        rows.check_as(
            "has_class",
            step,
            "context",
            context.has_class(name).to_string(),
        );
    }
    // GTK reports region flags inconsistently (0 after most adds, the untouched sentinel after a
    // flagless add, 0x1 in gtk2-r06's single add); presence is what every row agrees on.
    let present = |row: &str| row.starts_with("true").to_string();
    let check_region = |rows: &mut Rows, step: &str, found: Option<WidgetPathRegionFlags>| {
        let want = present(rows.table.want(&format!("has_region|{step}")));
        rows.sweep.check(
            &format!("has_region|{step}"),
            "engine presence",
            found.is_some().to_string(),
            want,
        );
    };
    check_region(rows, "absent", engine.has_region("row"));
    for bits in [0x1, 0x2, 0x4, 0x8, 0x10, 0x20, 0x5, 0x3f] {
        let flags = WidgetPathRegionFlags::from_bits(bits).unwrap();
        let _ = context.add_region("row", flags);
        check_region(rows, &format!("flags 0x{bits:x}"), engine.has_region("row"));
        context.remove_region("row");
    }
    let _ = context.add_region("Row", WidgetPathRegionFlags::from_bits(0).unwrap());
    check_region(rows, "upper case", engine.has_region("Row"));
    let _ = context.add_region("row", WidgetPathRegionFlags::from_bits(0).unwrap());
    check_region(rows, "no flags", engine.has_region("row"));
    context.remove_region("row");
    let states = [
        LegacyStyleState::Normal,
        LegacyStyleState::Active,
        LegacyStyleState::Prelight,
        LegacyStyleState::Selected,
        LegacyStyleState::Insensitive,
        LegacyStyleState::Inconsistent,
        LegacyStyleState::Focused,
    ];
    for (index, state) in states.into_iter().enumerate() {
        let step = format!("state {index}");
        rows.check_as(
            "state_is_running",
            &step,
            "engine",
            shown(engine.state_is_running(state), |running| {
                running.to_string()
            }),
        );
        rows.check_as(
            "state_is_running",
            &step,
            "context",
            context.state_is_running(state).to_string(),
        );
    }
}

fn direction(direction: StyleDirection) -> i32 {
    match direction {
        StyleDirection::None => 0,
        StyleDirection::LeftToRight => 1,
        StyleDirection::RightToLeft => 2,
    }
}

fn extreme_rows(rows: &mut Rows, engine: &ThemingEngine) {
    let context = engine.context();
    let before = context.get_state();
    context.set_state_flags(WidgetPathState::from_bits(ALL_STATES).unwrap());
    rows.check(
        "get_state",
        "all flags",
        format!("0x{:x}", engine.get_state().bits()),
    );
    rows.check(
        "get_direction",
        "all flags",
        direction(engine.get_direction()).to_string(),
    );
    context.set_state_flags(WidgetPathState::PRELIGHT);
    rows.check(
        "get_direction",
        "no direction flag",
        direction(engine.get_direction()).to_string(),
    );
    context.set_state_flags(before);
    let sides = context.get_junction_sides();
    context.set_junction_sides(StyleJunctionSides::from_bits(15).unwrap());
    rows.check(
        "get_junction_sides",
        "all",
        engine.get_junction_sides().bits().to_string(),
    );
    context.set_junction_sides(sides);
    context.set_screen(None, None);
    rows.check(
        "get_screen",
        "after null screen",
        if engine.get_screen().is_some() {
            "screen"
        } else {
            "null"
        },
    );
    let alone = StyleContext::new_standalone().unwrap();
    let bound = ThemingEngine::new(None, &alone, Rc::new(Chain)).unwrap();
    let types = WidgetPathTypes::new();
    let widget = types.register("GtkWidget", None).unwrap();
    let deep = WidgetPath::new();
    for name in ["GtkWindow", "GtkBox", "GtkLabel"] {
        deep.append_type(&types.register(name, Some(&widget)).unwrap())
            .unwrap();
    }
    alone.set_path(&deep).unwrap();
    deep.append_type(&types.register("GtkButton", Some(&widget)).unwrap())
        .unwrap();
    rows.check(
        "get_path",
        "deep path edited after set",
        path_length(&bound),
    );
}

fn path_length(engine: &ThemingEngine) -> String {
    engine
        .get_path()
        .map_or("null".to_owned(), |path| path.length().to_string())
}

#[test]
fn engine_path_of_an_empty_context_path_is_null_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("theming engine empty path");
    let alone = StyleContext::new_standalone().unwrap();
    alone.set_path(&WidgetPath::new()).unwrap();
    let bound = ThemingEngine::new(None, &alone, Rc::new(Chain)).unwrap();
    sweep.check(
        "get_path|empty path",
        "probe",
        path_length(&bound),
        table.want("get_path|empty path").to_owned(),
    );
    sweep.finish();
}

#[test]
fn engine_getters_take_guarded_states_and_names_like_gtk_contexts() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let _closer = crate::gtk_s03_support::Closer::new(&scene);
    let styled = Styled::new(&scene, Phase::Mapped, ENGINE_CSS, ENGINE_CLASS);
    let engine = ThemingEngine::new(None, &styled.context, Rc::new(Chain)).unwrap();
    let mut sweep = Sweep::new("theming engine guarded inputs");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    state_rows(&mut rows, &engine, WidgetPathState::PRELIGHT, "prelight");
    state_rows(
        &mut rows,
        &engine,
        WidgetPathState::from_bits(ALL_STATES).unwrap(),
        "all flags",
    );
    state_rows(
        &mut rows,
        &engine,
        WidgetPathState::BACKDROP.union(WidgetPathState::INSENSITIVE),
        "backdrop insensitive",
    );
    property_rows(&mut rows, &engine);
    name_rows(&mut rows, &engine);
    extreme_rows(&mut rows, &engine);
    for key in GTK_CRASHES {
        assert_eq!(table.want(key), "crash", "{key} is a GTK crash row");
    }
    let unknown = ["border-left-width", "k07-unknown"];
    let state = engine.get_state();
    for (how, refused) in [
        ("engine", engine.get(state, &unknown).is_err()),
        ("engine valist", engine.get_valist(state, &unknown).is_err()),
        ("context", styled.context.get(state, &unknown).is_err()),
        (
            "context valist",
            styled.context.get_valist(state, &unknown).is_err(),
        ),
    ] {
        sweep.check("get|unknown", how, refused, true);
    }
    sweep.finish();
}

fn style_rows(rows: &mut Rows, context: &StyleContext, engine: &ThemingEngine) {
    let single =
        |result: Result<StyleValue, String>| result.map_or("-9".to_owned(), |v| style_value(&v));
    for (name, step) in [
        ("", "empty"),
        ("focus-padding", "overridden"),
        ("-GtkWidget-focus-padding", "css name"),
    ] {
        rows.check_as(
            "get_style_property",
            step,
            "context",
            single(
                context
                    .get_style_property(name)
                    .map_err(|e| format!("{e:?}")),
            ),
        );
        rows.check_as(
            "get_style_property",
            step,
            "engine",
            single(
                engine
                    .get_style_property(name)
                    .map_err(|e| format!("{e:?}")),
            ),
        );
    }
    let names = ["focus-padding", "focus-line-width"];
    let shown_pair = |values: Vec<StyleValue>| {
        format!("{} {}", style_value(&values[0]), style_value(&values[1]))
    };
    for (how, got) in [
        ("context", shown(context.get_style(&names), shown_pair)),
        (
            "context valist",
            shown(context.get_style_valist(&names), shown_pair),
        ),
        ("engine", shown(engine.get_style(&names), shown_pair)),
        (
            "engine valist",
            shown(engine.get_style_valist(&names), shown_pair),
        ),
    ] {
        rows.check_as("get_style", "overridden pair", how, got);
    }
    for (how, got) in [
        ("context", context.get_style(&[]).ok().map(|v| v.len())),
        (
            "context valist",
            context.get_style_valist(&[]).ok().map(|v| v.len()),
        ),
        ("engine", engine.get_style(&[]).ok().map(|v| v.len())),
        (
            "engine valist",
            engine.get_style_valist(&[]).ok().map(|v| v.len()),
        ),
    ] {
        let ok = got == Some(0);
        rows.check_as(
            "get_style",
            "no names",
            how,
            if ok { "ok" } else { "refused" },
        );
    }
    // GTK warns at the unknown name and stops: the earlier value is written, the later kept.
    let want = rows.table.want("get_style|unknown").to_owned();
    let first = want.split(' ').next().unwrap_or_default().to_owned();
    for (how, got) in [
        (
            "context",
            context
                .get_style(&["focus-line-width", "k07-unknown"])
                .is_err(),
        ),
        (
            "context valist",
            context
                .get_style_valist(&["focus-line-width", "k07-unknown"])
                .is_err(),
        ),
        (
            "engine",
            engine
                .get_style(&["focus-line-width", "k07-unknown"])
                .is_err(),
        ),
        (
            "engine valist",
            engine
                .get_style_valist(&["focus-line-width", "k07-unknown"])
                .is_err(),
        ),
    ] {
        rows.sweep.check("get_style|unknown", how, got, true);
    }
    rows.sweep.check(
        "get_style|unknown",
        "first value alone",
        shown(context.get_style(&["focus-line-width"]), |v| {
            style_value(&v[0])
        }),
        first,
    );
}

#[test]
fn widget_style_property_queries_take_guarded_names_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let _closer = crate::gtk_s03_support::Closer::new(&scene);
    let styled = Styled::new(&scene, Phase::Mapped, ENGINE_CSS, ENGINE_CLASS);
    let engine = ThemingEngine::new(None, &styled.context, Rc::new(Chain)).unwrap();
    let mut sweep = Sweep::new("widget style property guarded names");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    style_rows(&mut rows, &styled.context, &engine);
    sweep.finish();
}

fn icon_source(size: Option<IconSize>) -> IconSource {
    let green = RgbaPixel {
        red: 0,
        green: u8::MAX,
        blue: 0,
        alpha: u8::MAX,
    };
    let mut source = IconSource::new();
    source.set_pixbuf(Some(Arc::new(ImagePixels::new(
        CpuSurface::new(PixelDimensions::new(ICON_SIDE, ICON_SIDE).unwrap(), green).unwrap(),
        RgbProfile::Srgb,
    ))));
    if let Some(size) = size {
        source.set_size(size);
        source.set_size_wildcarded(false);
    }
    source
}

#[test]
fn engine_render_icon_pixbuf_takes_every_icon_size_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let _closer = crate::gtk_s03_support::Closer::new(&scene);
    let styled = Styled::new(&scene, Phase::Mapped, ENGINE_CSS, ENGINE_CLASS);
    let engine = ThemingEngine::new(None, &styled.context, Rc::new(Chain)).unwrap();
    let sizes = IconSizes::new();
    let mut sweep = Sweep::new("theming engine render_icon_pixbuf sizes");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let rendered = |source: &IconSource, size: IconSize| {
        engine
            .render_icon_pixbuf(&StyleIconPixbufRequest {
                source,
                size,
                sizes: &sizes,
            })
            .map_or("null".to_owned(), |pixels| {
                let side = pixels.dimensions();
                format!("{}x{}", side.width(), side.height())
            })
    };
    let source = icon_source(None);
    for (step, size) in [
        ("menu", IconSize::MENU),
        ("natural", IconSize::NATURAL),
        ("dialog", IconSize::DIALOG),
        ("unregistered", UNREGISTERED),
    ] {
        rows.check("render_icon_pixbuf", step, rendered(&source, size));
    }
    let empty = rendered(&IconSource::new(), IconSize::MENU);
    rows.check(
        "render_icon_pixbuf",
        "empty source",
        if empty == "null" { "null" } else { "pixbuf" },
    );
    rows.check(
        "render_icon_pixbuf",
        "fixed other size",
        rendered(&icon_source(Some(IconSize::DIALOG)), IconSize::MENU),
    );
    sweep.finish();
}
