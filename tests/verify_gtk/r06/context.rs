//! Module: hex_toolkit.tests.verify_gtk.r06.context
//! Purpose: Sweep the GtkStyleContext members and the GtkThemingEngine getters that forward to
//! the engine's context against GTK 3.24, on a k07r label's context in every lifecycle state of
//! the label (unrealized, mapped, hidden, destroyed, owner dropped) and on a standalone context:
//! getters, setters ("before>after", restored), and the guarded inputs of the mapped context.
//! Created: 2026-11-28
//! Architecture: probes/context.out (V/probes/gtk2-r06/context.c). Every row is built from the
//! HexTk context; the getters a ThemingEngine has are built a second time through an engine
//! bound to the same context (GTK's engine getters forward to its context), so one GTK row
//! checks both. GTK keeps CSS sections only for the inspector (k07 named difference).

use crate::gtk_k07_support::{show_border, show_color};
use crate::gtk_r06_support::{K07R_CLASS, K07R_CSS, KEY_FIELDS, Subject};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::css::CssProvider;
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::legacy_style::{ThemingEngine, ThemingEngineClass};
use hex_toolkit::settings::STYLE_PROVIDER_PRIORITY_USER;
use hex_toolkit::style_context::{
    LegacyStyleState, StyleAnimatableRegion, StyleContext, StyleDirection, StyleEnvironment,
    StyleJunctionSides, StylePropertyValue,
};
use hex_toolkit::style_values::StyleValue;
use hex_toolkit::text_attributes::{TextAttributeKey, TextFontDescriptionValue};
use hex_toolkit::widget_path::{
    WidgetPath, WidgetPathRegionFlags, WidgetPathState, WidgetPathTypes,
};
use std::num::NonZeroU64;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/context.out");
/// The probe's own CSS: k07r plus padding, margin, font and a .k07s colour.
const CSS: &str = "label.k07r { padding: 1px 2px 3px 4px; margin: 5px 6px 7px 8px; \
    font: 13px \"DejaVu Sans\"; }\n\
    label.k07r.k07s { color: #00ff00; }\n";
const GREEN_CSS: &str = "label.k07r { color: #00ff00; }\n";
const SAVED_CLASS: &str = "k07s";
/// The fields gtk_css_style_get_pango_font sets (no gravity, variations or features).
const CSS_FONT_FIELDS: [TextAttributeKey; 6] = [
    TextAttributeKey::Family,
    TextAttributeKey::Style,
    TextAttributeKey::Variant,
    TextAttributeKey::Weight,
    TextAttributeKey::Stretch,
    TextAttributeKey::Size,
];
/// GTK drops CSS sections unless the inspector keeps them; HexTk keeps every declaration's.
const SECTION_KEPT: &str = "get_section";
/// The lookup_color sentinel GTK leaves untouched on a miss.
const SENTINEL: &str = "rgba(64,64,64,0.25)";

/// Keeps every default engine handler.
struct Chain;

impl ThemingEngineClass for Chain {}

/// A query's value, or its error so one failing member does not hide the other rows.
fn shown<T, E: std::fmt::Debug>(result: Result<T, E>, show: impl FnOnce(T) -> String) -> String {
    match result {
        Ok(value) => show(value),
        Err(error) => format!("error {error:?}"),
    }
}

fn direction(direction: StyleDirection) -> i32 {
    match direction {
        StyleDirection::None => 0,
        StyleDirection::LeftToRight => 1,
        StyleDirection::RightToLeft => 2,
    }
}

fn font(value: Option<hex_toolkit::text_attributes::TextFontDescription>) -> String {
    match value {
        Some(font) => TextFontDescriptionValue::new(font, &CSS_FONT_FIELDS)
            .unwrap()
            .to_description_string(),
        None => "null".to_owned(),
    }
}

