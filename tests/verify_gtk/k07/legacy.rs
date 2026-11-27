//! Module: hex_toolkit.tests.verify_gtk.k07.legacy
//! Purpose: Sweep the deprecated gtk_paint_* functions and GtkStyle members on a mapped label's
//! style against GTK 3.24: solid painters compare painted count and pixels, glyph painters
//! whether they paint, guarded sizes paint nothing; GtkStyle colour and icon-set lookups,
//! attach/detach without realize signals, and the no-op rc entry points.
//! Created: 2026-11-23
//! Architecture: probes/legacy.out (V/probes/gtk-k07/legacy.c): class k07r with a user provider
//! (red background, 2 px green border, blue color) and @define-color k07_color; each painter
//! draws into a cleared 24x24 surface at (2,2,20,20). Pixels print as premultiplied AARRGGBB.

use crate::gtk_k07_support::KEY_FIELDS;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::cell_renderer::{CellPaint, CellRenderContext};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::css::CssProvider;
use hex_toolkit::frame::FrameShadowType;
use hex_toolkit::geometry::{GdkRectangle, PixelDimensions, PixelRect};
use hex_toolkit::legacy_style::{
    LegacyExpanderStyle, LegacyStyle, StyleFrameGap, StylePaintError, StyleRenderRequest,
    StyleSide, paint_arrow, paint_box, paint_box_gap, paint_check, paint_diamond, paint_expander,
    paint_extension, paint_flat_box, paint_focus, paint_handle, paint_hline, paint_option,
    paint_resize_grip, paint_shadow, paint_shadow_gap, paint_slider, paint_spinner, paint_tab,
    paint_vline, rc_add_default_file, rc_get_default_files, rc_get_style, rc_parse_string,
    rc_reparse_all,
};
use hex_toolkit::misc::ArrowType;
use hex_toolkit::settings::STYLE_PROVIDER_PRIORITY_USER;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::vector_cpu::render_vector_cpu;
use hex_toolkit::vector_render::{VectorCoverage, VectorScene};
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/legacy.out");
const CSS: &str = "@define-color k07_color #abcdef;\n\
    label.k07r { background-color: #ff0000; background-image: none; \
    border: 2px solid #00ff00; border-radius: 0; box-shadow: none; outline: none; \
    color: #0000ff; -gtk-icon-shadow: none; }\n";
const SIDE: u32 = 24;
const SPINNER_STEP: u32 = 3;
/// gtk_paint_box_gap's gap_x and gap_width (the gap spans gap_x..gap_x + gap_width).
const GAP_X: f64 = 6.0;
const GAP_WIDTH: f64 = 8.0;

type Painter = fn(&LegacyStyle, &StyleRenderRequest) -> Result<CellPaint, StylePaintError>;

struct Fixture {
    _scene: Scene,
    _placed: crate::sweep::Placed,
    label: Label,
    style: LegacyStyle,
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
    let style = rc_get_style(&label.widget()).unwrap();
    Fixture {
        _scene: scene,
        _placed: placed,
        label,
        style,
    }
}

fn request(f: &Fixture, width: u32, height: u32) -> StyleRenderRequest {
    let context = CellRenderContext::for_widget(&f.label.widget()).unwrap();
    let mut request =
        StyleRenderRequest::new(context, PixelRect::new(2, 2, width, height).unwrap());
    request.shadow = FrameShadowType::In;
    request
}

/// The probe's row: painted count, the pixel at (12,12) and at (12,2), premultiplied AARRGGBB.
fn report(paint: Result<CellPaint, StylePaintError>) -> String {
    let Ok(paint) = paint else {
        return "count=0 center=00000000 edge=00000000".to_owned();
    };
    let scene = VectorScene::prepare_clipped_paints(
        PixelDimensions::new(SIDE, SIDE).unwrap(),
        RgbaPixel::TRANSPARENT,
        RgbProfile::Srgb,
        VectorCoverage::Center,
        &paint.clipped_fills,
    )
    .unwrap();
    let surface: CpuSurface = render_vector_cpu(&scene).unwrap();
    let mut count = 0;
    for y in 0..SIDE {
        for x in 0..SIDE {
            if surface.pixel(x, y).is_some_and(|p| p.alpha > 0) {
                count += 1;
            }
        }
    }
    let pixel = |x: u32, y: u32| {
        let p = surface.pixel(x, y).unwrap();
        let pre = |channel: u8| (u32::from(channel) * u32::from(p.alpha) + 127) / 255;
        format!(
            "{:02x}{:02x}{:02x}{:02x}",
            p.alpha,
            pre(p.red),
            pre(p.green),
            pre(p.blue)
        )
    };
    format!(
        "count={count} center={} edge={}",
        pixel(12, 12),
        pixel(12, 2)
    )
}

