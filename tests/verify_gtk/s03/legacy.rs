//! Module: hex_toolkit.tests.verify_gtk.s03.legacy
//! Purpose: Check the edge inputs of the deprecated GtkStyle, GtkRcStyle, GtkStyleProvider and
//! gtk_rc_* API against GTK 3.24: context-less, copied and edited styles, unpaired signals and
//! attach/detach, set_background per state, init_from_rc, style property reads in every phase,
//! paint_layout geometry, filled rc styles, provider paths, pixmap lookups, default files,
//! reparse/reset on a second screen, rc_get_style and rc paths in odd environments.
//! Created: 2026-12-01
//! Architecture: probes/legacy3.out (V/probes/gtk3-s03/legacy3.c). C ProbeStyle/ProbeRc/
//! ProbeProvider and the Rust classes below log the same vfuncs. Rows GTK answers by reading
//! freed or out-of-range memory, or crashing, are named constants with HexTk's refusal.

use crate::gtk_r06_support::{paint_report, painted};
use crate::gtk_s03_support::{Closer, KEY_FIELDS, Rows, Styled};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_renderer::{CellPaint, CellRenderContext};
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::gdk_values::GdkColor;
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::icon_set::IconFactory;
use hex_toolkit::legacy_style::{
    LegacyBevelColors, LegacyStyle, LegacyStyleClass, LegacyStyleDefaults, RcInstallation,
    RcPathEnvironment, RcPaths, RcStyle, RcStyleClass, RcStyleData, StylePaintError, StyleProvider,
    StyleProviderClass, StyleRenderRequest, paint_layout, rc_find_pixmap_in_path,
    rc_get_default_files, rc_get_im_module_file, rc_get_module_dir, rc_get_style, rc_reparse_all,
    rc_reparse_all_for_settings, rc_reset_styles,
};
use hex_toolkit::style_context::{LegacyStyleState, StyleContext};
use hex_toolkit::style_values::{
    RcParseError, RcScanner, StyleFontField, StyleFontValue, StyleProperties, StylePropertySpec,
    StyleValue,
};
use hex_toolkit::text_attributes::TextFontDescription;
use hex_toolkit::widget_path::{WidgetPath, WidgetPathState, WidgetPathTypes};
use std::cell::RefCell;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/legacy3.out");
pub const LEGACY_CSS: &str = "@define-color k07_color #abcdef;\n\
    label.k07r { background-color: #ff0000; background-image: none; border: 2px solid #00ff00; \
    border-radius: 0; box-shadow: none; outline: none; color: #0000ff; -gtk-icon-shadow: none; }\n\
    label.k07r:disabled { background-color: #00ff00; }\n\
    label.k07o { -GtkWidget-focus-padding: 7; }\n";
const GREY: f64 = 0.5;
const PANGO_SCALE: i32 = 1024;
const FONT_POINTS: i32 = 11;
const ALL_STATES: u32 = 0x1fff;
const FG: u32 = 1;
/// gtk_style_real_set_background reads past its 5-entry background array for INCONSISTENT and
/// FOCUSED (gtkstyle.c); HexTk refuses those states and leaves the window background.
const OUT_OF_RANGE_STATES: [&str; 2] = ["set_background|inconsistent", "set_background|focused"];
/// gtk_style_get on a context-less style dereferences its NULL context (isolated probe row);
/// HexTk refuses the read (its legacy registry has no widget style properties).
const GTK_CRASH_GET: &str = "get|no context";
/// gtk_style_provider_get_style_property asks an empty path for its object type and crashes
/// (gtk-k07 named row); HexTk refuses before the class.
const GTK_CRASH_EMPTY_PATH: [&str; 2] = [
    "get_style_property|empty path",
    "get_style_property unknown spec|empty path",
];

type Log = Rc<RefCell<Vec<String>>>;

fn take(log: &Log) -> String {
    let names = log.borrow().join(",");
    log.borrow_mut().clear();
    if names.is_empty() {
        "-".to_owned()
    } else {
        names
    }
}

struct Chain;

impl LegacyStyleClass for Chain {}

/// legacy3.c's ProbeStyle: logs the class handlers it overrides and chains up.
struct Logged(Log);

impl LegacyStyleClass for Logged {
    fn realize(&self, style: &LegacyStyle) {
        self.0.borrow_mut().push("realize".to_owned());
        Chain.realize(style);
    }

    fn unrealize(&self, style: &LegacyStyle) {
        self.0.borrow_mut().push("unrealize".to_owned());
        Chain.unrealize(style);
    }

    fn clone_style(&self, style: &LegacyStyle) -> Result<LegacyStyle, StylePaintError> {
        self.0.borrow_mut().push("clone".to_owned());
        Chain.clone_style(style)
    }

