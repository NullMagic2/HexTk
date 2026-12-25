//! Module: hex_toolkit::css_paint
//! Purpose: Unified CSS box, border, rounded-corner, focus-outline, gadget-inset,
//! icon, and URL-image painting shared by all HexTk widgets.

#![deny(unsafe_code)]

use crate::cell_renderer::CellPaint;
use crate::color::{ProfiledColor, RgbProfile};
use crate::css::{CssBorderRadii, CssBorderStyle, CssComputedStyle, CssIconSource, CssImageSource, CssInsets};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::{GdkRectangle, GeometryError, LogicalRect, PixelDimensions, PixelRect};
use crate::image::ImagePixels;
use crate::surface::{AlphaBlurAxes, AlphaBlurKernel, AlphaMask, RgbaPixel};
use crate::vector_path::{
    FlattenOptions, FlattenedPath, PathBuilder, PathCommand, PathFillRule, PathPoint, PathSnapshot,
};
use crate::vector_render::{
    VectorClipRect, VectorClippedPaintFill, VectorCoverage, VectorFill, VectorImageExtend,
    VectorImageFilter, VectorImageInterpolation, VectorImagePaint, VectorPaint, VectorPaintFill,
    VectorScene,
};
use crate::vector_stroke::{StrokeCap, StrokeGeometry, StrokeJoin, StrokeOptions};
use crate::vector_transform::VectorTransform;
use crate::widget_paint::WidgetPaintPadding;
use std::fmt;
use std::path::Path;
use std::sync::Arc;

const BOX_SIDES: usize = 4;
const QUARTER_ARC_KAPPA: f64 = 0.552_284_749_830_793_6;
const CAIRO_TOLERANCE: f64 = 0.1;
const CHECK_MARK_UNITS: f64 = 7.0;
const CHECK_MARK_PATH: [[f64; 2]; 8] = [
    [1.0, 3.0], [0.0, 4.0], [2.0, 6.0], [7.0, 1.0],
    [6.0, 0.0], [2.0, 4.0], [1.0, 3.0], [1.0, 3.0],
];

fn src_err(err: impl fmt::Display) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Style, ErrorKind::InvalidArgument, format!("style paint: source: {:?}", err.to_string()))
}
fn geo_err() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Style, ErrorKind::InvalidGeometry, "style paint: invalid geometry")
}
fn arg_err(tag: &str, err: impl fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Style, ErrorKind::InvalidArgument, format!("style paint: {tag}: {err:?}"))
}
fn path_err(err: impl fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Style, ErrorKind::Io, format!("style paint: path: {err:?}"))
}
fn img_err(tag: &str, err: impl fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Style, ErrorKind::Render, format!("style paint: {tag}: {err:?}"))
}

// ============================================================================
// CSS Gadget Box Model & Clipping
// ============================================================================

/// CSS gadget extents: positive subpixel border widths round up to 1px, others down,
/// then add padding and signed margin.
pub(crate) fn css_gadget_insets(style: CssComputedStyle) -> Result<CssInsets, ToolkitError> {
    let edge = |margin: i32, padding: u32, width: f64, border: CssBorderStyle| {
        if !width.is_finite() || width < 0.0 || width > f64::from(i32::MAX) {
            return Err(geo_err());
        }
        let w = if matches!(border, CssBorderStyle::None | CssBorderStyle::Hidden) {
            0
        } else if width < 1.0 {
            width.ceil() as u32
        } else {
            width.floor() as u32
        };
        i32::try_from(i64::from(margin) + i64::from(padding) + i64::from(w)).map_err(|_| geo_err())
    };
    Ok(CssInsets {
        left: edge(style.margin.left, style.padding.left, style.border_widths.left, style.border_styles.left)?,
        top: edge(style.margin.top, style.padding.top, style.border_widths.top, style.border_styles.top)?,
        right: edge(style.margin.right, style.padding.right, style.border_widths.right, style.border_styles.right)?,
        bottom: edge(style.margin.bottom, style.padding.bottom, style.border_widths.bottom, style.border_styles.bottom)?,
    })
}

pub(crate) fn css_gadget_content(
    style: CssComputedStyle,
    allocation: GdkRectangle,
) -> Result<GdkRectangle, ToolkitError> {
    let insets = css_gadget_insets(style)?;
    let conv = |v: i64| i32::try_from(v).map_err(|_| geo_err());
    Ok(GdkRectangle {
        x: conv(i64::from(allocation.x) + i64::from(insets.left))?,
        y: conv(i64::from(allocation.y) + i64::from(insets.top))?,
        width: conv((i64::from(allocation.width) - i64::from(insets.left) - i64::from(insets.right)).max(0))?,
        height: conv((i64::from(allocation.height) - i64::from(insets.top) - i64::from(insets.bottom)).max(0))?,
    })
}

fn css_outward_clip(bounds: LogicalRect) -> Result<GdkRectangle, ToolkitError> {
    let vals = [bounds.x.floor(), bounds.y.floor(), (bounds.x + bounds.width).ceil(), (bounds.y + bounds.height).ceil()];
    let stored = [vals[0], vals[1], vals[2] - vals[0], vals[3] - vals[1]];
    if vals.iter().any(|v| !v.is_finite())
        || stored.iter().any(|v| *v < f64::from(i32::MIN) || *v > f64::from(i32::MAX))
        || stored[2] < 0.0 || stored[3] < 0.0
    {
        return Err(geo_err());
    }
    Ok(GdkRectangle { x: stored[0] as i32, y: stored[1] as i32, width: stored[2] as i32, height: stored[3] as i32 })
}

pub(crate) fn css_icon_clip(style: CssComputedStyle, content: GdkRectangle) -> Result<GdkRectangle, ToolkitError> {
    if content.width < 0 || content.height < 0 {
        return Err(geo_err());
    }
    let Some(matrix) = style.icon_transform.matrix() else {
        return Ok(content);
    };
    let matrix = matrix
        .then(
            VectorTransform::translation(
                f64::from(content.x) + f64::from(content.width) / 2.0,
                f64::from(content.y) + f64::from(content.height) / 2.0,
            )
            .map_err(|e| arg_err("transform", e))?,
        )
        .map_err(|e| arg_err("transform", e))?;
    let axis = |size: i32| {
        let half = (i64::from(size) + 1) / 2;
        (-half as f64, half as f64)
    };
    let ((left, right), (top, bottom)) = (axis(content.width), axis(content.height));
    let (mut min, mut max) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for [x, y] in [[left, top], [right, top], [right, bottom], [left, bottom]] {
        let pt = matrix.apply(PathPoint::new(x, y).map_err(path_err)?).map_err(|e| arg_err("transform", e))?;
        min = [min[0].min(pt.x()), min[1].min(pt.y())];
        max = [max[0].max(pt.x()), max[1].max(pt.y())];
    }
    let mut clip = css_outward_clip(LogicalRect { x: min[0], y: min[1], width: max[0] - min[0], height: max[1] - min[1] })?;
    let shadow = style.icon_shadows.extents().map_err(src_err)?;
    clip.x = clip.x.checked_sub(shadow.left).ok_or_else(geo_err)?;
    clip.y = clip.y.checked_sub(shadow.top).ok_or_else(geo_err)?;
    clip.width = clip.width.checked_add(shadow.left).and_then(|v| v.checked_add(shadow.right)).ok_or_else(geo_err)?;
    clip.height = clip.height.checked_add(shadow.top).and_then(|v| v.checked_add(shadow.bottom)).ok_or_else(geo_err)?;
    Ok(clip)
}

