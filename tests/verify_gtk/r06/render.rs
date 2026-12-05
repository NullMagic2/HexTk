//! Module: hex_toolkit.tests.verify_gtk.r06.render
//! Purpose: Sweep gtk_render_* and the GtkThemingEngine render_* vfuncs against GTK 3.24 on a
//! k07r label's context in every label phase, saved and restored, and with guarded geometry
//! (zero extents, empty lines, refused gaps, outside icons/layouts, bad icon sizes/sources).
//! Created: 2026-11-28
//! Architecture: probes/render.out (V/probes/gtk2-r06/render.c). GTK 3.24 never dispatches to
//! engine classes, so its rows are the expected output of the free functions and the engine
//! methods (a recording class chains up). Solids compare the report, glyphs painted-or-not.

use crate::gtk_r06_support::{KEY_FIELDS, Subject, paint_report, painted};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_renderer::CellPaint;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::geometry::{PixelDimensions, PixelRect};
use hex_toolkit::icon_set::{IconSize, IconSizes, IconSource};
use hex_toolkit::image::ImagePixels;
use hex_toolkit::legacy_style::{
    StyleFrameGap, StyleIconPixbufRequest, StylePaintError, StyleRenderRequest, StyleSide,
    ThemingEngine, ThemingEngineClass, render_activity, render_arrow, render_background,
    render_background_get_clip, render_check, render_expander, render_extension, render_focus,
    render_frame, render_frame_gap, render_handle, render_icon, render_icon_pixbuf,
    render_icon_surface, render_layout, render_line, render_option, render_slider,
};
use hex_toolkit::style_context::StyleContext;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::widget_path::WidgetPathState;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const TABLE: &str = include_str!("probes/render.out");
/// Renders whose output both renderers make identically (solid fills, centre lines, pixbufs).
const SOLIDS: [&str; 7] = [
    "render_background",
    "render_frame",
    "render_frame_gap",
    "render_extension",
    "render_line",
    "render_icon",
    "render_icon_surface",
];
/// Deliberate difference (terminal destroy): text renders through the label's cell text path,
/// which refuses a destroyed widget, so gtk_render_layout paints nothing there; GTK draws it.
const DESTROYED_TEXT: [&str; 2] = ["render_layout|destroyed", "render_layout|owner-dropped"];
const NOTHING: &str = "count=0 center=00000000 edge=00000000";
const ICON_SIDE: u32 = 8;
const ICON_AT: i64 = 4;
const GREEN: RgbaPixel = RgbaPixel {
    red: 0,
    green: u8::MAX,
    blue: 0,
    alpha: u8::MAX,
};

type Render = fn(&ThemingEngine, &StyleRenderRequest) -> Result<CellPaint, StylePaintError>;
type Calls = Rc<RefCell<Vec<&'static str>>>;

/// Keeps every default engine handler (the chain-up target).
struct Chain;

impl ThemingEngineClass for Chain {}

/// Logs each render vfunc and chains up to the default.
struct Recorder(Calls);

macro_rules! recorded {
    ($($name:ident),* $(,)?) => {$(
        fn $name(
            &self,
            engine: &ThemingEngine,
            request: &StyleRenderRequest,
        ) -> Result<CellPaint, StylePaintError> {
            self.0.borrow_mut().push(stringify!($name));
            Chain.$name(engine, request)
        }
    )*};
}

impl ThemingEngineClass for Recorder {
    recorded!(
        render_activity,
        render_arrow,
        render_background,
        render_check,
        render_expander,
        render_extension,
        render_focus,
        render_frame,
        render_frame_gap,
        render_handle,
        render_icon,
        render_icon_surface,
        render_layout,
        render_line,
        render_option,
        render_slider,
    );

    fn render_icon_pixbuf(
        &self,
        engine: &ThemingEngine,
        request: &StyleIconPixbufRequest<'_>,
    ) -> Result<Arc<ImagePixels>, StylePaintError> {
        self.0.borrow_mut().push("render_icon_pixbuf");
        Chain.render_icon_pixbuf(engine, request)
    }
}

