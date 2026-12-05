//! Module: hex_toolkit.tests.verify_gtk.r06.style
//! Purpose: Check GtkStyle against GTK 3.24: realize/unrealize with class and re-entrant
//! handlers, silent attach/detach, copy's clone/copy vfuncs, render_icon, set_background and
//! apply_default_background with their vfuncs, members in every phase of the bound label.
//! Created: 2026-11-28
//! Architecture: probes/style.out (V/probes/gtk2-r06/style.c). C ProbeStyle and Rust Logged log
//! each vfunc and chain up. GTK never emits realize itself: the probe uses g_signal_emit_by_name,
//! HexTk LegacyStyle::realize (class handler first, as G_SIGNAL_RUN_FIRST).

use crate::gtk_r06_support::{KEY_FIELDS, Subject, paint_report};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_renderer::CellPaint;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::css::CssProvider;
use hex_toolkit::geometry::{GdkRectangle, PixelDimensions};
use hex_toolkit::icon_set::{IconDirection, IconSize, IconSizes, IconSource, IconState};
use hex_toolkit::image::ImagePixels;
use hex_toolkit::legacy_style::{
    LegacyStyle, LegacyStyleClass, LegacyStyleDefaults, LegacyStyleIconRequest, StylePaintError,
};
use hex_toolkit::settings::STYLE_PROVIDER_PRIORITY_USER;
use hex_toolkit::style_context::{LegacyStyleState, StyleContext};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::vector_path::FlattenOptions;
use hex_toolkit::widget::WidgetState;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const TABLE: &str = include_str!("probes/style.out");
const ICON_SIDE: u32 = 8;
const GREEN: RgbaPixel = RgbaPixel {
    red: 0,
    green: u8::MAX,
    blue: 0,
    alpha: u8::MAX,
};
const SIXTEEN_BITS: f64 = 65535.0;
/// The probe pins the insensitive icon effect (Adwaita's :disabled rule; HexTk's built-in
/// stylesheet is not Adwaita, k10 lesson).
const DIM_CSS: &str = "label.k07r:disabled { -gtk-icon-effect: dim; }\n";
/// Deliberate difference (terminal destroy): render_icon with a destroyed widget refuses (its
/// detail context cannot be taken from a destroyed widget) where GTK renders the icon.
const DESTROYED_ICON: [&str; 2] = ["render_icon|destroyed", "render_icon|owner-dropped"];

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

/// Keeps every default GtkStyle handler (the chain-up target).
struct Chain;

impl LegacyStyleClass for Chain {}

/// Logs the class handlers the probe's ProbeStyle logs, chaining up to the defaults.
struct Logged(Log);

impl LegacyStyleClass for Logged {
    fn realize(&self, style: &LegacyStyle) {
        self.0.borrow_mut().push("class");
        Chain.realize(style);
    }

    fn unrealize(&self, style: &LegacyStyle) {
        self.0.borrow_mut().push("class");
        Chain.unrealize(style);
    }

    fn clone_style(&self, style: &LegacyStyle) -> Result<LegacyStyle, StylePaintError> {
        self.0.borrow_mut().push("clone");
        Chain.clone_style(style)
    }

    fn copy(&self, source: &LegacyStyle, destination: &LegacyStyle) -> Result<(), StylePaintError> {
        self.0.borrow_mut().push("copy");
        Chain.copy(source, destination)
    }

    fn set_background(
        &self,
        style: &LegacyStyle,
        window: &hex_toolkit::gdk_window::GdkWindow,
        state: LegacyStyleState,
    ) -> Result<(), StylePaintError> {
        self.0.borrow_mut().push("set_background");
        Chain.set_background(style, window, state)
    }

    fn render_icon(
        &self,
        style: &LegacyStyle,
        request: &LegacyStyleIconRequest<'_>,
    ) -> Result<Arc<ImagePixels>, StylePaintError> {
        self.0.borrow_mut().push("render_icon");
        Chain.render_icon(style, request)
    }
}