pub(crate) fn css_gadget_clip(
    style: CssComputedStyle,
    allocation: GdkRectangle,
    content: Option<GdkRectangle>,
) -> Result<GdkRectangle, ToolkitError> {
    let shadow = style.box_shadows.extents().map_err(src_err)?;
    let frame = LogicalRect {
        x: f64::from(allocation.x) + f64::from(style.margin.left),
        y: f64::from(allocation.y) + f64::from(style.margin.top),
        width: f64::from(allocation.width) - f64::from(style.margin.left) - f64::from(style.margin.right),
        height: f64::from(allocation.height) - f64::from(style.margin.top) - f64::from(style.margin.bottom),
    };
    let mut clip = css_outward_clip(LogicalRect {
        x: frame.x - f64::from(shadow.left),
        y: frame.y - f64::from(shadow.top),
        width: (frame.width + f64::from(shadow.left) + f64::from(shadow.right)).max(0.0),
        height: (frame.height + f64::from(shadow.top) + f64::from(shadow.bottom)).max(0.0),
    })?;
    if let Some(content) = content.filter(|c| c.width > 0 && c.height > 0) {
        clip = clip.union(&content).map_err(src_err)?;
    }
    let outline = style.outline;
    if outline.width > 0.0 {
        let axis = |start: f64, extent: f64| {
            if extent <= -2.0 * outline.offset {
                (start + extent / 2.0 - outline.width, 2.0 * outline.width)
            } else {
                (start - outline.offset - outline.width, extent + 2.0 * (outline.offset + outline.width))
            }
        };
        let ((x, width), (y, height)) = (axis(frame.x, frame.width), axis(frame.y, frame.height));
        clip = clip.union(&css_outward_clip(LogicalRect { x, y, width, height })?).map_err(src_err)?;
    }
    Ok(clip)
}

// ============================================================================
// Unified CSS Box / Rounded-Rect / Border / Focus Outline Painter
// ============================================================================

pub(crate) struct CssGadget {
    pub(crate) style: CssComputedStyle,
    #[allow(dead_code)]
    pub(crate) insets: WidgetPaintPadding,
    pub(crate) signed: CssInsets,
}

impl CssGadget {
    pub fn new(style: CssComputedStyle) -> Result<Self, ToolkitError> {
        let signed = css_gadget_insets(style.clone())?;
        let side = |v: i32| v.max(0).unsigned_abs();
        Ok(Self {
            style,
            insets: WidgetPaintPadding {
                left: side(signed.left),
                top: side(signed.top),
                right: side(signed.right),
                bottom: side(signed.bottom),
            },
            signed,
        })
    }

    pub(crate) fn content(&self, margin_box: PixelRect) -> Result<PixelRect, ToolkitError> {
        self.signed.inner_box(margin_box)
    }

    pub(crate) fn border_widths(&self) -> [u32; BOX_SIDES] {
        let s = &self.style;
        let side = |inset: i32, margin: i32, pad: u32| {
            (i64::from(inset) - i64::from(margin) - i64::from(pad)).clamp(0, i64::from(u32::MAX)) as u32
        };
        [
            side(self.signed.top, s.margin.top, s.padding.top),
            side(self.signed.right, s.margin.right, s.padding.right),
            side(self.signed.bottom, s.margin.bottom, s.padding.bottom),
            side(self.signed.left, s.margin.left, s.padding.left),
        ]
    }
}

#[derive(Clone, Copy)]
struct RoundedBox {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    radii: [[f64; 2]; BOX_SIDES],
}

impl RoundedBox {
    fn new(rect: PixelRect, radii: CssBorderRadii) -> Self {
        let (width, height) = (f64::from(rect.width()), f64::from(rect.height()));
        let corner = |r: crate::css::CssCornerRadius| [r.x.resolve(width).max(0.0), r.y.resolve(height).max(0.0)];
        let mut corners = [corner(radii.top_left), corner(radii.top_right), corner(radii.bottom_right), corner(radii.bottom_left)];
        let mut factor: f64 = 1.0;
        for (sum, ext) in [
            (corners[0][0] + corners[1][0], width),
            (corners[3][0] + corners[2][0], width),
            (corners[0][1] + corners[3][1], height),
            (corners[1][1] + corners[2][1], height),
        ] {
            if sum > ext {
                factor = factor.min(ext / sum);
            }
        }
        for c in &mut corners {
            c[0] *= factor;
            c[1] *= factor;
        }
        Self { x: rect.x() as f64, y: rect.y() as f64, width, height, radii: corners }
    }

    fn circle(x: f64, y: f64, diameter: f64) -> Self {
        let r = diameter / 2.0;
        Self { x, y, width: diameter, height: diameter, radii: [[r, r]; BOX_SIDES] }
    }

    fn inset(self, [top, right, bottom, left]: [u32; BOX_SIDES]) -> Self {
        let [t, r, b, l] = [top, right, bottom, left].map(f64::from);
        let shrink = |[x, y]: [f64; 2], h: f64, v: f64| [(x - h).max(0.0), (y - v).max(0.0)];
        Self {
            x: self.x + l,
            y: self.y + t,
            width: (self.width - l - r).max(0.0),
            height: (self.height - t - b).max(0.0),
            radii: [
                shrink(self.radii[0], l, t),
                shrink(self.radii[1], r, t),
                shrink(self.radii[2], r, b),
                shrink(self.radii[3], l, b),
            ],
        }
    }

    fn is_right_angled(self) -> bool {
        self.radii.iter().all(|[rx, ry]| *rx == 0.0 && *ry == 0.0)
    }

    fn append(self, path: &mut Vec<(f64, f64, PathCorner)>) {
        let (l, t, r, b) = (self.x, self.y, self.x + self.width, self.y + self.height);
        let [tl, tr, br, bl] = self.radii;
        path.extend_from_slice(&[
            (l + tl[0], t, PathCorner::Start),
            (r - tr[0], t, PathCorner::Line),
            (r, t + tr[1], PathCorner::Arc(r, t)),
            (r, b - br[1], PathCorner::Line),
            (r - br[0], b, PathCorner::Arc(r, b)),
            (l + bl[0], b, PathCorner::Line),
            (l, b - bl[1], PathCorner::Arc(l, b)),
            (l, t + tl[1], PathCorner::Line),
            (l + tl[0], t, PathCorner::Arc(l, t)),
        ]);
    }
}

#[derive(Clone, Copy)]
enum PathCorner {
    Start,
    Line,
    Arc(f64, f64),
}

fn contour_to_commands(contour: &[(f64, f64, PathCorner)]) -> Result<Vec<PathCommand>, ToolkitError> {
    let pt = |x: f64, y: f64| PathPoint::new(x, y).map_err(path_err);
    let mut cmds = Vec::with_capacity(contour.len() + 2);
    let mut prev = (0.0, 0.0);
    for &(x, y, corner) in contour {
        let cmd = match corner {
            PathCorner::Start => {
                if !cmds.is_empty() {
                    cmds.push(PathCommand::Close);
                }
                PathCommand::Move(pt(x, y)?)
            }
            PathCorner::Line => PathCommand::Line(pt(x, y)?),
            PathCorner::Arc(cx, cy) => PathCommand::Cubic {
                control_one: pt(prev.0 + (cx - prev.0) * QUARTER_ARC_KAPPA, prev.1 + (cy - prev.1) * QUARTER_ARC_KAPPA)?,
                control_two: pt(x + (cx - x) * QUARTER_ARC_KAPPA, y + (cy - y) * QUARTER_ARC_KAPPA)?,
                end: pt(x, y)?,
            },
        };
        cmds.push(cmd);
        prev = (x, y);
    }
    cmds.push(PathCommand::Close);
    Ok(cmds)
}

