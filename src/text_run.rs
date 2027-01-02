//! Module: hex_toolkit.text_run
//! Purpose: Own scalar or clustered glyph placements and prepare ordered fills.
//! Created: 2026-10-05
//! Architecture: Owned Font data supplies spans, metrics and outlines; scalar mapping and
//! HarfRust shaping share checked curve preparation with per-glyph overlap compositing.

#![deny(unsafe_code)]

use crate::color::ProfiledColor;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::font::{ColorGlyph, ColorGlyphBitmap, Font, GlyphId};
use crate::font_kerning::LegacyKerning;
use crate::vector_path::{
    FlattenOptions, FlattenedPath, PathBounds, PathBuilder, PathCommand, PathCoverageMask,
    PathFillRule, PathPoint, PathSubpixelOrder,
};
use crate::vector_render::VectorFill;
use crate::vector_transform::VectorTransform;
use std::cell::{Cell, RefCell};
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
pub(crate) struct TextRunByteOffset {
    pub byte_offset: usize,
    pub character: Option<char>,
    pub missing: bool,
}

impl fmt::Display for TextRunByteOffset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "byte_offset={}, character={:?}, missing={}", self.byte_offset, self.character, self.missing)
    }
}

impl std::error::Error for TextRunByteOffset {}

pub(crate) fn text_run_offset_error(byte_offset: usize, character: Option<char>, missing: bool) -> ToolkitError {
    let (kind, tag) = if missing { (ErrorKind::NotFound, "text run: missing glyph") } else { (ErrorKind::Unsupported, "text run: control character") };
    ToolkitError::with_source(ErrorDomain::Text, kind, tag, TextRunByteOffset { byte_offset, character, missing })
}

fn overflow_err() -> TextRunError { ToolkitError::new(ErrorDomain::Text, ErrorKind::Overflow, "text run: arithmetic overflow") }
fn invalid_out_err() -> TextRunError { ToolkitError::new(ErrorDomain::Text, ErrorKind::InvalidArgument, "text run: invalid shaped output") }
fn cfg_err(msg: &str) -> TextRunError { ToolkitError::message(ErrorDomain::Text, ErrorKind::Io, format!("text run: shaping configuration: {msg}")) }