fn logged_style(context: &StyleContext) -> (LegacyStyle, Log) {
    let dim = CssProvider::new();
    dim.load_from_data(DIM_CSS, STYLE_PROVIDER_PRIORITY_USER)
        .unwrap();
    context.add_css_provider(&dim, STYLE_PROVIDER_PRIORITY_USER);
    let log: Log = Rc::default();
    let style = LegacyStyle::with_class(Some(context), Rc::new(Logged(log.clone())));
    (style, log)
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Order,
    SelfDisconnect,
    ConnectInHandler,
    DisconnectNext,
}

const MODES: [(Mode, &str); 4] = [
    (Mode::Order, "order"),
    (Mode::SelfDisconnect, "self-disconnect"),
    (Mode::ConnectInHandler, "connect-in-handler"),
    (Mode::DisconnectNext, "disconnect-next"),
];

type Ids = Rc<RefCell<[Option<hex_toolkit::signal::HandlerId>; 3]>>;

fn connect(
    style: &LegacyStyle,
    realize: bool,
    callback: impl Fn(&LegacyStyle) + 'static,
) -> hex_toolkit::signal::HandlerId {
    if realize {
        style.connect_realize(callback)
    } else {
        style.connect_unrealize(callback)
    }
}

fn disconnect(style: &LegacyStyle, realize: bool, id: hex_toolkit::signal::HandlerId) {
    if realize {
        style.disconnect_realize(id);
    } else {
        style.disconnect_unrealize(id);
    }
}

fn emit(style: &LegacyStyle, realize: bool) {
    if realize {
        style.realize();
    } else {
        style.unrealize();
    }
}

/// The probe's four handler scenarios for one signal: h1 then h2, h1 may edit the handlers.
fn scenarios(sweep: &mut Sweep, table: &ProbeTable, context: &StyleContext, signal: &str) {
    let realize = signal == "realize";
    for (mode, name) in MODES {
        let (style, log) = logged_style(context);
        let ids: Ids = Rc::default();
        let (l1, i1) = (log.clone(), ids.clone());
        let h1 = connect(&style, realize, move |style| {
            l1.borrow_mut().push("h1");
            match mode {
                Mode::SelfDisconnect => {
                    if let Some(id) = i1.borrow_mut()[0].take() {
                        disconnect(style, realize, id);
                    }
                }
                Mode::ConnectInHandler if i1.borrow()[2].is_none() => {
                    let l3 = l1.clone();
                    let h3 = connect(style, realize, move |_| l3.borrow_mut().push("h3"));
                    i1.borrow_mut()[2] = Some(h3);
                }
                Mode::DisconnectNext => {
                    if let Some(id) = i1.borrow_mut()[1].take() {
                        disconnect(style, realize, id);
                    }
                }
                _ => {}
            }
        });
        let l2 = log.clone();
        let h2 = connect(&style, realize, move |_| l2.borrow_mut().push("h2"));
        ids.borrow_mut()[0] = Some(h1);
        ids.borrow_mut()[1] = Some(h2);
        for pass in ["first", "second"] {
            emit(&style, realize);
            let key = format!("{signal}|{name} {pass}");
            sweep.check(&key, "log", take(&log), table.want(&key).to_owned());
        }
    }
}

#[test]
fn realize_signals_run_class_handlers_first_and_reenter_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let subject = Subject::new(&scene, Phase::Mapped);
    let mut sweep = Sweep::new("GtkStyle realize/unrealize");
    scenarios(&mut sweep, &table, &subject.context, "realize");
    scenarios(&mut sweep, &table, &subject.context, "unrealize");
    let (style, log) = logged_style(&subject.context);
    let (l2, l3) = (log.clone(), log.clone());
    style.connect_realize(move |_| l2.borrow_mut().push("h2"));
    style.connect_unrealize(move |_| l3.borrow_mut().push("h3"));
    let window = subject
        .placed
        .window()
        .unwrap()
        .widget()
        .get_window()
        .unwrap();
    let attached = style.attach(&window);
    sweep.check(
        "attach|mapped",
        "same log",
        format!(
            "{} log={}",
            if attached.shares_style_with(&style) {
                "same"
            } else {
                "other"
            },
            take(&log)
        ),
        table.want("attach|mapped").to_owned(),
    );
    attached.detach();
    sweep.check(
        "detach|mapped",
        "log",
        format!("log={}", take(&log)),
        table.want("detach|mapped").to_owned(),
    );
    subject.label.widget().destroy();
    style.realize();
    sweep.check(
        "realize|label destroyed",
        "log",
        take(&log),
        table.want("realize|label destroyed").to_owned(),
    );
    style.unrealize();
    sweep.check(
        "unrealize|label destroyed",
        "log",
        take(&log),
        table.want("unrealize|label destroyed").to_owned(),
    );
    sweep.finish();
}