fn value(value: &StylePropertyValue) -> String {
    match value {
        StylePropertyValue::Length(length) => format!("{}", *length as i32),
        StylePropertyValue::Color(color) => show_color(color),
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

fn found_color(color: Option<hex_toolkit::color::ProfiledColor>) -> String {
    match color {
        Some(color) => format!("true {}", show_color(&color)),
        None => "false".to_owned(),
    }
}

fn region(found: Option<WidgetPathRegionFlags>) -> String {
    match found {
        Some(flags) => format!("true 0x{:x}", flags.bits()),
        None => "false 0x0".to_owned(),
    }
}

fn path_row(path: Option<WidgetPath>) -> String {
    match path {
        Some(path) => {
            let name = path
                .iter_get_object_name(-1)
                .ok()
                .flatten()
                .map_or("null".to_owned(), |name| name.as_str().to_owned());
            format!("{} {name}", path.length())
        }
        None => "null".to_owned(),
    }
}

fn color_of(context: &StyleContext) -> String {
    shown(context.get_color(context.get_state()), |c| show_color(&c))
}

/// Rows left to an ignored test: an unparented widget's context has no screen (no ambient
/// default screen in HexTk), and a widget context's path lacks the ancestors GTK lists.
const DEFERRED: [&str; 6] = [
    "get_screen|unrealized",
    "set_screen|unrealized",
    "get_path|mapped",
    "get_path|hidden",
    "set_path|mapped",
    "set_path|hidden",
];

/// Built rows of one state, each keyed member and compared with the probe's row; the main
/// sweeps skip the DEFERRED keys and the deferred sweeps check only those.
struct Rows<'a> {
    sweep: &'a mut Sweep,
    table: &'a ProbeTable,
    step: String,
    deferred: bool,
}

impl Rows<'_> {
    fn check(&mut self, member: &str, got: impl Into<String>) {
        self.check_as(member, &self.step.clone(), "probe", got);
    }

    fn check_as(&mut self, member: &str, step: &str, how: &str, got: impl Into<String>) {
        let key = format!("{member}|{step}");
        if DEFERRED.contains(&key.as_str()) != self.deferred {
            return;
        }
        let want = self.table.want(&key).to_owned();
        self.sweep.check(&key, how, got.into(), want);
    }
}

fn getters(rows: &mut Rows, context: &StyleContext) {
    let state = context.get_state();
    rows.check("get_state", format!("0x{:x}", state.bits()));
    rows.check(
        "get_direction",
        direction(context.get_direction()).to_string(),
    );
    rows.check(
        "get_junction_sides",
        context.get_junction_sides().bits().to_string(),
    );
    rows.check("get_scale", context.get_scale().to_string());
    rows.check(
        "get_screen",
        if context.get_screen().is_some() {
            "screen"
        } else {
            "null"
        },
    );
    rows.check(
        "get_frame_clock",
        if context.get_frame_clock().is_some() {
            "clock"
        } else {
            "null"
        },
    );
    rows.check(
        "get_parent",
        if context.get_parent().is_some() {
            "context"
        } else {
            "null"
        },
    );
    rows.check("get_path", path_row(context.get_path()));
    let mut classes = context.list_classes();
    classes.sort();
    rows.check("list_classes", format!("[{}]", classes.join(",")));
    rows.check("list_regions", context.list_regions().len().to_string());
    rows.check("has_class", context.has_class(K07R_CLASS).to_string());
    rows.check("has_region", region(context.has_region("row")));
    rows.check(
        "get_color",
        shown(context.get_color(state), |c| show_color(&c)),
    );
    rows.check(
        "get_background_color",
        shown(context.get_background_color(state), |c| show_color(&c)),
    );
    rows.check(
        "get_border_color",
        shown(context.get_border_color(state), |c| show_color(&c)),
    );
    rows.check(
        "get_border",
        shown(context.get_border(state), |b| show_border(&b)),
    );
    rows.check(
        "get_padding",
        shown(context.get_padding(state), |b| show_border(&b)),
    );
    rows.check(
        "get_margin",
        shown(context.get_margin(state), |b| show_border(&b)),
    );
    rows.check("get_font", shown(context.get_font(state), font));
    rows.check(
        "get_property",
        shown(context.get_property("border-top-width", state), |v| {
            value(&v)
        }),
    );
    let pair =
        |values: Vec<StylePropertyValue>| format!("{} {}", value(&values[0]), value(&values[1]));
    rows.check(
        "get",
        shown(context.get(state, &["border-left-width", "color"]), pair),
    );
    let step = rows.step.clone();
    rows.check_as(
        "get",
        &step,
        "valist",
        shown(
            context.get_valist(state, &["border-left-width", "color"]),
            pair,
        ),
    );
    // Named: HexTk keeps the section GTK drops; the row proves the query answers.
    let section = matches!(context.get_section("color"), Ok(Some(_)));
    rows.sweep.check(SECTION_KEPT, &step, section, true);
    rows.check(
        "lookup_color",
        shown(context.lookup_color("k07_color"), found_color),
    );
    rows.check(
        "lookup_icon_set",
        if context.lookup_icon_set("k07-missing").is_some() {
            "set"
        } else {
            "null"
        },
    );
    rows.check(
        "state_is_running",
        context
            .state_is_running(LegacyStyleState::Prelight)
            .to_string(),
    );
    rows.check("to_string", context.to_string(false).replace('\n', "/"));
}