fn icon_pixels() -> Arc<ImagePixels> {
    Arc::new(ImagePixels::new(
        CpuSurface::new(PixelDimensions::new(ICON_SIDE, ICON_SIDE).unwrap(), GREEN).unwrap(),
        RgbProfile::Srgb,
    ))
}

fn at(base: &StyleRenderRequest, x: i64, y: i64, width: u32, height: u32) -> StyleRenderRequest {
    let mut request = base.clone();
    request.bounds = PixelRect::new(x, y, width, height).unwrap();
    request
}

fn gapped(base: &StyleRenderRequest, side: StyleSide, start: f64, end: f64) -> StyleRenderRequest {
    let mut request = base.clone();
    request.gap = Some(StyleFrameGap { side, start, end });
    request
}

fn lined(base: &StyleRenderRequest, from: [f64; 2], to: [f64; 2]) -> StyleRenderRequest {
    let mut request = base.clone();
    request.line = Some([from, to]);
    request
}

fn icon_at(base: &StyleRenderRequest, x: i64, y: i64) -> StyleRenderRequest {
    let mut request = at(base, x, y, ICON_SIDE, ICON_SIDE);
    request.image = Some(icon_pixels());
    request
}

fn texted(base: &StyleRenderRequest, x: i64, y: i64, text: &str) -> StyleRenderRequest {
    let mut request = at(base, x, y, 20, 20);
    request.text = Some(text.to_owned());
    request
}

/// Every render with the probe's all_renders() geometry: free function and engine method.
fn renders(base: &StyleRenderRequest) -> Vec<(&'static str, Render, Render, StyleRenderRequest)> {
    let mut slider = base.clone();
    slider.horizontal = true;
    vec![
        (
            "render_background",
            render_background as Render,
            ThemingEngine::render_background as Render,
            base.clone(),
        ),
        (
            "render_frame",
            render_frame,
            ThemingEngine::render_frame,
            base.clone(),
        ),
        (
            "render_frame_gap",
            render_frame_gap,
            ThemingEngine::render_frame_gap,
            gapped(base, StyleSide::Top, 6.0, 14.0),
        ),
        (
            "render_extension",
            render_extension,
            ThemingEngine::render_extension,
            gapped(base, StyleSide::Bottom, 0.0, 0.0),
        ),
        (
            "render_line",
            render_line,
            ThemingEngine::render_line,
            lined(base, [2.0, 12.0], [22.0, 12.0]),
        ),
        (
            "render_check",
            render_check,
            ThemingEngine::render_check,
            base.clone(),
        ),
        (
            "render_option",
            render_option,
            ThemingEngine::render_option,
            base.clone(),
        ),
        (
            "render_arrow",
            render_arrow,
            ThemingEngine::render_arrow,
            base.clone(),
        ),
        (
            "render_expander",
            render_expander,
            ThemingEngine::render_expander,
            base.clone(),
        ),
        (
            "render_handle",
            render_handle,
            ThemingEngine::render_handle,
            base.clone(),
        ),
        (
            "render_slider",
            render_slider,
            ThemingEngine::render_slider,
            slider,
        ),
        (
            "render_activity",
            render_activity,
            ThemingEngine::render_activity,
            base.clone(),
        ),
        (
            "render_focus",
            render_focus,
            ThemingEngine::render_focus,
            base.clone(),
        ),
        (
            "render_icon",
            render_icon,
            ThemingEngine::render_icon,
            icon_at(base, ICON_AT, ICON_AT),
        ),
        (
            "render_icon_surface",
            render_icon_surface,
            ThemingEngine::render_icon_surface,
            icon_at(base, ICON_AT, ICON_AT),
        ),
        (
            "render_layout",
            render_layout,
            ThemingEngine::render_layout,
            texted(base, 2, 2, "k07"),
        ),
    ]
}

