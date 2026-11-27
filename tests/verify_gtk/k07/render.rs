//! Module: hex_toolkit.tests.verify_gtk.k07.render
//! Purpose: Sweep the gtk_render_* functions on a mapped label's style context against GTK
//! 3.24: solid fills compare pixel by pixel; builtin glyphs (check, option, arrow, expander,
//! handle, slider, activity) compare whether they paint (each renderer draws its own glyphs).
//! Created: 2026-11-23
//! Architecture: probes/render.out (V/probes/gtk-k07/render.c): class k07r with a user provider
//! (solid red background, 2 px green border, blue color, no radius, shadow or outline), each
//! call drawn into a cleared 24x24 surface at (2,2,20,20); rows hold the painted pixel count
//! and premultiplied pixels at fixed samples; HexTk's fills use pixel-center coverage, equal
//! to Cairo's output for axis-aligned integer geometry.

use crate::gtk_k07_support::KEY_FIELDS;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_renderer::{CellPaint, CellRenderContext};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::css::CssProvider;
use hex_toolkit::geometry::{PixelDimensions, PixelRect};
use hex_toolkit::image::ImagePixels;
use hex_toolkit::legacy_style::{
    StyleFrameGap, StylePaintError, StyleRenderRequest, StyleSide, ThemingEngine,
    ThemingEngineClass, render_activity, render_arrow, render_background,
    render_background_get_clip, render_check, render_expander, render_extension, render_focus,
    render_frame, render_frame_gap, render_handle, render_icon, render_line, render_option,
    render_slider,
};
use hex_toolkit::settings::STYLE_PROVIDER_PRIORITY_USER;
use hex_toolkit::style_context::StyleContext;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::vector_cpu::render_vector_cpu;
use hex_toolkit::vector_render::{VectorCoverage, VectorScene};
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::widget_path::WidgetPathState;
use std::rc::Rc;
use std::sync::Arc;

const TABLE: &str = include_str!("probes/render.out");
const CSS: &str = "label.k07r { background-color: #ff0000; background-image: none; \
    border: 2px solid #00ff00; border-radius: 0; box-shadow: none; outline: none; \
    color: #0000ff; -gtk-icon-shadow: none; }\n\
    label.k07s { box-shadow: 3px 4px 0 1px #000000; }\n\
    label.k07i { box-shadow: inset 3px 4px 0 1px #000000; }\n";
const SIDE: u32 = 24;
const SAMPLES: [(u32, u32); 10] = [
    (12, 12),
    (2, 2),
    (3, 3),
    (4, 4),
    (21, 21),
    (22, 22),
    (0, 0),
    (12, 2),
    (2, 12),
    (12, 21),
];
const ICON_SIDE: u32 = 8;
const ICON_AT: i64 = 4;
const GREEN: RgbaPixel = RgbaPixel {
    red: 0,
    green: u8::MAX,
    blue: 0,
    alpha: u8::MAX,
};

/// Keeps every default engine handler.
struct Engine;

impl ThemingEngineClass for Engine {}

type Render = fn(&ThemingEngine, &StyleRenderRequest) -> Result<CellPaint, StylePaintError>;

struct Fixture {
    _scene: Scene,
    _placed: crate::sweep::Placed,
    label: Label,
    context: StyleContext,
    engine: ThemingEngine,
}

fn fixture() -> Fixture {
    let scene = Scene::open();
    let label = Label::new("k07");
    let owned = OwnedWidget::new(label.clone());
    let placed = scene.place(&owned, Phase::Mapped);
    let context = label.widget().get_style_context().unwrap();
    let provider = CssProvider::new();
    provider
        .load_from_data(CSS, STYLE_PROVIDER_PRIORITY_USER)
        .unwrap();
    context.add_css_provider(&provider, STYLE_PROVIDER_PRIORITY_USER);
    context.add_class("k07r").unwrap();
    let engine = ThemingEngine::new(None, &context, Rc::new(Engine)).unwrap();
    Fixture {
        _scene: scene,
        _placed: placed,
        label,
        context,
        engine,
    }
}

fn request(f: &Fixture, x: i64, y: i64, width: u32, height: u32) -> StyleRenderRequest {
    let context = CellRenderContext::for_widget(&f.label.widget()).unwrap();
    StyleRenderRequest::new(context, PixelRect::new(x, y, width, height).unwrap())
}

fn raster(paint: &CellPaint) -> CpuSurface {
    let scene = VectorScene::prepare_clipped_paints(
        PixelDimensions::new(SIDE, SIDE).unwrap(),
        RgbaPixel::TRANSPARENT,
        RgbProfile::Srgb,
        VectorCoverage::Center,
        &paint.clipped_fills,
    )
    .unwrap();
    render_vector_cpu(&scene).unwrap()
}

/// The probe's row: painted count, then premultiplied rrggbbaa at each sample.
fn report(surface: &CpuSurface) -> String {
    let mut count = 0;
    for y in 0..SIDE {
        for x in 0..SIDE {
            if surface.pixel(x, y).is_some_and(|p| p.alpha > 0) {
                count += 1;
            }
        }
    }
    let mut out = format!("count={count}");
    for (x, y) in SAMPLES {
        let p = surface.pixel(x, y).unwrap();
        let pre = |channel: u8| (u32::from(channel) * u32::from(p.alpha) + 127) / 255;
        out.push_str(&format!(
            " {x},{y}={:02x}{:02x}{:02x}{:02x}",
            pre(p.red),
            pre(p.green),
            pre(p.blue),
            p.alpha
        ));
    }
    out
}

fn painted(row: &str) -> bool {
    !row.starts_with("count=0 ")
}