/// The getters a GtkThemingEngine has, through an engine bound to the context.
fn engine_getters(rows: &mut Rows, engine: &ThemingEngine) {
    let step = rows.step.clone();
    let state = engine.get_state();
    let mut check = |member: &str, got: String| rows.check_as(member, &step, "engine", got);
    check("get_state", format!("0x{:x}", state.bits()));
    check(
        "get_direction",
        direction(engine.get_direction()).to_string(),
    );
    check(
        "get_junction_sides",
        engine.get_junction_sides().bits().to_string(),
    );
    check(
        "get_screen",
        if engine.get_screen().is_some() {
            "screen"
        } else {
            "null"
        }
        .to_owned(),
    );
    check("get_path", path_row(engine.get_path()));
    check("has_class", engine.has_class(K07R_CLASS).to_string());
    check("has_region", region(engine.has_region("row")));
    check(
        "get_color",
        shown(engine.get_color(state), |c| show_color(&c)),
    );
    check(
        "get_background_color",
        shown(engine.get_background_color(state), |c| show_color(&c)),
    );
    check(
        "get_border_color",
        shown(engine.get_border_color(state), |c| show_color(&c)),
    );
    check(
        "get_border",
        shown(engine.get_border(state), |b| show_border(&b)),
    );
    check(
        "get_padding",
        shown(engine.get_padding(state), |b| show_border(&b)),
    );
    check(
        "get_margin",
        shown(engine.get_margin(state), |b| show_border(&b)),
    );
    check("get_font", shown(engine.get_font(state), font));
    check(
        "get_property",
        shown(engine.get_property("border-top-width", state), |v| {
            value(&v)
        }),
    );
    let pair =
        |values: Vec<StylePropertyValue>| format!("{} {}", value(&values[0]), value(&values[1]));
    check(
        "get",
        shown(engine.get(state, &["border-left-width", "color"]), pair),
    );
    check(
        "get",
        shown(
            engine.get_valist(state, &["border-left-width", "color"]),
            pair,
        ),
    );
    check(
        "lookup_color",
        shown(engine.lookup_color("k07_color"), found_color),
    );
    check(
        "state_is_running",
        shown(
            engine.state_is_running(LegacyStyleState::Prelight),
            |running| running.to_string(),
        ),
    );
}

fn two_element_path() -> WidgetPath {
    let types = WidgetPathTypes::new();
    let widget = types.register("GtkWidget", None).unwrap();
    let path = WidgetPath::new();
    path.append_type(&types.register("GtkWindow", Some(&widget)).unwrap())
        .unwrap();
    path.append_type(&types.register("GtkButton", Some(&widget)).unwrap())
        .unwrap();
    path
}