pub(crate) struct CssBoxPainter {
    clip: VectorClipRect,
    flatten: FlattenOptions,
    fills: Vec<VectorClippedPaintFill>,
}

impl CssBoxPainter {
    pub fn new(clip: PixelRect, flatten: FlattenOptions) -> Result<Self, ToolkitError> {
        Ok(Self { clip: VectorClipRect::from_rect(clip).map_err(|e| arg_err("vector", e))?, flatten, fills: Vec::new() })
    }

    pub(crate) fn with_clip_rect(clip: VectorClipRect, flatten: FlattenOptions) -> Self {
        Self { clip, flatten, fills: Vec::new() }
    }

    pub(crate) fn extend(&mut self, fills: Vec<VectorClippedPaintFill>) {
        self.fills.extend(fills);
    }

    pub(crate) fn into_fills(self) -> Vec<VectorClippedPaintFill> {
        self.fills
    }

    pub(crate) fn finish(self, context: &crate::widget::WidgetDrawContext) -> Result<(), ToolkitError> {
        context.paint_vector_paints(&self.fills).map_err(src_err)
    }

    fn push(&mut self, contour: &[(f64, f64, PathCorner)], paint: VectorPaint, rule: PathFillRule) -> Result<(), ToolkitError> {
        let mut builder = PathBuilder::new();
        for cmd in contour_to_commands(contour)? {
            builder.push(cmd).map_err(path_err)?;
        }
        let path = builder.snapshot().flatten(self.flatten).map_err(path_err)?;
        self.fills.push(VectorPaintFill { path: Arc::new(path), paint, rule }.with_clip(self.clip));
        Ok(())
    }

    fn rectangle(x: f64, y: f64, w: f64, h: f64) -> Vec<(f64, f64, PathCorner)> {
        vec![
            (x, y, PathCorner::Start),
            (x + w, y, PathCorner::Line),
            (x + w, y + h, PathCorner::Line),
            (x, y + h, PathCorner::Line),
        ]
    }

    pub(crate) fn gadget(&mut self, gadget: &CssGadget, margin_box: PixelRect) -> Result<(), ToolkitError> {
        let border_box = gadget.style.margin.inner_box(margin_box)?;
        self.paint_box(&gadget.style, border_box, gadget.border_widths())
    }

    pub(crate) fn rounded_fills(
        style: &CssComputedStyle,
        bounds: PixelRect,
        clip: PixelRect,
        border: u32,
    ) -> Result<Vec<VectorClippedPaintFill>, ToolkitError> {
        let mut painter = Self::new(clip, FlattenOptions::default())?;
        let border = border.min(bounds.width() / 2).min(bounds.height() / 2);
        painter.paint_box(style, bounds, [border; BOX_SIDES])?;
        Ok(painter.fills)
    }

    pub(crate) fn paint_box(
        &mut self,
        style: &CssComputedStyle,
        border_box: PixelRect,
        widths: [u32; BOX_SIDES],
    ) -> Result<(), ToolkitError> {
        if border_box.is_empty() {
            return Ok(());
        }
        let effects = crate::effects::current_effect_settings();
        let radii = if effects.effective_corners().enabled { style.border_radii } else { CssBorderRadii::default() };
        let gradients_fx = effects.effective_gradients();
        let outer = RoundedBox::new(border_box, radii);
        let mut contour = Vec::new();
        outer.append(&mut contour);
        if style.background.to_pixel().alpha != 0 {
            self.push(&contour, VectorPaint::Solid(style.background), PathFillRule::NonZero)?;
        }
        let area = LogicalRect {
            x: border_box.x() as f64,
            y: border_box.y() as f64,
            width: f64::from(border_box.width()),
            height: f64::from(border_box.height()),
        };
        for ink in style.background_image_layers(area).map_err(|e| arg_err("gradient", e))? {
            let layer_clip = crate::css_image::css_ink_clip(&ink).map_err(src_err)?;
            let clip = self.clip;
            self.clip = clip.intersection(layer_clip);
            let pushed = self.push(&contour, gradients_fx.resolve_vector_paint(&ink.paint), PathFillRule::NonZero);
            self.clip = clip;
            pushed?;
        }
        self.paint_border(style, outer, contour, widths)
    }

    fn paint_border(
        &mut self,
        style: &CssComputedStyle,
        outer: RoundedBox,
        mut contour: Vec<(f64, f64, PathCorner)>,
        widths: [u32; BOX_SIDES],
    ) -> Result<(), ToolkitError> {
        if widths.iter().all(|w| *w == 0) {
            return Ok(());
        }
        let inner = outer.inset(widths);
        if !outer.is_right_angled() {
            inner.append(&mut contour);
            let side = widths.iter().position(|w| *w > 0).unwrap_or(0);
            return self.push(&contour, VectorPaint::Solid(style.border_colors()[side]), PathFillRule::EvenOdd);
        }
        let oc = [(outer.x, outer.y), (outer.x + outer.width, outer.y), (outer.x + outer.width, outer.y + outer.height), (outer.x, outer.y + outer.height)];
        let ic = [(inner.x, inner.y), (inner.x + inner.width, inner.y), (inner.x + inner.width, inner.y + inner.height), (inner.x, inner.y + inner.height)];
        for (side, color) in style.border_colors().into_iter().enumerate() {
            if widths[side] == 0 {
                continue;
            }
            let next = (side + 1) % BOX_SIDES;
            let quad = [
                (oc[side].0, oc[side].1, PathCorner::Start),
                (oc[next].0, oc[next].1, PathCorner::Line),
                (ic[next].0, ic[next].1, PathCorner::Line),
                (ic[side].0, ic[side].1, PathCorner::Line),
            ];
            self.push(&quad, VectorPaint::Solid(color), PathFillRule::NonZero)?;
        }
        Ok(())
    }

    pub(crate) fn paint_outline(&mut self, style: &CssComputedStyle, border_box: PixelRect) -> Result<(), ToolkitError> {
        let o = style.outline;
        if matches!(o.style, CssBorderStyle::None | CssBorderStyle::Hidden)
            || !o.width.is_finite() || o.width <= 0.0 || border_box.is_empty()
        {
            return Ok(());
        }
        let grow = |d: f64| (
            border_box.x() as f64 - d,
            border_box.y() as f64 - d,
            f64::from(border_box.width()) + 2.0 * d,
            f64::from(border_box.height()) + 2.0 * d,
        );
        let (x, y, w, h) = grow(o.offset + o.width);
        let mut contour = Self::rectangle(x, y, w, h);
        let (x, y, w, h) = grow(o.offset);
        if w > 0.0 && h > 0.0 {
            contour.extend(Self::rectangle(x, y, w, h));
        }
        self.push(&contour, VectorPaint::Solid(o.color), PathFillRule::EvenOdd)
    }

    pub(crate) fn outline(&mut self, gadget: &CssGadget, margin_box: PixelRect) -> Result<(), ToolkitError> {
        self.paint_outline(&gadget.style, gadget.style.margin.inner_box(margin_box)?)
    }
}