    fn copy(&self, source: &LegacyStyle, destination: &LegacyStyle) -> Result<(), StylePaintError> {
        self.0.borrow_mut().push("copy".to_owned());
        Chain.copy(source, destination)
    }

    fn set_background(
        &self,
        style: &LegacyStyle,
        window: &hex_toolkit::gdk_window::GdkWindow,
        state: LegacyStyleState,
    ) -> Result<(), StylePaintError> {
        self.0.borrow_mut().push("set_background".to_owned());
        Chain.set_background(style, window, state)
    }

    fn init_from_rc(&self, style: &LegacyStyle, rc_style: &RcStyle) {
        self.0.borrow_mut().push("init_from_rc".to_owned());
        Chain.init_from_rc(style, rc_style);
    }

    fn draw_layout(
        &self,
        style: &LegacyStyle,
        request: &StyleRenderRequest,
    ) -> Result<CellPaint, StylePaintError> {
        self.0.borrow_mut().push("draw_layout".to_owned());
        Chain.draw_layout(style, request)
    }
}

fn distinct(left: &LegacyStyle, right: &LegacyStyle) -> &'static str {
    if left.shares_style_with(right) {
        "same"
    } else {
        "distinct"
    }
}

fn background(window: &hex_toolkit::gdk_window::GdkWindow) -> String {
    match window.get_background_pattern().and_then(|p| p.rgba_color()) {
        Some(c) => format!("{:.3},{:.3},{:.3},{:.3}", c.red, c.green, c.blue, c.alpha),
        None => "null".to_owned(),
    }
}

/// Resets the window background, iterating until the X worker accepts the write (a burst of
/// background writes can meet its backpressure).
fn grey(scene: &Scene, window: &hex_toolkit::gdk_window::GdkWindow) {
    let rgba = hex_toolkit::color::GdkRgba::new(GREY, GREY, GREY, 1.0);
    assert!(scene.settle_until(|| window.set_background_rgba(Some(rgba)).is_ok()));
}

/// Repeats a background write the X worker refused for backpressure, iterating in between.
fn written(
    scene: &Scene,
    mut write: impl FnMut() -> Result<(), StylePaintError>,
) -> Result<(), StylePaintError> {
    let mut result = write();
    scene.settle_until(|| {
        if !matches!(result, Err(StylePaintError::Window(_))) {
            return true;
        }
        result = write();
        false
    });
    result
}

fn thickness(style: &LegacyStyle) -> i32 {
    style.get_thickness().map_or(-9, |[x, _]| x)
}