fn icon_source() -> IconSource {
    let mut source = IconSource::new();
    source.set_pixbuf(Some(Arc::new(ImagePixels::new(
        CpuSurface::new(PixelDimensions::new(ICON_SIDE, ICON_SIDE).unwrap(), GREEN).unwrap(),
        RgbProfile::Srgb,
    ))));
    source
}

/// "WxH rrggbbaa" of the centre pixel, as the probe's pixbuf_row (straight alpha).
fn pixbuf_row(pixels: &Result<Arc<ImagePixels>, StylePaintError>) -> String {
    let Ok(pixels) = pixels else {
        return "null".to_owned();
    };
    let surface = pixels.surface();
    let side = surface.dimensions();
    let (width, height) = (side.width(), side.height());
    let p = surface.pixel(width / 2, height / 2).unwrap();
    format!(
        "{width}x{height} {:02x}{:02x}{:02x}{:02x}",
        p.red, p.green, p.blue, p.alpha
    )
}

fn render_icon(
    style: &LegacyStyle,
    source: &IconSource,
    state: IconState,
    size: IconSize,
    widget: Option<&WidgetState>,
) -> Result<Arc<ImagePixels>, StylePaintError> {
    let sizes = IconSizes::new();
    style.render_icon(&LegacyStyleIconRequest {
        source,
        direction: IconDirection::LeftToRight,
        state,
        size,
        sizes: &sizes,
        widget,
        detail: None,
    })
}

fn background_row(window: &hex_toolkit::gdk_window::GdkWindow) -> String {
    match window.get_background_pattern().and_then(|p| p.rgba_color()) {
        Some(c) => format!("{:.3},{:.3},{:.3},{:.3}", c.red, c.green, c.blue, c.alpha),
        None => "null".to_owned(),
    }
}

fn apply_row(
    style: &LegacyStyle,
    window: &hex_toolkit::gdk_window::GdkWindow,
    area: GdkRectangle,
) -> String {
    let paint: Result<CellPaint, StylePaintError> = style.apply_default_background(
        window,
        LegacyStyleState::Normal,
        area,
        None,
        FlattenOptions::default(),
    );
    paint_report(&paint)
}

/// The probe's members() rows of one style (render_icon, copy, set_background and
/// apply_default_background; context, lookups and style properties are checked by the caller).
fn members(
    sweep: &mut Sweep,
    table: &ProbeTable,
    step: &str,
    style: &LegacyStyle,
    log: &Log,
    widget: Option<&WidgetState>,
    window: Option<&hex_toolkit::gdk_window::GdkWindow>,
) {
    let mut check = |member: &str, got: String| {
        let key = format!("{member}|{step}");
        let want = if DESTROYED_ICON.contains(&key.as_str()) {
            "null vfunc=render_icon"
        } else {
            table.want(&key)
        };
        sweep.check(&key, "probe", got, want.to_owned());
    };
    check(
        "context",
        if style.get_context().is_some() {
            "context"
        } else {
            "null"
        }
        .to_owned(),
    );
    check("has_context", style.has_context().to_string());
    let color = match style.lookup_color("k07_color") {
        Ok(Some(color)) => {
            let [r, g, b] = color
                .channels()
                .map(|channel| (channel * SIXTEEN_BITS).round() as u16);
            format!("true {r},{g},{b}")
        }
        _ => "false".to_owned(),
    };
    check("lookup_color", color);
    let set = matches!(style.lookup_icon_set("k07-missing"), Ok(Some(_)));
    check(
        "lookup_icon_set",
        if set { "set" } else { "null" }.to_owned(),
    );
    log.borrow_mut().clear();
    let icon = render_icon(
        style,
        &icon_source(),
        IconState::Normal,
        IconSize::MENU,
        widget,
    );
    check(
        "render_icon",
        format!("{} vfunc={}", pixbuf_row(&icon), take(log)),
    );
    let copy = style.copy();
    let distinct = copy
        .as_ref()
        .is_ok_and(|copy| !copy.shares_style_with(style));
    let has_context = copy.as_ref().is_ok_and(LegacyStyle::has_context);
    check(
        "copy",
        format!(
            "{} vfunc={} has_context={has_context}",
            if distinct { "distinct" } else { "same" },
            take(log)
        ),
    );
    if let Some(window) = window {
        let _ = style.set_background(window, LegacyStyleState::Normal);
        check(
            "set_background",
            format!("{} vfunc={}", background_row(window), take(log)),
        );
        check(
            "apply_default_background",
            apply_row(
                style,
                window,
                GdkRectangle {
                    x: 2,
                    y: 2,
                    width: 20,
                    height: 20,
                },
            ),
        );
    }
}