pub(crate) fn border_strip_rects(bounds: PixelRect, border_width: u32) -> Result<[Option<PixelRect>; 4], GeometryError> {
    let border = border_width.min(bounds.width() / 2).min(bounds.height() / 2);
    if border == 0 {
        return Ok([None; 4]);
    }
    let edge = i64::from(border);
    let (inner_y, inner_h) = (bounds.y() + edge, bounds.height() - border * 2);
    let make = |x: i64, y: i64, w: u32, h: u32| {
        if w == 0 || h == 0 { Ok(None) } else { PixelRect::new(x, y, w, h).map(Some) }
    };
    Ok([
        make(bounds.x(), bounds.y(), bounds.width(), border)?,
        make(bounds.x(), bounds.bottom() - edge, bounds.width(), border)?,
        make(bounds.x(), inner_y, border, inner_h)?,
        make(bounds.right() - edge, inner_y, border, inner_h)?,
    ])
}

pub(crate) fn paint_css_box(
    style: &CssComputedStyle,
    context: &crate::widget::WidgetDrawContext,
    bounds: PixelRect,
) -> Result<(), ToolkitError> {
    let widths = style.border_widths.sides();
    let border_visible = widths.iter().zip(style.border_colors()).any(|(w, c)| *w > 0.0 && c.alpha() > 0.0);
    if bounds.is_empty()
        || bounds.intersection(context.clip).is_none()
        || (style.background.alpha() <= 0.0 && style.background_image.is_none() && !border_visible)
    {
        return Ok(());
    }
    if style.check_uniform_border_paint().as_ref().is_err_and(|e| e.has_tag("css: asymmetric border requires side paint")) {
        let mut painter = CssBoxPainter::new(context.clip, FlattenOptions::default())?;
        painter.paint_box(style, bounds, widths.map(|w| w.round() as u32))?;
        return painter.finish(context);
    }
    style.check_uniform_border_paint().map_err(src_err)?;
    let effects = crate::effects::current_effect_settings();
    let corners_enabled = effects.effective_corners().enabled;
    let gradients_fx = effects.effective_gradients();
    if corners_enabled && !style.border_radii.is_right_angled() {
        if gradients_fx.needs_gradient_pass() && context.paint_rounded_css_box(bounds, style).map_err(src_err)? {
            return Ok(());
        }
        let fills = CssBoxPainter::rounded_fills(style, bounds, context.clip, style.border_width)?;
        return context.paint_vector_paints(&fills).map_err(src_err);
    }
    if !(gradients_fx.needs_gradient_pass() && context.paint_opaque_background(bounds, style).map_err(src_err)?) {
        let clip = VectorClipRect::from_rect(bounds).map_err(|e| arg_err("vector", e))?;
        let mut paints = style.background_fills(bounds, Some(clip)).map_err(src_err)?;
        if !gradients_fx.needs_gradient_pass() {
            for fill in &mut paints {
                fill.fill.paint = gradients_fx.resolve_vector_paint(&fill.fill.paint);
            }
        }
        if !paints.is_empty() {
            context.paint_vector_paints(&paints).map_err(src_err)?;
        }
    }
    if border_visible {
        let border_color = style.border.convert(RgbProfile::Srgb).color.to_pixel();
        for strip in border_strip_rects(bounds, style.border_width)?.into_iter().flatten() {
            context.fill(strip, border_color).map_err(src_err)?;
        }
    }
    Ok(())
}

pub(crate) fn paint_css_box_in_allocation(
    style: &CssComputedStyle,
    context: &crate::widget::WidgetDrawContext,
    allocation: GdkRectangle,
) -> Result<(), ToolkitError> {
    let m = style.margin;
    let width = i64::from(allocation.width) - i64::from(m.left) - i64::from(m.right);
    let height = i64::from(allocation.height) - i64::from(m.top) - i64::from(m.bottom);
    if width <= 0 || height <= 0 {
        return Ok(());
    }
    let bounds = PixelRect::new(
        i64::from(allocation.x) + i64::from(m.left),
        i64::from(allocation.y) + i64::from(m.top),
        width as u32,
        height as u32,
    )?;
    paint_css_box(style, context, bounds)?;
    paint_inner_highlights(style, context, bounds)
}

fn paint_inner_highlights(
    style: &CssComputedStyle,
    context: &crate::widget::WidgetDrawContext,
    bounds: PixelRect,
) -> Result<(), ToolkitError> {
    if !crate::effects::current_effect_settings().effective_border_highlights().needs_rim_pass() {
        return Ok(());
    }
    let [top, right, bottom, left] = style.border_widths.sides().map(|w| w.round() as i64);
    let (width, height) = (i64::from(bounds.width()) - left - right, i64::from(bounds.height()) - top - bottom);
    for shadow in style.box_shadows.shadows() {
        let line = shadow.vertical_offset.round() as i64;
        let sharp = shadow.blur_radius == 0.0 && shadow.spread == 0.0 && shadow.horizontal_offset == 0.0;
        if !shadow.inset || !sharp || line == 0 || line.abs() >= height || width <= 0 {
            continue;
        }
        let y = bounds.y() + top + if line < 0 { height + line } else { 0 };
        let strip = PixelRect::new(bounds.x() + left, y, width as u32, line.unsigned_abs() as u32)?;
        context.fill(strip, shadow.color.convert(RgbProfile::Srgb).color.to_pixel()).map_err(src_err)?;
    }
    Ok(())
}

// ============================================================================
// CSS URL Image Loading & Builtin Icon Painting
// ============================================================================

fn image_namespace(resources: Option<&crate::image::ImageResourceNamespace>) -> crate::image::ImageResourceNamespace {
    resources
        .cloned()
        .unwrap_or_else(|| crate::resource_registry::ResourceRegistry::get_default().namespace())
}

fn load_url_pixels(
    url: &crate::css::CssImageUrl,
    resources: Option<&crate::image::ImageResourceNamespace>,
    options: crate::png::PngDecodeOptions,
) -> Result<Arc<ImagePixels>, ToolkitError> {
    match css_image_location(url)? {
        CssImageLocation::Resource(path) => {
            crate::image::load_image_resource_pixels(&path, image_namespace(resources).provider(), options)
        }
        CssImageLocation::File(location) => crate::image::load_image_file_pixels(location.path(), options),
    }
    .map_err(|e| img_err("image load", e))
}

pub(crate) fn css_url_pixels(
    url: &crate::css::CssImageUrl,
    resources: Option<&crate::image::ImageResourceNamespace>,
) -> Result<Option<Arc<ImagePixels>>, ToolkitError> {
    let options = crate::png::PngDecodeOptions::default();
    let resources = image_namespace(resources);
    match url.begin_load(Some(&resources), options).map_err(|e| img_err("image load", e))? {
        crate::image::ImageCacheAdmission::Ready(pixels) => Ok(pixels),
        crate::image::ImageCacheAdmission::Load(lease) => match load_url_pixels(url, Some(&resources), options) {
            Ok(pixels) => {
                lease.complete(Some(Arc::clone(&pixels)));
                Ok(Some(pixels))
            }
            Err(error) => {
                lease.complete(None);
                Err(error)
            }
        },
    }
}

enum CssImageLocation {
    Resource(String),
    File(crate::file_chooser::FileLocation),
}