#[test]
fn styles_copy_signal_attach_and_init_without_pairing_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let _closer = Closer::new(&scene);
    let mut sweep = Sweep::new("GtkStyle edge inputs");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let bare = LegacyStyle::new();
    rows.check(
        "new",
        "no context",
        format!("has_context={}", bare.has_context()),
    );
    let defaults = LegacyStyleDefaults::new();
    let (n1, n2) = (defaults.style_new().unwrap(), defaults.style_new().unwrap());
    rows.check(
        "new",
        "twice",
        format!("{} has_context={}", distinct(&n1, &n2), n2.has_context()),
    );
    let copy = bare.copy().unwrap();
    rows.check(
        "copy",
        "no context",
        format!(
            "{} has_context={}",
            distinct(&copy, &bare),
            copy.has_context()
        ),
    );
    // HexTk has no public xthickness setter: the edited-field copies compare the background.
    let edited = LegacyBevelColors::from_background([0x1111, 0x2222, 0x3333]);
    bare.set_bevel_colors(LegacyStyleState::Normal, edited)
        .unwrap();
    let bg = |style: &LegacyStyle| {
        style
            .get_bevel_colors(LegacyStyleState::Normal)
            .map_or("error".to_owned(), |c| {
                let [r, g, b] = c.background;
                format!("{r:04x},{g:04x},{b:04x}")
            })
    };
    let copy2 = bare.copy().unwrap();
    let want = table.want("copy|edited fields").to_owned();
    rows.sweep.check(
        "copy|edited fields",
        "background",
        bg(&copy2),
        want.split("bg=").nth(1).unwrap_or_default().to_owned(),
    );
    let copy3 = copy2.copy().unwrap();
    let want = table.want("copy|copy of copy").to_owned();
    rows.sweep.check(
        "copy|copy of copy",
        "background red",
        bg(&copy3)[..4].to_owned(),
        want.split("bg=").nth(1).unwrap_or_default().to_owned(),
    );
    // "context" is construct-only: HexTk offers no setter and no notify, GTK keeps the
    // constructed context and notifies nothing on a later g_object_set.
    let constructed = StyleContext::new_standalone().unwrap();
    let with_context = LegacyStyle::with_context(&constructed);
    let kept = with_context
        .get_context()
        .is_some_and(|context| context.id() == constructed.id());
    rows.check(
        "context",
        "set after construction",
        format!("{} []", if kept { "kept" } else { "replaced" }),
    );
    rows.check(
        "context",
        "set on context-less",
        format!(
            "{} []",
            if bare.has_context() {
                "context"
            } else {
                "null"
            }
        ),
    );
    rows.check("has_context", "no context", bare.has_context().to_string());

    let styled = Styled::new(&scene, Phase::Mapped, LEGACY_CSS, "k07r");
    let log: Log = Rc::default();
    let style = LegacyStyle::with_class(Some(&styled.context), Rc::new(Logged(log.clone())));
    style.unrealize();
    rows.check("unrealize", "without realize", take(&log));
    style.realize();
    style.realize();
    rows.check("realize", "twice", take(&log));
    style.unrealize();
    style.unrealize();
    rows.check("unrealize", "twice", take(&log));
    let window = styled
        .placed
        .window()
        .unwrap()
        .widget()
        .get_window()
        .unwrap();
    let (a1, a2) = (style.attach(&window), style.attach(&window));
    rows.check(
        "attach",
        "twice",
        format!(
            "{} {} log={}",
            distinct(&a1, &style),
            distinct(&a2, &style),
            take(&log)
        ),
    );
    style.detach();
    style.detach();
    style.detach();
    rows.check("detach", "unpaired", format!("log={}", take(&log)));
    let probe_bare = LegacyStyle::with_class(None, Rc::new(Logged(log.clone())));
    let attached = probe_bare.attach(&window);
    probe_bare.detach();
    rows.check(
        "attach",
        "no context",
        format!("{} log={}", distinct(&attached, &probe_bare), take(&log)),
    );
    let probe_copy = probe_bare.copy().unwrap();
    rows.check(
        "copy",
        "probe no context",
        format!(
            "vfunc={} has_context={}",
            take(&log),
            probe_copy.has_context()
        ),
    );
    rows.check(
        "has_context",
        "probe no context",
        probe_bare.has_context().to_string(),
    );
    let rc = RcStyle::new();
    let mut data = RcStyleData {
        name: Some("k07".to_owned()),
        x_thickness: 5,
        y_thickness: 6,
        ..RcStyleData::default()
    };
    data.colors[0][1] = Some(GdkColor {
        pixel: 0,
        red: u16::MAX,
        green: 0,
        blue: 0,
    });
    rc.set_data(data).unwrap();
    style.init_from_rc(&rc);
    let [x, y] = style.get_thickness().unwrap_or([-9, -9]);
    rows.check(
        "init_from_rc",
        "filled rc",
        format!("vfunc={} xthickness={x} ythickness={y}", take(&log)),
    );
    style.init_from_rc(&RcStyle::new());
    rows.check(
        "init_from_rc",
        "empty rc",
        format!("vfunc={} xthickness={}", take(&log), thickness(&style)),
    );
    probe_bare.init_from_rc(&RcStyle::new());
    rows.check(
        "init_from_rc",
        "no context",
        format!("vfunc={} xthickness={}", take(&log), thickness(&probe_bare)),
    );
    styled.label.widget().destroy();
    style.init_from_rc(&RcStyle::new());
    rows.check(
        "init_from_rc",
        "label destroyed",
        format!("vfunc={} xthickness={}", take(&log), thickness(&style)),
    );
    sweep.finish();
}

#[test]
fn style_set_background_takes_every_state_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let _closer = Closer::new(&scene);
    let styled = Styled::new(&scene, Phase::Mapped, LEGACY_CSS, "k07r");
    let log: Log = Rc::default();
    let style = LegacyStyle::with_class(Some(&styled.context), Rc::new(Logged(log.clone())));
    let window = styled
        .placed
        .window()
        .unwrap()
        .widget()
        .get_window()
        .unwrap();
    let mut sweep = Sweep::new("GtkStyle set_background states");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    for (step, state) in [
        ("normal", LegacyStyleState::Normal),
        ("active", LegacyStyleState::Active),
        ("prelight", LegacyStyleState::Prelight),
        ("selected", LegacyStyleState::Selected),
        ("insensitive", LegacyStyleState::Insensitive),
        ("inconsistent", LegacyStyleState::Inconsistent),
        ("focused", LegacyStyleState::Focused),
    ] {
        grey(&scene, &window);
        let result = written(&scene, || style.set_background(&window, state));
        log.borrow_mut().dedup();
        let got = format!("{} vfunc={}", background(&window), take(&log));
        let key = format!("set_background|{step}");
        if OUT_OF_RANGE_STATES.contains(&key.as_str()) {
            rows.sweep.check(&key, "refused", result.is_err(), true);
            rows.sweep.check(
                &key,
                "unchanged",
                got,
                "0.500,0.500,0.500,1.000 vfunc=set_background".to_owned(),
            );
            continue;
        }
        rows.check("set_background", step, got);
    }
    grey(&scene, &window);
    let bare = LegacyStyle::with_class(None, Rc::new(Logged(log.clone())));
    let _ = written(&scene, || {
        bare.set_background(&window, LegacyStyleState::Normal)
    });
    log.borrow_mut().dedup();
    rows.check(
        "set_background",
        "no context",
        format!("{} vfunc={}", background(&window), take(&log)),
    );
    sweep.finish();
}