pub(crate) const TEXT_LAYOUT_UNITS: i32 = 1024;
const LETTER_SPACING_LIGATURE_TAGS: [[u8; 4]; 4] = [*b"liga", *b"clig", *b"dlig", *b"hlig"];
const CHANNEL_MAX: f64 = 255.0;
const MAX_COLOR_BITMAP_OUTPUT_PIXELS: usize = 1024 * 1024;
const HEX_BOX_MINI_SIZE_DIVISOR: f64 = 2.2;
const HEX_BOX_SINGLE_ROW_MINI_SIZE: f64 = 6.0;
const HEX_BOX_PAD_DIVISOR: f64 = 43.0;
const HEX_BOX_HINT_EPSILON: f64 = 1.0e-9;
const HEX_BOX_FALLBACK_HEIGHT: f64 = 14.0;
const HEX_BOX_ROWS: usize = 2;
const HEX_BOX_DIGITS: &str = "0123456789ABCDEF";
pub(crate) const HEX_BOX_MONOSPACE_FAMILY: &str = "monospace";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum GlyphAntialias { #[default] Gray, None, Subpixel(PathSubpixelOrder) }

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum GlyphHintStyle { #[default] None, Slight, Medium, Full }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GlyphRasterOptions {
    pub antialias: GlyphAntialias,
    pub hint_style: GlyphHintStyle,
    pub hint_metrics: bool,
}

impl GlyphRasterOptions {
    pub(crate) const fn coverage_mask(self) -> PathCoverageMask {
        match self.antialias {
            GlyphAntialias::Gray => PathCoverageMask::Area,
            GlyphAntialias::None => PathCoverageMask::Center,
            GlyphAntialias::Subpixel(order) => PathCoverageMask::Subpixel(order),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum MissingGlyphPolicy { #[default] Reject, Notdef }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TextKerningPolicy { #[default] Disabled, LegacyIfPresent }

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TextRunOptions {
    pub baseline: PathPoint,
    pub font_size: f64,
    pub missing_glyphs: MissingGlyphPolicy,
    pub kerning: TextKerningPolicy,
}

pub(crate) type TextRunError = crate::error::ToolkitError;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TextGlyph {
    pub glyph: GlyphId,
    pub character: char,
    pub byte_start: usize,
    pub byte_end: usize,
    pub baseline: PathPoint,
    pub advance: f64,
    pub kerning_before: f64,
    pub substituted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TextLineMetrics {
    pub ascent: f64,
    pub descent: f64,
    pub line_gap: f64,
    pub baseline_stride: f64,
}

impl TextLineMetrics {
    pub(crate) fn hinted(self, raster: GlyphRasterOptions) -> Self {
        if !raster.hint_metrics { return self; }
        let (ascent, descent, line_gap) = (self.ascent.ceil(), self.descent.floor(), self.line_gap.round());
        Self { ascent, descent, line_gap, baseline_stride: ascent - descent + line_gap }
    }
}

pub(crate) struct TextRun {
    font: Arc<Font>,
    text: String,
    options: TextRunOptions,
    glyphs: Vec<TextGlyph>,
    font_to_logical: f64,
    advance: f64,
    empty_glyph: Option<usize>,
}

impl TextRun {
    pub fn from_text(font: Arc<Font>, text: &str, options: TextRunOptions) -> Result<Self, TextRunError> {
        let font_to_logical = font_scale(&font, options.font_size)?;
        let mut glyphs = Vec::with_capacity(text.len());
        let kerning = match options.kerning {
            TextKerningPolicy::Disabled => None,
            TextKerningPolicy::LegacyIfPresent => LegacyKerning::from_font(&font)?,
        };
        let mut previous = None;
        for (byte_start, character) in text.char_indices() {
            if character.is_control() { return Err(text_run_offset_error(byte_start, Some(character), false)); }
            let (glyph, substituted) = match font.glyph_for_char(character)? {
                Some(g) => (g, false),
                None if options.missing_glyphs == MissingGlyphPolicy::Notdef => (GlyphId::new(0), true),
                None => return Err(text_run_offset_error(byte_start, Some(character), true)),
            };
            let advance = f64::from(font.glyph_metrics(glyph)?.advance_width) * font_to_logical;
            let kerning_before = match (kerning.as_ref(), previous) {
                (Some(table), Some(prev)) => f64::from(table.horizontal(prev, glyph)?) * font_to_logical,
                _ => 0.0,
            };
            glyphs.push(TextGlyph {
                glyph, character, byte_start, byte_end: byte_start + character.len_utf8(),
                baseline: options.baseline, advance, kerning_before, substituted,
            });
            previous = Some(glyph);
        }
        let advance = place_scalar_glyphs(&mut glyphs, options.baseline)?;
        Ok(Self { font, text: text.to_owned(), options, glyphs, font_to_logical, advance, empty_glyph: None })
    }

    pub fn font(&self) -> &Arc<Font> { &self.font }
    pub fn text(&self) -> &str { &self.text }
    pub const fn options(&self) -> TextRunOptions { self.options }
    pub fn glyphs(&self) -> &[TextGlyph] { &self.glyphs }
    pub const fn advance(&self) -> f64 { self.advance }

    pub fn reposition(mut self, baseline: PathPoint) -> Result<Self, TextRunError> {
        place_scalar_glyphs(&mut self.glyphs, baseline)?;
        self.options.baseline = baseline;
        Ok(self)
    }

    pub(crate) fn slice_for_layout(&self, range: Range<usize>) -> Result<Self, TextRunError> {
        let text = self.text.get(range.clone()).ok_or_else(overflow_err)?;
        let first = self.glyphs.partition_point(|g| g.byte_start < range.start);
        let last = self.glyphs.partition_point(|g| g.byte_end <= range.end);
        let mut glyphs = self.glyphs.get(first..last).ok_or_else(overflow_err)?.to_vec();
        for g in &mut glyphs { g.byte_start -= range.start; g.byte_end -= range.start; }
        if let Some(f) = glyphs.first_mut() { f.kerning_before = 0.0; }
        let advance = place_scalar_glyphs(&mut glyphs, self.options.baseline)?;
        Ok(Self {
            font: self.font.clone(), text: text.to_owned(), options: self.options, glyphs,
            font_to_logical: self.font_to_logical, advance,
            empty_glyph: self.empty_glyph.filter(|&i| i >= first && i < last).map(|i| i - first),
        })
    }

    pub(crate) fn collapse_final_space_for_layout(mut self) -> Result<Self, TextRunError> {
        let Some(index) = self.glyphs.len().checked_sub(1) else { return Ok(self); };
        let glyph = &mut self.glyphs[index];
        if !glyph.character.is_whitespace() { return Ok(self); }
        self.advance -= glyph.advance;
        glyph.advance = 0.0;
        self.empty_glyph = Some(index);
        if !self.advance.is_finite() { return Err(overflow_err()); }
        Ok(self)
    }

    pub(crate) fn glyph_range_ink_bounds(&self, range: Range<usize>) -> Result<Option<PathBounds>, TextRunError> {
        let glyphs = self.glyphs.get(range.clone()).ok_or_else(invalid_out_err)?;
        glyph_ink_bounds(
            glyphs.iter().enumerate()
                .filter(|(i, _)| self.empty_glyph != Some(range.start + *i))
                .map(|(_, g)| (self.font.as_ref(), self.font_to_logical, g.glyph, g.baseline)),
        )
    }

    pub(crate) fn line_metrics(&self) -> TextLineMetrics {
        let m = self.font.metrics();
        let (a, d, g) = (f64::from(m.ascent) * self.font_to_logical, f64::from(m.descent) * self.font_to_logical, f64::from(m.line_gap) * self.font_to_logical);
        TextLineMetrics { ascent: a, descent: d, line_gap: g, baseline_stride: a - d + g }
    }

    pub fn vector_fills(&self, options: FlattenOptions, color: ProfiledColor) -> Result<Vec<VectorFill>, TextRunError> {
        prepare_glyph_fills(
            self.glyphs.iter().enumerate()
                .filter(|(i, _)| self.empty_glyph != Some(*i))
                .map(|(_, g)| (self.font.as_ref(), self.font_to_logical, g.glyph, g.baseline, color)),
            options, GlyphRasterOptions::default(),
        )
    }

    pub(crate) fn vector_fills_with_colors(&self, options: FlattenOptions, colors: &[ProfiledColor]) -> Result<Vec<VectorFill>, TextRunError> {
        if colors.len() != self.glyphs.len() { return Err(invalid_out_err()); }
        prepare_glyph_fills(
            self.glyphs.iter().zip(colors).enumerate()
                .filter(|(i, _)| self.empty_glyph != Some(*i))
                .map(|(_, (g, c))| (self.font.as_ref(), self.font_to_logical, g.glyph, g.baseline, *c)),
            options, GlyphRasterOptions::default(),
        )
    }
}

fn place_scalar_glyphs(glyphs: &mut [TextGlyph], baseline: PathPoint) -> Result<f64, TextRunError> {
    let mut advance = 0.0;
    for g in glyphs {
        let cur = advance + g.kerning_before;
        g.baseline = PathPoint::new(baseline.x() + cur, baseline.y())?;
        advance = cur + g.advance;
        if !advance.is_finite() { return Err(overflow_err()); }
    }
    PathPoint::new(baseline.x() + advance, baseline.y())?;
    Ok(advance)
}

fn font_scale(font: &Font, font_size: f64) -> Result<f64, TextRunError> {
    if !font_size.is_finite() || font_size < 0.0 {
        return Err(ToolkitError::new(ErrorDomain::Text, ErrorKind::InvalidGeometry, "text run: invalid size"));
    }
    let scale = font_size / f64::from(font.units_per_em());
    if !scale.is_finite() { return Err(overflow_err()); }
    Ok(scale)
}

fn glyph_ink_bounds<'a>(placements: impl Iterator<Item = (&'a Font, f64, GlyphId, PathPoint)>) -> Result<Option<PathBounds>, TextRunError> {
    let mut bounds: Option<PathBounds> = None;
    for (font, scale, glyph, baseline) in placements {
        if scale == 0.0 { continue; }
        let pixel_size = scale * f64::from(font.units_per_em());
        if let Some(ink) = color_glyph_bounds(font, scale, glyph, baseline, pixel_size)? {
            bounds = Some(bounds.map_or(ink, |c| c.union(ink)));
            continue;
        }
        let transform = VectorTransform::new(scale, 0.0, 0.0, -scale, baseline.x(), baseline.y())?;
        if let Some(ink) = font.glyph_outline(glyph)?.path().transformed(transform)?.curve_bounds() {
            bounds = Some(bounds.map_or(ink, |c| c.union(ink)));
        }
    }
    Ok(bounds)
}

fn prepare_glyph_fills<'a>(
    placements: impl Iterator<Item = (&'a Font, f64, GlyphId, PathPoint, ProfiledColor)>,
    options: FlattenOptions,
    raster: GlyphRasterOptions,
) -> Result<Vec<VectorFill>, TextRunError> {
    options.validate()?;
    let options = FlattenOptions { tolerance: options.tolerance.min(1.0 / 64.0), ..options };
    let mut fills = Vec::new();
    for (font, scale, glyph, baseline, color) in placements {
        if scale == 0.0 { continue; }
        let origin = [baseline.x(), baseline.y()];
        let pixel_size = scale * f64::from(font.units_per_em());
        let layers = match font.color_glyph(glyph, pixel_size)? {
            Some(ColorGlyph::Bitmap(bitmap)) => {
                fills.extend(color_bitmap_fills(&bitmap, origin, pixel_size, options)?);
                continue;
            }
            Some(ColorGlyph::Layers(layers)) => layers.into_iter()
                .map(|l| Ok((l.glyph, layer_color(l.color, color)?)))
                .collect::<Result<Vec<_>, TextRunError>>()?,
            None => vec![(glyph, color)],
        };
        for (glyph, color) in layers {
            let Some(shape) = cached_glyph_shape(font, glyph, scale, options, raster)? else { continue };
            let path = shape.translated(origin[0], origin[1])?;
            if path.fill_edge_count() != 0 {
                fills.push(VectorFill { path: Arc::new(path), color, rule: PathFillRule::NonZero });
            }
        }
    }
    Ok(fills)
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
struct GlyphShapeKey {
    font: u64, glyph: GlyphId, scale: u64, tolerance: u64, depth: u8, mask: PathCoverageMask, hint: GlyphHintStyle,
}

const GLYPH_SHAPE_SHARDS: usize = 16;
const GLYPH_SHAPE_SHARD_LIMIT: usize = 1_024;
type GlyphShapeMap = std::collections::HashMap<GlyphShapeKey, Option<Arc<FlattenedPath>>>;

fn glyph_shape_shards() -> &'static [std::sync::RwLock<GlyphShapeMap>; GLYPH_SHAPE_SHARDS] {
    static SHARDS: std::sync::OnceLock<[std::sync::RwLock<GlyphShapeMap>; GLYPH_SHAPE_SHARDS]> = std::sync::OnceLock::new();
    SHARDS.get_or_init(|| std::array::from_fn(|_| std::sync::RwLock::new(GlyphShapeMap::new())))
}

pub fn cached_glyph_shape_count() -> usize {
    glyph_shape_shards().iter().map(|s| s.read().unwrap_or_else(|e| e.into_inner()).len()).sum()
}

fn cached_glyph_shape(
    font: &Font, glyph: GlyphId, scale: f64, options: FlattenOptions, raster: GlyphRasterOptions,
) -> Result<Option<Arc<FlattenedPath>>, TextRunError> {
    use std::hash::{Hash, Hasher};
    let mask = raster.coverage_mask();
    static NEXT_SHAPE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let key = GlyphShapeKey {
        font: font.id(), glyph, scale: scale.to_bits(), tolerance: options.tolerance.to_bits(),
        depth: options.maximum_depth, mask, hint: raster.hint_style,
    };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut h);
    let shard = &glyph_shape_shards()[(h.finish() as usize) & (GLYPH_SHAPE_SHARDS - 1)];
    if let Some(known) = shard.read().unwrap_or_else(|e| e.into_inner()).get(&key).cloned() {
        return Ok(known);
    }
    let mut path = font.glyph_outline(glyph)?
        .path()
        .transformed(VectorTransform::new(scale, 0.0, 0.0, -scale, 0.0, 0.0)?)?
        .flatten(options)?
        .with_coverage_mask(mask);
    path.glyph_hinted = raster.hint_style != GlyphHintStyle::None;
    let shape = if path.fill_edge_count() == 0 {
        None
    } else {
        path.glyph_origin = Some(PathPoint::new(0.0, 0.0)?);
        path.glyph_shape = NEXT_SHAPE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Some(Arc::new(path))
    };
    let mut shapes = shard.write().unwrap_or_else(|e| e.into_inner());
    if shapes.len() >= GLYPH_SHAPE_SHARD_LIMIT { shapes.clear(); }
    shapes.insert(key, shape.clone());
    Ok(shape)
}

fn layer_color(palette: Option<crate::surface::RgbaPixel>, text: ProfiledColor) -> Result<ProfiledColor, TextRunError> {
    match palette {
        None => Ok(text),
        Some(p) => color_from_pixel(p.red, p.green, p.blue, f64::from(p.alpha) / CHANNEL_MAX),
    }
}

fn color_from_pixel(red: u8, green: u8, blue: u8, alpha: f64) -> Result<ProfiledColor, TextRunError> {
    ProfiledColor::new([red, green, blue].map(|c| f64::from(c) / CHANNEL_MAX), alpha, crate::color::RgbProfile::Srgb)
        .map_err(|_| invalid_out_err())
}

fn color_glyph_bounds(font: &Font, scale: f64, glyph: GlyphId, baseline: PathPoint, pixel_size: f64) -> Result<Option<PathBounds>, TextRunError> {
    match font.color_glyph(glyph, pixel_size)? {
        None => Ok(None),
        Some(ColorGlyph::Bitmap(b)) => {
            let s = pixel_size / f64::from(b.pixels_per_em.max(1));
            let (left, top) = (baseline.x() + f64::from(b.left) * s, baseline.y() - f64::from(b.top) * s);
            Ok(PathBounds::from_corners(
                PathPoint::new(left, top)?,
                PathPoint::new(left + f64::from(b.dimensions.width()) * s, top + f64::from(b.dimensions.height()) * s)?,
            ))
        }
        Some(ColorGlyph::Layers(layers)) => {
            let transform = VectorTransform::new(scale, 0.0, 0.0, -scale, baseline.x(), baseline.y())?;
            let mut bounds: Option<PathBounds> = None;
            for layer in layers {
                if let Some(ink) = font.glyph_outline(layer.glyph)?.path().transformed(transform)?.curve_bounds() {
                    bounds = Some(bounds.map_or(ink, |c| c.union(ink)));
                }
            }
            Ok(bounds)
        }
    }
}

fn color_bitmap_fills(bitmap: &ColorGlyphBitmap, origin: [f64; 2], pixel_size: f64, options: FlattenOptions) -> Result<Vec<VectorFill>, TextRunError> {
    let scale = pixel_size / f64::from(bitmap.pixels_per_em.max(1));
    let (width, height) = (bitmap.dimensions.width(), bitmap.dimensions.height());
    if !scale.is_finite() || scale <= 0.0 || width == 0 || height == 0 { return Ok(Vec::new()); }
    let (left, top) = (origin[0] + f64::from(bitmap.left) * scale, origin[1] - f64::from(bitmap.top) * scale);
    let (right, bottom) = (left + f64::from(width) * scale, top + f64::from(height) * scale);
    let (cols, rows) = ((right.ceil() - left.floor()) as usize, (bottom.ceil() - top.floor()) as usize);
    if cols.saturating_mul(rows) > MAX_COLOR_BITMAP_OUTPUT_PIXELS { return Err(overflow_err()); }
    let span = |cell: f64, start: f64, count: u32| {
        let first = ((cell - start) / scale).floor().max(0.0) as u32;
        let last = (((cell + 1.0 - start) / scale).ceil().max(0.0) as u32).min(count);
        (first..last).map(move |i| {
            let lo = (start + f64::from(i) * scale).max(cell);
            let hi = (start + f64::from(i + 1) * scale).min(cell + 1.0);
            (i, (hi - lo).max(0.0))
        })
    };
    let mut fills = Vec::new();
    for row in 0..rows {
        let y = top.floor() + row as f64;
        let mut run: Option<(f64, [u8; 4])> = None;
        for col in 0..=cols {
            let x = left.floor() + col as f64;
            let cell = (col < cols).then(|| {
                let mut sums = [0.0f64; 4];
                for (sy, wy) in span(y, top, height) {
                    for (sx, wx) in span(x, left, width) {
                        let p = bitmap.pixels[(sy * width + sx) as usize];
                        let w = wx * wy * f64::from(p.alpha) / CHANNEL_MAX;
                        sums[0] += w * f64::from(p.red);
                        sums[1] += w * f64::from(p.green);
                        sums[2] += w * f64::from(p.blue);
                        sums[3] += w;
                    }
                }
                let a = sums[3].min(1.0);
                (a > 0.0).then(|| {
                    let ch = |s: f64| (s / sums[3]).round().clamp(0.0, CHANNEL_MAX) as u8;
                    [ch(sums[0]), ch(sums[1]), ch(sums[2]), (a * CHANNEL_MAX).round() as u8]
                })
            }).flatten();
            if run.is_some_and(|(_, v)| Some(v) != cell) {
                let (start, v) = run.take().expect("open bitmap run");
                let mut b = PathBuilder::new();
                for cmd in [
                    PathCommand::Move(PathPoint::new(start, y)?), PathCommand::Line(PathPoint::new(x, y)?),
                    PathCommand::Line(PathPoint::new(x, y + 1.0)?), PathCommand::Line(PathPoint::new(start, y + 1.0)?),
                    PathCommand::Close,
                ] { b.push(cmd)?; }
                fills.push(VectorFill {
                    path: Arc::new(b.snapshot().flatten(options)?),
                    color: color_from_pixel(v[0], v[1], v[2], f64::from(v[3]) / CHANNEL_MAX)?,
                    rule: PathFillRule::NonZero,
                });
            }
            if run.is_none() { run = cell.map(|v| (x, v)); }
        }
    }
    Ok(fills)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextShapeDirection { LeftToRight, RightToLeft }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ShapedGlyphInput {
    pub glyph: GlyphId,
    pub byte_cluster: usize,
    pub x_advance: i32,
    pub y_advance: i32,
    pub x_offset: i32,
    pub y_offset: i32,
    pub unsafe_to_break: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapedTextRunOptions {
    pub baseline: PathPoint,
    pub font_size: f64,
    pub direction: TextShapeDirection,
    pub missing_glyphs: MissingGlyphPolicy,
}

impl ShapedTextRunOptions {
    pub const fn new(baseline: PathPoint, font_size: f64, direction: TextShapeDirection) -> Self {
        Self { baseline, font_size, direction, missing_glyphs: MissingGlyphPolicy::Reject }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapedTextGlyph {
    pub source: ShapedGlyphInput,
    pub byte_end: usize,
    pub baseline: PathPoint,
}

#[derive(Clone, Copy, Default)]
struct GlyphSpacing { advance: f64, offset: f64 }

enum InertRun { Tab, HexBoxes(Arc<TextHexBoxMetrics>) }

pub struct ShapedTextRun {
    font: Arc<Font>,
    fallback_fonts: Vec<Arc<Font>>,
    glyph_faces: Vec<u16>,
    text: String,
    options: ShapedTextRunOptions,
    glyphs: Vec<ShapedTextGlyph>,
    font_to_logical: f64,
    advance_units: [i64; 2],
    shaping: Option<TextShapingConfig>,
    spacing: Vec<GlyphSpacing>,
    letter_adjustments: Vec<GlyphSpacing>,
    empty_glyph: Option<usize>,
    tab_glyphs: Vec<usize>,
    inert: Option<InertRun>,
}

pub struct TextHexBoxMetrics {
    mini_font: Arc<Font>,
    mini_scale: f64,
    rows: usize,
    pad: f64,
    digit_width: f64,
    digit_height: f64,
    box_height: f64,
    box_descent: f64,
    raster: GlyphRasterOptions,
}

impl TextHexBoxMetrics {
    pub fn new(font: &Font, font_size: f64, mini_font: Arc<Font>, raster: GlyphRasterOptions) -> Result<Self, TextRunError> {
        let hint = |v: f64| if raster.hint_metrics { (v - HEX_BOX_HINT_EPSILON).ceil() } else { v };
        let mut mini_size = hint(font_size / HEX_BOX_MINI_SIZE_DIVISOR);
        let mut rows = HEX_BOX_ROWS;
        if raster.hint_metrics && mini_size < HEX_BOX_SINGLE_ROW_MINI_SIZE {
            rows = 1;
            mini_size = (font_size - 1.0).clamp(0.0, HEX_BOX_SINGLE_ROW_MINI_SIZE);
        }
        let mini_scale = font_scale(&mini_font, mini_size)?;
        let origin = PathPoint::new(0.0, 0.0)?;
        let (mut digit_width, mut digit_height) = (0.0f64, 0.0f64);
        for d in HEX_BOX_DIGITS.chars() {
            if let Some(g) = mini_font.glyph_for_char(d)? {
                if let Some(ink) = glyph_ink_bounds(std::iter::once((mini_font.as_ref(), mini_scale, g, origin)))? {
                    digit_width = digit_width.max(ink.maximum().x() - ink.minimum().x());
                    digit_height = digit_height.max(ink.maximum().y() - ink.minimum().y());
                }
            }
        }
        let scale = font_scale(font, font_size)?;
        let m = font.metrics();
        let line = TextLineMetrics { ascent: f64::from(m.ascent) * scale, descent: f64::from(m.descent) * scale, line_gap: 0.0, baseline_stride: 0.0 }.hinted(raster);
        let (mut ascent, mut descent) = (line.ascent, -line.descent);
        if ascent + descent <= 0.0 { (ascent, descent) = (HEX_BOX_FALLBACK_HEIGHT, 0.0); }
        let height = ascent + descent;
        let pad = hint((height / HEX_BOX_PAD_DIVISOR).min(mini_size));
        let (digit_width, digit_height) = (hint(digit_width), hint(digit_height));
        let box_height = 3.0 * pad + rows as f64 * (pad + digit_height);
        let box_descent = if rows == 1 || box_height <= ascent { 2.0 * pad }
            else if box_height <= height - 2.0 * pad { 2.0 * pad + box_height - ascent }
            else { descent * box_height / height };
        if !box_height.is_finite() || !box_descent.is_finite() { return Err(overflow_err()); }
        Ok(Self { mini_font, mini_scale, rows, pad, digit_width, digit_height, box_height, box_descent, raster })
    }

    pub fn width(&self, character: char) -> f64 {
        let (_, _, cols) = hex_box_label(character, self.rows);
        5.0 * self.pad + cols as f64 * (self.digit_width + self.pad)
    }

    fn frame(&self, baseline: PathPoint, width: f64) -> [f64; 4] {
        [
            baseline.x() + 1.5 * self.pad,
            baseline.y() + self.box_descent - self.box_height + 0.5 * self.pad,
            width - 3.0 * self.pad,
            self.box_height - self.pad,
        ]
    }

    fn fills(&self, ch: char, baseline: PathPoint, width: f64, options: FlattenOptions, color: ProfiledColor) -> Result<Vec<VectorFill>, TextRunError> {
        let [x, y, fw, fh] = self.frame(baseline, width);
        let half = self.pad / 2.0;
        let mut path = PathBuilder::new();
        for [l, t, r, b] in [[x - half, y - half, x + fw + half, y + fh + half], [x + half, y + half, x + fw - half, y + fh - half]] {
            if r <= l || b <= t { continue; }
            for cmd in [
                PathCommand::Move(PathPoint::new(l, t)?), PathCommand::Line(PathPoint::new(r, t)?),
                PathCommand::Line(PathPoint::new(r, b)?), PathCommand::Line(PathPoint::new(l, b)?), PathCommand::Close,
            ] { path.push(cmd)?; }
        }
        let mut fills = Vec::new();
        let frame = path.snapshot().flatten(options)?;
        if frame.fill_edge_count() != 0 {
            fills.push(VectorFill { path: Arc::new(frame), color, rule: PathFillRule::EvenOdd });
        }
        let (label, rows, cols) = hex_box_label(ch, self.rows);
        let (left, bottom) = (baseline.x() + 3.0 * self.pad, baseline.y() + self.box_descent - 2.0 * self.pad);
        let mut placements = Vec::with_capacity(label.len());
        for (i, digit) in label.chars().enumerate() {
            let Some(g) = self.mini_font.glyph_for_char(digit)? else { continue };
            let origin = PathPoint::new(
                left + (i % cols) as f64 * (self.digit_width + self.pad),
                bottom - (rows - 1 - i / cols) as f64 * (self.digit_height + self.pad),
            )?;
            placements.push((self.mini_font.as_ref(), self.mini_scale, g, origin, color));
        }
        fills.extend(prepare_glyph_fills(placements.into_iter(), options, self.raster)?);
        Ok(fills)
    }
}

pub(crate) fn hex_box_label(character: char, rows: usize) -> (String, usize, usize) {
    match character {
        '\u{2028}' => ("LS".to_owned(), 1, 2),
        '\u{2029}' => ("PS".to_owned(), 1, 2),
        _ if u32::from(character) > u32::from(u16::MAX) => (format!("{:06X}", u32::from(character)), rows, 6 / rows),
        _ => (format!("{:04X}", u32::from(character)), rows, 4 / rows),
    }
}

impl ShapedTextRun {
    pub(crate) fn from_glyphs(font: Arc<Font>, text: &str, options: ShapedTextRunOptions, output: &[ShapedGlyphInput]) -> Result<Self, TextRunError> {
        Self::from_face_glyphs(font, FallbackGlyphs::default(), text, options, output)
    }

    fn from_face_glyphs(font: Arc<Font>, fallback: FallbackGlyphs, text: &str, options: ShapedTextRunOptions, output: &[ShapedGlyphInput]) -> Result<Self, TextRunError> {
        let font_to_logical = font_scale(&font, options.font_size)?;
        reject_controls(text)?;
        if !fallback.faces.is_empty() && fallback.faces.len() != output.len() { return Err(invalid_out_err()); }
        let mut previous = None;
        for (i, g) in output.iter().enumerate() {
            let gf = match fallback.faces.get(i).copied().unwrap_or(0) {
                0 => &font,
                face => fallback.fonts.get(usize::from(face) - 1).ok_or_else(invalid_out_err)?,
            };
            if g.glyph.value() >= gf.glyph_count() || g.byte_cluster >= text.len() || !text.is_char_boundary(g.byte_cluster) {
                return Err(invalid_out_err());
            }
            if let Some(prev) = previous {
                let ordered = match options.direction {
                    TextShapeDirection::LeftToRight => prev <= g.byte_cluster,
                    TextShapeDirection::RightToLeft => prev >= g.byte_cluster,
                };
                if !ordered { return Err(invalid_out_err()); }
            }
            if g.glyph.value() == 0 && options.missing_glyphs == MissingGlyphPolicy::Reject {
                return Err(text_run_offset_error(g.byte_cluster, None, true));
            }
            previous = Some(g.byte_cluster);
        }
        let mut clusters: Vec<usize> = output.iter().map(|g| g.byte_cluster).collect();
        clusters.sort_unstable();
        clusters.dedup();
        let mut glyphs = Vec::with_capacity(output.len());
        let mut pen = [0i64; 2];
        for &source in output {
            let baseline = shaped_baseline(options.baseline, pen, source, font_to_logical)?;
            advance_shaped_pen(&mut pen, source)?;
            validate_shaped_pen(options.baseline, pen, font_to_logical)?;
            let next = clusters.partition_point(|&c| c <= source.byte_cluster);
            glyphs.push(ShapedTextGlyph { source, byte_end: clusters.get(next).copied().unwrap_or(text.len()), baseline });
        }
        Ok(Self {
            font, fallback_fonts: fallback.fonts, glyph_faces: fallback.faces, text: text.to_owned(),
            options, glyphs, font_to_logical, advance_units: pen, shaping: None,
            spacing: Vec::new(), letter_adjustments: Vec::new(), empty_glyph: None, tab_glyphs: Vec::new(), inert: None,
        })
    }

    pub fn from_text(font: Arc<Font>, text: &str, options: ShapedTextRunOptions, configuration: &TextShapingConfig) -> Result<Self, TextRunError> {
        Self::from_text_with_context(font, text, "", "", options, configuration)
    }

    pub(crate) fn from_text_with_tabs(
        font: Arc<Font>, text: &str, options: ShapedTextRunOptions, configuration: &TextShapingConfig,
        tabs: &crate::text_layout::TextTabStops, indent: f64, normalize_spacing: bool,
    ) -> Result<Self, TextRunError> {
        enum Fragment { Text { start: usize, run: ShapedTextRun }, Tab { byte: usize, advance: f64 } }
        let tab_err = |e| ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("text run: tabs: {:?}", Box::new(e)));
        let font_to_logical = font_scale(&font, options.font_size)?;
        configuration.prepare(text)?;
        let (mut fragments, mut start, mut pen, mut tab_index) = (Vec::new(), 0usize, 0.0, 0);
        let mut pending_tab: Option<(usize, crate::text_layout::TextTabField)> = None;
        for end in text.match_indices('\t').map(|(b, _)| b).chain(std::iter::once(text.len())) {
            if start < end {
                let local = crate::text_layout::copy_shaping_configuration(configuration, text, start..end).map_err(tab_err)?;
                let mut run = Self::from_text_with_context(font.clone(), &text[start..end], &text[..start], &text[end..], options, &local)
                    .map_err(|e| crate::text_layout::source_error(e, start))?;
                run.retain_item_letter_spacing(text, start)?;
                let adv = run.advance();
                if adv[1] != 0.0 || !adv[0].is_finite() { return Err(invalid_out_err()); }
                if let Some((idx, field)) = pending_tab.as_mut() {
                    let adj = field.push_run(&run).map_err(tab_err)?;
                    let Some(Fragment::Tab { advance, .. }) = fragments.get_mut(*idx) else { return Err(invalid_out_err()); };
                    *advance = adj.after;
                    pen += adj.after - adj.before;
                }
                pen += adv[0];
                fragments.push(Fragment::Text { start, run });
            }
            if end < text.len() {
                let placement = tabs.placement(pen, indent, tab_index).map_err(tab_err)?;
                let field = crate::text_layout::TextTabField::new(placement).map_err(tab_err)?;
                pen += placement.advance;
                tab_index = placement.index;
                pending_tab = Some((fragments.len(), field));
                fragments.push(Fragment::Tab { byte: end, advance: placement.advance });
                start = end + 1;
            }
        }
        if options.direction == TextShapeDirection::RightToLeft { fragments.reverse(); }
        let (mut glyphs, mut spacing, mut letter_adjustments, mut tab_glyphs) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let (mut advance_units, mut fallback) = ([0i64; 2], FallbackGlyphs::default());
        for frag in fragments {
            match frag {
                Fragment::Text { start, run } => {
                    for i in 0..run.glyphs.len() {
                        let face = match run.glyph_faces.get(i).copied().unwrap_or(0) {
                            0 => 0,
                            _ => {
                                let used = run.glyph_font(i);
                                let pos = fallback.fonts.iter().position(|k| Arc::ptr_eq(k, used)).unwrap_or_else(|| {
                                    fallback.fonts.push(used.clone());
                                    fallback.fonts.len() - 1
                                });
                                u16::try_from(pos + 1).map_err(|_| overflow_err())?
                            }
                        };
                        fallback.faces.push(face);
                    }
                    for (i, mut g) in run.glyphs.into_iter().enumerate() {
                        g.source.byte_cluster += start;
                        g.byte_end += start;
                        advance_shaped_pen(&mut advance_units, g.source)?;
                        glyphs.push(g);
                        spacing.push(run.spacing.get(i).copied().unwrap_or_default());
                        letter_adjustments.push(run.letter_adjustments.get(i).copied().unwrap_or_default());
                    }
                }
                Fragment::Tab { byte, advance } => {
                    fallback.faces.push(0);
                    tab_glyphs.push(glyphs.len());
                    glyphs.push(ShapedTextGlyph {
                        source: ShapedGlyphInput { glyph: GlyphId::new(0), byte_cluster: byte, x_advance: 0, y_advance: 0, x_offset: 0, y_offset: 0, unsafe_to_break: false },
                        byte_end: byte + 1, baseline: options.baseline,
                    });
                    spacing.push(GlyphSpacing { advance, offset: 0.0 });
                    letter_adjustments.push(GlyphSpacing::default());
                }
            }
        }
        if fallback.fonts.is_empty() { fallback.faces.clear(); }
        let mut run = Self {
            font, fallback_fonts: fallback.fonts, glyph_faces: fallback.faces, text: text.to_owned(),
            options, glyphs, font_to_logical, advance_units, shaping: Some(configuration.clone()),
            spacing, letter_adjustments, empty_glyph: None, tab_glyphs, inert: None,
        }.reposition(options.baseline)?;
        if normalize_spacing {
            space_shaped_line(text, &mut [TextLineItem::Glyphs { run: &mut run, source_byte: 0 }], options.direction)?;
        }
        Ok(run)
    }

    pub(crate) fn glyph_is_tab(&self, ordinal: usize) -> bool {
        self.tab_glyphs.binary_search(&ordinal).is_ok() || matches!(self.inert, Some(InertRun::Tab)) && ordinal < self.glyphs.len()
    }

    fn glyph_is_inert(&self, ordinal: usize) -> bool {
        self.empty_glyph == Some(ordinal) || self.glyph_is_tab(ordinal) || self.inert.is_some()
    }

    pub fn inert(font: Arc<Font>, text: &str, options: ShapedTextRunOptions, raster: GlyphRasterOptions, boxes: Option<Arc<TextHexBoxMetrics>>) -> Result<Self, TextRunError> {
        let font_to_logical = font_scale(&font, options.font_size)?;
        if text.is_empty() || (boxes.is_none() && text != "\t") { return Err(invalid_out_err()); }
        let mut scalars: Vec<(usize, char)> = text.char_indices().collect();
        if options.direction == TextShapeDirection::RightToLeft { scalars.reverse(); }
        let (mut glyphs, mut spacing) = (Vec::with_capacity(scalars.len()), Vec::with_capacity(scalars.len()));
        for (byte, ch) in scalars {
            glyphs.push(ShapedTextGlyph {
                source: ShapedGlyphInput { glyph: GlyphId::new(0), byte_cluster: byte, x_advance: 0, y_advance: 0, x_offset: 0, y_offset: 0, unsafe_to_break: false },
                byte_end: byte + ch.len_utf8(), baseline: options.baseline,
            });
            spacing.push(GlyphSpacing { advance: boxes.as_ref().map_or(0.0, |b| b.width(ch)), offset: 0.0 });
        }
        let mut shaping = TextShapingConfig::new(*b"Zyyy");
        shaping.raster = raster;
        let mut run = Self {
            font, fallback_fonts: Vec::new(), glyph_faces: Vec::new(), text: text.to_owned(), options,
            letter_adjustments: vec![GlyphSpacing::default(); glyphs.len()], glyphs, font_to_logical,
            advance_units: [0, 0], shaping: Some(shaping), spacing, empty_glyph: None, tab_glyphs: Vec::new(),
            inert: Some(match boxes { Some(b) => InertRun::HexBoxes(b), None => InertRun::Tab }),
        };
        run.replay_positions(options.baseline)?;
        Ok(run)
    }

    pub(crate) fn widen_inert_tab(&mut self, advance: f64) -> Result<(), TextRunError> {
        if !matches!(self.inert, Some(InertRun::Tab)) || !advance.is_finite() { return Err(invalid_out_err()); }
        if let Some(s) = self.spacing.first_mut() { s.advance += advance; }
        let baseline = self.options.baseline;
        self.replay_positions(baseline)
    }

    pub(crate) fn is_inert_tab(&self) -> bool { matches!(self.inert, Some(InertRun::Tab)) }

    fn hex_box_fills(&self, options: FlattenOptions, colors: &mut dyn Iterator<Item = ProfiledColor>) -> Result<Vec<VectorFill>, TextRunError> {
        let Some(InertRun::HexBoxes(boxes)) = &self.inert else { return Ok(Vec::new()); };
        let mut fills = Vec::new();
        for (i, g) in self.glyphs.iter().enumerate() {
            let color = colors.next().ok_or_else(invalid_out_err)?;
            let ch = self.text[g.source.byte_cluster..].chars().next().ok_or_else(invalid_out_err)?;
            let width = self.glyph_advance(i).map_or(0.0, |a| a[0]);
            fills.extend(boxes.fills(ch, g.baseline, width, options, color)?);
        }
        Ok(fills)
    }

    pub(crate) fn from_text_with_context(
        font: Arc<Font>, text: &str, before: &str, after: &str, options: ShapedTextRunOptions, configuration: &TextShapingConfig,
    ) -> Result<Self, TextRunError> {
        font_scale(&font, options.font_size)?;
        reject_controls(text)?;
        let context = ShapingContext { text, before, after, direction: options.direction, configuration };
        let output = context.shape(&font, 0..text.len())?;
        let missing = output.iter().any(|g| g.glyph.value() == 0)
            || (configuration.fallback.is_some()
                && text.chars().any(|c| crate::text_boundaries::emoji_presentation_cluster(c.encode_utf8(&mut [0; 4]))));
        let mut run = match &configuration.fallback {
            Some(fb) if missing => {
                let (output, fb) = context.fallback(&font, fb, output)?;
                Self::from_face_glyphs(font, fb, text, options, &output)?
            }
            _ => Self::from_glyphs(font, text, options, &output)?,
        };
        #[cfg(feature = "optical-kerning")]
        run.optical_spacing(configuration)?;
        if let Some(spacing) = configuration.letter_spacing {
            run = run.with_letter_spacing(spacing, before.is_empty(), after.is_empty())?;
        }
        run.shaping = Some(configuration.clone());
        if configuration.raster.hint_metrics { run.round_glyph_metrics()?; }
        Ok(run)
    }

    pub(crate) fn glyph_font(&self, index: usize) -> &Arc<Font> {
        match self.glyph_faces.get(index).copied().unwrap_or(0) {
            0 => &self.font,
            face => &self.fallback_fonts[usize::from(face) - 1],
        }
    }

    fn glyph_scale(&self, index: usize) -> (&Font, f64) {
        let font = self.glyph_font(index);
        if Arc::ptr_eq(font, &self.font) { (font, self.font_to_logical) }
        else { (font, self.options.font_size / f64::from(font.units_per_em())) }
    }

    fn raster(&self) -> GlyphRasterOptions { self.shaping.as_ref().map_or_else(GlyphRasterOptions::default, |s| s.raster) }

    #[cfg(feature = "optical-kerning")]
    fn optical_spacing(&mut self, config: &TextShapingConfig) -> Result<(), TextRunError> {
        if self.options.direction != TextShapeDirection::LeftToRight || self.glyphs.len() < 2 || !self.glyph_faces.is_empty()
            || config.letter_spacing.is_some() || config.raster.hint_metrics || config.features.iter().any(|f| f.tag == *b"kern")
            || !self.text.bytes().any(|c| c.is_ascii_uppercase())
        { return Ok(()); }
        let w = |c| self.font.glyph_for_char(c).ok().flatten().and_then(|id| self.font.glyph_metrics(id).ok()).map(|m| m.advance_width);
        if w('i') == w('W') { return Ok(()); }
        let simple = |g: &ShapedTextGlyph| {
            let s = g.source;
            let bytes = &self.text.as_bytes()[s.byte_cluster..g.byte_end];
            bytes.len() == 1 && bytes[0].is_ascii_alphabetic() && s.x_offset == 0 && s.y_offset == 0 && s.y_advance == 0
                && !s.unsafe_to_break && self.font.glyph_metrics(s.glyph).is_ok_and(|m| i32::from(m.advance_width) == s.x_advance)
        };
        let em = f64::from(self.font.units_per_em());
        let mut adj = std::collections::HashMap::new();
        for (i, pair) in self.glyphs.windows(2).enumerate() {
            let (left, right) = (pair[0].source, pair[1].source);
            if !self.text.as_bytes()[left.byte_cluster].is_ascii_uppercase() || !simple(&pair[0]) || !simple(&pair[1])
                || pair[0].byte_end != right.byte_cluster
                || (i > 0 && self.glyphs[i - 1].source.byte_cluster == left.byte_cluster)
                || self.glyphs.get(i + 2).is_some_and(|g| g.source.byte_cluster == right.byte_cluster)
            { continue; }
            let shift = *adj.entry((left.glyph.value(), right.glyph.value())).or_insert_with(|| optical_tuck(&self.font, left, right, em).unwrap_or_default());
            if shift > 0.0 {
                self.spacing.resize(self.glyphs.len(), GlyphSpacing::default());
                self.spacing[i].advance -= shift * self.font_to_logical;
            }
        }
        if !self.spacing.is_empty() { self.replay_positions(self.options.baseline)?; }
        Ok(())
    }

    fn round_glyph_metrics(&mut self) -> Result<(), TextRunError> {
        self.spacing.resize(self.glyphs.len(), GlyphSpacing::default());
        for (g, s) in self.glyphs.iter().zip(&mut self.spacing) {
            let (adv, off) = (f64::from(g.source.x_advance) * self.font_to_logical, f64::from(g.source.x_offset) * self.font_to_logical);
            s.advance += adv.round() - adv;
            s.offset += off.round() - off;
        }
        let baseline = self.options.baseline;
        self.replay_positions(baseline)
    }

    pub(crate) fn line_metrics(&self) -> TextLineMetrics {
        let m = self.font.metrics();
        let (mut a, mut d, mut g) = (f64::from(m.ascent) * self.font_to_logical, f64::from(m.descent) * self.font_to_logical, f64::from(m.line_gap) * self.font_to_logical);
        for font in &self.fallback_fonts {
            let m = font.metrics();
            let s = self.options.font_size / f64::from(font.units_per_em());
            a = a.max(f64::from(m.ascent) * s);
            d = d.min(f64::from(m.descent) * s);
            g = g.max(f64::from(m.line_gap) * s);
        }
        TextLineMetrics { ascent: a, descent: d, line_gap: g, baseline_stride: a - d + g }.hinted(self.raster())
    }

    pub fn font(&self) -> &Arc<Font> { &self.font }
    pub fn text(&self) -> &str { &self.text }
    pub const fn options(&self) -> ShapedTextRunOptions { self.options }
    pub(crate) fn shaping_configuration(&self) -> Option<&TextShapingConfig> { self.shaping.as_ref() }
    pub(crate) fn collapsed_space_glyph(&self) -> Option<usize> { self.empty_glyph }
    pub fn glyphs(&self) -> &[ShapedTextGlyph] { &self.glyphs }

    pub(crate) fn collapse_final_space_for_layout(mut self) -> Result<Self, TextRunError> {
        self.collapse_final_space_in_place()?;
        Ok(self)
    }

    pub(crate) fn collapse_final_space_in_place(&mut self) -> Result<(), TextRunError> {
        let Some(index) = self.final_space_glyph()? else { return Ok(()); };
        let glyph = &self.glyphs[index];
        if self.spacing.len() < self.glyphs.len() { self.spacing.resize(self.glyphs.len(), GlyphSpacing::default()); }
        self.spacing[index].advance = -f64::from(glyph.source.x_advance) * self.font_to_logical;
        if let Some(s) = self.letter_adjustments.get_mut(index) { s.advance = 0.0; }
        self.empty_glyph = Some(index);
        let baseline = self.options.baseline;
        self.replay_positions(baseline)
    }

    pub(crate) fn final_space_advance(&self) -> Result<f64, TextRunError> {
        Ok(self.final_space_glyph()?.and_then(|i| self.glyph_advance(i)).map_or(0.0, |a| a[0]))
    }

    fn final_space_glyph(&self) -> Result<Option<usize>, TextRunError> {
        let Some((last_byte, scalar)) = self.text.char_indices().next_back() else { return Ok(None); };
        if !scalar.is_whitespace() || self.glyphs.is_empty() || matches!(self.inert, Some(InertRun::HexBoxes(_))) {
            return Ok(None);
        }
        let index = if self.options.direction == TextShapeDirection::RightToLeft { 0 } else { self.glyphs.len() - 1 };
        let glyph = &self.glyphs[index];
        let adj = if index == 0 { self.glyphs.get(1) } else { self.glyphs.get(index - 1) };
        if glyph.source.byte_cluster != last_byte || glyph.byte_end != self.text.len()
            || adj.is_some_and(|o| o.source.byte_cluster == glyph.source.byte_cluster)
        {
            return Ok(None);
        }
        if glyph.source.y_advance != 0 { return Err(invalid_out_err()); }
        Ok(Some(index))
    }

    /// Use the font's shaping box for damage without rebuilding glyph outlines.
    pub(crate) fn glyph_damage(&self, i: usize) -> Result<Option<[f64; 4]>, TextRunError> {
        let g = &self.glyphs[i];
        let (font, scale) = self.glyph_scale(i);
        if self.glyph_is_inert(i) || font.color_glyph(g.source.glyph, self.options.font_size)?.is_some() {
            return Ok(self.glyph_range_ink_bounds(i..i + 1)?.map(|b| [
                b.minimum().x(), b.minimum().y(), b.maximum().x(), b.maximum().y(),
            ]));
        }
        let mut work = usize::MAX;
        Ok(font.glyph_shaping_extents(g.source.glyph, &mut work)?.map(|[x, y, w, h]| {
            let left = g.baseline.x() + f64::from(x) * scale;
            let top = g.baseline.y() - f64::from(y) * scale;
            [left, top, left + f64::from(w) * scale, top - f64::from(h) * scale]
        }))
    }

    pub(crate) fn ink_bounds(&self) -> Result<Option<PathBounds>, TextRunError> {
        self.glyph_range_ink_bounds(0..self.glyphs.len())
    }

    pub(crate) fn glyph_range_ink_bounds(&self, range: Range<usize>) -> Result<Option<PathBounds>, TextRunError> {
        let glyphs = self.glyphs.get(range.clone()).ok_or_else(invalid_out_err)?;
        let mut bounds = glyph_ink_bounds(
            glyphs.iter().enumerate()
                .filter(|(i, _)| !self.glyph_is_inert(range.start + *i))
                .map(|(i, g)| { let (font, scale) = self.glyph_scale(range.start + i); (font, scale, g.source.glyph, g.baseline) }),
        )?;
        if let Some(InertRun::HexBoxes(boxes)) = &self.inert {
            for (off, g) in glyphs.iter().enumerate() {
                let w = self.glyph_advance(range.start + off).map_or(0.0, |a| a[0]);
                let [x, y, fw, fh] = boxes.frame(g.baseline, w);
                let half = boxes.pad / 2.0;
                if let Some(f) = PathBounds::from_corners(PathPoint::new(x - half, y - half)?, PathPoint::new(x + fw + half, y + fh + half)?) {
                    bounds = Some(bounds.map_or(f, |c| c.union(f)));
                }
            }
        }
        Ok(bounds)
    }

    pub fn advance(&self) -> [f64; 2] {
        [
            self.advance_units[0] as f64 * self.font_to_logical + self.spacing.iter().map(|v| v.advance).sum::<f64>(),
            -(self.advance_units[1] as f64) * self.font_to_logical,
        ]
    }

    pub fn reposition(mut self, baseline: PathPoint) -> Result<Self, TextRunError> {
        self.replay_positions(baseline)?;
        Ok(self)
    }

    fn replay_positions(&mut self, baseline: PathPoint) -> Result<(), TextRunError> {
        let (mut pen, mut spacing_pen) = ([0i64; 2], 0.0);
        for (i, g) in self.glyphs.iter_mut().enumerate() {
            let orig = shaped_baseline(baseline, pen, g.source, self.font_to_logical)?;
            let sp = self.spacing.get(i).copied().unwrap_or_default();
            g.baseline = PathPoint::new(orig.x() + spacing_pen + sp.offset, orig.y())?;
            spacing_pen += sp.advance;
            if !spacing_pen.is_finite() { return Err(overflow_err()); }
            advance_shaped_pen(&mut pen, g.source)?;
            validate_shaped_pen(baseline, pen, self.font_to_logical)?;
            PathPoint::new(baseline.x() + pen[0] as f64 * self.font_to_logical + spacing_pen, baseline.y() - pen[1] as f64 * self.font_to_logical)?;
        }
        self.options.baseline = baseline;
        Ok(())
    }

    pub(crate) fn glyph_advance(&self, index: usize) -> Option<[f64; 2]> {
        let g = self.glyphs.get(index)?;
        let sp = self.spacing.get(index).copied().unwrap_or_default();
        Some([f64::from(g.source.x_advance) * self.font_to_logical + sp.advance, -f64::from(g.source.y_advance) * self.font_to_logical])
    }

    pub(crate) fn decimal_prefix(&self, decimal: char) -> Result<TextDecimalPrefix, TextRunError> {
        let bytes = scalar_bytes(&self.text);
        let mut widths = vec![0i64; bytes.len() - 1];
        let mut first = 0;
        while first < self.glyphs.len() {
            let byte = self.glyphs[first].source.byte_cluster;
            let mut end = first + 1;
            while end < self.glyphs.len() && self.glyphs[end].source.byte_cluster == byte { end += 1; }
            let start_sc = bytes.binary_search(&byte).map_err(|_| invalid_out_err())?;
            let end_sc = bytes.binary_search(&self.glyphs[first].byte_end).map_err(|_| invalid_out_err())?;
            let count = end_sc.checked_sub(start_sc).filter(|&c| c != 0).ok_or_else(invalid_out_err)? as i64;
            let mut width = 0i64;
            for i in first..end {
                let v = self.glyph_advance(i).ok_or_else(invalid_out_err)?[0];
                width = width.checked_add(text_layout_units(v)?).ok_or_else(overflow_err)?;
            }
            let each = width / count;
            widths[start_sc..end_sc].fill(each);
            widths[start_sc] += width - each * count;
            first = end;
        }
        let mut advance = 0i64;
        for (scalar, width) in self.text.chars().zip(widths) {
            advance = advance.checked_add(if scalar == decimal { width / 2 } else { width }).ok_or_else(overflow_err)?;
            if scalar == decimal {
                return Ok(TextDecimalPrefix { advance: advance as f64 / f64::from(TEXT_LAYOUT_UNITS), found: true });
            }
        }
        Ok(TextDecimalPrefix { advance: advance as f64 / f64::from(TEXT_LAYOUT_UNITS), found: false })
    }

    fn with_letter_spacing(mut self, spacing: i32, beginning: bool, ending: bool) -> Result<Self, TextRunError> {
        let cursor = cursor_map(&self.text)?;
        let bytes = scalar_bytes(&self.text);
        self.apply_line_letter_spacing(&cursor, &bytes, 0, spacing)?;
        let [left, right] = letter_spacing_halves(spacing);
        let rtl = self.options.direction == TextShapeDirection::RightToLeft;
        if if rtl { ending } else { beginning } { self.pad_letter_side(true, -left); }
        if if rtl { beginning } else { ending } { self.pad_letter_side(false, -right); }
        let baseline = self.options.baseline;
        self.reposition(baseline)
    }

    fn apply_line_letter_spacing(&mut self, cursor: &crate::text_boundaries::TextCursorMap, bytes: &[usize], source_byte: usize, spacing: i32) -> Result<(), TextRunError> {
        for (i, prev) in self.letter_adjustments.iter().enumerate() {
            self.spacing[i].advance -= prev.advance;
            self.spacing[i].offset -= prev.offset;
        }
        self.spacing.resize(self.glyphs.len(), GlyphSpacing::default());
        self.letter_adjustments.clear();
        self.letter_adjustments.resize(self.glyphs.len(), GlyphSpacing::default());
        let [left, right] = letter_spacing_halves(spacing);
        let rtl = self.options.direction == TextShapeDirection::RightToLeft;
        let tabs: Vec<usize> = self.text.match_indices('\t').map(|(b, _)| b).collect();
        let mut first = 0;
        while first < self.glyphs.len() {
            if self.glyph_is_tab(first) { first += 1; continue; }
            let (start, end_byte) = (self.glyphs[first].source.byte_cluster, self.glyphs[first].byte_end);
            let frag = tabs.partition_point(|&b| b < start);
            let frag_start = frag.checked_sub(1).map_or(0, |i| tabs[i] + 1);
            let frag_end = tabs.get(frag).copied().unwrap_or(self.text.len());
            let mut end = first + 1;
            while end < self.glyphs.len() && self.glyphs[end].source.byte_cluster == start { end += 1; }
            let logical_first = if rtl { end - 1 } else { first };
            let scalar = bytes.binary_search(&(source_byte + start)).map_err(|_| invalid_out_err())?;
            if !cursor.is_cursor_position(scalar).map_err(|_| invalid_out_err())? {
                if self.glyphs[logical_first].source.x_advance == 0 {
                    self.letter_adjustments[logical_first].offset += if rtl { left } else { -right };
                }
            } else if rtl {
                if start > frag_start { self.letter_adjustments[end - 1].advance += right; }
                if end_byte < frag_end { self.letter_adjustments[first].advance += left; self.letter_adjustments[first].offset += left; }
            } else {
                if start > frag_start { self.letter_adjustments[first].advance += left; self.letter_adjustments[first].offset += left; }
                if end_byte < frag_end { self.letter_adjustments[end - 1].advance += right; }
            }
            first = end;
        }
        let mut first = 0;
        while first < self.glyphs.len() {
            if self.glyph_is_tab(first) { first += 1; continue; }
            let mut end = first + 1;
            while end < self.glyphs.len() && !self.glyph_is_tab(end) { end += 1; }
            self.letter_adjustments[first].advance += left;
            self.letter_adjustments[first].offset += left;
            self.letter_adjustments[end - 1].advance += right;
            first = end;
        }
        for (i, sp) in self.letter_adjustments.iter_mut().enumerate() {
            if self.empty_glyph == Some(i) { sp.advance = 0.0; }
            self.spacing[i].advance += sp.advance;
            self.spacing[i].offset += sp.offset;
        }
        Ok(())
    }

    pub(crate) fn retain_item_letter_spacing(&mut self, text: &str, source_byte: usize) -> Result<(), TextRunError> {
        let Some(spacing) = self.shaping.as_ref().and_then(|s| s.letter_spacing) else { return Ok(()); };
        let end = source_byte.checked_add(self.text.len()).ok_or_else(invalid_out_err)?;
        if text.get(source_byte..end) != Some(self.text.as_str()) || !self.tab_glyphs.is_empty() { return Err(invalid_out_err()); }
        let cursor = cursor_map(text)?;
        self.apply_line_letter_spacing(&cursor, &scalar_bytes(text), source_byte, spacing)?;
        self.replay_positions(self.options.baseline)
    }

    fn pad_letter_side(&mut self, left: bool, adjustment: f64) { self.pad_letter_range(0..self.glyphs.len(), left, adjustment); }

    fn pad_letter_range(&mut self, range: Range<usize>, left: bool, adjustment: f64) {
        let nz = |i| self.glyph_advance(i).is_some_and(|a| a[0] != 0.0);
        let Some(index) = (if left { range.clone().find(|&i| nz(i)) } else { range.rev().find(|&i| nz(i)) }) else { return };
        let adj = if left { adjustment } else { adjustment.max(-self.glyph_advance(index).expect("selected glyph")[0]) };
        self.spacing[index].advance += adj;
        self.letter_adjustments[index].advance += adj;
        if left { self.spacing[index].offset += adj; self.letter_adjustments[index].offset += adj; }
    }

    fn normalize_tabbed_letter_spacing(&mut self, cursor: &crate::text_boundaries::TextCursorMap, bytes: &[usize], source_byte: usize) -> Result<(), TextRunError> {
        let Some(spacing) = self.shaping.as_ref().and_then(|s| s.letter_spacing) else { return Ok(()); };
        self.apply_line_letter_spacing(cursor, bytes, source_byte, spacing)?;
        let (mut parts, mut first) = (Vec::new(), 0);
        while first < self.glyphs.len() {
            let mut end = first + 1;
            if !self.glyph_is_tab(first) { while end < self.glyphs.len() && !self.glyph_is_tab(end) { end += 1; } }
            parts.push(first..end);
            first = end;
        }
        let [left, right] = letter_spacing_halves(spacing);
        let mut correction = 0.0;
        for step in 0..parts.len() {
            let idx = if self.options.direction == TextShapeDirection::RightToLeft { parts.len() - 1 - step } else { step };
            let range = parts[idx].clone();
            if self.glyph_is_tab(range.start) {
                self.pad_letter_range(range, false, correction);
                correction = 0.0;
            } else {
                let l_zero = self.glyph_advance(range.start).is_some_and(|a| a[0] == 0.0);
                self.pad_letter_range(range.clone(), true, -left);
                if !l_zero { correction += left; }
                let r_zero = self.glyph_advance(range.end - 1).is_some_and(|a| a[0] == 0.0);
                self.pad_letter_range(range, false, -right);
                if !r_zero { correction += right; }
            }
        }
        Ok(())
    }

    pub fn vector_fills(&self, options: FlattenOptions, color: ProfiledColor) -> Result<Vec<VectorFill>, TextRunError> {
        let mut fills = prepare_glyph_fills(
            self.glyphs.iter().enumerate()
                .filter(|(i, _)| !self.glyph_is_inert(*i))
                .map(|(i, g)| { let (f, s) = self.glyph_scale(i); (f, s, g.source.glyph, g.baseline, color) }),
            options, self.raster(),
        )?;
        fills.extend(self.hex_box_fills(options, &mut std::iter::repeat(color))?);
        Ok(fills)
    }

    pub(crate) fn vector_fills_with_colors(&self, options: FlattenOptions, colors: &[ProfiledColor]) -> Result<Vec<VectorFill>, TextRunError> {
        if colors.len() != self.glyphs.len() { return Err(invalid_out_err()); }
        let mut fills = prepare_glyph_fills(
            self.glyphs.iter().zip(colors).enumerate()
                .filter(|(i, _)| !self.glyph_is_inert(*i))
                .map(|(i, (g, c))| { let (f, s) = self.glyph_scale(i); (f, s, g.source.glyph, g.baseline, *c) }),
            options, self.raster(),
        )?;
        fills.extend(self.hex_box_fills(options, &mut colors.iter().copied())?);
        Ok(fills)
    }
}

pub(crate) fn is_boxed_control(character: char) -> bool { character.is_control() && !matches!(character, '\t' | '\n' | '\r') }

fn reject_controls(text: &str) -> Result<(), TextRunError> {
    match text.char_indices().find(|(_, c)| c.is_control()) {
        Some((off, c)) => Err(text_run_offset_error(off, Some(c), false)),
        None => Ok(()),
    }
}

fn scalar_bytes(text: &str) -> Vec<usize> {
    text.char_indices().map(|(o, _)| o).chain(std::iter::once(text.len())).collect()
}

fn cursor_map(text: &str) -> Result<crate::text_boundaries::TextCursorMap, TextRunError> {
    crate::text_boundaries::TextCursorMap::for_gtk_paragraph(text, usize::MAX).map_err(|_| cfg_err("cursor profile rejected"))
}

pub(crate) struct TextDecimalPrefix { pub advance: f64, pub found: bool }

pub(crate) fn text_layout_units(value: f64) -> Result<i64, TextRunError> {
    let u = (value * f64::from(TEXT_LAYOUT_UNITS)).round();
    if !u.is_finite() || u <= i64::MIN as f64 || u >= i64::MAX as f64 { Err(overflow_err()) } else { Ok(u as i64) }
}

fn letter_spacing_halves(spacing: i32) -> [f64; 2] {
    let units = i64::from(TEXT_LAYOUT_UNITS);
    let mut left = i64::from(spacing / 2);
    if i64::from(spacing) & (units - 1) == 0 { left = (left + units / 2) & !(units - 1); }
    [left as f64 / units as f64, (i64::from(spacing) - left) as f64 / units as f64]
}

pub(crate) enum TextLineItem<'a> {
    Glyphs { run: &'a mut ShapedTextRun, source_byte: usize },
    Object { width: &'a mut f64, offset: &'a mut f64, source_byte: usize, letter_spacing: Option<i32> },
}

impl TextLineItem<'_> {
    fn source_byte(&self) -> usize { match self { Self::Glyphs { source_byte, .. } | Self::Object { source_byte, .. } => *source_byte } }
    fn glyph_count(&self) -> usize { match self { Self::Glyphs { run, .. } => run.glyphs.len(), Self::Object { .. } => 1 } }
    fn glyph_run(&self) -> Option<&ShapedTextRun> { match self { Self::Glyphs { run, .. } => Some(run), Self::Object { .. } => None } }
    fn letter_spacing(&self) -> Option<i32> {
        match self { Self::Glyphs { run, .. } => run.shaping.as_ref().and_then(|s| s.letter_spacing), Self::Object { letter_spacing, .. } => *letter_spacing }
    }
    fn edge_width(&self, left: bool) -> Option<f64> {
        match self {
            Self::Glyphs { run, .. } => Some(run.glyph_advance(if left { 0 } else { run.glyphs.len().checked_sub(1)? })?[0]),
            Self::Object { width, .. } => Some(**width),
        }
    }
    fn pad_letter_side(&mut self, left: bool, adjustment: f64) {
        match self {
            Self::Glyphs { run, .. } => run.pad_letter_side(left, adjustment),
            Self::Object { width, offset, .. } if **width != 0.0 => {
                let adj = if left { adjustment } else { adjustment.max(-**width) };
                **width += adj;
                if left { **offset += adj; }
            }
            Self::Object { .. } => (),
        }
    }
    fn replay(&mut self) -> Result<(), TextRunError> {
        match self {
            Self::Glyphs { run, .. } => run.replay_positions(run.options.baseline),
            Self::Object { width, offset, .. } => if width.is_finite() && offset.is_finite() { Ok(()) } else { Err(overflow_err()) },
        }
    }
}

pub(crate) fn space_shaped_line(text: &str, items: &mut [TextLineItem<'_>], direction: TextShapeDirection) -> Result<(), TextRunError> {
    if items.iter().all(|i| i.glyph_count() == 0) { return Ok(()); }
    let cursor = cursor_map(text)?;
    let bytes = scalar_bytes(text);
    let (mut tabs, mut active) = (Vec::with_capacity(items.len()), Vec::with_capacity(items.len()));
    for (i, item) in items.iter_mut().enumerate() {
        if item.glyph_count() != 0 { active.push(i); }
        let source = item.source_byte();
        let tail = text.get(source..).ok_or_else(invalid_out_err)?;
        let tab = tail.starts_with('\t');
        tabs.push(tab);
        let spacing = item.letter_spacing();
        match item {
            TextLineItem::Glyphs { run, .. } => {
                let end = source.checked_add(run.text.len()).ok_or_else(invalid_out_err)?;
                if text.get(source..end) != Some(run.text.as_str()) { return Err(invalid_out_err()); }
                if !run.tab_glyphs.is_empty() { run.normalize_tabbed_letter_spacing(&cursor, &bytes, source)?; }
                else if let Some(sp) = spacing { run.apply_line_letter_spacing(&cursor, &bytes, source, sp)?; }
            }
            TextLineItem::Object { width, offset, .. } if !tab => {
                if !width.is_finite() || !offset.is_finite() || tail.is_empty() { return Err(invalid_out_err()); }
                if let Some(sp) = spacing { let [l, r] = letter_spacing_halves(sp); **width += l + r; **offset += l; }
            }
            _ => (),
        }
    }
    let reversed = direction == TextShapeDirection::RightToLeft && active.iter().any(|&i| tabs[i]);
    let mut tab_adj = 0.0;
    for step in 0..active.len() {
        let pos = if reversed { active.len() - 1 - step } else { step };
        let idx = active[pos];
        let item = &mut items[idx];
        if item.glyph_run().is_some_and(|r| !r.tab_glyphs.is_empty()) { continue; }
        if tabs[idx] { item.pad_letter_side(false, tab_adj); tab_adj = 0.0; continue; }
        let Some(sp) = item.letter_spacing() else { continue };
        let [left, right] = letter_spacing_halves(sp);
        if item.edge_width(true) == Some(0.0) { item.pad_letter_side(true, -left); }
        else if pos == 0 || tabs[active[pos - 1]] { item.pad_letter_side(true, -left); tab_adj += left; }
        if item.edge_width(false) == Some(0.0) { item.pad_letter_side(false, -right); }
        else if pos + 1 == active.len() || tabs[active[pos + 1]] { item.pad_letter_side(false, -right); tab_adj += right; }
    }
    for item in items { item.replay()?; }
    Ok(())
}

fn pad_justification_item(item: &mut TextLineItem<'_>, glyph: usize, advance: i64, offset: i64) {
    let u = f64::from(TEXT_LAYOUT_UNITS);
    match item {
        TextLineItem::Object { width, offset: leading, .. } => { **width += advance as f64 / u; **leading += offset as f64 / u; }
        TextLineItem::Glyphs { run, .. } => { run.spacing[glyph].advance += advance as f64 / u; run.spacing[glyph].offset += offset as f64 / u; }
    }
}

struct JustificationCluster { run: usize, glyphs: Range<usize>, cursor: bool }
struct JustificationSpace { run: usize, glyph: usize, width: i64 }

pub(crate) fn justify_shaped_line(text: &str, runs: &mut [TextLineItem<'_>], remaining: f64) -> Result<(), TextRunError> {
    if !remaining.is_finite() { return Err(overflow_err()); }
    if remaining <= 0.0 { return Ok(()); }
    let units = i64::from(TEXT_LAYOUT_UNITS);
    let rem_u = (remaining * units as f64).floor();
    if rem_u > i64::MAX as f64 || rem_u < 0.0 { return Err(overflow_err()); }
    let remaining = rem_u as i64;
    if remaining == 0 { return Ok(()); }
    let hinted = remaining % units == 0;
    let round = |v: i64| -> Result<i64, TextRunError> {
        if hinted { v.checked_add(units / 2).map(|v| v & !(units - 1)).ok_or_else(overflow_err) } else { Ok(v) }
    };
    let cursor = cursor_map(text)?;
    let bytes = scalar_bytes(text);
    let (mut clusters, mut spaces, mut total_space) = (Vec::new(), Vec::new(), 0i64);
    for (run_index, item) in runs.iter_mut().enumerate() {
        let source_byte = item.source_byte();
        if let TextLineItem::Object { width, offset, .. } = item {
            if !width.is_finite() || !offset.is_finite() { return Err(invalid_out_err()); }
            let scalar = bytes.binary_search(&source_byte).map_err(|_| invalid_out_err())?;
            if scalar == cursor.scalar_count() { return Err(invalid_out_err()); }
            if (**width * units as f64).round() != 0.0 {
                clusters.push(JustificationCluster { run: run_index, glyphs: 0..1, cursor: cursor.is_cursor_position(scalar).map_err(|_| invalid_out_err())? });
            }
            continue;
        }
        let TextLineItem::Glyphs { run, .. } = item else { unreachable!() };
        let source_end = source_byte.checked_add(run.text.len()).ok_or_else(invalid_out_err)?;
        if text.get(source_byte..source_end) != Some(run.text.as_str()) { return Err(invalid_out_err()); }
        if run.spacing.len() < run.glyphs.len() { run.spacing.resize(run.glyphs.len(), GlyphSpacing::default()); }
        let mut first = 0;
        while first < run.glyphs.len() {
            let byte = run.glyphs[first].source.byte_cluster;
            let mut end = first + 1;
            while end < run.glyphs.len() && run.glyphs[end].source.byte_cluster == byte { end += 1; }
            let source = source_byte + byte;
            let scalar = bytes.binary_search(&source).map_err(|_| invalid_out_err())?;
            let expandable = matches!(text[source..].chars().next(), Some(' ' | '\u{00a0}'));
            let mut cluster_width = 0i64;
            for glyph in first..end {
                if run.glyphs[glyph].source.y_advance != 0 { return Err(invalid_out_err()); }
                let w = (run.glyph_advance(glyph).ok_or_else(invalid_out_err)?[0] * units as f64).round();
                if !w.is_finite() || w <= i64::MIN as f64 || w >= i64::MAX as f64 { return Err(invalid_out_err()); }
                let w = w as i64;
                cluster_width = cluster_width.checked_add(w).ok_or_else(overflow_err)?;
                if expandable && w != 0 && !run.glyph_is_tab(glyph) {
                    total_space = total_space.checked_add(w).ok_or_else(overflow_err)?;
                    spaces.push(JustificationSpace { run: run_index, glyph, width: w });
                }
            }
            if cluster_width != 0 {
                clusters.push(JustificationCluster { run: run_index, glyphs: first..end, cursor: cursor.is_cursor_position(scalar).map_err(|_| invalid_out_err())? });
            }
            first = end;
        }
    }
    if total_space != 0 {
        spaces.sort_unstable_by(|l, r| {
            l.run.cmp(&r.run).then_with(|| {
                let run = runs[l.run].glyph_run().expect("space source is a glyph run");
                run.glyphs[l.glyph].source.byte_cluster.cmp(&run.glyphs[r.glyph].source.byte_cluster).then_with(|| {
                    if run.options.direction == TextShapeDirection::RightToLeft { r.glyph.cmp(&l.glyph) } else { l.glyph.cmp(&r.glyph) }
                })
            })
        });
        let (mut widths, mut added) = (0i64, 0i64);
        for space in spaces {
            widths = widths.checked_add(space.width).ok_or_else(overflow_err)?;
            let adj = if widths < 0 || total_space < 0 {
                let desired = (widths as u64).wrapping_mul(remaining as u64) / total_space as u64;
                i64::from(desired.wrapping_sub(added as u64) as i32)
            } else {
                i64::try_from(i128::from(widths) * i128::from(remaining) / i128::from(total_space))
                    .map_err(|_| overflow_err())?.checked_sub(added).ok_or_else(overflow_err)?
            };
            let adj = round(adj)?;
            pad_justification_item(&mut runs[space.run], space.glyph, adj, 0);
            added = added.checked_add(adj).ok_or_else(overflow_err)?;
        }
    } else {
        let count = clusters.iter().filter(|c| c.cursor).count();
        if count < 2 { return Ok(()); }
        let (gaps, mut residual, mut idx) = ((count - 1) as i64, 0i64, 0);
        for cluster in clusters.into_iter().filter(|c| c.cursor) {
            let raw = (remaining / gaps).checked_add(residual).ok_or_else(overflow_err)?;
            let adj = round(raw)?;
            residual = raw - adj;
            let mut left = adj / 2;
            if adj & (units - 1) == 0 {
                left = left.checked_add(units / 2).map(|v| v & !(units - 1)).ok_or_else(overflow_err)?;
            }
            let right = adj - left;
            if idx != 0 { pad_justification_item(&mut runs[cluster.run], cluster.glyphs.start, left, left); }
            if idx + 1 != count { pad_justification_item(&mut runs[cluster.run], cluster.glyphs.end - 1, right, 0); }
            idx += 1;
        }
    }
    for item in runs { item.replay()?; }
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TextShapeFeature { pub tag: [u8; 4], pub value: u32, pub bytes: Option<Range<usize>> }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TextShapingConfig {
    pub script: [u8; 4],
    pub language: Option<String>,
    pub features: Vec<TextShapeFeature>,
    pub letter_spacing: Option<i32>,
    pub raster: GlyphRasterOptions,
    pub fallback: Option<TextFontFallback>,
}

pub trait TextFallbackSource: Send + Sync {
    fn covering_font(&self, primary: &Arc<Font>, character: char) -> Option<Arc<Font>>;
    fn emoji_font(&self, primary: &Arc<Font>, character: char) -> Option<Arc<Font>> { let _ = (primary, character); None }
}

#[derive(Clone)]
pub struct TextFontFallback(pub Arc<dyn TextFallbackSource>);

impl PartialEq for TextFontFallback {
    fn eq(&self, other: &Self) -> bool { std::ptr::addr_eq(Arc::as_ptr(&self.0), Arc::as_ptr(&other.0)) }
}
impl Eq for TextFontFallback {}
impl fmt::Debug for TextFontFallback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str("TextFontFallback") }
}

impl TextShapingConfig {
    pub fn new(script: [u8; 4]) -> Self {
        Self { script, language: None, features: Vec::new(), letter_spacing: None, raster: GlyphRasterOptions::default(), fallback: None }
    }

    fn for_range(&self, range: Range<usize>) -> Self {
        let mut local = self.clone();
        for f in &mut local.features {
            if let Some(bytes) = &mut f.bytes {
                *bytes = bytes.start.clamp(range.start, range.end) - range.start..bytes.end.clamp(range.start, range.end) - range.start;
            }
        }
        local
    }

    fn prepare(&self, text: &str) -> Result<(harfrust::Script, Option<harfrust::Language>, Vec<harfrust::Feature>), TextRunError> {
        if !self.script.iter().all(u8::is_ascii_alphabetic) { return Err(cfg_err("script must contain four ASCII letters")); }
        let script = harfrust::Script::from_iso15924_tag(harfrust::Tag::new(&self.script)).ok_or_else(|| cfg_err("script tag rejected"))?;
        let language = match &self.language {
            Some(lang) => {
                if !lang.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) { return Err(cfg_err("invalid ASCII language bytes")); }
                harfrust::Language::new(lang.as_bytes())
            }
            None => None,
        };
        let mut features = Vec::with_capacity(self.features.len());
        for f in &self.features {
            if !f.tag.iter().all(|b| b.is_ascii_graphic() || *b == b' ') { return Err(cfg_err("feature tag must be printable ASCII")); }
            let (start, end) = match &f.bytes {
                Some(b) => {
                    if b.start > b.end || b.end > text.len() || !text.is_char_boundary(b.start) || !text.is_char_boundary(b.end) {
                        return Err(cfg_err("feature range is not an original UTF8 byte range"));
                    }
                    (u32::try_from(b.start).map_err(|_| overflow_err())?, u32::try_from(b.end).map_err(|_| overflow_err())?)
                }
                None => (0, u32::MAX),
            };
            features.push(harfrust::Feature { tag: harfrust::Tag::new(&f.tag), value: f.value, start, end });
        }
        if self.letter_spacing.is_some() {
            for tag in LETTER_SPACING_LIGATURE_TAGS {
                features.push(harfrust::Feature { tag: harfrust::Tag::new(&tag), value: 0, start: 0, end: u32::MAX });
            }
        }
        Ok((script, language, features))
    }
}

#[derive(Default)]
struct FallbackGlyphs { fonts: Vec<Arc<Font>>, faces: Vec<u16> }

struct ShapingContext<'a> {
    text: &'a str, before: &'a str, after: &'a str, direction: TextShapeDirection, configuration: &'a TextShapingConfig,
}

impl ShapingContext<'_> {
    fn shape(&self, font: &Font, range: Range<usize>) -> Result<Vec<ShapedGlyphInput>, TextRunError> {
        let local;
        let config = if range == (0..self.text.len()) { self.configuration } else { local = self.configuration.for_range(range.clone()); &local };
        let text = &self.text[range.clone()];
        let before = if range.start == 0 { self.before } else { &self.text[..range.start] };
        let after = if range.end == self.text.len() { self.after } else { &self.text[range.end..] };
        let (script, language, features) = config.prepare(text)?;
        let engine_font = font.shaping_face.get_or_init(|| {
            harfrust::Font::new(harfrust::font::Blob::Shared(Arc::new(ShapingBytes(font.source_bytes()))), 0)
        }).as_ref().ok_or_else(|| cfg_err("engine rejected static font bytes"))?;
        if engine_font.num_glyphs() != u32::from(font.glyph_count()) || engine_font.units_per_em() != font.units_per_em() {
            return Err(cfg_err("engine font identity/metrics mismatch"));
        }
        let callbacks = ShapingFont { font, failure: Cell::new(None), failed: Cell::new(false), extents: RefCell::new(Vec::new()) };
        let engine = harfrust::ShaperFont::new(engine_font).with_font_funcs(Some(&callbacks));
        let mut buffer = harfrust::Buffer::new();
        buffer.set_direction(match self.direction {
            TextShapeDirection::LeftToRight => harfrust::Direction::LeftToRight,
            TextShapeDirection::RightToLeft => harfrust::Direction::RightToLeft,
        });
        buffer.set_script(Some(script));
        buffer.set_language(language);
        buffer.set_cluster_level(harfrust::ClusterLevel::MonotoneGraphemes);
        let mut flags = harfrust::BufferFlags::empty();
        if before.is_empty() { flags |= harfrust::BufferFlags::BEGINNING_OF_TEXT; }
        if after.is_empty() { flags |= harfrust::BufferFlags::END_OF_TEXT; }
        buffer.set_flags(flags);
        buffer.set_pre_context(before);
        buffer.set_post_context(after);
        buffer.push_str(text);
        let shaped = harfrust::shape(&engine, &mut buffer, harfrust::ShapeOptions::new().features(&features));
        if let Some(err) = callbacks.failure.take() { return Err(err); }
        shaped.map_err(|e| ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("text run: shaping: {e:?}")))?;
        if let Some(failure) = buffer.failure() {
            return Err(ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("text run: shaping: {:?}", harfrust::ShapeError::BufferFailure(failure))));
        }
        if !buffer.allocation_successful() || buffer.content_type() != Some(harfrust::ContentType::Glyphs)
            || buffer.glyph_infos().len() != buffer.glyph_positions().len() || buffer.len() != buffer.glyph_infos().len()
        {
            return Err(invalid_out_err());
        }
        buffer.glyph_infos().iter().zip(buffer.glyph_positions()).map(|(info, pos)| {
            Ok(ShapedGlyphInput {
                glyph: GlyphId::new(u16::try_from(info.glyph_id).map_err(|_| invalid_out_err())?),
                byte_cluster: usize::try_from(info.cluster).map_err(|_| invalid_out_err())? + range.start,
                x_advance: pos.x_advance, y_advance: pos.y_advance, x_offset: pos.x_offset, y_offset: pos.y_offset,
                unsafe_to_break: info.unsafe_to_break(),
            })
        }).collect()
    }

    fn fallback(&self, font: &Arc<Font>, source: &TextFontFallback, output: Vec<ShapedGlyphInput>) -> Result<(Vec<ShapedGlyphInput>, FallbackGlyphs), TextRunError> {
        let mut starts: Vec<usize> = output.iter().map(|g| g.byte_cluster).collect();
        starts.sort_unstable();
        starts.dedup();
        let mut missing: Vec<usize> = output.iter().filter(|g| g.glyph.value() == 0).map(|g| g.byte_cluster).collect();
        missing.sort_unstable();
        missing.dedup();
        let mut fallback = FallbackGlyphs::default();
        let mut groups: Vec<(Range<usize>, u16)> = Vec::new();
        for (pos, &start) in starts.iter().enumerate() {
            let end = starts.get(pos + 1).copied().unwrap_or(self.text.len());
            let cluster = &self.text[start..end];
            let emoji = crate::text_boundaries::emoji_presentation_cluster(cluster)
                .then(|| cluster.chars().next()).flatten()
                .and_then(|c| source.0.emoji_font(font, c));
            let lacking = || missing.binary_search(&start).ok()
                .and_then(|_| cluster.chars().find(|&c| matches!(font.glyph_for_char(c), Ok(None))))
                .and_then(|c| source.0.covering_font(font, c));
            let Some(covering) = emoji.or_else(lacking) else { continue };
            if Arc::ptr_eq(&covering, font) { continue; }
            let face = match fallback.fonts.iter().position(|k| Arc::ptr_eq(k, &covering)) {
                Some(p) => p,
                None if fallback.fonts.len() < usize::from(u16::MAX) => { fallback.fonts.push(covering); fallback.fonts.len() - 1 }
                None => continue,
            };
            let face = u16::try_from(face + 1).map_err(|_| overflow_err())?;
            match groups.last_mut() {
                Some((r, prev)) if r.end == start && *prev == face => r.end = end,
                _ => groups.push((start..end, face)),
            }
        }
        if groups.is_empty() { return Ok((output, FallbackGlyphs::default())); }
        let mut replacements = Vec::with_capacity(groups.len());
        for (range, face) in &groups {
            let covering = &fallback.fonts[usize::from(*face) - 1];
            let ratio = f64::from(font.units_per_em()) / f64::from(covering.units_per_em());
            let scale = |v: i32| {
                let s = (f64::from(v) * ratio).round();
                if s < f64::from(i32::MIN) || s > f64::from(i32::MAX) { Err(overflow_err()) } else { Ok(s as i32) }
            };
            let mut glyphs = self.shape(covering, range.clone())?;
            for g in &mut glyphs {
                g.x_advance = scale(g.x_advance)?;
                g.y_advance = scale(g.y_advance)?;
                g.x_offset = scale(g.x_offset)?;
                g.y_offset = scale(g.y_offset)?;
            }
            replacements.push(Some(glyphs));
        }
        let mut spliced = Vec::with_capacity(output.len());
        for g in output {
            let grp = groups.partition_point(|(r, _)| r.end <= g.byte_cluster).min(groups.len() - 1);
            let (range, face) = &groups[grp];
            if !range.contains(&g.byte_cluster) {
                spliced.push(g);
                fallback.faces.push(0);
            } else if let Some(glyphs) = replacements[grp].take() {
                fallback.faces.extend(std::iter::repeat_n(*face, glyphs.len()));
                spliced.extend(glyphs);
            }
        }
        Ok((spliced, fallback))
    }
}

struct ShapingBytes(Arc<[u8]>);
impl AsRef<[u8]> for ShapingBytes { fn as_ref(&self) -> &[u8] { self.0.as_ref() } }

struct ShapingFont<'a> {
    font: &'a Font, failure: Cell<Option<ToolkitError>>, failed: Cell<bool>, extents: RefCell<Vec<(GlyphId, Option<[i32; 4]>)>>,
}