fn css_resource_path(value: &str, base: Option<&str>) -> Result<String, ToolkitError> {
    if value.contains('\0') || base.is_some_and(|b| b.contains('\0') || !b.starts_with('/')) {
        return Err(ToolkitError::new(ErrorDomain::Style, ErrorKind::Unsupported, "CSS resource path or base"));
    }
    let dir = if value.starts_with('/') {
        ""
    } else {
        base.and_then(|b| b.rsplit_once('/').map(|(p, _)| p)).unwrap_or("")
    };
    let mut comps = Vec::new();
    for c in dir.split('/').chain(value.split('/')) {
        match c {
            "" | "." => {}
            ".." => { comps.pop(); }
            _ => comps.push(c),
        }
    }
    Ok(if comps.is_empty() { "/".to_owned() } else { format!("/{}", comps.join("/")) })
}

fn css_resource_uri_path(uri: &str) -> Result<String, ToolkitError> {
    let scheme = crate::css::css_uri_scheme(uri)
        .filter(|s| s.eq_ignore_ascii_case("resource"))
        .ok_or_else(|| ToolkitError::new(ErrorDomain::Style, ErrorKind::Unsupported, "CSS resource URI scheme"))?;
    let bytes = crate::file_chooser::decode_uri_path(&uri[scheme.len() + 1..])
        .map_err(|e| ToolkitError::message(ErrorDomain::Style, ErrorKind::Io, format!("style paint: image location: {:?}", Box::new(e))))?;
    let path = String::from_utf8(bytes).map_err(|_| {
        ToolkitError::new(ErrorDomain::Style, ErrorKind::Io, "style paint: image location: unsupported encoding")
    })?;
    css_resource_path(&path, None)
}

fn css_image_location(url: &crate::css::CssImageUrl) -> Result<CssImageLocation, ToolkitError> {
    use crate::file_chooser::{FILE_URI_PREFIX, FileLocation};
    let (value, scheme) = (url.url(), url.scheme());
    if url.is_resource() {
        let path = if scheme.is_some() {
            css_resource_uri_path(value)?
        } else {
            let base = url.base().ok_or_else(|| ToolkitError::new(ErrorDomain::Style, ErrorKind::Unsupported, "CSS resource image base"))?;
            css_resource_path(value, Some(&css_resource_uri_path(base)?))?
        };
        return Ok(CssImageLocation::Resource(path));
    }
    let loc_err = |e: ToolkitError| ToolkitError::message(ErrorDomain::Style, ErrorKind::Io, format!("style paint: image location: {:?}", Box::new(e)));
    let location = if let Some(scheme) = scheme {
        if !scheme.eq_ignore_ascii_case("file") {
            return Err(ToolkitError::new(ErrorDomain::Style, ErrorKind::Unsupported, "CSS image URI scheme"));
        }
        let suffix = value[scheme.len()..]
            .strip_prefix("://")
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Style, ErrorKind::Unsupported, "CSS file URI form"))?;
        FileLocation::from_uri(&format!("{FILE_URI_PREFIX}{suffix}"))
    } else if Path::new(value).is_absolute() {
        FileLocation::from_path(Path::new(value))
    } else {
        let base = url.base().ok_or_else(|| ToolkitError::new(ErrorDomain::Style, ErrorKind::Unsupported, "relative CSS image has no document base"))?;
        let is_dir = base.ends_with('/');
        let base = if base.starts_with(FILE_URI_PREFIX) {
            FileLocation::from_uri(base)
        } else {
            FileLocation::from_path(Path::new(base))
        }
        .map_err(loc_err)?;
        let parent = if is_dir {
            base.path()
        } else {
            base.path().parent().ok_or_else(|| ToolkitError::new(ErrorDomain::Style, ErrorKind::Unsupported, "CSS image document parent"))?
        };
        FileLocation::from_path(&parent.join(value))
    }
    .map_err(loc_err)?;
    Ok(CssImageLocation::File(location))
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum CssBuiltinIcon {
    None,
    Check,
    CheckInconsistent,
    Option,
    OptionInconsistent,
}

pub(crate) struct CssIconPaintRequest {
    pub(crate) bounds: LogicalRect,
    pub(crate) clip: Option<VectorClipRect>,
    pub(crate) device_scale: crate::scaling::ScaleFactor,
    pub(crate) flatten: FlattenOptions,
    pub(crate) image_resources: Option<crate::image::ImageResourceNamespace>,
    pub(crate) image_decode_options: crate::png::PngDecodeOptions,
}

impl CssIconPaintRequest {
    fn css_icon_bounds(&self) -> Result<Option<LogicalRect>, ToolkitError> {
        let b = self.bounds;
        if [b.x, b.y, b.width, b.height].iter().any(|v| !v.is_finite()) {
            return Err(geo_err());
        }
        Ok((b.width > 0.0 && b.height > 0.0).then_some(b))
    }

    fn clip_fill(&self, fill: VectorPaintFill) -> VectorClippedPaintFill {
        match self.clip {
            Some(clip) => fill.with_clip(clip),
            None => fill.unclipped(),
        }
    }

    pub(crate) fn paint(&self, capture: &crate::style_context::StyleCapture) -> Result<CellPaint, ToolkitError> {
        let style = capture.computed();
        let paint = match style.icon_source {
            Some(CssIconSource::Image(reference)) => {
                if style.icon_effect != crate::css::CssIconEffect::None {
                    return Err(ToolkitError::new(ErrorDomain::Style, ErrorKind::Unsupported, "CSS builtin icon effect"));
                }
                self.paint_css_icon_image(capture, reference, &style.icon_transform)?
            }
            _ => CellPaint::default(),
        };
        paint_css_icon_shadows(paint, style.icon_shadows, self)
    }

    pub(crate) fn paint_toggle_indicator(
        &self,
        capture: &crate::style_context::StyleCapture,
        radio: bool,
        checked: bool,
        inconsistent: bool,
    ) -> Result<CellPaint, ToolkitError> {
        let icon = match (radio, inconsistent, checked) {
            (false, true, _) => CssBuiltinIcon::CheckInconsistent,
            (false, false, true) => CssBuiltinIcon::Check,
            (true, true, _) => CssBuiltinIcon::OptionInconsistent,
            (true, false, true) => CssBuiltinIcon::Option,
            (_, false, false) => CssBuiltinIcon::None,
        };
        let style = capture.computed();
        let Some(CssIconSource::Builtin { foreground, background }) = style.icon_source else {
            return self.paint(capture);
        };
        let Some(bounds) = self.css_icon_bounds()? else {
            return Ok(CellPaint::default());
        };
        let Some(matrix) = css_icon_transform(bounds, &style.icon_transform)? else {
            return Ok(CellPaint::default());
        };
        let mut paint = CellPaint::default();
        for fill in css_builtin_icon_ink(icon, [bounds.width, bounds.height], [foreground, background], self.flatten)? {
            let fill = fill.transformed(matrix).map_err(|e| arg_err("transform", e))?;
            paint.clipped_fills.push(self.clip_fill(fill));
        }
        paint_css_icon_shadows(paint, style.icon_shadows, self)
    }