fn compare(sweep: &mut Sweep, member: &str, state: &str, got: &str, want: &str) {
    if SOLIDS.contains(&member) {
        sweep.check(member, state, got, want);
    } else {
        sweep.check(member, state, painted(got), painted(want));
    }
}

fn clip_row(context: &StyleContext, x: f64, y: f64, width: f64, height: f64) -> String {
    match render_background_get_clip(context, x, y, width, height) {
        Ok(r) => format!("{},{},{},{}", r.x, r.y, r.width, r.height),
        Err(error) => format!("error {error:?}"),
    }
}

fn pixbuf_row(engine: &ThemingEngine, source: &IconSource, size: IconSize) -> String {
    let sizes = IconSizes::new();
    let request = StyleIconPixbufRequest {
        source,
        size,
        sizes: &sizes,
    };
    let shown = |result: Result<Arc<ImagePixels>, StylePaintError>| match result {
        Ok(pixels) => {
            let side = pixels.surface().dimensions();
            format!("{}x{}", side.width(), side.height())
        }
        Err(_) => "null".to_owned(),
    };
    // The free function renders with the engine's defaults, the method through its class
    // (the recording engine chains up): both give GTK's answer.
    let free = shown(render_icon_pixbuf(engine, &request));
    let method = shown(engine.render_icon_pixbuf(&request));
    if free == method {
        free
    } else {
        format!("free {free} engine {method}")
    }
}

fn icon_source() -> IconSource {
    let mut source = IconSource::new();
    source.set_pixbuf(Some(icon_pixels()));
    source
}

/// Compares every render of one state, through the free function and the engine method.
fn sweep_state(
    sweep: &mut Sweep,
    table: &ProbeTable,
    subject: &Subject,
    step: &str,
    calls: &Calls,
    engine: &ThemingEngine,
) {
    for (member, free, method, request) in renders(&subject.request) {
        let key = format!("{member}|{step}");
        let want = if DESTROYED_TEXT.contains(&key.as_str()) {
            NOTHING
        } else {
            table.want(&key)
        };
        let got = paint_report(&free(engine, &request));
        compare(sweep, member, &format!("{step} free"), &got, want);
        calls.borrow_mut().clear();
        let got = paint_report(&method(engine, &request));
        compare(sweep, member, &format!("{step} engine"), &got, want);
        sweep.check(
            member,
            &format!("{step} vfunc"),
            calls.borrow().clone(),
            vec![member],
        );
    }
    sweep.check(
        "render_background_get_clip",
        step,
        clip_row(&subject.context, 2.0, 2.0, 20.0, 20.0),
        table
            .want(&format!("render_background_get_clip|{step}"))
            .to_owned(),
    );
    calls.borrow_mut().clear();
    sweep.check(
        "render_icon_pixbuf",
        step,
        pixbuf_row(engine, &icon_source(), IconSize::MENU),
        table.want(&format!("render_icon_pixbuf|{step}")).to_owned(),
    );
}

fn recording_engine(subject: &Subject) -> (ThemingEngine, Calls) {
    let calls: Calls = Rc::default();
    let engine =
        ThemingEngine::new(None, &subject.context, Rc::new(Recorder(calls.clone()))).unwrap();
    (engine, calls)
}

#[test]
fn renders_paint_in_every_widget_state_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let mut sweep = Sweep::new("gtk_render_* lifecycle");
    for phase in Phase::WITH_OWNER_DROP {
        let subject = Subject::new(&scene, phase);
        let (engine, calls) = recording_engine(&subject);
        sweep_state(&mut sweep, &table, &subject, phase.label(), &calls, &engine);
    }
    sweep.finish();
}

#[test]
fn renders_follow_a_saved_and_restored_context_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let subject = Subject::new(&scene, Phase::Mapped);
    let (engine, calls) = recording_engine(&subject);
    let mut sweep = Sweep::new("gtk_render_* saved context");
    subject.context.save();
    subject.context.set_state_flags(WidgetPathState::PRELIGHT);
    sweep_state(
        &mut sweep,
        &table,
        &subject,
        "saved prelight",
        &calls,
        &engine,
    );
    subject.context.restore().unwrap();
    sweep_state(&mut sweep, &table, &subject, "restored", &calls, &engine);
    sweep.finish();
}