impl ShapingFont<'_> {
    fn record<T>(&self, value: Result<T, ToolkitError>) -> Option<T> {
        match value {
            Ok(v) => Some(v),
            Err(e) => {
                self.failed.set(true);
                let prev = self.failure.take();
                self.failure.set(prev.or(Some(e)));
                None
            }
        }
    }
    fn glyph(&self, glyph: harfrust::GlyphId) -> Option<GlyphId> {
        self.record(u16::try_from(glyph.to_u32()).map(GlyphId::new).map_err(|_| ToolkitError::new(ErrorDomain::Text, ErrorKind::Native, "font: invalid glyph")))
    }
}

impl harfrust::FontFuncs for ShapingFont<'_> {
    fn nominal_glyph(&self, _: &harfrust::ShaperFont, cp: u32) -> Option<harfrust::GlyphId> {
        self.record(self.font.glyph_for_char(char::from_u32(cp)?))?.map(|g| harfrust::GlyphId::new(u32::from(g.value())))
    }
    fn variation_glyph(&self, _: &harfrust::ShaperFont, cp: u32, sel: u32) -> Option<harfrust::GlyphId> {
        self.record(self.font.glyph_for_variation(char::from_u32(cp)?, char::from_u32(sel)?))?.map(|g| harfrust::GlyphId::new(u32::from(g.value())))
    }
    fn glyph_h_advance(&self, _: &harfrust::ShaperFont, glyph: harfrust::GlyphId) -> i32 {
        self.glyph(glyph).and_then(|g| self.record(self.font.glyph_metrics(g))).map_or(0, |m| i32::from(m.advance_width))
    }
    fn glyph_extents(&self, _: &harfrust::ShaperFont, glyph: harfrust::GlyphId) -> Option<harfrust::GlyphExtents> {
        if self.failed.get() { return None; }
        let glyph = self.glyph(glyph)?;
        let idx = self.extents.borrow().binary_search_by_key(&glyph.value(), |(g, _)| g.value());
        let b = match idx {
            Ok(i) => self.extents.borrow()[i].1,
            Err(i) => {
                let mut work = usize::MAX;
                let bounds = self.record(self.font.glyph_shaping_extents(glyph, &mut work))?;
                self.extents.borrow_mut().insert(i, (glyph, bounds));
                bounds
            }
        }?;
        Some(harfrust::GlyphExtents { x_bearing: b[0], y_bearing: b[1], width: b[2], height: b[3] })
    }
}

