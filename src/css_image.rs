//! Module: hex_toolkit.css_image
//! Purpose: Parse, compute and paint CSS gradients, URL/icon-theme images, and multi-layer backgrounds.

#![deny(unsafe_code)]

use crate::color::{ProfiledColor, RgbProfile};
use crate::css::{
    CssCalc, CssColorExpr, CssColorScope, CssError, CssImageReference, CssImageUrl, CssImageUrlId,
    CssLengthPercent, CssNumberFlags, CssStylesheet, CssValueTables, PaintColor,
};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::{LogicalRect, PixelDimensions, PixelRect};
use crate::icon_theme::{IconLookupFlags, IconSymbolicColors, IconTheme};
use crate::image::ImagePixels;
use crate::surface::{CpuSurface, MAX_COLOR_CHANNEL, RgbaPixel};
use crate::vector_path::{FlattenOptions, PathCommand, PathFillRule, PathPoint, PathSnapshot};
use crate::vector_render::{
    MAX_VECTOR_GRADIENT_STOPS, VectorClipRect, VectorClippedPaintFill, VectorCoverage,
    VectorGradientInterpolation, VectorGradientSpread, VectorGradientStop, VectorImageExtend,
    VectorImageFilter, VectorImageInterpolation, VectorImagePaint, VectorLinearGradient,
    VectorPaint, VectorPaintFill, VectorRadialGradient, VectorScene,
};
use crate::vector_transform::VectorTransform;
use std::fmt;
use std::sync::Arc;

const PERCENT: f64 = 100.0;
const HALF_TURN: f64 = 180.0;
const FULL_TURN: f64 = 360.0;
const QUARTER_TURN: f64 = 90.0;
const MIN_STOPS: usize = 2;
const MAX_STOPS: usize = MAX_VECTOR_GRADIENT_STOPS - 2;

const POSITION_KEYWORDS: [(&str, f64, CssAxis); 5] = [
    ("left", 0.0, CssAxis::Horizontal),
    ("right", PERCENT, CssAxis::Horizontal),
    ("top", 0.0, CssAxis::Vertical),
    ("bottom", PERCENT, CssAxis::Vertical),
    ("center", 50.0, CssAxis::Either),
];
const RADIAL_EXTENTS: [(&str, CssRadialExtent); 4] = [
    ("closest-side", CssRadialExtent::ClosestSide),
    ("farthest-side", CssRadialExtent::FarthestSide),
    ("closest-corner", CssRadialExtent::ClosestCorner),
    ("farthest-corner", CssRadialExtent::FarthestCorner),
];