fn draw(f: &Fixture, render: Render, request: &StyleRenderRequest) -> String {
    match render(&f.engine, request) {
        Ok(paint) => report(&raster(&paint)),
        Err(error) => format!("error {error:?}"),
    }
}

#[test]
fn solid_renders_match_gtk_pixels() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let f = fixture();
    let mut sweep = Sweep::new("render solids");
    let full = request(&f, 2, 2, 20, 20);
    let check = |sweep: &mut Sweep, key: &str, got: String| {
        sweep.check(key, "pixels", got, table.want(key).to_owned());
    };
    check(
        &mut sweep,
        "render_background|solid",
        draw(&f, render_background, &full),
    );
    check(
        &mut sweep,
        "render_frame|solid",
        draw(&f, render_frame, &full),
    );
    check(
        &mut sweep,
        "render_frame|smaller than borders",
        draw(&f, render_frame, &request(&f, 2, 2, 3, 3)),
    );
    for (key, side, start, end) in [
        ("render_frame_gap|top 6-14", StyleSide::Top, 6.0, 14.0),
        (
            "render_frame_gap|left whole side",
            StyleSide::Left,
            0.0,
            20.0,
        ),
    ] {
        let mut gap = full.clone();
        gap.gap = Some(StyleFrameGap { side, start, end });
        check(&mut sweep, key, draw(&f, render_frame_gap, &gap));
    }
    let mut extension = full.clone();
    extension.gap = Some(StyleFrameGap {
        side: StyleSide::Bottom,
        start: 0.0,
        end: 0.0,
    });
    check(
        &mut sweep,
        "render_extension|bottom",
        draw(&f, render_extension, &extension),
    );
    for (key, line) in [
        ("render_line|horizontal", [[2.0, 12.0], [22.0, 12.0]]),
        ("render_line|vertical", [[12.0, 2.0], [12.0, 22.0]]),
    ] {
        let mut request = full.clone();
        request.line = Some(line);
        check(&mut sweep, key, draw(&f, render_line, &request));
    }
    let pixels = Arc::new(ImagePixels::new(
        CpuSurface::new(PixelDimensions::new(ICON_SIDE, ICON_SIDE).unwrap(), GREEN).unwrap(),
        RgbProfile::Srgb,
    ));
    let mut icon = request(&f, ICON_AT, ICON_AT, ICON_SIDE, ICON_SIDE);
    icon.image = Some(pixels);
    check(
        &mut sweep,
        "render_icon|pixbuf at 4,4",
        draw(&f, render_icon, &icon),
    );
    check(
        &mut sweep,
        "render_focus|default",
        draw(&f, render_focus, &full),
    );
    f.context.save();
    f.context.set_state_flags(WidgetPathState::PRELIGHT);
    let hovered = draw(&f, render_background, &full);
    f.context.restore().unwrap();
    check(&mut sweep, "render_background|saved prelight", hovered);
    sweep.check(
        "render_background|state after restore",
        "probe",
        format!("0x{:x}", f.context.get_state().bits()),
        table
            .want("render_background|state after restore")
            .to_owned(),
    );
    sweep.finish();
}

#[test]
fn empty_geometry_paints_nothing_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let f = fixture();
    let mut sweep = Sweep::new("render empty geometry");
    for (key, render, width, height) in [
        (
            "render_background|zero width",
            render_background as Render,
            0,
            20,
        ),
        ("render_frame|zero size", render_frame as Render, 0, 0),
    ] {
        let got = draw(&f, render, &request(&f, 2, 2, width, height));
        sweep.check(key, "paints", painted(&got), painted(table.want(key)));
    }
    // A negative extent has no PixelRect (unsigned sizes); GTK paints nothing for it.
    sweep.check(
        "render_background|negative width",
        "gtk paints",
        painted(table.want("render_background|negative width")),
        false,
    );
    let clip = |x: f64, y: f64, w: f64, h: f64| {
        let r = render_background_get_clip(&f.context, x, y, w, h).unwrap();
        format!("{},{},{},{}", r.x, r.y, r.width, r.height)
    };
    sweep.check(
        "render_background_get_clip|no shadow",
        "probe",
        clip(2.0, 2.0, 20.0, 20.0),
        table
            .want("render_background_get_clip|no shadow")
            .to_owned(),
    );
    for (class, key) in [
        ("k07s", "render_background_get_clip|outer shadow"),
        ("k07i", "render_background_get_clip|inset shadow"),
    ] {
        f.context.add_class(class).unwrap();
        sweep.check(
            key,
            "probe",
            clip(2.5, 2.5, 19.2, 19.2),
            table.want(key).to_owned(),
        );
        f.context.remove_class(class);
    }
    sweep.finish();
}

#[test]
fn glyph_renders_paint_where_gtk_paints() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let f = fixture();
    let mut sweep = Sweep::new("render glyphs");
    let full = request(&f, 2, 2, 20, 20);
    let mut slider = full.clone();
    slider.horizontal = true;
    let cases: [(&str, Render, &StyleRenderRequest); 7] = [
        ("render_check|unchecked", render_check, &full),
        ("render_option|unchecked", render_option, &full),
        ("render_arrow|up", render_arrow, &full),
        ("render_expander|collapsed", render_expander, &full),
        ("render_handle|default", render_handle, &full),
        ("render_slider|horizontal", render_slider, &slider),
        ("render_activity|default", render_activity, &full),
    ];
    for (key, render, request) in cases {
        let got = draw(&f, render, request);
        sweep.check(key, "paints", painted(&got), painted(table.want(key)));
    }
    sweep.finish();
}