fn painted(row: &str) -> bool {
    !row.starts_with("count=0 ")
}

#[test]
fn solid_painters_match_gtk_pixels() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let f = fixture();
    let mut sweep = Sweep::new("paint solids");
    let full = request(&f, 20, 20);
    let gap = |side: StyleSide, start: f64, end: f64| {
        let mut request = full.clone();
        request.gap = Some(StyleFrameGap { side, start, end });
        request
    };
    let mut hline = full.clone();
    hline.line = Some([[2.0, 12.0], [22.0, 12.0]]);
    let mut vline = full.clone();
    vline.line = Some([[12.0, 2.0], [12.0, 22.0]]);
    let mut slider = full.clone();
    slider.horizontal = true;
    let cases: [(&str, Painter, StyleRenderRequest); 9] = [
        ("paint_flat_box|solid", paint_flat_box, full.clone()),
        ("paint_box|solid", paint_box, full.clone()),
        ("paint_shadow|solid", paint_shadow, full.clone()),
        (
            "paint_box_gap|top",
            paint_box_gap,
            gap(StyleSide::Top, GAP_X, GAP_X + GAP_WIDTH),
        ),
        (
            "paint_shadow_gap|top",
            paint_shadow_gap,
            gap(StyleSide::Top, GAP_X, GAP_X + GAP_WIDTH),
        ),
        (
            "paint_extension|bottom",
            paint_extension,
            gap(StyleSide::Bottom, 0.0, 0.0),
        ),
        ("paint_hline|row 12", paint_hline, hline),
        ("paint_vline|column 12", paint_vline, vline),
        ("paint_slider|horizontal", paint_slider, slider),
    ];
    for (key, paint, request) in cases {
        sweep.check(
            key,
            "pixels",
            report(paint(&f.style, &request)),
            table.want(key).to_owned(),
        );
    }
    sweep.finish();
}

#[test]
fn glyph_painters_paint_where_gtk_paints() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let f = fixture();
    let mut sweep = Sweep::new("paint glyphs");
    let full = request(&f, 20, 20);
    let mut arrow = full.clone();
    arrow.arrow = ArrowType::Down;
    arrow.filled = true;
    let mut expander = full.clone();
    expander.expander_style = LegacyExpanderStyle::Expanded;
    let mut handle = full.clone();
    handle.horizontal = true;
    let mut spinner = full.clone();
    spinner.frame = SPINNER_STEP;
    let cases: [(&str, Painter, StyleRenderRequest); 10] = [
        ("paint_check|in", paint_check, full.clone()),
        ("paint_option|in", paint_option, full.clone()),
        ("paint_arrow|down", paint_arrow, arrow),
        ("paint_diamond|in", paint_diamond, full.clone()),
        ("paint_expander|expanded", paint_expander, expander),
        ("paint_focus|default", paint_focus, full.clone()),
        ("paint_handle|horizontal", paint_handle, handle),
        ("paint_tab|in", paint_tab, full.clone()),
        ("paint_spinner|step 3", paint_spinner, spinner),
        (
            "paint_resize_grip|south east",
            paint_resize_grip,
            full.clone(),
        ),
    ];
    for (key, paint, request) in cases {
        let got = report(paint(&f.style, &request));
        sweep.check(key, "paints", painted(&got), painted(table.want(key)));
    }
    sweep.finish();
}

#[test]
fn guarded_sizes_paint_nothing_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let f = fixture();
    let mut sweep = Sweep::new("paint guarded sizes");
    let zero = request(&f, 0, 20);
    sweep.check(
        "paint_box|zero width",
        "pixels",
        report(paint_box(&f.style, &zero)),
        table.want("paint_box|zero width").to_owned(),
    );
    let negative = |width: i32, height: i32| {
        let mut request = request(&f, 20, 20);
        request.legacy_bounds = Some(GdkRectangle {
            x: 2,
            y: 2,
            width,
            height,
        });
        request
    };
    for (key, paint, request) in [
        (
            "paint_box|negative width",
            paint_box as Painter,
            negative(-1, 20),
        ),
        (
            "paint_flat_box|negative height",
            paint_flat_box as Painter,
            negative(20, -1),
        ),
        (
            "paint_focus|negative width",
            paint_focus as Painter,
            negative(-1, 20),
        ),
    ] {
        let got = report(paint(&f.style, &request));
        sweep.check(key, "paints", painted(&got), painted(table.want(key)));
    }
    sweep.finish();
}