fn syntax_err() -> CssError { ToolkitError::new(ErrorDomain::Style, ErrorKind::InvalidText, "css: syntax") }
fn limit_err() -> CssError { ToolkitError::new(ErrorDomain::Style, ErrorKind::Overflow, "css: limit") }
fn unsup_err() -> CssError { ToolkitError::new(ErrorDomain::Style, ErrorKind::Unsupported, "css: unsupported") }
fn paint_err(kind: ErrorKind, tag: &str, err: impl fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Style, kind, format!("css gradient paint: {tag}: {err:?}"))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CssAxis {
    Horizontal,
    Vertical,
    Either,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CssLengthContext {
    pub font_size: f64,
    pub default_size: f64,
    pub dpi: f64,
}

impl CssLengthContext {
    pub(crate) const DEFAULT: Self = Self {
        font_size: crate::css::DEFAULT_CSS_FONT_SIZE,
        default_size: crate::css::DEFAULT_CSS_FONT_SIZE,
        dpi: crate::style_values::STYLE_FONT_DEFAULT_DPI,
    };

    fn resolve(self, calc: CssCalc) -> Result<CssLengthPercent, CssError> {
        calc.length_percent(self.font_size, self.default_size, self.dpi)
    }
}

pub(crate) struct CssImageCompute<'c, 's> {
    pub sheet: &'c CssStylesheet,
    pub color: ProfiledColor,
    pub scope: &'c CssColorScope<'s>,
    pub lengths: CssLengthContext,
    pub palette: &'c IconSymbolicColors,
}

// ---------------------------------------------------------------------------------------------
// Specified values & parsing

#[derive(Clone, Copy, Debug)]
struct CssStopSpec {
    color: PaintColor,
    position: Option<CssCalc>,
}

#[derive(Clone, Debug)]
pub(crate) struct CssLinearSpec {
    direction: CssGradientDirection,
    stops: Arc<[CssStopSpec]>,
    repeating: bool,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct CssPositionSpec {
    x: CssCalc,
    y: CssCalc,
}

impl CssPositionSpec {
    const CENTER: Self = Self { x: CssCalc::percent(50.0), y: CssCalc::percent(50.0) };

    fn compute(self, lengths: CssLengthContext) -> Result<CssPosition, CssError> {
        Ok(CssPosition { x: lengths.resolve(self.x)?, y: lengths.resolve(self.y)? })
    }
}

#[derive(Clone, Copy, Debug)]
enum CssRadialSizeSpec {
    Extent(CssRadialExtent),
    Explicit([CssCalc; 2]),
}

#[derive(Clone, Debug)]
pub(crate) struct CssRadialSpec {
    circle: bool,
    size: CssRadialSizeSpec,
    position: CssPositionSpec,
    stops: Arc<[CssStopSpec]>,
    repeating: bool,
}

#[derive(Clone, Debug)]
pub(crate) enum CssImageSpec {
    Linear(CssLinearSpec),
    Radial(CssRadialSpec),
    Url(CssImageUrlId),
    IconTheme(Arc<str>),
}

impl CssImageSpec {
    pub(crate) fn compute(&self, input: &CssImageCompute<'_, '_>) -> Result<CssImage, CssError> {
        let paint = |c: PaintColor| {
            input.scope.paint(c, input.color)
                .unwrap_or_else(|| ProfiledColor::from_pixel(RgbaPixel::TRANSPARENT, RgbProfile::Srgb))
        };
        let stops = |list: &[CssStopSpec]| -> Result<Arc<[CssColorStop]>, CssError> {
            list.iter()
                .map(|s| Ok(CssColorStop {
                    color: paint(s.color),
                    position: s.position.map(|p| input.lengths.resolve(p)).transpose()?,
                }))
                .collect()
        };
        Ok(match self {
            Self::Linear(spec) => CssImage::Linear(CssLinearGradient {
                direction: spec.direction,
                stops: stops(&spec.stops)?,
                repeating: spec.repeating,
            }),
            Self::Radial(spec) => CssImage::Radial(CssRadialGradient {
                circle: spec.circle,
                size: match spec.size {
                    CssRadialSizeSpec::Extent(e) => CssRadialSize::Extent(e),
                    CssRadialSizeSpec::Explicit([w, h]) => CssRadialSize::Explicit([
                        input.lengths.resolve(w)?,
                        input.lengths.resolve(h)?,
                    ]),
                },
                position: spec.position.compute(input.lengths)?,
                stops: stops(&spec.stops)?,
                repeating: spec.repeating,
            }),
            Self::Url(id) => {
                let reference = input.sheet.image_reference(*id)?;
                let url = input.sheet.image_url(reference).cloned().ok_or_else(|| {
                    ToolkitError::new(ErrorDomain::Style, ErrorKind::InvalidText, "css: invalid context")
                })?;
                CssImage::Url(CssUrlImage { url, reference, loaded: None })
            }
            Self::IconTheme(name) => CssImage::IconTheme(CssIconThemeImage {
                name: name.clone(),
                colors: input.palette.clone(),
                scale: 1,
                theme: None,
                theme_revision: None,
            }),
        })
    }
}

/// Parse one CSS image function (`linear-gradient`, `radial-gradient`, `url`, `-gtk-icontheme`).
pub(crate) fn parse_css_image(
    value: &str,
    offset: usize,
    tables: &mut CssValueTables,
    base: Option<&Arc<str>>,
) -> Result<CssImageSpec, CssError> {
    let value = value.trim();
    let (name, body) = crate::css::css_function(value).ok_or_else(unsup_err)?;
    Ok(match name.to_ascii_lowercase().as_str() {
        "url" => CssImageSpec::Url(tables.push_image_url(crate::css::css_url_text(value, offset)?, base)),
        "linear-gradient" | "repeating-linear-gradient" => {
            CssImageSpec::Linear(parse_linear(body, offset, tables, name.len() > "linear-gradient".len())?)
        }
        "radial-gradient" | "repeating-radial-gradient" => {
            CssImageSpec::Radial(parse_radial(body, offset, tables, name.len() > "radial-gradient".len())?)
        }
        "-gtk-icontheme" => CssImageSpec::IconTheme(Arc::from(crate::css::css_string_text(body.trim(), offset)?)),
        _ => return Err(unsup_err()),
    })
}

fn parse_stops(items: &[&str], offset: usize, tables: &CssValueTables) -> Result<Arc<[CssStopSpec]>, CssError> {
    if items.len() < MIN_STOPS {
        return Err(syntax_err());
    }
    if items.len() > MAX_STOPS {
        return Err(limit_err());
    }
    items.iter().map(|item| parse_stop(item, offset, tables)).collect()
}

fn parse_stop(item: &str, offset: usize, tables: &CssValueTables) -> Result<CssStopSpec, CssError> {
    if let Ok(color) = crate::css::parse_color(item, offset, tables.colors()) {
        return Ok(CssStopSpec { color, position: None });
    }
    let words = crate::css::css_words(item, offset)?;
    let last = words.last().ok_or_else(syntax_err)?;
    let split = last.as_ptr() as usize - item.as_ptr() as usize;
    let position = crate::css::parse_css_numeric(last, offset, CssNumberFlags::LENGTH_PERCENT)?;
    Ok(CssStopSpec {
        color: crate::css::parse_color(item[..split].trim(), offset, tables.colors())?,
        position: Some(position),
    })
}

fn parse_linear(body: &str, offset: usize, tables: &CssValueTables, repeating: bool) -> Result<CssLinearSpec, CssError> {
    let items = crate::css::css_comma_items(body, offset)?;
    let first = items[0];
    let words = crate::css::css_words(first, offset)?;
    let (direction, stops) = if words.first().is_some_and(|w| w.eq_ignore_ascii_case("to")) {
        let (mut horizontal, mut vertical) = (0_i8, 0_i8);
        for w in &words[1..] {
            let (axis, sign) = match w.to_ascii_lowercase().as_str() {
                "left" => (&mut horizontal, -1),
                "right" => (&mut horizontal, 1),
                "top" => (&mut vertical, -1),
                "bottom" => (&mut vertical, 1),
                _ => return Err(syntax_err()),
            };
            if *axis != 0 {
                return Err(syntax_err());
            }
            *axis = sign;
        }
        if horizontal == 0 && vertical == 0 {
            return Err(syntax_err());
        }
        (CssGradientDirection::Sides { horizontal, vertical }, &items[1..])
    } else if let Ok(angle) = crate::css::parse_css_numeric(first, offset, CssNumberFlags::ANGLE) {
        (CssGradientDirection::Angle(angle.degrees()), &items[1..])
    } else {
        (CssGradientDirection::Angle(HALF_TURN), &items[..])
    };
    Ok(CssLinearSpec { direction, stops: parse_stops(stops, offset, tables)?, repeating })
}

fn parse_radial(body: &str, offset: usize, tables: &CssValueTables, repeating: bool) -> Result<CssRadialSpec, CssError> {
    let items = crate::css::css_comma_items(body, offset)?;
    let prelude = parse_stop(items[0], offset, tables).is_err();
    let (mut circle, mut extent, mut sizes, mut position) = (None, None, Vec::new(), CssPositionSpec::CENTER);
    if prelude {
        let words = crate::css::css_words(items[0], offset)?;
        for (i, w) in words.iter().enumerate() {
            let lower = w.to_ascii_lowercase();
            if lower == "at" {
                position = parse_position(&words[i + 1..], offset)?;
                break;
            }
            if lower == "circle" || lower == "ellipse" {
                if circle.replace(lower == "circle").is_some() {
                    return Err(syntax_err());
                }
            } else if let Some((_, kw)) = RADIAL_EXTENTS.iter().find(|(n, _)| *n == lower) {
                if extent.replace(*kw).is_some() {
                    return Err(syntax_err());
                }
            } else {
                let sz = crate::css::parse_css_numeric(w, offset, CssNumberFlags::LENGTH_PERCENT)?;
                if sizes.len() == 2 || sz.is_negative_literal() {
                    return Err(syntax_err());
                }
                sizes.push(sz);
            }
        }
    }
    let circle = circle.unwrap_or(sizes.len() == 1);
    let size = match (extent, sizes.as_slice()) {
        (Some(_), [_, ..]) => return Err(syntax_err()),
        (Some(e), []) => CssRadialSizeSpec::Extent(e),
        (None, []) => CssRadialSizeSpec::Extent(CssRadialExtent::FarthestCorner),
        (None, [r]) if circle && !r.has_percent() => CssRadialSizeSpec::Explicit([*r, *r]),
        (None, [w, h]) if !circle => CssRadialSizeSpec::Explicit([*w, *h]),
        _ => return Err(syntax_err()),
    };
    Ok(CssRadialSpec {
        circle,
        size,
        position,
        stops: parse_stops(&items[usize::from(prelude)..], offset, tables)?,
        repeating,
    })
}

pub(crate) fn parse_position(words: &[&str], offset: usize) -> Result<CssPositionSpec, CssError> {
    let kw = |w: &str| {
        POSITION_KEYWORDS
            .iter()
            .find(|(n, _, _)| n.eq_ignore_ascii_case(w))
            .map(|(_, pct, axis)| (CssCalc::percent(*pct), *axis))
    };
    let num = |w: &str| crate::css::parse_css_numeric(w, offset, CssNumberFlags::LENGTH_PERCENT);
    let center = CssCalc::percent(50.0);
    let (x, y) = match words {
        [a] => match kw(a) {
            Some((v, CssAxis::Vertical)) => (center, v),
            Some((v, _)) => (v, center),
            None => (num(a)?, center),
        },
        [a, b] => match (kw(a), kw(b)) {
            (Some((v1, CssAxis::Vertical)), Some((v2, CssAxis::Horizontal | CssAxis::Either))) => (v2, v1),
            (Some((v1, CssAxis::Horizontal | CssAxis::Either)), Some((v2, CssAxis::Vertical))) => (v1, v2),
            (Some((v1, CssAxis::Either)), Some((v2, CssAxis::Either | CssAxis::Horizontal))) => (v2, v1),
            (Some((v1, CssAxis::Horizontal)), Some((v2, CssAxis::Either))) => (v1, v2),
            (Some((_, CssAxis::Vertical)), None) => return Err(syntax_err()),
            (Some((v1, _)), None) => (v1, num(b)?),
            (None, Some((v2, CssAxis::Vertical | CssAxis::Either))) => (num(a)?, v2),
            (None, None) => (num(a)?, num(b)?),
            _ => return Err(syntax_err()),
        },
        _ => return Err(syntax_err()),
    };
    Ok(CssPositionSpec { x, y })
}

// ---------------------------------------------------------------------------------------------
// Computed values

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CssGradientDirection {
    Angle(f64),
    Sides { horizontal: i8, vertical: i8 },
}

impl CssGradientDirection {
    pub fn degrees(self, width: f64, height: f64) -> f64 {
        match self {
            Self::Angle(a) => a.rem_euclid(FULL_TURN),
            Self::Sides { horizontal, vertical: 0 } => if horizontal > 0 { QUARTER_TURN } else { FULL_TURN - QUARTER_TURN },
            Self::Sides { horizontal: 0, vertical } => if vertical > 0 { HALF_TURN } else { 0.0 },
            Self::Sides { horizontal, vertical } => {
                (f64::from(horizontal) * height).atan2(-(f64::from(vertical) * width)).to_degrees().rem_euclid(FULL_TURN)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CssColorStop {
    pub color: ProfiledColor,
    pub position: Option<CssLengthPercent>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CssLinearGradient {
    direction: CssGradientDirection,
    stops: Arc<[CssColorStop]>,
    repeating: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CssRadialExtent {
    ClosestSide,
    FarthestSide,
    ClosestCorner,
    FarthestCorner,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum CssRadialSize {
    Extent(CssRadialExtent),
    Explicit([CssLengthPercent; 2]),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CssPosition {
    pub x: CssLengthPercent,
    pub y: CssLengthPercent,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CssRadialGradient {
    circle: bool,
    size: CssRadialSize,
    position: CssPosition,
    stops: Arc<[CssColorStop]>,
    repeating: bool,
}

#[derive(Clone)]
pub struct CssUrlImage {
    url: CssImageUrl,
    reference: CssImageReference,
    loaded: Option<Option<Arc<ImagePixels>>>,
}

impl CssUrlImage {
    pub fn url(&self) -> &CssImageUrl { &self.url }
    pub fn reference(&self) -> CssImageReference { self.reference }
    pub(crate) fn attach_pixels(&mut self, pixels: Option<Arc<ImagePixels>>) { self.loaded = Some(pixels); }
    pub(crate) fn is_attached(&self) -> bool { self.loaded.is_some() }

    pub(crate) fn load(&self, resources: Option<&crate::image::ImageResourceNamespace>) -> Result<Option<Arc<ImagePixels>>, ToolkitError> {
        crate::css_paint::css_url_pixels(&self.url, resources)
    }

    pub fn pixels(&self) -> Option<Arc<ImagePixels>> {
        match &self.loaded {
            Some(p) => p.clone(),
            None => self.load(None).ok().flatten(),
        }
    }
}

impl fmt::Debug for CssUrlImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CssUrlImage")
            .field("url", &self.url.url())
            .field("loaded", &self.loaded.as_ref().map(Option::is_some))
            .finish()
    }
}

impl PartialEq for CssUrlImage {
    fn eq(&self, other: &Self) -> bool {
        let same_pixels = match (&self.loaded, &other.loaded) {
            (Some(Some(a)), Some(Some(b))) => Arc::ptr_eq(a, b),
            (a, b) => a.as_ref().map(Option::is_some) == b.as_ref().map(Option::is_some),
        };
        self.reference == other.reference && same_pixels
    }
}

#[derive(Clone)]
pub struct CssIconThemeImage {
    name: Arc<str>,
    colors: IconSymbolicColors,
    scale: u32,
    theme: Option<IconTheme>,
    theme_revision: Option<u64>,
}

impl CssIconThemeImage {
    pub(crate) fn attach(&mut self, theme: Option<&IconTheme>, scale: u32) {
        self.theme = theme.cloned();
        self.theme_revision = theme.map(IconTheme::revision);
        self.scale = scale.max(1);
    }
}

impl fmt::Debug for CssIconThemeImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CssIconThemeImage")
            .field("name", &self.name)
            .field("scale", &self.scale)
            .field("theme", &self.theme.is_some())
            .finish()
    }
}

impl PartialEq for CssIconThemeImage {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.colors == other.colors
            && self.scale == other.scale
            && self.theme_revision == other.theme_revision
            && match (&self.theme, &other.theme) {
                (Some(a), Some(b)) => a.same_theme(b),
                (None, None) => true,
                _ => false,
            }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CssCrossFadeImage {
    progress: f64,
    start: Option<Box<CssImage>>,
    end: Option<Box<CssImage>>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CssImage {
    Linear(CssLinearGradient),
    Radial(CssRadialGradient),
    Url(CssUrlImage),
    IconTheme(CssIconThemeImage),
    CrossFade(CssCrossFadeImage),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CssImageSize {
    pub width: f64,
    pub height: f64,
    pub aspect: f64,
}

#[derive(Clone, Debug)]
pub struct CssImageInk {
    pub area: LogicalRect,
    pub paint: VectorPaint,
}

#[derive(Clone, Default)]
pub struct CssImageServices {
    pub resources: Option<crate::image::ImageResourceNamespace>,
    pub icon_theme: Option<IconTheme>,
    pub scale: u32,
}

// ---------------------------------------------------------------------------------------------
// Gradient evaluation

impl CssLinearGradient {
    pub fn paint(&self, rect: LogicalRect) -> Result<VectorPaint, ToolkitError> {
        let angle = self.direction.degrees(rect.width, rect.height);
        let (dx, dy) = match angle {
            a if a == 0.0 => (0.0, -1.0),
            a if a == QUARTER_TURN => (1.0, 0.0),
            a if a == HALF_TURN => (0.0, 1.0),
            a if a == FULL_TURN - QUARTER_TURN => (-1.0, 0.0),
            a => {
                let rad = a.to_radians();
                (rad.sin(), -rad.cos())
            }
        };
        let length = (rect.width * dx).abs() + (rect.height * dy).abs();
        let placed = css_place_stops(&self.stops, length, self.repeating);
        if placed.start == placed.end || length <= 0.0 {
            return Ok(VectorPaint::Solid(placed.last));
        }
        let (cx, cy) = (rect.x + rect.width * 0.5, rect.y + rect.height * 0.5);
        let pt = |off: f64| PathPoint::new(cx + dx * length * (off - 0.5), cy + dy * length * (off - 0.5))
            .map_err(|e| paint_err(ErrorKind::Io, "path", e));
        let grad = VectorLinearGradient::new(pt(placed.start)?, pt(placed.end)?, placed.spread, placed.vector_stops()?)
            .and_then(|g| g.with_interpolation(VectorGradientInterpolation::EncodedSrgb))
            .map_err(|e| paint_err(ErrorKind::InvalidArgument, "gradient", e))?;
        Ok(VectorPaint::LinearGradient(grad))
    }
}

impl CssRadialGradient {
    pub fn paint(&self, rect: LogicalRect) -> Result<VectorPaint, ToolkitError> {
        let (x, y) = (self.position.x.resolve(rect.width), self.position.y.resolve(rect.height));
        let sides = [x, rect.width - x, y, rect.height - y].map(f64::abs);
        let corners = [x.hypot(y), x.hypot(sides[3]), sides[1].hypot(y), sides[1].hypot(sides[3])];
        let min = |vs: &[f64]| vs.iter().copied().fold(f64::INFINITY, f64::min);
        let max = |vs: &[f64]| vs.iter().copied().fold(0.0, f64::max);
        let (rx, ry) = match (self.circle, self.size) {
            (_, CssRadialSize::Explicit([w, h])) => {
                let w = w.resolve(rect.width);
                (w, if self.circle { w } else { h.resolve(rect.height) })
            }
            (true, CssRadialSize::Extent(e)) => {
                let r = match e {
                    CssRadialExtent::ClosestSide => min(&sides),
                    CssRadialExtent::FarthestSide => max(&sides),
                    CssRadialExtent::ClosestCorner => min(&corners),
                    CssRadialExtent::FarthestCorner => max(&corners),
                };
                (r, r)
            }
            (false, CssRadialSize::Extent(e)) => {
                let (pick, factor): (&dyn Fn(&[f64]) -> f64, f64) = match e {
                    CssRadialExtent::ClosestSide => (&min, 1.0),
                    CssRadialExtent::FarthestSide => (&max, 1.0),
                    CssRadialExtent::ClosestCorner => (&min, std::f64::consts::SQRT_2),
                    CssRadialExtent::FarthestCorner => (&max, std::f64::consts::SQRT_2),
                };
                (pick(&sides[..2]) * factor, pick(&sides[2..]) * factor)
            }
        };
        let placed = css_place_stops(&self.stops, rx, self.repeating);
        if placed.start == placed.end || !(rx > 0.0 && ry > 0.0) || !rx.is_finite() || !ry.is_finite() {
            return Ok(VectorPaint::Solid(placed.last));
        }
        let origin = PathPoint::new(0.0, 0.0).map_err(|e| paint_err(ErrorKind::Io, "path", e))?;
        let stops = placed.vector_stops()?;
        let unit = if placed.start == 0.0 && placed.end == 1.0 {
            VectorRadialGradient::new(origin, 1.0, placed.spread, stops)
        } else {
            VectorRadialGradient::new_two_circle(origin, placed.start, origin, placed.end, placed.spread, stops)
        }
        .map_err(|e| paint_err(ErrorKind::InvalidArgument, "gradient", e))?;
        let tx = VectorTransform::scaling(rx, ry)
            .and_then(|s| s.then(VectorTransform::translation(rect.x + x, rect.y + y)?))
            .map_err(|e| paint_err(ErrorKind::InvalidArgument, "transform", e))?;
        let grad = unit
            .transformed(tx)
            .map_err(|e| paint_err(ErrorKind::InvalidArgument, "transform", e))?
            .with_interpolation(VectorGradientInterpolation::EncodedSrgb)
            .map_err(|e| paint_err(ErrorKind::InvalidArgument, "gradient", e))?;
        Ok(VectorPaint::RadialGradient(grad))
    }
}

struct CssPlacedStops {
    start: f64,
    end: f64,
    spread: VectorGradientSpread,
    stops: Vec<(f64, ProfiledColor)>,
    last: ProfiledColor,
}

fn css_place_stops(stops: &[CssColorStop], length: f64, repeating: bool) -> CssPlacedStops {
    let pos = |s: &CssColorStop| {
        s.position.map(|p| if length > 0.0 { p.resolve(length) / length } else { p.percent / PERCENT })
    };
    let last = stops.last().map_or(ProfiledColor::from_pixel(RgbaPixel::TRANSPARENT, RgbProfile::Srgb), |s| s.color);
    let (start, end) = if repeating {
        let start = stops.first().and_then(pos).unwrap_or(0.0);
        let mut end = stops.iter().filter_map(pos).fold(start, f64::max);
        if stops.last().is_some_and(|s| s.position.is_none()) {
            end = end.max(1.0);
        }
        (start, end)
    } else {
        (0.0, 1.0)
    };
    let mut placed = Vec::with_capacity(stops.len());
    let (mut offset, mut prev) = (start, -1_isize);
    for (i, stop) in stops.iter().enumerate() {
        let target = match pos(stop) {
            Some(t) => t,
            None if i == 0 => 0.0,
            None if i + 1 == stops.len() => 1.0,
            None => continue,
        }
        .max(offset);
        let step = (target - offset) / (i as isize - prev) as f64;
        for between in (prev + 1) as usize..=i {
            offset += step;
            let norm = if end > start { (offset - start) / (end - start) } else { 0.0 };
            placed.push((norm, stops[between].color));
        }
        offset = target;
        prev = i as isize;
    }
    CssPlacedStops {
        start,
        end,
        spread: if repeating { VectorGradientSpread::Repeat } else { VectorGradientSpread::Pad },
        stops: placed,
        last,
    }
}

impl CssPlacedStops {
    fn vector_stops(&self) -> Result<Vec<VectorGradientStop>, ToolkitError> {
        let srgb = |c: ProfiledColor| c.convert(RgbProfile::Srgb).color;
        let mut out: Vec<VectorGradientStop> = Vec::with_capacity(self.stops.len() + 2);
        for (i, &(off, color)) in self.stops.iter().enumerate() {
            let color = srgb(color);
            if off > 1.0 {
                if let Some(&(prev, before)) = i.checked_sub(1).and_then(|p| self.stops.get(p)).filter(|&&(p, _)| p < 1.0) {
                    out.push(VectorGradientStop { offset: 1.0, color: css_mix(srgb(before), color, (1.0 - prev) / (off - prev)) });
                } else if out.is_empty() {
                    out.push(VectorGradientStop { offset: 1.0, color });
                }
                break;
            }
            out.push(VectorGradientStop { offset: off.max(0.0), color });
        }
        let stop_err = || paint_err(ErrorKind::InvalidArgument, "gradient", "vector gradient: stop limit");
        let first = *out.first().ok_or_else(stop_err)?;
        if first.offset > 0.0 {
            out.insert(0, VectorGradientStop { offset: 0.0, color: first.color });
        }
        let last = *out.last().expect("nonempty stops");
        if last.offset < 1.0 || out.len() < MIN_STOPS {
            out.push(VectorGradientStop { offset: 1.0, color: last.color });
        }
        for i in 1..out.len() {
            let prev = out[i - 1].offset;
            if out[i].offset < prev || (out[i].offset as f32 - prev as f32) < f32::MIN_POSITIVE {
                out[i].offset = prev;
            }
        }
        if let Some(last) = out.last_mut() {
            last.offset = 1.0;
        }
        for i in (0..out.len().saturating_sub(1)).rev() {
            if out[i].offset as f32 != 1.0 {
                break;
            }
            out[i].offset = 1.0;
        }
        if out.len() > MAX_VECTOR_GRADIENT_STOPS {
            return Err(stop_err());
        }
        Ok(out)
    }
}

fn css_mix(from: ProfiledColor, to: ProfiledColor, t: f64) -> ProfiledColor {
    let mix = |a: f64, b: f64| (a + (b - a) * t).clamp(0.0, 1.0);
    let ([r0, g0, b0], [r1, g1, b1]) = (from.channels(), to.channels());
    ProfiledColor::new([mix(r0, r1), mix(g0, g1), mix(b0, b1)], mix(from.alpha(), to.alpha()), RgbProfile::Srgb).unwrap_or(to)
}

// ---------------------------------------------------------------------------------------------
// CssImage evaluation & rendering

impl CssImage {
    pub(crate) fn cross_fade(progress: f64, start: Option<CssImage>, end: Option<CssImage>) -> Option<CssImage> {
        if start.is_none() && end.is_none() {
            return None;
        }
        Some(Self::CrossFade(CssCrossFadeImage { progress, start: start.map(Box::new), end: end.map(Box::new) }))
    }

    pub fn intrinsic_size(&self) -> CssImageSize {
        match self {
            Self::Url(image) => image.pixels().map_or_else(CssImageSize::default, |p| {
                let (w, h) = (f64::from(p.dimensions().width()), f64::from(p.dimensions().height()));
                CssImageSize { width: w, height: h, aspect: w / h }
            }),
            Self::IconTheme(_) => CssImageSize { width: 0.0, height: 0.0, aspect: 1.0 },
            Self::CrossFade(image) => {
                let (s, e) = (image.start.as_deref().map(Self::intrinsic_size), image.end.as_deref().map(Self::intrinsic_size));
                let blend = |pick: fn(&CssImageSize) -> f64| {
                    let from = s.as_ref().map_or(Some(0.0), |sz| Some(pick(sz)).filter(|v| *v != 0.0));
                    let to = e.as_ref().map_or(Some(0.0), |sz| Some(pick(sz)).filter(|v| *v != 0.0));
                    match (from, to) {
                        (Some(a), Some(b)) => a + (b - a) * image.progress,
                        _ => 0.0,
                    }
                };
                let (w, h) = (blend(|sz| sz.width), blend(|sz| sz.height));
                CssImageSize { width: w, height: h, aspect: if w > 0.0 && h > 0.0 { w / h } else { 0.0 } }
            }
            _ => CssImageSize::default(),
        }
    }

    pub(crate) fn concrete_size(&self, [w, h]: [f64; 2], default: [f64; 2]) -> [f64; 2] {
        let sz = self.intrinsic_size();
        if w > 0.0 && h > 0.0 {
            return [w, h];
        }
        if w <= 0.0 && h <= 0.0 {
            if sz.aspect > 0.0 && sz.width == 0.0 && sz.height == 0.0 {
                return if sz.aspect * default[1] > default[0] {
                    [default[0], default[0] / sz.aspect]
                } else {
                    [default[1] * sz.aspect, default[1]]
                };
            }
            let rw = if sz.width > 0.0 { sz.width } else if sz.aspect > 0.0 { sz.height * sz.aspect } else { default[0] };
            let rh = if sz.height > 0.0 { sz.height } else if sz.aspect > 0.0 { sz.width / sz.aspect } else { default[1] };
            return [rw, rh];
        }
        if w > 0.0 {
            [w, if sz.aspect > 0.0 { w / sz.aspect } else if sz.height > 0.0 { sz.height } else { default[1] }]
        } else {
            [if sz.aspect > 0.0 { h * sz.aspect } else if sz.width > 0.0 { sz.width } else { default[0] }, h]
        }
    }

    pub fn draw(&self, rect: LogicalRect) -> Result<Option<CssImageInk>, ToolkitError> {
        if !(rect.width > 0.0 && rect.height > 0.0) {
            return Ok(None);
        }
        let ink = |paint| Some(CssImageInk { area: rect, paint });
        Ok(match self {
            Self::Linear(g) => ink(g.paint(rect)?),
            Self::Radial(g) => ink(g.paint(rect)?),
            Self::Url(img) => match img.pixels() {
                Some(pixels) => {
                    let d = pixels.dimensions();
                    let scale = VectorTransform::scaling(rect.width / f64::from(d.width()), rect.height / f64::from(d.height()));
                    ink(css_image_paint(pixels, scale, rect, VectorImageExtend::Pad)?)
                }
                None => None,
            },
            Self::IconTheme(img) => css_icon_theme_ink(img, rect)?,
            Self::CrossFade(img) => css_cross_fade_ink(img, rect)?,
        })
    }

    pub fn rasterize(&self, width: u32, height: u32, rect: LogicalRect) -> Result<Option<Arc<ImagePixels>>, ToolkitError> {
        match self.draw(rect)? {
            Some(ink) => css_raster(width, height, &[ink]).map(Some),
            None => Ok(None),
        }
    }

    pub(crate) fn attach_services(&mut self, services: &CssImageServices) {
        match self {
            Self::Url(img) if !img.is_attached() => img.attach_pixels(img.load(services.resources.as_ref()).ok().flatten()),
            Self::IconTheme(img) => img.attach(services.icon_theme.as_ref(), services.scale),
            Self::CrossFade(img) => {
                for part in [&mut img.start, &mut img.end].into_iter().flatten() {
                    part.attach_services(services);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn urls(&self, output: &mut Vec<CssUrlImage>) {
        match self {
            Self::Url(img) => output.push(img.clone()),
            Self::CrossFade(img) => {
                for part in [&img.start, &img.end].into_iter().flatten() {
                    part.urls(output);
                }
            }
            _ => {}
        }
    }
}

fn css_image_paint(
    pixels: Arc<ImagePixels>,
    scale: Result<VectorTransform, ToolkitError>,
    rect: LogicalRect,
    extend: VectorImageExtend,
) -> Result<VectorPaint, ToolkitError> {
    let d = pixels.dimensions();
    let crop = PixelRect::new(0, 0, d.width(), d.height()).map_err(|e| paint_err(ErrorKind::InvalidGeometry, "geometry", e))?;
    let tx = scale
        .and_then(|s| s.then(VectorTransform::translation(rect.x, rect.y)?))
        .map_err(|e| paint_err(ErrorKind::InvalidArgument, "transform", e))?;
    let img = VectorImagePaint::new(
        pixels, crop, tx, extend, VectorImageFilter::Bilinear, VectorImageInterpolation::EncodedSource,
    )
    .map_err(|e| paint_err(ErrorKind::Render, "image", e))?;
    Ok(VectorPaint::Image(img))
}

fn css_icon_theme_ink(image: &CssIconThemeImage, rect: LogicalRect) -> Result<Option<CssImageInk>, ToolkitError> {
    let size = rect.width.min(rect.height).floor();
    let Some(theme) = image.theme.as_ref().filter(|_| size >= 1.0) else { return Ok(None); };
    let flags = IconLookupFlags { allow_builtin: true, ..IconLookupFlags::default() };
    let Ok(Some(info)) = theme.lookup_icon_for_scale(&image.name, size as u32, image.scale, flags) else { return Ok(None); };
    let Ok((pixels, _)) = info.load_symbolic(&image.colors) else { return Ok(None); };
    let scale = f64::from(image.scale.max(1));
    let (w, h) = (f64::from(pixels.dimensions().width()) / scale, f64::from(pixels.dimensions().height()) / scale);
    let area = LogicalRect { x: rect.x + (rect.width - w) * 0.5, y: rect.y + (rect.height - h) * 0.5, width: w, height: h };
    let paint = css_image_paint(pixels, VectorTransform::scaling(scale.recip(), scale.recip()), area, VectorImageExtend::Transparent)?;
    Ok(Some(CssImageInk { area, paint }))
}

fn css_cross_fade_ink(image: &CssCrossFadeImage, rect: LogicalRect) -> Result<Option<CssImageInk>, ToolkitError> {
    if image.progress <= 0.0 {
        return image.start.as_deref().map_or(Ok(None), |s| s.draw(rect));
    }
    if image.progress >= 1.0 {
        return image.end.as_deref().map_or(Ok(None), |e| e.draw(rect));
    }
    let (w, h) = (rect.width.ceil() as u32, rect.height.ceil() as u32);
    let local = LogicalRect { x: 0.0, y: 0.0, ..rect };
    let start = image.start.as_deref().map(|s| s.rasterize(w, h, local)).transpose()?.flatten();
    let end = image.end.as_deref().map(|e| e.rasterize(w, h, local)).transpose()?.flatten();
    let dims = PixelDimensions::new(w, h).map_err(|e| paint_err(ErrorKind::InvalidGeometry, "geometry", e))?;
    let mut acc = vec![[0.0_f64; 4]; w as usize * h as usize];
    let unit = f64::from(MAX_COLOR_CHANNEL);
    let mut over = |src: &ImagePixels, alpha: f64| {
        for (dst, px) in acc.iter_mut().zip(src.surface().pixels()) {
            let sa = f64::from(px.alpha) / unit * alpha;
            if sa <= 0.0 {
                continue;
            }
            let sc = [px.red, px.green, px.blue].map(|c| f64::from(c) / unit);
            let inv = 1.0 - sa;
            for c in 0..3 {
                dst[c] = sc[c] * sa + dst[c] * inv;
            }
            dst[3] = sa + dst[3] * inv;
        }
    };
    if let Some(s) = &start { over(s, 1.0 - image.progress); }
    if let Some(e) = &end { over(e, image.progress); }
    let byte = |v: f64| (v.clamp(0.0, 1.0) * unit).round() as u8;
    let pixels = acc
        .into_iter()
        .map(|[r, g, b, a]| if a <= 0.0 { RgbaPixel::TRANSPARENT } else { RgbaPixel::new(byte(r / a), byte(g / a), byte(b / a), byte(a)) })
        .collect();
    let surface = CpuSurface::from_pixels(dims, pixels).map_err(|e| paint_err(ErrorKind::Render, "render", e))?;
    let paint = css_image_paint(Arc::new(ImagePixels::new(surface, RgbProfile::Srgb)), Ok(VectorTransform::IDENTITY), rect, VectorImageExtend::Transparent)?;
    Ok(Some(CssImageInk { area: rect, paint }))
}

fn css_rect_path(rect: LogicalRect) -> Result<Arc<crate::vector_path::FlattenedPath>, ToolkitError> {
    let corners = [[rect.x, rect.y], [rect.x + rect.width, rect.y], [rect.x + rect.width, rect.y + rect.height], [rect.x, rect.y + rect.height]];
    let cmds: Vec<_> = corners
        .into_iter()
        .enumerate()
        .map(|(i, [x, y])| {
            let p = PathPoint::new(x, y).map_err(|e| paint_err(ErrorKind::Io, "path", e))?;
            Ok(if i == 0 { PathCommand::Move(p) } else { PathCommand::Line(p) })
        })
        .collect::<Result<_, ToolkitError>>()?;
    Ok(Arc::new(
        PathSnapshot::from_commands(cmds)
            .and_then(|p| p.flatten(FlattenOptions::default()))
            .map_err(|e| paint_err(ErrorKind::Io, "path", e))?,
    ))
}

fn css_raster(width: u32, height: u32, inks: &[CssImageInk]) -> Result<Arc<ImagePixels>, ToolkitError> {
    let dims = PixelDimensions::new(width, height).map_err(|e| paint_err(ErrorKind::InvalidGeometry, "geometry", e))?;
    let fills: Vec<_> = inks
        .iter()
        .map(|ink| Ok(VectorPaintFill { path: css_rect_path(ink.area)?, paint: ink.paint.clone(), rule: PathFillRule::NonZero }))
        .collect::<Result<_, ToolkitError>>()?;
    let scene = VectorScene::prepare_paints(dims, RgbaPixel::TRANSPARENT, RgbProfile::Srgb, VectorCoverage::FourSamples, &fills)
        .map_err(|e| paint_err(ErrorKind::InvalidArgument, "vector", e))?;
    let surface = crate::vector_cpu::render_vector_cpu(&scene).map_err(|e| paint_err(ErrorKind::Render, "render", e))?;
    Ok(Arc::new(ImagePixels::new(surface, RgbProfile::Srgb)))
}

pub(crate) fn css_palette(text: &str, color: ProfiledColor, scope: &CssColorScope<'_>) -> IconSymbolicColors {
    if text.trim().eq_ignore_ascii_case("default") {
        return IconSymbolicColors { foreground: color, success: None, warning: None, error: None };
    }
    let mut named = Vec::new();
    for item in text.split(',') {
        let Some((name, val)) = item.trim().split_once(char::is_whitespace) else { continue; };
        if let Some(c) = crate::css::parse_color_expr(val, 0).ok().and_then(|e: CssColorExpr| scope.evaluate(&e, color, &mut Vec::new())) {
            named.push((name, c));
        }
    }
    let lookup = |k: &str| Some(named.iter().rev().find(|(n, _)| *n == k).map_or(color, |(_, c)| *c));
    IconSymbolicColors { foreground: color, success: lookup("success"), warning: lookup("warning"), error: lookup("error") }
}

// ---------------------------------------------------------------------------------------------
// Background layers

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CssBackgroundBox {
    #[default]
    Border,
    Padding,
    Content,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CssBackgroundRepeat {
    #[default]
    Repeat,
    Space,
    Round,
    NoRepeat,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CssBackgroundSize {
    Cover,
    Contain,
    Explicit([Option<CssLengthPercent>; 2]),
}

#[derive(Clone, Debug, PartialEq)]
pub struct CssBackgroundLayer {
    pub image: Option<CssImage>,
    pub position: CssPosition,
    pub size: CssBackgroundSize,
    pub repeat: [CssBackgroundRepeat; 2],
    pub origin: CssBackgroundBox,
    pub clip: CssBackgroundBox,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CssBackgroundImage {
    layers: Arc<[CssBackgroundLayer]>,
}

pub(crate) struct CssBackgroundTexts<'t> {
    pub position: &'t str,
    pub size: &'t str,
    pub repeat: &'t str,
    pub origin: &'t str,
    pub clip: &'t str,
}

#[derive(Clone, Debug)]
pub(crate) enum CssBackgroundImageValue {
    Layers(Arc<[Option<CssImageSpec>]>),
    Inherit,
    Initial,
}

pub(crate) fn parse_background_image(
    value: &str,
    offset: usize,
    tables: &mut CssValueTables,
    base: Option<&Arc<str>>,
) -> Result<CssBackgroundImageValue, CssError> {
    let value = value.trim();
    match value.to_ascii_lowercase().as_str() {
        "inherit" => return Ok(CssBackgroundImageValue::Inherit),
        "initial" | "unset" => return Ok(CssBackgroundImageValue::Initial),
        _ => {}
    }
    let layers: Vec<_> = crate::css::css_comma_items(value, offset)?
        .into_iter()
        .map(|item| {
            if item.eq_ignore_ascii_case("none") {
                Ok(None)
            } else {
                parse_css_image(item, offset, tables, base).map(Some)
            }
        })
        .collect::<Result<_, _>>()?;
    Ok(CssBackgroundImageValue::Layers(layers.into()))
}

fn css_box(word: &str) -> Option<CssBackgroundBox> {
    match word.to_ascii_lowercase().as_str() {
        "border-box" => Some(CssBackgroundBox::Border),
        "padding-box" => Some(CssBackgroundBox::Padding),
        "content-box" => Some(CssBackgroundBox::Content),
        _ => None,
    }
}

fn css_repeat(word: &str) -> Option<CssBackgroundRepeat> {
    match word.to_ascii_lowercase().as_str() {
        "repeat" => Some(CssBackgroundRepeat::Repeat),
        "space" => Some(CssBackgroundRepeat::Space),
        "round" => Some(CssBackgroundRepeat::Round),
        "no-repeat" => Some(CssBackgroundRepeat::NoRepeat),
        _ => None,
    }
}

pub(crate) fn parse_repeat(item: &str) -> Option<[CssBackgroundRepeat; 2]> {
    let words: Vec<&str> = item.split_whitespace().collect();
    match words.as_slice() {
        [w] if w.eq_ignore_ascii_case("repeat-x") => Some([CssBackgroundRepeat::Repeat, CssBackgroundRepeat::NoRepeat]),
        [w] if w.eq_ignore_ascii_case("repeat-y") => Some([CssBackgroundRepeat::NoRepeat, CssBackgroundRepeat::Repeat]),
        [w] => css_repeat(w).map(|r| [r; 2]),
        [a, b] => Some([css_repeat(a)?, css_repeat(b)?]),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum CssBackgroundSizeSpec { Cover, Contain, Explicit([Option<CssCalc>; 2]) }

pub(crate) fn parse_size(item: &str, offset: usize) -> Result<CssBackgroundSizeSpec, CssError> {
    let words = crate::css::css_words(item, offset)?;
    let axis = |w: &str| -> Result<Option<CssCalc>, CssError> {
        if w.eq_ignore_ascii_case("auto") { return Ok(None); }
        let v = crate::css::parse_css_numeric(w, offset, CssNumberFlags::LENGTH_PERCENT)?;
        if v.is_negative_literal() { return Err(limit_err()); }
        Ok(Some(v))
    };
    match words.as_slice() {
        [w] if w.eq_ignore_ascii_case("cover") => Ok(CssBackgroundSizeSpec::Cover),
        [w] if w.eq_ignore_ascii_case("contain") => Ok(CssBackgroundSizeSpec::Contain),
        [w] => Ok(CssBackgroundSizeSpec::Explicit([axis(w)?, None])),
        [w, h] => Ok(CssBackgroundSizeSpec::Explicit([axis(w)?, axis(h)?])),
        _ => Err(syntax_err()),
    }
}

pub(crate) fn css_background_layers(
    images: Vec<Option<CssImage>>,
    texts: &CssBackgroundTexts<'_>,
    lengths: CssLengthContext,
) -> Result<(Option<CssBackgroundImage>, CssBackgroundBox), CssError> {
    let items = |t: &str| -> Vec<String> {
        crate::css::css_comma_items(t, 0).map(|v| v.into_iter().map(str::to_owned).collect()).unwrap_or_else(|_| vec![t.to_owned()])
    };
    fn nth(list: &[String], i: usize) -> &str { &list[i % list.len()] }
    let (positions, sizes, repeats, origins, clips) = (
        items(texts.position), items(texts.size), items(texts.repeat), items(texts.origin), items(texts.clip),
    );
    let color_clip = css_box(nth(&clips, images.len().max(1) - 1)).unwrap_or_default();
    if images.iter().all(Option::is_none) { return Ok((None, color_clip)); }
    let mut layers = Vec::with_capacity(images.len());
    for (i, image) in images.into_iter().enumerate() {
        let words = crate::css::css_words(nth(&positions, i), 0).unwrap_or_default();
        let position = parse_position(&words, 0)
            .unwrap_or(CssPositionSpec { x: CssCalc::percent(0.0), y: CssCalc::percent(0.0) })
            .compute(lengths)?;
        let size = match parse_size(nth(&sizes, i), 0).unwrap_or(CssBackgroundSizeSpec::Explicit([None; 2])) {
            CssBackgroundSizeSpec::Cover => CssBackgroundSize::Cover,
            CssBackgroundSizeSpec::Contain => CssBackgroundSize::Contain,
            CssBackgroundSizeSpec::Explicit([w, h]) => CssBackgroundSize::Explicit([
                w.map(|v| lengths.resolve(v)).transpose()?, h.map(|v| lengths.resolve(v)).transpose()?,
            ]),
        };
        layers.push(CssBackgroundLayer {
            image, position, size,
            repeat: parse_repeat(nth(&repeats, i)).unwrap_or_default(),
            origin: css_box(nth(&origins, i)).unwrap_or(CssBackgroundBox::Padding),
            clip: css_box(nth(&clips, i)).unwrap_or_default(),
        });
    }
    Ok((Some(CssBackgroundImage { layers: layers.into() }), color_clip))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CssBackgroundBoxes { pub border: LogicalRect, pub padding: LogicalRect, pub content: LogicalRect }

impl CssBackgroundBoxes {
    pub fn new(border: LogicalRect, borders: [f64; 4], padding: [f64; 4]) -> Self {
        let shrink = |rect: LogicalRect, [t, r, b, l]: [f64; 4]| {
            let axis = |start: f64, size: f64, before: f64, after: f64| {
                let (before, after) = (before.max(0.0), after.max(0.0));
                if size - before - after < 0.0 {
                    let total = before + after;
                    (start + if total > 0.0 { size * before / total } else { 0.0 }, 0.0)
                } else { (start + before, size - before - after) }
            };
            let ((x, width), (y, height)) = (axis(rect.x, rect.width, l, r), axis(rect.y, rect.height, t, b));
            LogicalRect { x, y, width, height }
        };
        let padding_box = shrink(border, borders);
        Self { border, padding: padding_box, content: shrink(padding_box, padding) }
    }

    pub fn get(&self, which: CssBackgroundBox) -> LogicalRect {
        match which { CssBackgroundBox::Border => self.border, CssBackgroundBox::Padding => self.padding, CssBackgroundBox::Content => self.content }
    }
}

#[derive(Clone, Debug)]
pub struct CssBackgroundInk { pub area: LogicalRect, #[allow(dead_code)] pub clip: CssBackgroundBox, pub paint: VectorPaint }

fn css_intersect(a: LogicalRect, b: LogicalRect) -> Option<LogicalRect> {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    let (w, h) = ((a.x + a.width).min(b.x + b.width) - x, (a.y + a.height).min(b.y + b.height) - y);
    (w > 0.0 && h > 0.0).then_some(LogicalRect { x, y, width: w, height: h })
}

impl CssBackgroundImage {
    pub fn layers(&self) -> &[CssBackgroundLayer] { &self.layers }
    pub(crate) fn with_layers(layers: Vec<CssBackgroundLayer>) -> Self { Self { layers: layers.into() } }
    pub(crate) fn with_images(&self, images: Vec<Option<CssImage>>) -> Self {
        Self { layers: self.layers.iter().zip(images).map(|(l, image)| CssBackgroundLayer { image, ..l.clone() }).collect() }
    }
    pub(crate) fn attach_services(&mut self, services: &CssImageServices) {
        let mut layers = self.layers.to_vec();
        for img in layers.iter_mut().filter_map(|l| l.image.as_mut()) { img.attach_services(services); }
        self.layers = layers.into();
    }
    pub(crate) fn urls(&self) -> Vec<CssUrlImage> {
        let mut urls = Vec::new();
        for img in self.layers.iter().filter_map(|l| l.image.as_ref()) { img.urls(&mut urls); }
        urls
    }
}

pub(crate) fn css_background_inks(
    color: ProfiledColor, color_clip: CssBackgroundBox, image: Option<&CssBackgroundImage>, boxes: &CssBackgroundBoxes,
) -> Result<Vec<CssBackgroundInk>, ToolkitError> {
    let mut inks = Vec::new();
    let color_area = boxes.get(color_clip);
    if color.alpha() > 0.0 && color_area.width > 0.0 && color_area.height > 0.0 {
        inks.push(CssBackgroundInk { area: color_area, clip: color_clip, paint: VectorPaint::Solid(color) });
    }
    if let Some(image) = image {
        for layer in image.layers.iter().rev() {
            if let Some(ink) = css_layer_ink(layer, boxes)? { inks.push(ink); }
        }
    }
    Ok(inks)
}

fn css_layer_ink(layer: &CssBackgroundLayer, boxes: &CssBackgroundBoxes) -> Result<Option<CssBackgroundInk>, ToolkitError> {
    let Some(image) = &layer.image else { return Ok(None); };
    let (origin, clip) = (boxes.get(layer.origin), boxes.get(layer.clip));
    let (width, height) = (origin.width, origin.height);
    if !(width > 0.0 && height > 0.0) { return Ok(None); }
    let [mut iw, mut ih] = css_layer_size(layer.size, image, width, height);
    if !(iw > 0.0 && ih > 0.0) { return Ok(None); }
    let [mut rx, mut ry] = layer.repeat;
    if iw == width { rx = CssBackgroundRepeat::NoRepeat; }
    if ih == height { ry = CssBackgroundRepeat::NoRepeat; }
    let ink = if rx == CssBackgroundRepeat::NoRepeat && ry == CssBackgroundRepeat::NoRepeat {
        let tile = LogicalRect { x: origin.x + layer.position.x.resolve(width - iw), y: origin.y + layer.position.y.resolve(height - ih), width: iw, height: ih };
        image.draw(tile)?.map(|i| (i.area, i.paint))
    } else {
        if rx == CssBackgroundRepeat::Round {
            let n = (width / iw).round().max(1.0);
            if ry != CssBackgroundRepeat::Round { ih *= width / (iw * n); }
            iw = width / n;
        }
        if ry == CssBackgroundRepeat::Round {
            let n = (height / ih).round().max(1.0);
            if rx != CssBackgroundRepeat::Round { iw *= height / (ih * n); }
            ih = height / n;
        }
        let tile_dim = |rep: CssBackgroundRepeat, box_sz: f64, img_sz: f64| {
            if rep == CssBackgroundRepeat::Space {
                let n = (box_sz / img_sz).floor();
                if n > 0.0 { (box_sz / n).round() } else { 0.0 }
            } else { img_sz.round() }
        };
        let (sw, sh) = (tile_dim(rx, width, iw), tile_dim(ry, height, ih));
        if sw < 1.0 || sh < 1.0 { return Ok(None); }
        let tile = LogicalRect { x: 0.5 * (sw - iw), y: 0.5 * (sh - ih), width: iw, height: ih };
        let Some(pixels) = image.rasterize(sw as u32, sh as u32, tile)? else { return Ok(None); };
        let (x, y) = (origin.x + layer.position.x.resolve(width - iw), origin.y + layer.position.y.resolve(height - ih));
        let paint = css_image_paint(pixels, Ok(VectorTransform::IDENTITY), LogicalRect { x, y, width: sw, height: sh }, VectorImageExtend::Repeat)?;
        let (fx, fw) = if rx == CssBackgroundRepeat::NoRepeat { (x, iw) } else { (origin.x, width) };
        let (fy, fh) = if ry == CssBackgroundRepeat::NoRepeat { (y, ih) } else { (origin.y, height) };
        Some((LogicalRect { x: fx, y: fy, width: fw, height: fh }, paint))
    };
    Ok(ink.and_then(|(area, paint)| css_intersect(area, clip).map(|area| CssBackgroundInk { area, clip: layer.clip, paint })))
}

fn css_layer_size(size: CssBackgroundSize, image: &CssImage, w: f64, h: f64) -> [f64; 2] {
    match size {
        CssBackgroundSize::Cover | CssBackgroundSize::Contain => {
            let aspect = image.intrinsic_size().aspect;
            if aspect <= 0.0 { return [w, h]; }
            if (size == CssBackgroundSize::Cover) ^ (aspect < w / h) { [w, w / aspect] } else { [h * aspect, h] }
        }
        CssBackgroundSize::Explicit([x, y]) => {
            let (x, y) = (x.map(|v| v.resolve(w)), y.map(|v| v.resolve(h)));
            if x.is_some_and(|v| v <= 0.0) || y.is_some_and(|v| v <= 0.0) { return [0.0, 0.0]; }
            image.concrete_size([x.unwrap_or(0.0), y.unwrap_or(0.0)], [w, h])
        }
    }
}

pub(crate) fn css_background_fills(inks: Vec<CssBackgroundInk>, clip: Option<VectorClipRect>) -> Result<Vec<VectorClippedPaintFill>, ToolkitError> {
    inks.into_iter().map(|ink| Ok(VectorClippedPaintFill {
        fill: VectorPaintFill { path: css_rect_path(ink.area)?, paint: ink.paint, rule: PathFillRule::NonZero }, clip,
    })).collect()
}

pub(crate) fn css_ink_clip(ink: &CssBackgroundInk) -> Result<VectorClipRect, ToolkitError> {
    VectorClipRect::new(ink.area.x, ink.area.y, ink.area.x + ink.area.width, ink.area.y + ink.area.height)
        .map_err(|e| paint_err(ErrorKind::InvalidArgument, "vector", e))
}