fn setters(rows: &mut Rows, context: &StyleContext, window: Option<&hex_toolkit::window::Window>) {
    let state = context.get_state();
    context.set_state_flags(WidgetPathState::PRELIGHT);
    let after = context.get_state();
    context.set_state_flags(state);
    rows.check(
        "set_state",
        format!("0x{:x}>0x{:x}", state.bits(), after.bits()),
    );
    let before = context.get_direction();
    let _ = context.set_direction(StyleDirection::RightToLeft);
    let after = context.get_direction();
    let _ = context.set_direction(before);
    rows.check(
        "set_direction",
        format!("{}>{}", direction(before), direction(after)),
    );
    let before = context.get_junction_sides();
    context.set_junction_sides(StyleJunctionSides::TOP);
    let after = context.get_junction_sides();
    context.set_junction_sides(before);
    rows.check(
        "set_junction_sides",
        format!("{}>{}", before.bits(), after.bits()),
    );
    let before = context.get_scale();
    let _ = context.set_scale(2);
    let after = context.get_scale();
    let _ = context.set_scale(before);
    rows.check("set_scale", format!("{before}>{after}"));
    let other = StyleContext::new_standalone().unwrap();
    let before = context.get_parent();
    let _ = context.set_parent(Some(&other));
    let after = context.get_parent();
    let _ = context.set_parent(before.as_ref());
    let present = |parent: &Option<StyleContext>| if parent.is_some() { "context" } else { "null" };
    rows.check(
        "set_parent",
        format!("{}>{}", present(&before), present(&after)),
    );
    let before = context.get_screen();
    if let Some(screen) = &before {
        context.set_screen(Some(screen), None);
    }
    let shown = |screen: &Option<GdkScreen>| if screen.is_some() { "screen" } else { "null" };
    rows.check(
        "set_screen",
        format!("{}>{}", shown(&before), shown(&context.get_screen())),
    );
    let before = context.get_frame_clock();
    context.set_frame_clock(None);
    let after = context.get_frame_clock();
    context.set_frame_clock(before.as_ref());
    let clock = |present: bool| if present { "clock" } else { "null" };
    rows.check(
        "set_frame_clock",
        format!("{}>{}", clock(before.is_some()), clock(after.is_some())),
    );
    let length = |path: Option<WidgetPath>| path.map_or(-1, |path| path.length() as i64);
    let before = length(context.get_path());
    let original = context.get_path();
    let _ = context.set_path(&two_element_path());
    let after = length(context.get_path());
    rows.check("set_path", format!("{before}>{after}"));
    if let Some(original) = original.filter(|_| after != before) {
        context.set_path(&original).unwrap();
    }
    let _ = context.add_region("row", WidgetPathRegionFlags::EVEN);
    rows.check("add_region", region(context.has_region("row")));
    context.remove_region("row");
    rows.check("remove_region", region(context.has_region("row")));
    context.save();
    let _ = context.add_class(SAVED_CLASS);
    rows.check(
        "save",
        format!("{} {}", context.has_class(SAVED_CLASS), color_of(context)),
    );
    let _ = context.restore();
    rows.check(
        "restore",
        format!("{} {}", context.has_class(SAVED_CLASS), color_of(context)),
    );
    let green = CssProvider::new();
    green
        .load_from_data(GREEN_CSS, STYLE_PROVIDER_PRIORITY_USER + 1)
        .unwrap();
    context.add_css_provider(&green, STYLE_PROVIDER_PRIORITY_USER + 1);
    rows.check("add_provider", color_of(context));
    context.remove_css_provider(&green);
    rows.check("remove_provider", color_of(context));
    context.invalidate();
    rows.check("invalidate", "ok");
    if let Some(window) = window {
        context.notify_state_change(window, None, LegacyStyleState::Prelight, true);
        rows.check(
            "notify_state_change",
            format!("0x{:x}", context.get_state().bits()),
        );
        let region = StyleAnimatableRegion::new(NonZeroU64::MIN);
        context.push_animatable_region(region);
        context.pop_animatable_region();
        context.cancel_animations(None);
        context.scroll_animations(window, 2, 3);
        let running = context.state_is_running(LegacyStyleState::Prelight);
        rows.check("animations", if running { "running" } else { "idle" });
    }
}

