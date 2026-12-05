//! Module: hex_toolkit.tests.verify_gtk.r06.paint
//! Purpose: Sweep gtk_paint_* and the GtkStyle draw_* vfuncs they dispatch to against GTK 3.24
//! in every lifecycle state of the style's widget and with guarded or degenerate geometry
//! (zero and negative extents, reversed or empty lines, outside gaps, arrow none, big steps).
//! Created: 2026-11-28
//! Architecture: probes/paint.out (V/probes/gtk2-r06/paint.c). C ProbeStyle and Rust Recorder
//! log each draw_* vfunc and chain up; rows are the paint report plus vfunc=name ("-" when
//! gtk_paint_* returned first). Solids compare the report, glyphs painted-or-not and vfunc.

use crate::gtk_r06_support::{KEY_FIELDS, Subject, field, paint_report, painted};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_renderer::CellPaint;
use hex_toolkit::frame::FrameShadowType;
use hex_toolkit::geometry::{GdkRectangle, PixelRect};
use hex_toolkit::legacy_style::{
    LegacyExpanderStyle, LegacyStyle, LegacyStyleClass, StyleFrameGap, StylePaintError,
    StyleRenderRequest, StyleSide, paint_arrow, paint_box, paint_box_gap, paint_check,
    paint_diamond, paint_expander, paint_extension, paint_flat_box, paint_focus, paint_handle,
    paint_hline, paint_layout, paint_option, paint_resize_grip, paint_shadow, paint_shadow_gap,
    paint_slider, paint_spinner, paint_tab, paint_vline,
};
use hex_toolkit::misc::ArrowType;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/paint.out");
/// Painters whose output both renderers make identically (solid fills and centre lines).
const SOLIDS: [&str; 9] = [
    "paint_flat_box",
    "paint_box",
    "paint_shadow",
    "paint_box_gap",
    "paint_shadow_gap",
    "paint_extension",
    "paint_hline",
    "paint_vline",
    "paint_slider",
];
/// Deliberate difference (terminal destroy): a destroyed label releases its text services, so
/// gtk_paint_layout with it paints nothing where GTK still draws the layout; the vfunc runs.
const DESTROYED_TEXT: [&str; 2] = ["paint_layout|destroyed", "paint_layout|owner-dropped"];
/// gtk_paint_box_gap's gap_x and gap_width of the k07 geometry.
const GAP_X: f64 = 6.0;
const GAP_WIDTH: f64 = 8.0;
const SPINNER_STEP: u32 = 3;
const HUGE_SPINNER_STEP: u32 = 1000;
/// gtk_paint_expander takes the expander centre.
const EXPANDER_CENTER: i64 = 12;
const EXPANDER_OUTSIDE: i64 = -30;

type Painter = fn(&LegacyStyle, &StyleRenderRequest) -> Result<CellPaint, StylePaintError>;
type Calls = Rc<RefCell<Vec<&'static str>>>;

/// Keeps every default GtkStyle handler (the chain-up target).
struct Chain;

impl LegacyStyleClass for Chain {}

/// Logs each draw_* vfunc and chains up, as the probe's ProbeStyle does.
struct Recorder(Calls);

macro_rules! recorded {
    ($($name:ident),* $(,)?) => {$(
        fn $name(
            &self,
            style: &LegacyStyle,
            request: &StyleRenderRequest,
        ) -> Result<CellPaint, StylePaintError> {
            self.0.borrow_mut().push(stringify!($name));
            Chain.$name(style, request)
        }
    )*};
}

impl LegacyStyleClass for Recorder {
    recorded!(
        draw_arrow,
        draw_box,
        draw_box_gap,
        draw_check,
        draw_diamond,
        draw_expander,
        draw_extension,
        draw_flat_box,
        draw_focus,
        draw_handle,
        draw_hline,
        draw_layout,
        draw_option,
        draw_resize_grip,
        draw_shadow,
        draw_shadow_gap,
        draw_slider,
        draw_spinner,
        draw_tab,
        draw_vline,
    );
}

fn gap(base: &StyleRenderRequest, side: StyleSide, start: f64, end: f64) -> StyleRenderRequest {
    let mut request = base.clone();
    request.gap = Some(StyleFrameGap { side, start, end });
    request
}

fn line(base: &StyleRenderRequest, from: [f64; 2], to: [f64; 2]) -> StyleRenderRequest {
    let mut request = base.clone();
    request.line = Some([from, to]);
    request
}