#[test]
fn style_lookups_attach_and_rc_entry_points_follow_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let f = fixture();
    let mut sweep = Sweep::new("GtkStyle members");
    let style = &f.style;
    sweep.check(
        "style_has_context",
        "widget",
        style.has_context().to_string(),
        table.want("style_has_context|widget").to_owned(),
    );
    let color = style.lookup_color("k07_color").unwrap();
    let sixteen = |value: f64| (value * f64::from(u16::MAX)).round() as u16;
    let got = color.map_or("false".to_owned(), |color| {
        let [r, g, b] = color.channels().map(sixteen);
        format!("true {r},{g},{b}")
    });
    sweep.check(
        "style_lookup_color",
        "widget defined",
        got,
        table.want("style_lookup_color|widget defined").to_owned(),
    );
    sweep.check(
        "style_lookup_color",
        "widget missing",
        style.lookup_color("k07_missing").unwrap().is_some(),
        table.want("style_lookup_color|widget missing") == "true",
    );
    sweep.check(
        "style_lookup_icon_set",
        "widget missing",
        style.lookup_icon_set("k07-missing").unwrap().is_some(),
        table.want("style_lookup_icon_set|widget missing") == "set",
    );
    let fresh = LegacyStyle::new();
    let copy = fresh.copy().unwrap();
    sweep.check(
        "style_copy",
        "distinct",
        copy.shares_style_with(&fresh),
        false,
    );
    let realized = Rc::new(Cell::new(0));
    let unrealized = Rc::new(Cell::new(0));
    let (r, u) = (realized.clone(), unrealized.clone());
    fresh.connect_realize(move |_| r.set(r.get() + 1));
    fresh.connect_unrealize(move |_| u.set(u.get() + 1));
    let window = f._placed.window().unwrap().widget().get_window().unwrap();
    let attached = fresh.attach(&window);
    let again = attached.attach(&window);
    sweep.check(
        "style_attach",
        "same",
        again.shares_style_with(&fresh),
        true,
    );
    sweep.check(
        "style_attach",
        "realize",
        format!("realize={}", realized.get()),
        table
            .want("style_attach|second")
            .split(' ')
            .nth(1)
            .unwrap()
            .to_owned(),
    );
    again.detach();
    attached.detach();
    sweep.check(
        "style_detach",
        "unrealize",
        format!("unrealize={}", unrealized.get()),
        table.want("style_detach|second").to_owned(),
    );
    sweep.check(
        "rc_reparse_all",
        "call",
        rc_reparse_all().to_string(),
        table.want("rc_reparse_all|call").to_owned(),
    );
    let empty = |files: Option<Vec<std::path::PathBuf>>| files.is_none_or(|files| files.is_empty());
    sweep.check(
        "rc_get_default_files",
        "initial",
        empty(rc_get_default_files()),
        table.want("rc_get_default_files|initial") == "empty",
    );
    rc_add_default_file(Path::new("/k07/rc"));
    sweep.check(
        "rc_add_default_file",
        "after",
        empty(rc_get_default_files()),
        table.want("rc_add_default_file|after").starts_with("0 "),
    );
    rc_parse_string("style \"k07\" { fg[NORMAL] = \"#ff0000\" }");
    sweep.check(
        "rc_get_style",
        "label",
        rc_get_style(&f.label.widget()).is_ok(),
        table.want("rc_get_style|label") == "style",
    );
    sweep.finish();
}

#[test]
#[ignore = "question: gtk_style_new() creates its own style context (gtk_style_has_context is TRUE, probe row style_has_context|new); HexTk's LegacyStyle::new() keeps gtk_style_init's context-less palette"]
fn new_style_owns_a_context_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("GtkStyle new");
    sweep.check(
        "style_has_context",
        "new",
        LegacyStyle::new().has_context().to_string(),
        table.want("style_has_context|new").to_owned(),
    );
    sweep.finish();
}