fn get_row(style: &LegacyStyle) -> String {
    let state = WidgetPathState::NORMAL;
    let shown = |values: Result<Vec<StyleValue>, StylePaintError>| {
        values.map_or("-9 -9".to_owned(), |values| {
            values.iter().map(style_value).collect::<Vec<_>>().join(" ")
        })
    };
    let names = ["focus-line-width", "focus-padding"];
    let pair = shown(style.get(state, &names));
    // gtk_style_get is the gtk_style_get_valist wrapper: both answer the probe's get rows.
    let valist = shown(style.get_valist(state, &names));
    if pair == valist {
        pair
    } else {
        format!("get {pair} valist {valist}")
    }
}

fn single_row(style: &LegacyStyle, name: &str) -> String {
    style
        .get_style_property(name, WidgetPathState::NORMAL)
        .map_or("-9".to_owned(), |value| style_value(&value))
}

fn style_value(value: &StyleValue) -> String {
    match value {
        StyleValue::Number(number) => format!("{}", *number as i32),
        StyleValue::Bool(flag) => flag.to_string(),
        other => format!("<{other:?}>"),
    }
}

#[test]
fn style_property_reads_follow_names_overrides_and_phases_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let _closer = Closer::new(&scene);
    let mut sweep = Sweep::new("GtkStyle style property reads");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let styled = Styled::new(&scene, Phase::Mapped, LEGACY_CSS, "k07r");
    let style = LegacyStyle::with_context(&styled.context);
    rows.check("get", "mapped", get_row(&style));
    rows.check(
        "get_style_property",
        "mapped",
        single_row(&style, "focus-padding"),
    );
    rows.check(
        "get",
        "property of another class",
        single_row(&style, "arrow-size"),
    );
    rows.check("get", "unknown", single_row(&style, "k07-unknown"));
    rows.check("get_style_property", "empty", single_row(&style, ""));
    // GTK writes focus-padding, then warns at the unknown name and stops; HexTk refuses the
    // whole read (k04 misuse rule) and reads the first name alone the same.
    let want = table.want("get|unknown second").to_owned();
    rows.sweep.check(
        "get|unknown second",
        "refused",
        style
            .get(WidgetPathState::NORMAL, &["focus-padding", "k07-unknown"])
            .is_err(),
        true,
    );
    rows.sweep.check(
        "get|unknown second",
        "first alone",
        single_row(&style, "focus-padding"),
        want.split(' ').next().unwrap_or_default().to_owned(),
    );
    let overridden = Styled::new(&scene, Phase::Unrealized, LEGACY_CSS, "k07o");
    let style = LegacyStyle::with_context(&overridden.context);
    rows.check("get", "css override", get_row(&style));
    rows.check(
        "get_style_property",
        "css override",
        single_row(&style, "focus-padding"),
    );
    assert_eq!(table.want(GTK_CRASH_GET), "crash", "{GTK_CRASH_GET}");
    let bare = LegacyStyle::new();
    rows.sweep
        .check(GTK_CRASH_GET, "refused", get_row(&bare), "-9 -9".to_owned());
    for phase in Phase::WITH_OWNER_DROP {
        let styled = Styled::new(&scene, phase, LEGACY_CSS, "k07r");
        let style = LegacyStyle::with_context(&styled.context);
        let step = phase.label();
        rows.check("get", step, get_row(&style));
        rows.check(
            "get_style_property",
            step,
            single_row(&style, "focus-padding"),
        );
        let copy = style.copy().unwrap();
        let step = format!("{step} copy");
        rows.check("get", &step, get_row(&copy));
        rows.check(
            "get_style_property",
            &step,
            single_row(&copy, "focus-padding"),
        );
    }
    sweep.finish();
}