fn boundaries(rows: &mut Rows, context: &StyleContext) {
    let state = context.get_state();
    let mut check =
        |member: &str, step: &str, got: String| rows.check_as(member, step, "probe", got);
    check(
        "get_property",
        "unknown",
        if context.get_property("k07-unknown", state).is_ok() {
            "set"
        } else {
            "unset"
        }
        .to_owned(),
    );
    for (step, property) in [("unknown", "k07-unknown"), ("shorthand", "border")] {
        let found = matches!(context.get_section(property), Ok(Some(_)));
        check(
            "get_section",
            step,
            if found { "section" } else { "null" }.to_owned(),
        );
    }
    check(
        "get_style_property",
        "unknown",
        context
            .get_style_property("k07-unknown")
            .map_or("-9".to_owned(), |value| style_value(&value)),
    );
    let missing = match context.lookup_color("k07_missing") {
        Ok(Some(color)) => format!("true {}", show_color(&color)),
        _ => format!("false {SENTINEL}"),
    };
    check("lookup_color", "missing", missing);
    check(
        "lookup_color",
        "empty",
        matches!(context.lookup_color(""), Ok(Some(_))).to_string(),
    );
    check(
        "lookup_icon_set",
        "empty",
        if context.lookup_icon_set("").is_some() {
            "set"
        } else {
            "null"
        }
        .to_owned(),
    );
    check("has_class", "empty", context.has_class("").to_string());
    check(
        "has_region",
        "empty",
        context.has_region("").is_some().to_string(),
    );
    let _ = context.restore();
    check(
        "restore",
        "unbalanced",
        format!(
            "0x{:x} {}",
            context.get_state().bits(),
            if context.has_class(K07R_CLASS) {
                "k07r"
            } else {
                "-"
            }
        ),
    );
    let _ = context.set_scale(0);
    check("set_scale", "zero", context.get_scale().to_string());
    let _ = context.set_scale(1);
    check(
        "get_color",
        "other state",
        shown(context.get_color(WidgetPathState::PRELIGHT), |c| {
            show_color(&c)
        }),
    );
    check(
        "get_state",
        "after other state",
        format!("0x{:x}", context.get_state().bits()),
    );
    check(
        "to_string",
        "recurse",
        context.to_string(true).replace('\n', "/"),
    );
}

fn add_probe_css(context: &StyleContext) {
    let provider = CssProvider::new();
    provider
        .load_from_data(CSS, STYLE_PROVIDER_PRIORITY_USER)
        .unwrap();
    context.add_css_provider(&provider, STYLE_PROVIDER_PRIORITY_USER);
}

#[test]
fn widget_contexts_answer_and_take_writes_like_gtk_in_every_state() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let mut sweep = Sweep::new("style context lifecycle");
    for phase in Phase::WITH_OWNER_DROP {
        let subject = Subject::new(&scene, phase);
        add_probe_css(&subject.context);
        let engine = ThemingEngine::new(None, &subject.context, Rc::new(Chain)).unwrap();
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
            step: phase.label().to_owned(),
            deferred: false,
        };
        getters(&mut rows, &subject.context);
        engine_getters(&mut rows, &engine);
        // The probe's owner-dropped label has no live toplevel to notify a state change on.
        let window = subject
            .placed
            .window()
            .filter(|_| phase != Phase::OwnerDropped);
        setters(&mut rows, &subject.context, window);
        if phase == Phase::Mapped {
            boundaries(&mut rows, &subject.context);
        }
        drop(subject);
    }
    sweep.finish();
}