fn path_err(e: impl fmt::Debug) -> TextRunError { ToolkitError::message(ErrorDomain::Text, ErrorKind::Io, format!("text run: path: {e:?}")) }

fn shaped_baseline(origin: PathPoint, pen: [i64; 2], g: ShapedGlyphInput, scale: f64) -> Result<PathPoint, TextRunError> {
    let x = pen[0].checked_add(i64::from(g.x_offset)).ok_or_else(overflow_err)?;
    let y = pen[1].checked_add(i64::from(g.y_offset)).ok_or_else(overflow_err)?;
    PathPoint::new(origin.x() + x as f64 * scale, origin.y() - y as f64 * scale).map_err(path_err)
}

fn advance_shaped_pen(pen: &mut [i64; 2], g: ShapedGlyphInput) -> Result<(), TextRunError> {
    pen[0] = pen[0].checked_add(i64::from(g.x_advance)).ok_or_else(overflow_err)?;
    pen[1] = pen[1].checked_add(i64::from(g.y_advance)).ok_or_else(overflow_err)?;
    Ok(())
}

fn validate_shaped_pen(origin: PathPoint, pen: [i64; 2], scale: f64) -> Result<(), TextRunError> {
    PathPoint::new(origin.x() + pen[0] as f64 * scale, origin.y() - pen[1] as f64 * scale).map(|_| ()).map_err(path_err)
}