#[test]
fn paint_layout_dispatches_and_clips_every_position_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let _closer = Closer::new(&scene);
    let styled = Styled::new(&scene, Phase::Mapped, LEGACY_CSS, "k07r");
    let log: Log = Rc::default();
    let style = LegacyStyle::with_class(Some(&styled.context), Rc::new(Logged(log.clone())));
    scene.settle_for(std::time::Duration::from_millis(20));
    let cell = CellRenderContext::for_widget(&styled.label.widget()).unwrap();
    let mut sweep = Sweep::new("paint_layout geometry");
    for (step, text, x, y) in [
        ("inside", "k07", 2, 2),
        ("empty text", "", 2, 2),
        ("outside", "k07", 200, 200),
        ("negative", "k07", -100, -100),
        ("partly outside", "k07", -6, 2),
    ] {
        let mut request =
            StyleRenderRequest::new(cell.clone(), PixelRect::new(x, y, 20, 20).unwrap());
        request.text = Some(text.to_owned());
        let report = paint_report(&paint_layout(&style, &request));
        let key = format!("paint_layout|{step}");
        let want = table.want(&key);
        sweep.check(
            &key,
            "painted vfunc",
            (painted(&report), take(&log)),
            (
                painted(want),
                want.split("vfunc=").nth(1).unwrap_or_default().to_owned(),
            ),
        );
    }
    sweep.finish();
}

/// legacy3.c's ProbeRc: logs its class methods and chains up.
struct LoggedRc(Log);

struct RcChain;

impl RcStyleClass for RcChain {}

impl RcStyleClass for LoggedRc {
    fn create_rc_style(&self, style: &RcStyle) -> Result<RcStyle, StylePaintError> {
        self.0.borrow_mut().push("create_rc_style".to_owned());
        RcChain.create_rc_style(style)
    }

    fn create_style(&self, style: &RcStyle) -> Result<LegacyStyle, StylePaintError> {
        self.0.borrow_mut().push("create_style".to_owned());
        RcChain.create_style(style)
    }

    fn merge(&self, destination: &RcStyle, source: &RcStyle) -> Result<(), StylePaintError> {
        self.0.borrow_mut().push("merge".to_owned());
        RcChain.merge(destination, source)
    }

    fn parse(
        &self,
        style: &RcStyle,
        settings: Option<&hex_toolkit::settings::Settings>,
        scanner: &mut RcScanner,
    ) -> Option<Result<(), RcParseError>> {
        self.0.borrow_mut().push("parse".to_owned());
        RcChain.parse(style, settings, scanner)
    }
}

/// The colour flags of one state (GTK_RC_FG 1, BG 2, TEXT 4, BASE 8: the colours array order).
fn flags(data: &RcStyleData, state: usize) -> u32 {
    data.colors[state]
        .iter()
        .enumerate()
        .filter(|(_, color)| color.is_some())
        .map(|(index, _)| FG << index)
        .sum()
}

fn rc_row(rc: &RcStyle) -> String {
    let data = rc.data();
    let font = data.font.as_ref().map_or("null".to_owned(), |font| {
        format!(
            "{} {}",
            font.description.family.as_deref().unwrap_or("?"),
            font.description.size / PANGO_SCALE
        )
    });
    format!(
        "name={} x={} y={} flags={:x},{:x} bg0={:04x} font={font} pixmap0={}",
        data.name.as_deref().unwrap_or("null"),
        data.x_thickness,
        data.y_thickness,
        flags(&data, 0),
        flags(&data, 4),
        data.colors[0][1].map_or(0, |color| color.red),
        data.background_pixmaps[0].as_deref().unwrap_or("null")
    )
}

fn filled(log: &Log) -> RcStyle {
    let rc = RcStyle::with_class(Rc::new(LoggedRc(log.clone())));
    let red = GdkColor {
        pixel: 0,
        red: 0xff00,
        green: 0,
        blue: 0,
    };
    let mut data = RcStyleData {
        name: Some("k07".to_owned()),
        x_thickness: 3,
        y_thickness: 4,
        font: Some(StyleFontValue {
            description: TextFontDescription {
                family: Some("DejaVu Sans".to_owned()),
                size: FONT_POINTS * PANGO_SCALE,
                ..TextFontDescription::default()
            },
            fields: [StyleFontField::Family, StyleFontField::Size]
                .into_iter()
                .collect(),
        }),
        ..RcStyleData::default()
    };
    for state in 0..5 {
        data.colors[state] = [Some(red); 4];
        data.background_pixmaps[state] = Some("k07.png".to_owned());
    }
    rc.set_data(data).unwrap();
    rc
}