    pub(crate) fn paint_arrow_indicator(
        &self,
        capture: &crate::style_context::StyleCapture,
        angle: f64,
    ) -> Result<CellPaint, ToolkitError> {
        let style = capture.computed();
        let Some(CssIconSource::Builtin { foreground, .. }) = style.icon_source else {
            return self.paint(capture);
        };
        let Some(bounds) = self.css_icon_bounds()? else {
            return Ok(CellPaint::default());
        };
        let rotation = css_arrow_rotation(angle)?;
        let Some(matrix) = css_icon_transform(bounds, &style.icon_transform)? else {
            return Ok(CellPaint::default());
        };
        let size = bounds.width.min(bounds.height);
        let line_width = size / 3.0 / std::f64::consts::SQRT_2;
        let shrink = size / (size + line_width);
        let pts = [[-size / 2.0, size * 0.25], [0.0, -size * 0.25], [size / 2.0, size * 0.25]];
        let cmds: Vec<_> = pts
            .into_iter()
            .enumerate()
            .map(|(i, [x, y])| {
                let p = PathPoint::new(x, y).map_err(path_err)?;
                Ok(if i == 0 { PathCommand::Move(p) } else { PathCommand::Line(p) })
            })
            .collect::<Result<_, ToolkitError>>()?;
        let path = PathSnapshot::from_commands(cmds).map_err(path_err)?.flatten(self.flatten).map_err(path_err)?;
        let options = StrokeOptions {
            width: line_width,
            cap: StrokeCap::Round,
            join: StrokeJoin::Round,
            arc_tolerance: CAIRO_TOLERANCE,
            ..Default::default()
        };
        let fill = VectorFill::from_stroke(
            StrokeGeometry::prepare(&path, &options).map_err(|e| arg_err("stroke", e))?,
            foreground,
        );
        let transform = VectorTransform::translation(bounds.width / 2.0, bounds.height / 2.0)
            .and_then(|c| c.then(matrix))
            .and_then(|m| VectorTransform::rotation(rotation)?.then(m))
            .and_then(|m| VectorTransform::scaling(shrink, shrink)?.then(m))
            .map_err(|e| arg_err("transform", e))?;
        let fill = fill.transformed(transform).map_err(|e| arg_err("transform", e))?;
        let mut paint = CellPaint::default();
        paint.clipped_fills.push(self.clip_fill(fill.into()));
        paint_css_icon_shadows(paint, style.icon_shadows, self)
    }

    fn cached_css_image_url(
        &self,
        capture: &crate::style_context::StyleCapture,
        reference: crate::css::CssImageReference,
        url: &crate::css::CssImageUrl,
    ) -> Result<Option<Arc<ImagePixels>>, ToolkitError> {
        let resources = image_namespace(self.image_resources.as_ref());
        match url.begin_load(Some(&resources), self.image_decode_options).map_err(|e| img_err("image load", e))? {
            crate::image::ImageCacheAdmission::Ready(pixels) => Ok(pixels),
            crate::image::ImageCacheAdmission::Load(lease) => {
                match load_url_pixels(url, Some(&resources), self.image_decode_options) {
                    Ok(pixels) => {
                        lease.complete(Some(Arc::clone(&pixels)));
                        Ok(Some(pixels))
                    }
                    Err(load) => {
                        lease.complete(None);
                        match capture.report_image_error(reference, url, &load) {
                            Ok(true) => Ok(None),
                            Ok(false) => Err(load),
                            Err(diag) => Err(ToolkitError::message(
                                ErrorDomain::Style,
                                ErrorKind::Render,
                                format!("style paint: image diagnostic (load={:?}, diagnostic={:?})", Box::new(load), diag),
                            )),
                        }
                    }
                }
            }
        }
    }

    fn paint_css_icon_image(
        &self,
        capture: &crate::style_context::StyleCapture,
        reference: crate::css::CssIconImageReference,
        icon_transform: &crate::css::CssIconTransform,
    ) -> Result<CellPaint, ToolkitError> {
        let Some(bounds) = self.css_icon_bounds()? else {
            return Ok(CellPaint::default());
        };
        let source = capture.icon_image_source(reference)?;
        let pixels = match &source {
            CssImageSource::Url(r) => {
                let url = capture.image_url(*r)?;
                match self.cached_css_image_url(capture, *r, &url)? {
                    Some(p) => Some(p),
                    None => return Ok(CellPaint::default()),
                }
            }
            _ => None,
        };
        let Some(transform) = css_icon_transform(bounds, icon_transform)? else {
            return Ok(CellPaint::default());
        };
        let local = LogicalRect { x: 0.0, y: 0.0, width: bounds.width, height: bounds.height };
        let (area, paint) = match source {
            CssImageSource::Gradient(g) => (local, g.paint(local).map_err(|e| arg_err("gradient", e))?),
            CssImageSource::Image(mut image) => {
                image.attach_services(&capture.image_services());
                match image.draw(local).map_err(|e| arg_err("gradient", e))? {
                    Some(ink) => (ink.area, ink.paint),
                    None => return Ok(CellPaint::default()),
                }
            }
            CssImageSource::Url(_) => {
                let pixels = pixels.expect("resolved CSS icon URL pixels");
                let dim = pixels.dimensions();
                let crop = PixelRect::new(0, 0, dim.width(), dim.height())?;
                let scale = VectorTransform::scaling(local.width / f64::from(dim.width()), local.height / f64::from(dim.height()))
                    .map_err(|e| arg_err("transform", e))?;
                let img = VectorImagePaint::new(
                    pixels, crop, scale, VectorImageExtend::Transparent,
                    VectorImageFilter::Bilinear, VectorImageInterpolation::EncodedSource,
                )
                .map_err(|e| img_err("image", e))?;
                (local, VectorPaint::Image(img))
            }
        };
        let fill = VectorPaintFill { path: rectangular_path(area, self.flatten)?, paint, rule: PathFillRule::NonZero }
            .transformed(transform)
            .map_err(|e| arg_err("transform", e))?;
        let mut out = CellPaint::default();
        out.clipped_fills.push(self.clip_fill(fill));
        Ok(out)
    }
}

fn rectangular_path(bounds: LogicalRect, flatten: FlattenOptions) -> Result<Arc<FlattenedPath>, ToolkitError> {
    let mut cmds = Vec::new();
    css_rectangle_commands([bounds.x, bounds.y, bounds.width, bounds.height], &mut cmds)?;
    Ok(Arc::new(PathSnapshot::from_commands(cmds).map_err(path_err)?.flatten(flatten).map_err(path_err)?))
}

fn css_rectangle_commands([x, y, w, h]: [f64; 4], cmds: &mut Vec<PathCommand>) -> Result<(), ToolkitError> {
    for (i, [px, py]) in [[x, y], [x + w, y], [x + w, y + h], [x, y + h]].into_iter().enumerate() {
        let p = PathPoint::new(px, py).map_err(path_err)?;
        cmds.push(if i == 0 { PathCommand::Move(p) } else { PathCommand::Line(p) });
    }
    cmds.push(PathCommand::Close);
    Ok(())
}

fn css_arrow_rotation(angle: f64) -> Result<f64, ToolkitError> {
    let quarter = (2.0 * angle / std::f64::consts::PI).round();
    if !quarter.is_finite() || quarter < f64::from(i32::MIN) || quarter > f64::from(i32::MAX) {
        return Err(geo_err());
    }
    Ok(f64::from((quarter as i32) & 3) * std::f64::consts::FRAC_PI_2)
}