fn expander(base: &StyleRenderRequest, center: i64) -> StyleRenderRequest {
    let mut request = base.clone();
    request.bounds = PixelRect::new(center, center, 20, 20).unwrap();
    request.expander_style = LegacyExpanderStyle::Expanded;
    request
}

/// Every painter with the k07 geometry, as the probe's all_painters().
fn painters(base: &StyleRenderRequest) -> Vec<(&'static str, Painter, StyleRenderRequest)> {
    let mut arrow = base.clone();
    arrow.arrow = ArrowType::Down;
    arrow.filled = true;
    let mut spinner = base.clone();
    spinner.frame = SPINNER_STEP;
    let mut layout = base.clone();
    layout.text = Some("k07".to_owned());
    let top_gap = gap(base, StyleSide::Top, GAP_X, GAP_X + GAP_WIDTH);
    vec![
        ("paint_flat_box", paint_flat_box as Painter, base.clone()),
        ("paint_box", paint_box, base.clone()),
        ("paint_shadow", paint_shadow, base.clone()),
        ("paint_box_gap", paint_box_gap, top_gap.clone()),
        ("paint_shadow_gap", paint_shadow_gap, top_gap),
        (
            "paint_extension",
            paint_extension,
            gap(base, StyleSide::Bottom, 0.0, 0.0),
        ),
        (
            "paint_hline",
            paint_hline,
            line(base, [2.0, 12.0], [22.0, 12.0]),
        ),
        (
            "paint_vline",
            paint_vline,
            line(base, [12.0, 2.0], [12.0, 22.0]),
        ),
        ("paint_check", paint_check, base.clone()),
        ("paint_option", paint_option, base.clone()),
        ("paint_arrow", paint_arrow, arrow),
        ("paint_diamond", paint_diamond, base.clone()),
        (
            "paint_expander",
            paint_expander,
            expander(base, EXPANDER_CENTER),
        ),
        ("paint_focus", paint_focus, base.clone()),
        ("paint_handle", paint_handle, base.clone()),
        ("paint_slider", paint_slider, base.clone()),
        ("paint_tab", paint_tab, base.clone()),
        ("paint_spinner", paint_spinner, spinner),
        ("paint_resize_grip", paint_resize_grip, base.clone()),
        ("paint_layout", paint_layout, layout),
    ]
}

/// The probe's row of one paint: its report and the vfuncs it reached.
fn row(style: &LegacyStyle, calls: &Calls, paint: Painter, request: &StyleRenderRequest) -> String {
    calls.borrow_mut().clear();
    let report = paint_report(&paint(style, request));
    let names = calls.borrow().join(",");
    let vfunc = if names.is_empty() {
        "-".to_owned()
    } else {
        names
    };
    format!("{report} vfunc={vfunc}")
}

/// Solids compare the whole row; glyphs whether they painted and which vfunc ran.
fn compare(sweep: &mut Sweep, member: &str, step: &str, got: &str, want: &str) {
    let key = format!("{member}|{step}");
    if SOLIDS.contains(&member) {
        sweep.check(&key, "row", got, want);
    } else {
        sweep.check(
            &key,
            "painted vfunc",
            (painted(got), field(got, "vfunc")),
            (painted(want), field(want, "vfunc")),
        );
    }
}

/// A recording style bound to the subject label's context.
fn recording_style(subject: &Subject) -> (LegacyStyle, Calls) {
    let calls: Calls = Rc::default();
    let style = LegacyStyle::with_class(Some(&subject.context), Rc::new(Recorder(calls.clone())));
    (style, calls)
}

fn base_request(subject: &Subject) -> StyleRenderRequest {
    let mut request = subject.request.clone();
    request.shadow = FrameShadowType::In;
    request
}

#[test]
fn painters_dispatch_and_paint_in_every_widget_state_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let mut sweep = Sweep::new("gtk_paint_* lifecycle");
    for phase in Phase::WITH_OWNER_DROP {
        let subject = Subject::new(&scene, phase);
        let (style, calls) = recording_style(&subject);
        scene.settle_for(std::time::Duration::from_millis(20));
        for (member, paint, request) in painters(&base_request(&subject)) {
            let got = row(&style, &calls, paint, &request);
            let key = format!("{member}|{}", phase.label());
            if DESTROYED_TEXT.contains(&key.as_str()) {
                let want = format!("count=0 vfunc={}", field(table.want(&key), "vfunc"));
                compare(&mut sweep, member, phase.label(), &got, &want);
                continue;
            }
            compare(&mut sweep, member, phase.label(), &got, table.want(&key));
        }
    }
    sweep.finish();
}