#[test]
fn rc_styles_create_merge_parse_and_copy_edge_values_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("GtkRcStyle edge values");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let log: Log = Rc::default();
    let fresh = RcStyle::new();
    rows.check("rc_style_new", "defaults", rc_row(&fresh));
    let rc = filled(&log);
    let made = rc.create_rc_style().unwrap();
    rows.check(
        "create_rc_style",
        "filled source",
        format!("{} type=ProbeRc {}", take(&log), rc_row(&made)),
    );
    let style = rc.create_style();
    let want = table.want("create_style|filled source").to_owned();
    rows.sweep.check(
        "create_style|filled source",
        "vfunc style",
        format!(
            "{} {}",
            take(&log),
            if style.is_ok() { "style" } else { "null" }
        ),
        want.split(" xthickness")
            .next()
            .unwrap_or_default()
            .to_owned(),
    );
    let destination = RcStyle::new();
    let mut data = RcStyleData {
        x_thickness: 0,
        y_thickness: -1,
        ..RcStyleData::default()
    };
    data.colors[0][1] = Some(GdkColor {
        pixel: 0,
        red: 0x00ff,
        green: 0,
        blue: 0,
    });
    destination.set_data(data).unwrap();
    LoggedRc(log.clone()).merge(&destination, &rc).unwrap();
    rows.check(
        "merge",
        "partly set destination",
        format!("{} {}", take(&log), rc_row(&destination)),
    );
    LoggedRc(log.clone()).merge(&rc, &rc).unwrap();
    rows.check("merge", "itself", format!("{} {}", take(&log), rc_row(&rc)));
    let negative = RcStyle::new();
    negative
        .set_data(RcStyleData {
            x_thickness: -5,
            ..RcStyleData::default()
        })
        .unwrap();
    let destination = RcStyle::new();
    LoggedRc(log.clone())
        .merge(&destination, &negative)
        .unwrap();
    rows.check(
        "merge",
        "negative source thickness",
        format!("{} x={}", take(&log), destination.data().x_thickness),
    );
    // GTK 3.24's GtkRcStyle has no parse class method: the probe's chain-up answers 9999.
    let token = |parsed: Option<Result<(), RcParseError>>| match parsed {
        None => "9999".to_owned(),
        Some(Ok(())) => "0".to_owned(),
        Some(Err(error)) => format!("{error:?}"),
    };
    let mut scanner = RcScanner::new();
    scanner.input_text("").unwrap();
    let parsed = LoggedRc(log.clone()).parse(&rc, None, &mut scanner);
    rows.check(
        "parse",
        "empty input",
        format!("{} token={}", take(&log), token(parsed)),
    );
    scanner.input_text("}}}{").unwrap();
    let parsed = LoggedRc(log.clone()).parse(&rc, None, &mut scanner);
    rows.check(
        "parse",
        "garbage without settings",
        format!("{} token={}", take(&log), token(parsed)),
    );
    let copy = rc.copy().unwrap();
    rows.check(
        "rc_style_copy",
        "filled",
        format!("{} type=ProbeRc {}", take(&log), rc_row(&copy)),
    );
    let fresh_copy = fresh.copy().unwrap();
    rows.check(
        "rc_style_copy",
        "defaults",
        format!("type=GtkRcStyle {}", rc_row(&fresh_copy)),
    );
    sweep.finish();
}

#[test]
fn rc_style_create_style_binds_a_context_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("GtkRcStyle create_style context");
    let style = RcStyle::new().create_style().unwrap();
    sweep.check(
        "create_style|context",
        "probe",
        style.has_context().to_string(),
        table.want("create_style|context").to_owned(),
    );
    sweep.finish();
}

/// legacy3.c's ProbeProvider: logs each vfunc with the path length (and state and property).
struct LoggedProvider(Log);

impl StyleProviderClass for LoggedProvider {
    fn get_style(
        &self,
        _provider: &StyleProvider,
        path: &WidgetPath,
    ) -> Result<Option<StyleProperties>, StylePaintError> {
        self.0
            .borrow_mut()
            .push(format!("get_style:{}", path.length()));
        Ok(None)
    }

    fn get_icon_factory(
        &self,
        _provider: &StyleProvider,
        path: &WidgetPath,
    ) -> Result<Option<IconFactory>, StylePaintError> {
        self.0
            .borrow_mut()
            .push(format!("get_icon_factory:{}", path.length()));
        Ok(None)
    }

    fn get_style_property(
        &self,
        _provider: &StyleProvider,
        path: &WidgetPath,
        state: WidgetPathState,
        property: &StylePropertySpec,
    ) -> Result<Option<StyleValue>, StylePaintError> {
        self.0.borrow_mut().push(format!(
            "get_style_property:{}:0x{:x}:{}",
            path.length(),
            state.bits(),
            property.name
        ));
        Ok(None)
    }
}