fn css_icon_transform(bounds: LogicalRect, icon_transform: &crate::css::CssIconTransform) -> Result<Option<VectorTransform>, ToolkitError> {
    let Some(icon_matrix) = icon_transform.matrix() else {
        return Ok(None);
    };
    let tx = VectorTransform::translation(-bounds.width / 2.0, -bounds.height / 2.0)
        .and_then(|t| t.then(icon_matrix.then(VectorTransform::translation(bounds.width / 2.0, bounds.height / 2.0)?)?))
        .and_then(|o| o.then(VectorTransform::translation(bounds.x, bounds.y)?))
        .map_err(|e| arg_err("transform", e))?;
    Ok(Some(tx))
}

pub(crate) fn builtin_option_dot(style: &CssComputedStyle, content: GdkRectangle) -> Option<(PixelRect, f64, RgbaPixel)> {
    let Some(CssIconSource::Builtin { foreground, .. }) = style.icon_source else { return None; };
    if !style.icon_shadows.is_empty() || style.icon_transform.matrix() != Some(VectorTransform::IDENTITY)
        || content.width <= 0 || content.height <= 0
    {
        return None;
    }
    let (w, h) = (f64::from(content.width), f64::from(content.height));
    let (exterior, pad, interior) = css_indicator_metrics(w, h, 2);
    let ox = (-(1.0 + exterior as f64 - w) / 2.0) as i64 + pad;
    let oy = (-(1.0 + exterior as f64 - h) / 2.0) as i64 + pad;
    let side = u32::try_from(interior).ok()?;
    let rect = PixelRect::new(i64::from(content.x) + ox, i64::from(content.y) + oy, side, side).ok()?;
    Some((rect, interior as f64 * 0.5, foreground.convert(RgbProfile::Srgb).color.to_pixel()))
}

fn css_indicator_metrics(width: f64, height: f64, pad_scale: i64) -> (i64, i64, i64) {
    let mut exterior = width.min(height) as i64;
    if exterior % 2 == 0 {
        exterior -= 1;
    }
    let mut pad = 1 + 1.max(pad_scale * (exterior - 2) / 9);
    let interior = 1.max(exterior - 2 * pad);
    if interior < 7 {
        pad = 0.max((exterior - interior) / 2);
    }
    (exterior, pad, interior)
}

fn css_indicator_line(interior: i64) -> i64 {
    1.max((3 + interior * 2) / 7)
}

fn push_builtin_fill(
    fills: &mut Vec<VectorPaintFill>,
    commands: Vec<PathCommand>,
    color: ProfiledColor,
    clip: Option<&FlattenedPath>,
    flatten: FlattenOptions,
) -> Result<(), ToolkitError> {
    if commands.is_empty() {
        return Ok(());
    }
    let mut path = PathSnapshot::from_commands(commands).map_err(path_err)?.flatten(flatten).map_err(path_err)?;
    if let Some(clip) = clip {
        path = path.intersected_fill(clip, PathFillRule::NonZero, PathFillRule::NonZero).map_err(path_err)?;
    }
    if path.fill_edge_count() > 0 {
        fills.push(VectorFill { path: Arc::new(path), color, rule: PathFillRule::NonZero }.into());
    }
    Ok(())
}

fn css_builtin_icon_ink(
    icon: CssBuiltinIcon,
    [width, height]: [f64; 2],
    [foreground, _background]: [ProfiledColor; 2],
    flatten: FlattenOptions,
) -> Result<Vec<VectorPaintFill>, ToolkitError> {
    let mut fills = Vec::new();
    match icon {
        CssBuiltinIcon::None => {}
        CssBuiltinIcon::Check | CssBuiltinIcon::CheckInconsistent => {
            let (exterior, pad, interior) = css_indicator_metrics(width, height, 1);
            let origin = [(-(1 + exterior - width as i64) / 2 + pad) as f64, (-(1 + exterior - height as i64) / 2 + pad) as f64];
            if icon == CssBuiltinIcon::CheckInconsistent {
                let line = css_indicator_line(interior);
                let mut cmds = Vec::new();
                css_rectangle_commands([origin[0], origin[1] + ((1 + interior - line) / 2) as f64, interior as f64, line as f64], &mut cmds)?;
                push_builtin_fill(&mut fills, cmds, foreground, None, flatten)?;
            } else {
                let scale = interior as f64 / CHECK_MARK_UNITS;
                let cmds: Vec<_> = CHECK_MARK_PATH
                    .iter()
                    .enumerate()
                    .map(|(i, [px, py])| {
                        let p = PathPoint::new(origin[0] + px * scale, origin[1] + py * scale).map_err(path_err)?;
                        Ok(if i == 0 { PathCommand::Move(p) } else { PathCommand::Line(p) })
                    })
                    .collect::<Result<_, ToolkitError>>()?;
                let clip = rectangular_path(
                    LogicalRect { x: origin[0], y: origin[1], width: CHECK_MARK_UNITS * scale, height: CHECK_MARK_UNITS * scale },
                    flatten,
                )?;
                push_builtin_fill(&mut fills, cmds, foreground, Some(&clip), flatten)?;
            }
        }
        CssBuiltinIcon::Option | CssBuiltinIcon::OptionInconsistent => {
            let (exterior, pad, interior) = css_indicator_metrics(width, height, 2);
            let origin = [((-(1.0 + exterior as f64 - width) / 2.0) as i64 + pad) as f64, ((-(1.0 + exterior as f64 - height) / 2.0) as i64 + pad) as f64];
            let interior_f = interior as f64;
            let cmds = if icon == CssBuiltinIcon::OptionInconsistent {
                let line = css_indicator_line(interior) as f64;
                let mut cmds = Vec::new();
                css_rectangle_commands([origin[0], origin[1] + (interior_f - line) / 2.0, interior_f, line], &mut cmds)?;
                cmds
            } else {
                let mut contour = Vec::new();
                RoundedBox::circle(origin[0], origin[1], interior_f).append(&mut contour);
                contour_to_commands(&contour)?
            };
            push_builtin_fill(&mut fills, cmds, foreground, None, flatten)?;
        }
    }
    Ok(fills)
}

#[derive(Clone, Copy)]
struct IconRasterBounds { x: f64, y: f64, dimensions: PixelDimensions }

impl IconRasterBounds {
    fn new([left, top, right, bottom]: [f64; 4]) -> Result<Self, ToolkitError> {
        let (x, y) = (left.floor(), top.floor());
        let (w, h) = (right.ceil() - x, bottom.ceil() - y);
        if [x, y, w, h].iter().any(|v| !v.is_finite()) || w <= 0.0 || h <= 0.0 || w > f64::from(u32::MAX) || h > f64::from(u32::MAX) {
            return Err(geo_err());
        }
        Ok(Self { x, y, dimensions: PixelDimensions::new(w as u32, h as u32)? })
    }
    fn rectangle(self) -> LogicalRect {
        LogicalRect { x: self.x, y: self.y, width: f64::from(self.dimensions.width()), height: f64::from(self.dimensions.height()) }
    }
}

fn css_icon_pixel_fill(pixels: Arc<ImagePixels>, x: f64, y: f64, area: LogicalRect, flatten: FlattenOptions) -> Result<VectorPaintFill, ToolkitError> {
    let dim = pixels.dimensions();
    let image = VectorImagePaint::new(
        pixels, PixelRect::new(0, 0, dim.width(), dim.height())?,
        VectorTransform::translation(x, y).map_err(|e| arg_err("transform", e))?,
        VectorImageExtend::Transparent, VectorImageFilter::Bilinear, VectorImageInterpolation::EncodedSource,
    ).map_err(|e| img_err("image", e))?;
    Ok(VectorPaintFill { path: rectangular_path(area, flatten)?, paint: VectorPaint::Image(image), rule: PathFillRule::NonZero })
}