#[test]
fn guarded_render_geometry_paints_nothing_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let scene = Scene::open();
    let subject = Subject::new(&scene, Phase::Mapped);
    let (engine, _calls) = recording_engine(&subject);
    let base = &subject.request;
    let mut sweep = Sweep::new("gtk_render_* geometry");
    // A negative extent has no PixelRect (unsigned sizes); GTK's w-1 rows paint nothing, as
    // the zero rows do.
    for step in ["w0", "h0"] {
        let (width, height) = if step == "w0" { (0, 20) } else { (20, 0) };
        for (member, free, method, request) in renders(base) {
            let key = format!("{member}|{step}");
            let Some(want) = table.values(&key).first().copied() else {
                continue;
            };
            let mut request = at(&request, 2, 2, width, height);
            if member == "render_arrow" {
                // gtk_render_arrow takes one size: the probe passes the width as that size.
                request = at(&request, 2, 2, width, width);
            }
            compare(
                &mut sweep,
                member,
                &format!("{step} free"),
                &paint_report(&free(&engine, &request)),
                want,
            );
            compare(
                &mut sweep,
                member,
                &format!("{step} engine"),
                &paint_report(&method(&engine, &request)),
                want,
            );
        }
    }
    let cases: [(&str, Render, StyleRenderRequest); 9] = [
        (
            "render_line|empty",
            render_line,
            lined(base, [12.0, 12.0], [12.0, 12.0]),
        ),
        (
            "render_line|reversed",
            render_line,
            lined(base, [22.0, 12.0], [2.0, 12.0]),
        ),
        (
            "render_frame_gap|reversed gap",
            render_frame_gap,
            gapped(base, StyleSide::Top, 14.0, 6.0),
        ),
        (
            "render_frame_gap|gap past width",
            render_frame_gap,
            gapped(base, StyleSide::Top, 6.0, 30.0),
        ),
        (
            "render_frame_gap|whole left",
            render_frame_gap,
            gapped(base, StyleSide::Left, 0.0, 20.0),
        ),
        ("render_icon|outside", render_icon, icon_at(base, -20, -20)),
        (
            "render_icon_surface|outside",
            render_icon_surface,
            icon_at(base, 30, 30),
        ),
        (
            "render_layout|empty text",
            render_layout,
            texted(base, 2, 2, ""),
        ),
        (
            "render_layout|outside",
            render_layout,
            texted(base, -40, -40, "k07"),
        ),
    ];
    for (key, render, request) in cases {
        let member = key.split('|').next().unwrap();
        let got = paint_report(&render(&engine, &request));
        compare(&mut sweep, member, key, &got, table.want(key));
    }
    let source = icon_source();
    for (step, size) in [
        ("size -1", IconSize::NATURAL),
        ("dialog", IconSize::DIALOG),
        ("unregistered", IconSize(100)),
    ] {
        let want = table.want(&format!("render_icon_pixbuf|{step}"));
        let want = if want == "pixbuf" { "8x8" } else { want };
        sweep.check(
            "render_icon_pixbuf",
            step,
            pixbuf_row(&engine, &source, size).as_str(),
            want,
        );
    }
    sweep.check(
        "render_icon_pixbuf",
        "empty source",
        pixbuf_row(&engine, &IconSource::new(), IconSize::MENU),
        table.want("render_icon_pixbuf|empty source").to_owned(),
    );
    for (step, x, y, width, height) in [
        ("empty", 2.5, 2.5, 0.0, 0.0),
        ("negative origin", -3.5, -3.5, 5.2, 5.2),
    ] {
        sweep.check(
            "render_background_get_clip",
            step,
            clip_row(&subject.context, x, y, width, height),
            table
                .want(&format!("render_background_get_clip|{step}"))
                .to_owned(),
        );
    }
    sweep.finish();
}