#[test]
fn style_members_follow_gtk_in_every_widget_state() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let mut sweep = Sweep::new("GtkStyle members");
    for phase in Phase::WITH_OWNER_DROP {
        let subject = Subject::new(&scene, phase);
        let (style, log) = logged_style(&subject.context);
        let window = subject
            .placed
            .window()
            .filter(|_| phase != Phase::OwnerDropped)
            .and_then(|window| window.widget().get_window());
        let widget = subject.label.widget();
        members(
            &mut sweep,
            &table,
            phase.label(),
            &style,
            &log,
            Some(&widget),
            window.as_ref(),
        );
    }
    sweep.finish();
}

#[test]
fn style_icons_backgrounds_and_guards_follow_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let subject = Subject::new(&scene, Phase::Mapped);
    let (style, log) = logged_style(&subject.context);
    let widget = subject.label.widget();
    let mut sweep = Sweep::new("GtkStyle icons and backgrounds");
    let source = icon_source();
    for (step, state, size) in [
        ("insensitive", IconState::Insensitive, IconSize::MENU),
        ("prelight", IconState::Prelight, IconSize::MENU),
        ("size -1", IconState::Normal, IconSize::NATURAL),
        ("dialog", IconState::Normal, IconSize::DIALOG),
        ("unregistered", IconState::Normal, IconSize(100)),
    ] {
        let icon = render_icon(&style, &source, state, size, Some(&widget));
        let key = format!("render_icon|{step}");
        sweep.check(
            &key,
            "probe",
            format!("{} vfunc={}", pixbuf_row(&icon), take(&log)),
            table.want(&key).to_owned(),
        );
    }
    let icon = render_icon(
        &style,
        &IconSource::new(),
        IconState::Normal,
        IconSize::MENU,
        Some(&widget),
    );
    sweep.check(
        "render_icon|empty source",
        "probe",
        format!("{} vfunc={}", pixbuf_row(&icon), take(&log)),
        table.want("render_icon|empty source").to_owned(),
    );
    let window = subject
        .placed
        .window()
        .unwrap()
        .widget()
        .get_window()
        .unwrap();
    let _ = style.set_background(&window, LegacyStyleState::Selected);
    sweep.check(
        "set_background|selected",
        "probe",
        format!("{} vfunc={}", background_row(&window), take(&log)),
        table.want("set_background|selected").to_owned(),
    );
    for (step, area) in [
        (
            "w0",
            GdkRectangle {
                x: 2,
                y: 2,
                width: 0,
                height: 20,
            },
        ),
        (
            "negative",
            GdkRectangle {
                x: 22,
                y: 22,
                width: -20,
                height: -20,
            },
        ),
    ] {
        let key = format!("apply_default_background|{step}");
        sweep.check(
            &key,
            "probe",
            apply_row(&style, &window, area),
            table.want(&key).to_owned(),
        );
    }
    sweep.finish();
}

#[test]
fn new_style_members_follow_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let _scene = Scene::open();
    let defaults = LegacyStyleDefaults::new();
    let style = defaults.style_new().unwrap();
    let log: Log = Rc::default();
    let mut sweep = Sweep::new("gtk_style_new members");
    // gtk_style_new's style is a plain GtkStyle (no logging subclass): its vfunc column is "-".
    members(&mut sweep, &table, "new", &style, &log, None, None);
    sweep.finish();
}