#[test]
fn provider_calls_take_empty_and_deep_paths_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("style provider paths");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let types = WidgetPathTypes::new();
    let widget = types.register("GtkWidget", None).unwrap();
    let container = types.register("GtkContainer", Some(&widget)).unwrap();
    let label = types.register("GtkLabel", Some(&widget)).unwrap();
    let unrelated = types.register("K07Unknown", None).unwrap();
    let deep = WidgetPath::new();
    deep.append_type(&types.register("GtkWindow", Some(&container)).unwrap())
        .unwrap();
    deep.append_type(&types.register("GtkBox", Some(&container)).unwrap())
        .unwrap();
    deep.append_type(&label).unwrap();
    let spec = StylePropertySpec {
        name: "focus-padding".to_owned(),
        default: StyleValue::Number(1.0),
    };
    let unknown = StylePropertySpec {
        name: "k07-unknown".to_owned(),
        default: StyleValue::Number(3.0),
    };
    let log: Log = Rc::default();
    let provider = StyleProvider::with_class(Rc::new(LoggedProvider(log.clone())));
    let all = WidgetPathState::from_bits(ALL_STATES).unwrap();
    for (step, path) in [("empty path", WidgetPath::new()), ("deep path", deep)] {
        let style = provider.get_style(&path).ok().flatten();
        rows.check(
            "get_style",
            step,
            format!(
                "{} vfunc={}",
                if style.is_some() {
                    "properties"
                } else {
                    "null"
                },
                take(&log)
            ),
        );
        let factory = provider.get_icon_factory(&path).ok().flatten();
        rows.check(
            "get_icon_factory",
            step,
            format!(
                "{} vfunc={}",
                if factory.is_some() { "factory" } else { "null" },
                take(&log)
            ),
        );
        let found = provider.get_style_property(&path, all, &widget, &spec);
        let got = format!("{} vfunc={}", matches!(found, Ok(Some(_))), take(&log));
        let key = format!("get_style_property|{step}");
        if GTK_CRASH_EMPTY_PATH.contains(&key.as_str()) {
            rows.sweep.check(
                &key,
                "refused",
                (found.is_err(), got),
                (true, "false vfunc=-".to_owned()),
            );
        } else {
            rows.check("get_style_property", step, got);
        }
        let found =
            provider.get_style_property(&path, WidgetPathState::NORMAL, &unrelated, &unknown);
        let got = format!("{} vfunc={}", matches!(found, Ok(Some(_))), take(&log));
        let key = format!("get_style_property unknown spec|{step}");
        if GTK_CRASH_EMPTY_PATH.contains(&key.as_str()) {
            rows.sweep.check(
                &key,
                "refused",
                (found.is_err(), got),
                (true, "false vfunc=-".to_owned()),
            );
        } else {
            rows.check("get_style_property unknown spec", step, got);
        }
    }
    for key in GTK_CRASH_EMPTY_PATH {
        assert_eq!(table.want(key), "crash", "{key} is a GTK crash row");
    }
    sweep.finish();
}

fn installation() -> RcInstallation {
    RcInstallation {
        library_directory: PathBuf::from("/usr/lib/x86_64-linux-gnu"),
        data_prefix: PathBuf::from("/usr"),
        binary_version: OsString::from("3.0.0"),
        host: OsString::from("linux"),
        module_suffix: OsString::from("so"),
        home_directory: PathBuf::from("/k07/home"),
        im_module_file: None,
    }
}