/// Zero, -1 and -5 extents: GTK guards width/height >= 0 before dispatching for every painter
/// but box, check, option, tab, spinner and resize grip.
fn sized(base: &StyleRenderRequest, step: &str) -> StyleRenderRequest {
    let mut request = base.clone();
    let rectangle = |width: i32, height: i32| GdkRectangle {
        x: 2,
        y: 2,
        width,
        height,
    };
    match step {
        "w0" => request.bounds = PixelRect::new(2, 2, 0, 20).unwrap(),
        "h0" => request.bounds = PixelRect::new(2, 2, 20, 0).unwrap(),
        "w-1" => request.legacy_bounds = Some(rectangle(-1, 20)),
        "h-1" => request.legacy_bounds = Some(rectangle(20, -1)),
        "w-5" => request.legacy_bounds = Some(rectangle(-5, 20)),
        _ => unreachable!("unknown size step {step}"),
    }
    request
}

const SIZED: [&str; 16] = [
    "paint_flat_box",
    "paint_box",
    "paint_shadow",
    "paint_box_gap",
    "paint_shadow_gap",
    "paint_extension",
    "paint_check",
    "paint_option",
    "paint_arrow",
    "paint_diamond",
    "paint_focus",
    "paint_handle",
    "paint_slider",
    "paint_tab",
    "paint_spinner",
    "paint_resize_grip",
];

#[test]
fn guarded_sizes_never_reach_the_style_class_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let subject = Subject::new(&scene, Phase::Mapped);
    let (style, calls) = recording_style(&subject);
    let mut sweep = Sweep::new("gtk_paint_* sizes");
    for step in ["w0", "h0", "w-1", "h-1", "w-5"] {
        for (member, paint, request) in painters(&base_request(&subject)) {
            if !SIZED.contains(&member) {
                continue;
            }
            let request = sized(&request, step);
            let got = row(&style, &calls, paint, &request);
            let want = table.want(&format!("{member}|{step}"));
            compare(&mut sweep, member, step, &got, want);
        }
    }
    sweep.finish();
}

#[test]
fn degenerate_lines_gaps_arrows_and_steps_paint_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let subject = Subject::new(&scene, Phase::Mapped);
    let (style, calls) = recording_style(&subject);
    let base = base_request(&subject);
    let mut arrow = base.clone();
    arrow.arrow = ArrowType::None;
    let mut spinner = base.clone();
    spinner.frame = HUGE_SPINNER_STEP;
    let cases: [(&str, &str, Painter, StyleRenderRequest); 10] = [
        (
            "paint_hline",
            "reversed",
            paint_hline,
            line(&base, [22.0, 12.0], [2.0, 12.0]),
        ),
        (
            "paint_hline",
            "empty",
            paint_hline,
            line(&base, [12.0, 12.0], [12.0, 12.0]),
        ),
        (
            "paint_vline",
            "reversed",
            paint_vline,
            line(&base, [12.0, 22.0], [12.0, 2.0]),
        ),
        (
            "paint_vline",
            "empty",
            paint_vline,
            line(&base, [12.0, 12.0], [12.0, 12.0]),
        ),
        (
            "paint_expander",
            "outside",
            paint_expander,
            expander(&base, EXPANDER_OUTSIDE),
        ),
        (
            "paint_box_gap",
            "gap outside",
            paint_box_gap,
            gap(&base, StyleSide::Top, 30.0, 38.0),
        ),
        (
            "paint_box_gap",
            "negative gap",
            paint_box_gap,
            gap(&base, StyleSide::Top, GAP_X, GAP_X - 4.0),
        ),
        (
            "paint_shadow_gap",
            "gap longer",
            paint_shadow_gap,
            gap(&base, StyleSide::Left, 0.0, 40.0),
        ),
        ("paint_spinner", "step 1000", paint_spinner, spinner),
        ("paint_arrow", "none", paint_arrow, arrow),
    ];
    let mut sweep = Sweep::new("gtk_paint_* degenerate geometry");
    for (member, step, paint, request) in cases {
        let got = row(&style, &calls, paint, &request);
        let want = table.want(&format!("{member}|{step}"));
        compare(&mut sweep, member, step, &got, want);
    }
    sweep.finish();
}