fn paint_css_icon_shadows(original: CellPaint, shadows: crate::css::CssIconShadows, request: &CssIconPaintRequest) -> Result<CellPaint, ToolkitError> {
    if shadows.is_empty() || original.clipped_fills.is_empty() || !crate::effects::current_effect_settings().effective_shadows().enabled {
        return Ok(original);
    }
    let mut extent: Option<[f64; 4]> = None;
    for fill in &original.clipped_fills {
        let Some(bounds) = fill.fill.path.bounds() else { continue; };
        let [mut l, mut t, mut r, mut b] = [bounds.minimum().x(), bounds.minimum().y(), bounds.maximum().x(), bounds.maximum().y()];
        if let Some(clip) = fill.clip {
            let [cx, cy, cx2, cy2] = clip.bounds();
            l = l.max(cx); t = t.max(cy); r = r.min(cx2); b = b.min(cy2);
        }
        if l >= r || t >= b { continue; }
        extent = Some(match extent { None => [l, t, r, b], Some(o) => [o[0].min(l), o[1].min(t), o[2].max(r), o[3].max(b)] });
    }
    let Some(extent) = extent else { return Ok(original); };
    let scale = request.device_scale;
    let ratio = f64::from(scale.numerator()) / f64::from(scale.denominator());
    let (to_physical, to_logical) = (VectorTransform::from_scale(scale), VectorTransform::from_scale(scale.inverse()));
    let group = IconRasterBounds::new(extent.map(|e| e * ratio))?;
    let group_area = group.rectangle();
    let mut plans = Vec::new();
    for shadow in shadows.shadows() {
        if shadow.color.to_pixel().alpha == 0 { continue; }
        let needs_blur = shadow.blur_radius > 1.0;
        let kernel = AlphaBlurKernel::new(if needs_blur { shadow.blur_radius * ratio } else { 0.0 }).map_err(|e| arg_err("alpha mask", e))?;
        let pad = if needs_blur { f64::from(AlphaBlurKernel::new(shadow.blur_radius).map_err(|e| arg_err("alpha mask", e))?.padding()) * ratio } else { 0.0 };
        let (sx, sy) = (group.x + shadow.horizontal_offset * ratio, group.y + shadow.vertical_offset * ratio);
        plans.push((IconRasterBounds::new([sx - pad, sy - pad, sx + group_area.width + pad, sy + group_area.height + pad])?, sx, sy, kernel, shadow.color));
    }
    let profile = match &original.clipped_fills[0].fill.paint {
        VectorPaint::Solid(c) => c.profile(), VectorPaint::Image(img) => img.pixels().profile(), _ => RgbProfile::Srgb,
    };
    let group_tx = to_physical.then(VectorTransform::translation(-group.x, -group.y).map_err(|e| arg_err("transform", e))?).map_err(|e| arg_err("transform", e))?;
    let fills: Vec<_> = original.clipped_fills.iter().map(|f| f.transformed(group_tx).map_err(|e| arg_err("transform", e))).collect::<Result<_, _>>()?;
    let scene = VectorScene::prepare_clipped_paints(group.dimensions, RgbaPixel::TRANSPARENT, profile, VectorCoverage::FourSamples, &fills).map_err(|e| arg_err("vector", e))?;
    let pixels = Arc::new(ImagePixels::new(crate::vector_cpu::render_vector_cpu(&scene).map_err(|e| img_err("render", e))?, profile));
    let mut result = CellPaint::default();
    for (bounds, sx, sy, kernel, color) in plans {
        let area = LogicalRect { x: 0.0, y: 0.0, width: f64::from(bounds.dimensions.width()), height: f64::from(bounds.dimensions.height()) };
        let fill = css_icon_pixel_fill(pixels.clone(), sx - bounds.x, sy - bounds.y, area, request.flatten)?;
        let scene = VectorScene::prepare_paints(bounds.dimensions, RgbaPixel::TRANSPARENT, profile, VectorCoverage::Center, &[fill]).map_err(|e| arg_err("vector", e))?;
        let frame = crate::vector_cpu::render_vector_cpu(&scene).map_err(|e| img_err("render", e))?;
        let surface = AlphaMask::from_surface(&frame).blurred(kernel, AlphaBlurAxes::Both).colored(color.to_pixel()).map_err(|e| arg_err("alpha mask", e))?;
        let fill = css_icon_pixel_fill(Arc::new(ImagePixels::new(surface, color.profile())), bounds.x, bounds.y, bounds.rectangle(), request.flatten)?
            .transformed(to_logical).map_err(|e| arg_err("transform", e))?;
        result.clipped_fills.push(request.clip_fill(fill));
    }
    let fill = css_icon_pixel_fill(pixels, group.x, group.y, group_area, request.flatten)?.transformed(to_logical).map_err(|e| arg_err("transform", e))?;
    result.clipped_fills.push(request.clip_fill(fill));
    Ok(result)
}

#[derive(Clone, Copy)]
pub(crate) enum StylePrimitive { Background, Frame, Focus, AngleArrow }

pub(crate) struct StyleRenderRequest {
    pub context: crate::cell_renderer::CellRenderContext,
    bounds: PixelRect,
    pub clip: Option<VectorClipRect>,
    pub angle: f64,
}

impl StyleRenderRequest {
    pub fn new(context: crate::cell_renderer::CellRenderContext, bounds: PixelRect) -> Self {
        Self { context, bounds, clip: None, angle: 0.0 }
    }

    pub(crate) fn paint_default(&self, primitive: StylePrimitive, context: Option<&crate::style_context::StyleContext>) -> Result<CellPaint, ToolkitError> {
        let context = context.ok_or_else(geo_err)?;
        let bounds = self.bounds;
        let mut painter = match self.clip {
            Some(clip) => CssBoxPainter::with_clip_rect(clip, self.context.flatten),
            None => CssBoxPainter::new(bounds, self.context.flatten)?,
        };
        let style = context.computed_for_state(self.context.state).map_err(src_err)?;
        match primitive {
            StylePrimitive::Background => painter.paint_box(&style, bounds, [0; 4])?,
            StylePrimitive::Frame => {
                let radii = if crate::effects::current_effect_settings().effective_corners().enabled { style.border_radii } else { CssBorderRadii::default() };
                let outer = RoundedBox::new(bounds, radii);
                let mut contour = Vec::new();
                outer.append(&mut contour);
                let gadget = CssGadget::new(style)?;
                painter.paint_border(&gadget.style, outer, contour, gadget.border_widths())?;
            }
            StylePrimitive::Focus => painter.paint_outline(&style, bounds)?,
            StylePrimitive::AngleArrow => {
                let request = CssIconPaintRequest {
                    bounds: LogicalRect { x: bounds.x() as f64, y: bounds.y() as f64, width: bounds.width().into(), height: bounds.height().into() },
                    clip: self.clip,
                    device_scale: self.context.widget.get_scale_factor().map_err(src_err)?,
                    flatten: self.context.flatten,
                    image_resources: None,
                    image_decode_options: Default::default(),
                };
                return request.paint_arrow_indicator(&context.capture().map_err(src_err)?, self.angle);
            }
        }
        Ok(CellPaint { clipped_fills: painter.into_fills() })
    }
}