#[test]
fn rc_functions_take_edge_names_environments_and_screens_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let _closer = Closer::new(&scene);
    let mut sweep = Sweep::new("gtk_rc_* edge inputs");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let styled = Styled::new(&scene, Phase::Mapped, LEGACY_CSS, "k07r");
    let widget = styled.label.widget();
    let registry = hex_toolkit::settings::SettingsRegistry::new();
    let settings = registry
        .get_for_screen(&styled.context.get_screen().unwrap())
        .unwrap();
    for (step, name) in [
        ("empty name", ""),
        (
            "absolute",
            "/home/x/.cache/hextk-verify/probes/gtk3-s03/k07.png",
        ),
        ("quoted", "k07 \"q\".png"),
    ] {
        let lookup = rc_find_pixmap_in_path(&settings, Path::new(name));
        rows.check(
            "rc_find_pixmap_in_path",
            step,
            format!(
                "{} warning={}",
                lookup
                    .filename
                    .map_or("null".to_owned(), |path| path.display().to_string()),
                lookup.warning
            ),
        );
    }
    for index in 0..300 {
        hex_toolkit::legacy_style::rc_add_default_file(Path::new(&format!("/k07/many-{index}.rc")));
    }
    hex_toolkit::legacy_style::rc_add_default_file(Path::new("/k07/\u{e9}.rc"));
    rows.check(
        "rc_get_default_files",
        "after 301 adds",
        rc_get_default_files().map_or("-1".to_owned(), |files| files.len().to_string()),
    );
    hex_toolkit::legacy_style::rc_parse_string("}}} garbage {{{");
    rows.check(
        "rc_reparse_all",
        "after garbage",
        rc_reparse_all().to_string(),
    );
    rows.check("rc_reparse_all", "again", rc_reparse_all().to_string());
    let display = GdkDisplay::new(":gtk3-s03-second").unwrap();
    let second = GdkScreen::new(&display, 0, ":gtk3-s03-second.0").unwrap();
    let other = registry.get_for_screen(&second).unwrap();
    rows.check(
        "rc_reparse_all_for_settings",
        "second display force",
        rc_reparse_all_for_settings(&other, true).to_string(),
    );
    rows.check(
        "rc_reparse_all_for_settings",
        "second display lazy",
        rc_reparse_all_for_settings(&other, false).to_string(),
    );
    scene.settle_for(std::time::Duration::from_millis(20));
    let updated = Rc::new(std::cell::Cell::new(0));
    let sink = updated.clone();
    let _ = widget.connect_style_updated(move |_| sink.set(sink.get() + 1));
    let environment = styled.context.get_style_environment().unwrap();
    let _ = rc_reset_styles(&environment, &other);
    scene.settle_for(std::time::Duration::from_millis(20));
    rows.check(
        "rc_reset_styles",
        "second display",
        if updated.get() > 0 { "updated" } else { "-" },
    );
    let (s1, s2) = (
        rc_get_style(&widget).unwrap(),
        rc_get_style(&widget).unwrap(),
    );
    rows.check(
        "rc_get_style",
        "twice",
        if s1.shares_style_with(&s2) {
            "same"
        } else {
            "other"
        },
    );
    widget.set_sensitive(false).unwrap();
    let s3 = rc_get_style(&widget).unwrap();
    rows.check(
        "rc_get_style",
        "insensitive",
        format!(
            "{} context={}",
            if s3.shares_style_with(&s1) {
                "same"
            } else {
                "other"
            },
            s3.has_context()
        ),
    );
    widget.set_name(Some("k07-named")).unwrap();
    let s4 = rc_get_style(&widget).unwrap();
    rows.check(
        "rc_get_style",
        "renamed",
        if s4.shares_style_with(&s1) {
            "same"
        } else {
            "other"
        },
    );
    for (step, exe, im) in [
        ("empty", "", ""),
        ("relative", "k07/exe", "k07/im.cache"),
        ("trailing", "/k07/exe/", "/k07/im/"),
    ] {
        let environment = RcPathEnvironment {
            gtk_exe_prefix: Some(PathBuf::from(exe)),
            gtk_im_module_file: Some(PathBuf::from(im)),
            ..RcPathEnvironment::default()
        };
        let paths = RcPaths::new(installation(), environment);
        rows.check(
            "rc_get_module_dir",
            step,
            rc_get_module_dir(&paths).display().to_string(),
        );
        rows.check(
            "rc_get_im_module_file",
            step,
            rc_get_im_module_file(&paths).display().to_string(),
        );
    }
    sweep.finish();
}

#[test]
fn theming_engine_names_stay_construct_only_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("theming engine names");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let context = StyleContext::new_standalone().unwrap();
    let engines = hex_toolkit::legacy_style::ThemingEngines::default();
    let name = |engine: &Option<hex_toolkit::legacy_style::ThemingEngine>| {
        engine
            .as_ref()
            .and_then(hex_toolkit::legacy_style::ThemingEngine::name)
            .unwrap_or_else(|| "null".to_owned())
    };
    let default = engines.load(None, &context).unwrap();
    rows.check(
        "theming_engine_load",
        "default",
        format!(
            "{} name={}",
            if default.is_some() { "engine" } else { "null" },
            name(&default)
        ),
    );
    let again = engines.load(None, &context).unwrap();
    let same = match (&default, &again) {
        (Some(left), Some(right)) => left.name() == right.name(),
        _ => false,
    };
    rows.check(
        "theming_engine_load",
        "default again",
        if same { "same" } else { "other" },
    );
    let missing = engines.load(Some("k07-engine"), &context).unwrap();
    rows.check(
        "theming_engine_load",
        "missing",
        format!(
            "{} name={}",
            if missing.is_some() { "engine" } else { "null" },
            name(&missing)
        ),
    );
    // "name" is construct-only: HexTk has no setter and no notify; GTK keeps the name and
    // notifies nothing on a later g_object_set.
    rows.check(
        "name",
        "set after construction",
        format!("name={} []", name(&default)),
    );
    let made = hex_toolkit::legacy_style::ThemingEngine::new(
        Some("k07-made"),
        &context,
        Rc::new(EngineChain),
    )
    .unwrap();
    engines.register(&made);
    rows.check(
        "name",
        "constructed",
        format!("name={} []", made.name().unwrap_or_default()),
    );
    sweep.finish();
}

struct EngineChain;

impl hex_toolkit::legacy_style::ThemingEngineClass for EngineChain {}