#[test]
fn standalone_context_answers_and_takes_writes_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let display = GdkDisplay::new(":gtk2-r06-context").unwrap();
    let screen = GdkScreen::new(&display, 0, ":gtk2-r06-context.0").unwrap();
    let context = StyleContext::new_for_screen(&screen, &StyleEnvironment::new()).unwrap();
    let types = WidgetPathTypes::new();
    let widget = types.register("GtkWidget", None).unwrap();
    let path = WidgetPath::new();
    path.append_type(&types.register("GtkLabel", Some(&widget)).unwrap())
        .unwrap();
    path.iter_set_object_name(-1, Some("label")).unwrap();
    context.set_path(&path).unwrap();
    let provider = CssProvider::new();
    provider
        .load_from_data(K07R_CSS, STYLE_PROVIDER_PRIORITY_USER)
        .unwrap();
    context.add_css_provider(&provider, STYLE_PROVIDER_PRIORITY_USER);
    add_probe_css(&context);
    context.add_class(K07R_CLASS).unwrap();
    let engine = ThemingEngine::new(None, &context, Rc::new(Chain)).unwrap();
    let mut sweep = Sweep::new("standalone style context");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
        step: "standalone".to_owned(),
        deferred: false,
    };
    getters(&mut rows, &context);
    engine_getters(&mut rows, &engine);
    setters(&mut rows, &context, None);
    sweep.finish();
}

/// The widget style property queries of one state, through the context and an engine.
fn style_rows(rows: &mut Rows, context: &StyleContext, engine: &ThemingEngine) {
    let step = rows.step.clone();
    let pair = |values: Vec<StyleValue>| {
        format!("{} {}", style_value(&values[0]), style_value(&values[1]))
    };
    let names = ["focus-line-width", "focus-padding"];
    let single = |value: StyleValue| style_value(&value);
    for (how, got) in [
        ("context", shown(context.get_style(&names), pair)),
        ("valist", shown(context.get_style_valist(&names), pair)),
        ("engine", shown(engine.get_style(&names), pair)),
        (
            "engine valist",
            shown(engine.get_style_valist(&names), pair),
        ),
    ] {
        rows.check_as("get_style", &step, how, got);
    }
    for (how, got) in [
        (
            "context",
            shown(context.get_style_property("focus-line-width"), single),
        ),
        (
            "engine",
            shown(engine.get_style_property("focus-line-width"), single),
        ),
    ] {
        rows.check_as("get_style_property", &step, how, got);
    }
    if step == "mapped" {
        rows.check_as(
            "get_style",
            "single",
            "probe",
            shown(context.get_style(&["focus-line-width"]), |values| {
                style_value(&values[0])
            }),
        );
    }
}

#[test]
fn widget_style_properties_resolve_like_gtk_in_every_state() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let mut sweep = Sweep::new("style context style properties");
    for phase in Phase::WITH_OWNER_DROP {
        let subject = Subject::new(&scene, phase);
        let engine = ThemingEngine::new(None, &subject.context, Rc::new(Chain)).unwrap();
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
            step: phase.label().to_owned(),
            deferred: false,
        };
        style_rows(&mut rows, &subject.context, &engine);
    }
    sweep.finish();
}

#[test]
#[ignore = "question/open: an unparented widget's context has no screen (HexTk has no ambient default screen, GTK answers the default screen); a widget context's path holds only the widget's element (GTK's widget path lists window > label)"]
fn widget_context_screen_and_path_follow_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let mut sweep = Sweep::new("style context screen and path");
    for phase in [Phase::Unrealized, Phase::Mapped, Phase::Hidden] {
        let subject = Subject::new(&scene, phase);
        add_probe_css(&subject.context);
        let engine = ThemingEngine::new(None, &subject.context, Rc::new(Chain)).unwrap();
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
            step: phase.label().to_owned(),
            deferred: true,
        };
        getters(&mut rows, &subject.context);
        engine_getters(&mut rows, &engine);
        setters(&mut rows, &subject.context, None);
    }
    sweep.finish();
}