#[cfg(feature = "optical-kerning")]
fn optical_tuck(font: &Font, left: ShapedGlyphInput, right: ShapedGlyphInput, em: f64) -> Option<f64> {
    const ROWS: usize = 32;
    let outline = |g| font.glyph_outline(g).ok()?.path().flatten(FlattenOptions { tolerance: em / 256.0, ..Default::default() }).ok();
    let (a, b) = (outline(left.glyph)?, outline(right.glyph)?);
    let adv = f64::from(left.x_advance);
    let box_gap = adv + b.bounds()?.minimum().x() - a.bounds()?.maximum().x();
    let mut gap = f64::INFINITY;
    for row in 0..ROWS {
        let y = (row as f64 + 0.5) * em / ROWS as f64;
        let xing = |e: crate::vector_path::PathEdge| {
            let (p, q) = (e.start, e.end);
            ((p.y() <= y) != (q.y() <= y)).then(|| p.x() + (q.x() - p.x()) * (y - p.y()) / (q.y() - p.y()))
        };
        let end = a.fill_edges().filter_map(xing).fold(f64::NEG_INFINITY, f64::max);
        let start = b.fill_edges().filter_map(xing).fold(f64::INFINITY, f64::min);
        gap = gap.min(adv + start - end);
    }
    gap.is_finite().then(|| (gap - box_gap.max(0.085 * em)).clamp(0.0, 0.04 * em))
}

#[cfg(all(test, feature = "optical-kerning"))]
#[path = "../drawing_tests/unit/optical_kerning.rs"]
mod optical_kerning_tests;
