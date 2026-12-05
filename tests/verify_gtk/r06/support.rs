//! Module: hex_toolkit.tests.verify_gtk.r06.support
//! Purpose: Share the gtk2-r06 paint reports, probe row comparisons and the k07r label fixture
//! of the style, theming, icon and painting sweeps.
//! Created: 2026-11-28
//! Architecture: The probes (V/probes/gtk2-r06/*.c) draw into cleared 24x24 ARGB surfaces and
//! print the painted pixel count plus premultiplied AARRGGBB samples at the centre (12,12) and
//! the top edge (12,2). HexTk paints are rasterized the same way with pixel-centre coverage
//! (equal to Cairo for axis-aligned integer fills). Labels carry the k07r user provider.

use crate::fixture::bind_text_services;
use crate::sweep::{Phase, Placed, Scene};
use hex_toolkit::cell_renderer::{CellPaint, CellRenderContext};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::css::CssProvider;
use hex_toolkit::geometry::{PixelDimensions, PixelRect};
use hex_toolkit::legacy_style::StyleRenderRequest;
use hex_toolkit::settings::STYLE_PROVIDER_PRIORITY_USER;
use hex_toolkit::style_context::StyleContext;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::vector_cpu::render_vector_cpu;
use hex_toolkit::vector_render::{VectorCoverage, VectorScene};
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;

/// The key fields of every gtk2-r06 probe row: member and step.
pub const KEY_FIELDS: usize = 2;
/// The cleared surface every paint row draws into.
pub const SIDE: u32 = 24;
/// The k07r user provider: red background, 2 px green border, blue colour, no radius or shadow.
pub const K07R_CSS: &str = "@define-color k07_color #abcdef;\n\
    label.k07r { background-color: #ff0000; background-image: none; \
    border: 2px solid #00ff00; border-radius: 0; box-shadow: none; outline: none; \
    color: #0000ff; -gtk-icon-shadow: none; }\n";
pub const K07R_CLASS: &str = "k07r";
const CENTER: (u32, u32) = (12, 12);
const EDGE: (u32, u32) = (12, 2);

/// "count=N center=AARRGGBB edge=AARRGGBB" of a paint; a refused paint draws nothing.
pub fn paint_report<E>(paint: &Result<CellPaint, E>) -> String {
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
    let pixel = |(x, y): (u32, u32)| {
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
        pixel(CENTER),
        pixel(EDGE)
    )
}

/// Whether a report row painted any pixel.
pub fn painted(row: &str) -> bool {
    !row.starts_with("count=0 ")
}

/// The value of one "name=value" field of a row, or "" when absent.
pub fn field<'a>(row: &'a str, name: &str) -> &'a str {
    row.split(' ')
        .find_map(|part| part.strip_prefix(name)?.strip_prefix('='))
        .unwrap_or("")
}

/// A k07r label in a lifecycle phase; its context and request are taken while it is live, as
/// the probes take the style before the transition. The toplevel is destroyed on drop.
pub struct Subject {
    pub label: Label,
    pub context: StyleContext,
    pub request: StyleRenderRequest,
    pub placed: Placed,
    _owned: OwnedWidget,
}

impl Subject {
    /// Places the label, takes its context and a (2,2,20,20) request, then applies the phase's
    /// transition (hide, destroy, or destroy of the owner toplevel).
    pub fn new(scene: &Scene, phase: Phase) -> Self {
        let label = Label::new("k07");
        let owned = OwnedWidget::new(label.clone());
        let placed = if phase == Phase::Unrealized {
            bind_text_services(&label.widget());
            scene.place(&owned, Phase::Unrealized)
        } else {
            scene.place(&owned, Phase::Mapped)
        };
        let context = label.widget().get_style_context().unwrap();
        let provider = CssProvider::new();
        provider
            .load_from_data(K07R_CSS, STYLE_PROVIDER_PRIORITY_USER)
            .unwrap();
        context.add_css_provider(&provider, STYLE_PROVIDER_PRIORITY_USER);
        context.add_class(K07R_CLASS).unwrap();
        let cell = CellRenderContext::for_widget(&label.widget()).unwrap();
        let request = StyleRenderRequest::new(cell, PixelRect::new(2, 2, 20, 20).unwrap());
        match phase {
            Phase::Hidden => label.widget().hide().unwrap(),
            Phase::Destroyed => label.widget().destroy(),
            Phase::OwnerDropped => placed.window().unwrap().widget().destroy(),
            _ => {}
        }
        Self {
            label,
            context,
            request,
            placed,
            _owned: owned,
        }
    }
}
