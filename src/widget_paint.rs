//! Module: hex_toolkit.widget_paint
//! Purpose: Turn captured local widget state into owned vector/text paint primitives.
//! Created: 2026-10-05
//! Architecture: UI captures freeze widget state and bounds; explicit font/style feeds owned
//! vector/text primitives, selection backgrounds and worker scenes.

#![deny(unsafe_code)]

use crate::box_layout::BoxOrientation;
use crate::check_button::{DEFAULT_CHECK_INDICATOR_GAP, DEFAULT_CHECK_INDICATOR_SIZE};
use crate::color::ProfiledColor;
use crate::css::CssComputedStyle;
use crate::entry::{
    Entry, EntryDisplayKind, EntryLayoutSnapshot, EntryProgressGeometry, EntryProgressSnapshot,
    EntryScrollGeometry,
};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::font::Font;
use crate::font_chooser::FontMap;
use crate::geometry::{LogicalRect, PixelRect};
use crate::image::{Image, ImagePixels, ImageSnapshot};
use crate::progress_bar::{
    ProgressBar, ProgressBarEllipsize, ProgressBarGeometry, ProgressBarLayoutMetrics,
};
use crate::style_values::{STYLE_FONT_DEFAULT_DPI, STYLE_FONT_POINTS_PER_INCH};
use crate::text_attributes::{
    TEXT_FONT_SCALE, TextAttributeKey, TextAttributesValues, TextDirection, TextFontDescription,
    TextFontDescriptionValue, TextTabArray, TextTagStyle, TextUnderline, resolve_text_attributes,
};
use crate::text_bidi::{TextBidiDirection, TextBidiParagraph};
use crate::text_layout::{
    ShapedPieceLayout, ShapedTextLayout, ShapedTextLayoutLine, ShapedTextLayoutOptions,
    ShapedTextPiece, ShapedTextWrapMode, TextEllipsisOptions, TextEllipsizeMode, TextLayout,
    TextLayoutOptions, TextLineAlignment, TextLineCursorGeometry, TextUnderlineMarkKind,
    TextUnderlineMetrics, TextUnderlinePaint, TextUnderlineSource, TextUnderlineSpan, TextWrapMode,
};
use crate::text_run::{
    MissingGlyphPolicy, TextKerningPolicy, TextLineMetrics, TextShapeDirection, TextShapingConfig,
};
use crate::vector_path::{FlattenOptions, PathBuilder, PathCommand, PathFillRule, PathPoint};
use crate::vector_render::{
    MAX_VECTOR_GPU_COORDINATE, VectorClipRect, VectorClippedPaintFill, VectorFill, VectorPaintFill,
};
use crate::vector_transform::VectorTransform;
use crate::widget::{
    Label, LabelAttribute, LabelAttributes, LabelJustification, LabelMarkupAttributeOrigin,
    LabelSelection, LabelSnapshot, LabelWrapMode, WidgetState, WidgetStateFlags,
};
use crate::widget_layout::WidgetLayoutDirection;
use std::fmt;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

const CENTER_ALIGNMENT_FRACTION: f64 = 0.5;
const INDICATOR_CIRCLE_CONTROL_RATIO: f64 = 0.5522847498307936;
const INDICATOR_HALF: f64 = 0.5;
const INDICATOR_MARK_THIRD: f64 = 1.0 / 3.0;
const INDICATOR_MARK_SIXTH: f64 = 1.0 / 6.0;
const INDICATOR_MARK_QUARTER: f64 = 0.25;
const INDICATOR_MIXED_THICKNESS_PARTS: u32 = 3;
const DIRECTIONAL_ARROW_INSET: f64 = 0.25;
const DIRECTIONAL_ARROW_CENTER: f64 = 0.5;
const INDICATOR_CENTER_PARTS: u32 = 2;
const WINDOW_FOCUS_OUTLINE_WIDTH: u32 = 1;
const DEFAULT_WIDGET_INDICATOR_OUTLINE: u32 = 1;
const DEFAULT_WIDGET_INDICATOR_MARK_INSET: u32 = 4;

pub use crate::check_button::CheckIndicatorKind as WidgetIndicatorKind;

fn render_err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Render, kind, msg)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WidgetIndicatorMetrics {
    pub size: u32,
    pub gap: u32,
    pub outline: u32,
    pub mark_inset: u32,
}

impl Default for WidgetIndicatorMetrics {
    fn default() -> Self {
        Self {
            size: DEFAULT_CHECK_INDICATOR_SIZE,
            gap: DEFAULT_CHECK_INDICATOR_GAP,
            outline: DEFAULT_WIDGET_INDICATOR_OUTLINE,
            mark_inset: DEFAULT_WIDGET_INDICATOR_MARK_INSET,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WidgetPaintAlignment { Start, Center, End }

impl WidgetPaintAlignment {
    fn fraction(self) -> f64 {
        match self { Self::Start => 0.0, Self::Center => CENTER_ALIGNMENT_FRACTION, Self::End => 1.0 }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct WidgetPaintPadding { pub left: u32, pub top: u32, pub right: u32, pub bottom: u32 }

impl WidgetPaintPadding {
    pub(crate) const fn uniform(w: u32) -> Self { Self { left: w, top: w, right: w, bottom: w } }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WidgetPaintPalette { pub background: ProfiledColor, pub border: ProfiledColor, pub text: ProfiledColor }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WidgetPaintStyle {
    pub normal: WidgetPaintPalette,
    pub disabled: WidgetPaintPalette,
    pub active: WidgetPaintPalette,
    pub active_disabled: WidgetPaintPalette,
    pub border_width: u32,
    pub padding: WidgetPaintPadding,
    pub font_size: f64,
    pub horizontal: WidgetPaintAlignment,
    pub vertical: WidgetPaintAlignment,
    pub missing_glyphs: MissingGlyphPolicy,
    pub kerning: TextKerningPolicy,
}

impl WidgetPaintStyle {
    fn set_text(&mut self, color: ProfiledColor) {
        for p in [&mut self.normal, &mut self.disabled, &mut self.active, &mut self.active_disabled] {
            p.text = color;
        }
    }

    fn palette(self, sensitive: bool, active: bool) -> WidgetPaintPalette {
        match (sensitive, active) {
            (true, false) => self.normal,
            (false, false) => self.disabled,
            (true, true) => self.active,
            (false, true) => self.active_disabled,
        }
    }
}

pub(crate) struct LabelPaintAttributes {
    pub values: TextAttributesValues,
    pub underline_set: bool,
    pub selects_font: bool,
    pub size_set: bool,
    pub requires_shaping: bool,
    strikethrough_set: bool,
    paint_spans: Vec<TextPaintSpan>,
}

impl LabelPaintAttributes {
    fn shaping_override(&self, mode: PaintTextMode<'_>, unsupported: ToolkitError) -> Result<Option<TextShapingConfig>, ToolkitError> {
        match mode {
            PaintTextMode::Shaped { configuration, .. } => Ok(Some(self.values.shaping_configuration(configuration))),
            PaintTextMode::Scalar { .. } if self.requires_shaping => Err(unsupported),
            PaintTextMode::Scalar { .. } => Ok(None),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct TextPaintSpan {
    bytes: Range<usize>,
    color: Option<ProfiledColor>,
    underline: Option<TextUnderline>,
    strikethrough: Option<bool>,
}

fn is_decoration(f: TextAttributeKey) -> bool {
    matches!(f, TextAttributeKey::Foreground | TextAttributeKey::Underline | TextAttributeKey::Strikethrough)
}
fn is_face(f: TextAttributeKey) -> bool {
    matches!(f, TextAttributeKey::Family | TextAttributeKey::Style | TextAttributeKey::Weight | TextAttributeKey::Stretch)
}
fn is_shaping(f: TextAttributeKey) -> bool {
    matches!(f, TextAttributeKey::Language | TextAttributeKey::LetterSpacing | TextAttributeKey::FontFeatures | TextAttributeKey::FontDescriptionFeatures)
}
fn is_paintable(f: TextAttributeKey) -> bool {
    use TextAttributeKey::*;
    is_decoration(f) || is_face(f) || is_shaping(f) || matches!(f, Size | Scale | Variant | FontGravity | FontVariations)
}

fn attribute_error(err: impl fmt::Display) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Render, ErrorKind::InvalidText, format!("widget paint: label attributes: {:?}", err.to_string()))
}

fn normalized_font(desc: &TextFontDescription) -> Result<TextFontDescription, ToolkitError> {
    TextFontDescriptionValue::from_description(desc.clone()).map(|v| v.description).map_err(attribute_error)
}

pub(crate) fn resolve_label_paint_attributes(
    attributes: Option<&LabelAttributes>,
    text: &str,
    base_font: Option<&TextFontDescription>,
) -> Result<LabelPaintAttributes, ToolkitError> {
    let entries = attributes.map_or(&[][..], LabelAttributes::entries);
    let mut styles = Vec::new();
    let (mut underline_set, mut strikethrough_set, mut selects_font) = (false, false, false);
    let (mut size_set, mut requires_shaping, mut partial_paint) = (false, false, false);
    for attr in entries {
        if attr.start_byte >= text.len() || attr.start_byte == attr.end_byte { continue; }
        let style = &attr.style;
        let partial = attr.start_byte != 0 || attr.end_byte < text.len();
        if style.values.direction != TextDirection::None
            || (partial && style.fields().any(|f| !is_decoration(f)))
            || style.fields().any(|f| !is_paintable(f))
        {
            return Err(render_err(ErrorKind::Unsupported, "widget paint: label attributes unsupported"));
        }
        partial_paint |= partial && style.fields().any(is_decoration);
        selects_font |= style.fields().any(is_face);
        underline_set |= style.is_set(TextAttributeKey::Underline);
        strikethrough_set |= style.is_set(TextAttributeKey::Strikethrough);
        size_set |= style.is_set(TextAttributeKey::Size);
        requires_shaping |= style.fields().any(is_shaping);
        if !partial { styles.push(Rc::new(style.clone())); }
    }
    if selects_font && base_font.is_none() {
        return Err(render_err(ErrorKind::Unsupported, "widget paint: label attributes unsupported"));
    }
    let base = TextAttributesValues { font: base_font.cloned(), ..TextAttributesValues::default() };
    if partial_paint {
        for style in &mut styles {
            let s = Rc::make_mut(style);
            for k in [TextAttributeKey::Foreground, TextAttributeKey::Underline, TextAttributeKey::Strikethrough] {
                s.set_enabled(k, false);
            }
        }
    }
    let mut values = resolve_text_attributes(&base, &styles).map_err(attribute_error)?;
    let mut paint_spans = if partial_paint { text_paint_spans(entries, text)? } else { Vec::new() };
    if let [span] = paint_spans.as_slice() {
        values.foreground = span.color;
        values.underline = span.underline.unwrap_or(TextUnderline::None);
        values.strikethrough = span.strikethrough.unwrap_or(false);
        paint_spans.clear();
    }
    requires_shaping |= values.font.as_ref().is_some_and(|f| f.features.is_some() || f.variant.opentype_features().is_some());
    Ok(LabelPaintAttributes { values, underline_set, selects_font, size_set, requires_shaping, strikethrough_set, paint_spans })
}

fn text_paint_spans(entries: &[LabelAttribute], text: &str) -> Result<Vec<TextPaintSpan>, ToolkitError> {
    let mut cuts = vec![0, text.len()];
    let mut styles = Vec::new();
    for entry in entries {
        if !entry.style.fields().any(is_decoration) || entry.start_byte >= text.len() || entry.start_byte == entry.end_byte {
            continue;
        }
        let end = entry.end_byte.min(text.len());
        if !text.is_char_boundary(entry.start_byte) || !text.is_char_boundary(end) {
            return Err(render_err(ErrorKind::InvalidText, "widget paint: label attribute source"));
        }
        cuts.extend([entry.start_byte, end]);
        styles.push((entry.start_byte..end, Rc::new(entry.style.clone())));
    }
    cuts.sort_unstable();
    cuts.dedup();
    let mut spans: Vec<TextPaintSpan> = Vec::new();
    for pair in cuts.windows(2) {
        let selected: Vec<_> = styles.iter().filter(|(b, _)| b.start <= pair[0] && b.end >= pair[1]).map(|(_, s)| s.clone()).collect();
        let values = resolve_text_attributes(&TextAttributesValues::default(), &selected).map_err(attribute_error)?;
        let sets = |k| selected.iter().any(|s| s.is_set(k));
        let underline = sets(TextAttributeKey::Underline).then_some(values.underline);
        let strikethrough = sets(TextAttributeKey::Strikethrough).then_some(values.strikethrough);
        if underline.is_some_and(|u| !matches!(u, TextUnderline::None | TextUnderline::Single | TextUnderline::Low | TextUnderline::SingleLine)) {
            return Err(render_err(ErrorKind::Unsupported, "widget paint: label attributes unsupported"));
        }
        if let Some(prev) = spans.last_mut().filter(|p| p.color == values.foreground && p.underline == underline && p.strikethrough == strikethrough) {
            prev.bytes.end = pair[1];
        } else {
            spans.push(TextPaintSpan { bytes: pair[0]..pair[1], color: values.foreground, underline, strikethrough });
        }
    }
    Ok(spans)
}

pub(crate) fn resolve_entry_paint_attributes(
    attributes: Option<&LabelAttributes>,
    text: &str,
    base_font: Option<&TextFontDescription>,
    placeholder: bool,
) -> Result<LabelPaintAttributes, ToolkitError> {
    let entries = attributes.map_or(&[][..], LabelAttributes::entries);
    if entries.iter().any(|a| a.style.fields().any(|f| !is_paintable(f))) {
        return Err(render_err(ErrorKind::InvalidText, "widget paint: entry text attributes"));
    }
    let effective = if placeholder && attributes.is_some() {
        let mut entries = entries.to_vec();
        entries.iter_mut().for_each(|e| e.style.set_enabled(TextAttributeKey::Foreground, false));
        Some(LabelAttributes::new(&entries))
    } else {
        attributes.cloned()
    };
    let resolved = resolve_label_paint_attributes(effective.as_ref(), text, base_font)?;
    if resolved.size_set && resolved.values.font.as_ref().is_some_and(|f| f.size <= 0) {
        return Err(render_err(ErrorKind::InvalidText, "widget paint: entry text attributes"));
    }
    Ok(resolved)
}

fn label_attribute_pieces(attributes: Option<&LabelAttributes>, text: &str) -> Result<Vec<(Range<usize>, LabelAttributes)>, ToolkitError> {
    let entries = attributes.map_or(&[][..], LabelAttributes::entries);
    let mut cuts = vec![0, text.len()];
    for entry in entries {
        for edge in [entry.start_byte.min(text.len()), entry.end_byte.min(text.len())] {
            if !text.is_char_boundary(edge) {
                return Err(render_err(ErrorKind::InvalidText, "widget paint: label attribute source"));
            }
            cuts.push(edge);
        }
    }
    cuts.sort_unstable();
    cuts.dedup();
    Ok(cuts
        .windows(2)
        .map(|p| {
            let covering: Vec<_> = entries
                .iter()
                .filter(|e| e.start_byte <= p[0] && e.end_byte >= p[1])
                .map(|e| LabelAttribute { start_byte: 0, end_byte: p[1] - p[0], style: e.style.clone() })
                .collect();
            (p[0]..p[1], LabelAttributes::new(&covering))
        })
        .collect())
}

pub(crate) struct EntryRunBase<'a> {
    pub description: &'a TextFontDescription,
    pub font: &'a Arc<Font>,
    pub font_size: f64,
    pub configuration: &'a TextShapingConfig,
    pub font_map: Option<&'a FontMap>,
    pub placeholder: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct EntryRunStyle {
    pub bytes: Range<usize>,
    pub font: Arc<Font>,
    pub font_size: f64,
    pub configuration: TextShapingConfig,
    pub level: u8,
}

impl EntryRunStyle {
    pub(crate) fn resolve(bytes: Range<usize>, resolved: &LabelPaintAttributes, base: &EntryRunBase<'_>) -> Result<Self, ToolkitError> {
        let font = if resolved.selects_font {
            let desc = resolved.values.font.as_ref().ok_or_else(|| render_err(ErrorKind::InvalidText, "widget paint: entry text attributes"))?;
            base.font_map.ok_or_else(|| render_err(ErrorKind::NotFound, "widget paint: missing font map"))?.resolve(desc)?.font()
        } else {
            base.font.clone()
        };
        Ok(Self {
            bytes,
            font,
            font_size: label_paint_font_size(base.font_size, &resolved.values, resolved.size_set)?,
            configuration: resolved.values.shaping_configuration(base.configuration),
            level: 0,
        })
    }

    pub(crate) fn layout(
        &self,
        text: &str,
        width: f64,
        missing_glyphs: MissingGlyphPolicy,
        tabs: Option<&TextTabArray>,
    ) -> Result<ShapedTextLayout, ToolkitError> {
        let dir = if self.level % 2 == 1 { TextShapeDirection::RightToLeft } else { TextShapeDirection::LeftToRight };
        let mut opts = ShapedTextLayoutOptions::new(PathPoint::new(0.0, 0.0)?, width, self.font_size, dir);
        opts.missing_glyphs = missing_glyphs;
        Ok(if text.contains('\t') {
            ShapedTextLayout::from_text_tabbed_clipped(self.font.clone(), text, opts, &self.configuration, tabs)
        } else {
            ShapedTextLayout::from_text_clipped(self.font.clone(), text, opts, &self.configuration)
        }?)
    }
}

pub(crate) fn entry_bidi_runs(
    text: &str,
    runs: Option<Vec<EntryRunStyle>>,
    base: Option<&EntryRunStyle>,
    direction: TextShapeDirection,
) -> Result<Option<Vec<EntryRunStyle>>, ToolkitError> {
    let para = match direction {
        TextShapeDirection::LeftToRight => TextBidiDirection::LeftToRight,
        TextShapeDirection::RightToLeft => TextBidiDirection::RightToLeft,
    };
    let para_level = u8::from(para == TextBidiDirection::RightToLeft);
    let levels = TextBidiParagraph::resolve_single_paragraph(text, Some(para), para)
        .map_err(|_| render_err(ErrorKind::InvalidText, "widget paint: entry text attributes"))?
        .logical_line_runs();
    let runs = match runs {
        Some(runs) => runs,
        None if levels.iter().all(|r| r.level == para_level) => return Ok(None),
        None => vec![EntryRunStyle {
            bytes: 0..text.len(),
            ..base.ok_or_else(|| render_err(ErrorKind::InvalidText, "widget paint: entry text attributes"))?.clone()
        }],
    };
    let mut split = Vec::with_capacity(runs.len() + levels.len());
    for run in runs {
        for level in &levels {
            let (s, e) = (run.bytes.start.max(level.bytes.start), run.bytes.end.min(level.bytes.end));
            if s < e {
                split.push(EntryRunStyle { bytes: s..e, level: level.level, ..run.clone() });
            }
        }
    }
    Ok(Some(split))
}

pub(crate) fn entry_piece_layout(
    text: &str,
    runs: &[EntryRunStyle],
    width: f64,
    direction: TextShapeDirection,
    missing_glyphs: MissingGlyphPolicy,
    tabs: Option<&TextTabArray>,
    origin: PathPoint,
) -> Result<ShapedPieceLayout, ToolkitError> {
    let mut pieces = Vec::with_capacity(runs.len());
    for run in runs {
        let piece = text.get(run.bytes.clone()).ok_or_else(|| render_err(ErrorKind::InvalidText, "widget paint: label attribute source"))?;
        pieces.push(ShapedTextPiece::new(run.bytes.clone(), run.level, run.layout(piece, width, missing_glyphs, tabs)?)?);
    }
    Ok(ShapedPieceLayout::new(text, pieces, direction, origin)?)
}

pub(crate) fn entry_attribute_runs(
    attributes: Option<&LabelAttributes>,
    text: &str,
    base: &EntryRunBase<'_>,
) -> Result<Option<Vec<EntryRunStyle>>, ToolkitError> {
    if resolve_entry_paint_attributes(attributes, text, Some(base.description), base.placeholder).is_ok() {
        return Ok(None);
    }
    label_attribute_pieces(attributes, text)?
        .into_iter()
        .map(|(bytes, covering)| {
            let piece = text.get(bytes.clone()).ok_or_else(|| render_err(ErrorKind::InvalidText, "widget paint: label attribute source"))?;
            let resolved = resolve_entry_paint_attributes(Some(&covering), piece, Some(base.description), base.placeholder)?;
            EntryRunStyle::resolve(bytes, &resolved, base)
        })
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

pub(crate) fn label_paint_font_size(base: f64, values: &TextAttributesValues, size_set: bool) -> Result<f64, ToolkitError> {
    let size = values
        .font
        .as_ref()
        .filter(|f| size_set && f.size > 0)
        .map_or(base, |f| {
            f64::from(f.size) / f64::from(TEXT_FONT_SCALE)
                * if f.absolute_size { 1.0 } else { STYLE_FONT_DEFAULT_DPI / STYLE_FONT_POINTS_PER_INCH }
        })
        * values.font_scale;
    if !size.is_finite() || size < 0.0 {
        return Err(render_err(ErrorKind::Unsupported, "widget paint: unsupported text metrics"));
    }
    Ok(size)
}

fn mirrored(fraction: f64, dir: WidgetLayoutDirection) -> f64 {
    match dir { WidgetLayoutDirection::LeftToRight => fraction, WidgetLayoutDirection::RightToLeft => 1.0 - fraction }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct EntryPaintState {
    display_revision: u64,
    standard_cursor_byte: usize,
    kind: EntryDisplayKind,
    selection_anchor: usize,
    cursor: usize,
    scroll_offset: i32,
    allocated_baseline: Option<i32>,
    character_count: usize,
    direction: WidgetLayoutDirection,
    xalign: f32,
    has_frame: bool,
    progress: EntryProgressSnapshot,
}

#[derive(Clone, Debug, PartialEq)]
struct EntryProgressPaint {
    geometry: EntryProgressGeometry,
    chrome: CssComputedStyle,
}

#[derive(Clone, Debug)]
struct LabelPaintState {
    angle: f64,
    pattern: Option<String>,
    attributes: Option<LabelAttributes>,
    underline_positions: Vec<usize>,
    xalign: f32,
    yalign: f32,
    wrap: bool,
    single_line_mode: bool,
    selectable: bool,
    selection: LabelSelection,
    wrap_mode: LabelWrapMode,
    lines: i32,
    ellipsize: TextEllipsizeMode,
    justification: LabelJustification,
    direction: WidgetLayoutDirection,
    base_font_description: Option<TextFontDescription>,
    paint_spans: Arc<[TextPaintSpan]>,
    underline_style: Option<TextUnderline>,
    strikethrough_positions: Arc<[usize]>,
    strikethrough_metrics: Option<TextUnderlineMetrics>,
    allocated_baseline: Option<f64>,
    decoration_geometry_clip: Option<VectorClipRect>,
}

impl LabelPaintState {
    fn capture(source: &LabelSnapshot, direction: WidgetLayoutDirection) -> Result<Self, ToolkitError> {
        if !source.xalign.is_finite() || !source.yalign.is_finite() || !(0.0..=1.0).contains(&source.xalign) || !(0.0..=1.0).contains(&source.yalign) {
            return Err(render_err(ErrorKind::Unsupported, "widget paint: unsupported text metrics"));
        }
        Ok(Self {
            angle: source.effective_angle(),
            pattern: None,
            attributes: source.effective_attributes(),
            underline_positions: if source.markup_attribute_origin == LabelMarkupAttributeOrigin::Pattern {
                Vec::new()
            } else {
                source.underline_positions.to_vec()
            },
            xalign: source.xalign,
            yalign: source.yalign,
            wrap: source.wrap,
            single_line_mode: source.single_line_mode,
            selectable: source.selectable,
            selection: source.selection,
            wrap_mode: source.wrap_mode,
            lines: source.lines,
            ellipsize: source.ellipsize,
            justification: source.justification,
            direction,
            base_font_description: None,
            paint_spans: Arc::from([]),
            underline_style: None,
            strikethrough_positions: Arc::from([]),
            strikethrough_metrics: None,
            allocated_baseline: None,
            decoration_geometry_clip: None,
        })
    }

    fn horizontal_fraction(&self) -> f64 { mirrored(f64::from(self.xalign), self.direction) }

    fn layout_origin(&self, width: f64, height: f64, ascent: f64, bounds: PixelRect, content: PixelRect) -> Result<PathPoint, ToolkitError> {
        if !width.is_finite() || width < 0.0 {
            return Err(render_err(ErrorKind::Overflow, "widget paint: text outside bounds"));
        }
        let x = content.x() as f64 + (f64::from(content.width()) - width) * self.horizontal_fraction();
        let y = self.allocated_baseline.map_or_else(
            || content.y() as f64 + (f64::from(content.height()) - height) * f64::from(self.yalign),
            |b| bounds.y() as f64 + b - ascent,
        );
        PathPoint::new(x, y).map_err(ToolkitError::from)
    }

    fn line_alignment(&self) -> TextLineAlignment {
        match (self.justification, self.direction) {
            (LabelJustification::Left | LabelJustification::Fill, WidgetLayoutDirection::LeftToRight)
            | (LabelJustification::Right, WidgetLayoutDirection::RightToLeft) => TextLineAlignment::Start,
            (LabelJustification::Right, WidgetLayoutDirection::LeftToRight)
            | (LabelJustification::Left | LabelJustification::Fill, WidgetLayoutDirection::RightToLeft) => TextLineAlignment::End,
            (LabelJustification::Center, _) => TextLineAlignment::Center,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct WidgetPaintSnapshot {
    bounds: PixelRect,
    text: String,
    visible: bool,
    sensitive: bool,
    active: bool,
    focus_visible: bool,
    mnemonics_visible: bool,
    font_map: Option<FontMap>,
    progress: Option<ProgressBarGeometry>,
    label: Option<Arc<LabelPaintState>>,
    image: Option<Arc<ImageSnapshot>>,
    entry: Option<EntryPaintState>,
    entry_attributes: Option<LabelAttributes>,
    entry_tabs: Option<TextTabArray>,
    entry_font_description: Option<TextFontDescription>,
    entry_paint_spans: Option<Arc<[TextPaintSpan]>>,
    entry_runs: Option<Arc<[EntryRunStyle]>>,
    entry_progress: Option<EntryProgressPaint>,
}

fn append_raster_image(
    fills: &mut Vec<VectorFill>,
    clips: &mut Option<Vec<Option<VectorClipRect>>>,
    image: &ImageSnapshot,
    bounds: PixelRect,
    clip: PixelRect,
    flatten: FlattenOptions,
) -> Result<bool, ToolkitError> {
    let geom = image.geometry(bounds, clip)?;
    let (Some(pixels), Some(origin), Some(painted)) = (image.storage.pixels(), geom.image, geom.painted) else {
        return Ok(false);
    };
    let source = PixelRect::new(painted.x() - origin.x(), painted.y() - origin.y(), painted.width(), painted.height())?;
    let image_fills = raster_pixel_fills(pixels, source, PathPoint::new(painted.x() as f64, painted.y() as f64)?, flatten)?;
    let emitted = !image_fills.is_empty();
    push_clipped(fills, clips, image_fills, VectorClipRect::from_rect(painted)?);
    Ok(emitted)
}

pub(crate) fn raster_pixel_fills(
    pixels: &ImagePixels,
    source: PixelRect,
    origin: PathPoint,
    flatten: FlattenOptions,
) -> Result<Vec<VectorFill>, ToolkitError> {
    let oob = || ToolkitError::new(ErrorDomain::Widget, ErrorKind::Overflow, "surface: out of bounds");
    if source.intersection(pixels.dimensions().bounds()) != Some(source) && !source.is_empty() {
        return Err(oob());
    }
    let mut fills = Vec::new();
    for row in source.y()..source.bottom() {
        let mut col = source.x();
        while col < source.right() {
            let color = pixels.surface().pixel(col as u32, row as u32).ok_or_else(oob)?;
            let begin = col;
            col += 1;
            while col < source.right() && pixels.surface().pixel(col as u32, row as u32) == Some(color) {
                col += 1;
            }
            if color.alpha == 0 { continue; }
            let (l, t) = (origin.x() + (begin - source.x()) as f64, origin.y() + (row - source.y()) as f64);
            fills.push(polygon_fill(&rect_points(l, t, l + (col - begin) as f64, t + 1.0), ProfiledColor::from_pixel(color, pixels.profile()), flatten)?);
        }
    }
    Ok(fills)
}

fn paint_image_snapshot(snapshot: WidgetPaintSnapshot, clip: PixelRect, flatten: FlattenOptions) -> Result<WidgetPaint, ToolkitError> {
    let image = snapshot.image.clone().ok_or_else(|| render_err(ErrorKind::Render, "widget paint: expected image"))?;
    let (mut fills, mut clips, mut linear_samples) = (Vec::new(), None, false);
    if let Some(clip) = snapshot.bounds.intersection(clip).filter(|_| snapshot.visible) {
        flatten.validate()?;
        linear_samples = append_raster_image(&mut fills, &mut clips, &image, snapshot.bounds, clip, flatten)?;
    }
    let mut paint = WidgetPaint::new(snapshot, fills, clips);
    paint.linear_samples = linear_samples;
    Ok(paint)
}

impl WidgetPaintSnapshot {
    fn capture(widget: &WidgetState, bounds: PixelRect, text: String) -> Result<Self, ToolkitError> {
        let live = !widget.is_destroyed();
        let window = if live { widget.containing_window()? } else { None };
        let flags = widget.get_state_flags();
        Ok(Self {
            bounds,
            text,
            visible: widget.is_effectively_visible(),
            sensitive: widget.is_effectively_sensitive(),
            active: flags.contains(WidgetStateFlags::ACTIVE) || flags.contains(WidgetStateFlags::CHECKED),
            focus_visible: live && widget.has_visible_focus()?,
            mnemonics_visible: widget.setting_boolean("gtk-enable-mnemonics", true)
                && widget.is_effectively_sensitive()
                && window.as_ref().is_some_and(|w| w.get_mnemonics_visible()),
            font_map: if live { widget.effective_font_map()? } else { None },
            progress: None,
            label: None,
            image: None,
            entry: None,
            entry_attributes: None,
            entry_tabs: None,
            entry_font_description: None,
            entry_paint_spans: None,
            entry_runs: None,
            entry_progress: None,
        })
    }

    pub(crate) fn capture_image(image: &Image, bounds: PixelRect) -> Result<Self, ToolkitError> {
        let source = image.prepare_snapshot()?;
        let mut s = Self::capture(&image.widget(), bounds, String::new())?;
        s.image = Some(Arc::new(source.as_ref().clone()));
        Ok(s)
    }

    pub(crate) fn paint_image(self, flatten: FlattenOptions) -> Result<WidgetPaint, ToolkitError> {
        let clip = self.bounds;
        paint_image_snapshot(self, clip, flatten)
    }

    pub(crate) fn paint_image_clipped(self, clip: PixelRect, flatten: FlattenOptions) -> Result<WidgetPaint, ToolkitError> {
        paint_image_snapshot(self, clip, flatten)
    }

    pub(crate) fn capture_label_with_direction(
        label: &Label,
        logical_bounds: PixelRect,
        direction: WidgetLayoutDirection,
    ) -> Result<Self, ToolkitError> {
        let source = label.snapshot();
        let mut policy = LabelPaintState::capture(&source, direction)?;
        let css = label.widget().get_style_context().ok().and_then(|c| c.capture().ok()).and_then(|c| c.computed().text_attributes());
        policy.attributes = styled_label_attributes(css.as_ref(), policy.attributes.take());
        if !source.links.is_empty() {
            let pointer = label.link_paint_state();
            let ctx = label.widget().get_style_context().map_err(attribute_error)?;
            let mut colors: Vec<(crate::widget_path::WidgetPathState, ProfiledColor)> = Vec::new();
            let mut attrs = Vec::new();
            for (index, link) in source.links.iter().enumerate() {
                let state = pointer.flags(index, link.visited);
                let color = match colors.iter().find(|(f, _)| *f == state) {
                    Some((_, c)) => *c,
                    None => {
                        let c = ctx.capture_named("link", state).map_err(attribute_error)?.computed().color;
                        let color = ProfiledColor::new(c.channels(), 1.0, c.profile())?;
                        colors.push((state, color));
                        color
                    }
                };
                let mut style = TextTagStyle::default();
                style.values.foreground = Some(color);
                style.values.underline = TextUnderline::Single;
                style.set_enabled(TextAttributeKey::Foreground, true);
                style.set_enabled(TextAttributeKey::Underline, true);
                attrs.push(LabelAttribute { start_byte: link.bytes.start, end_byte: link.bytes.end, style });
            }
            if let Some(existing) = &policy.attributes { attrs.extend_from_slice(existing.entries()); }
            policy.attributes = Some(LabelAttributes::new(&attrs));
        }
        let widget = label.widget();
        let mut captured = Self::capture(widget, logical_bounds, source.text.to_string())?;
        captured.mnemonics_visible = label.mnemonics_visible()
            && widget.setting_boolean("gtk-enable-mnemonics", true)
            && widget.is_effectively_sensitive()
            && label.get_mnemonic_widget().is_none_or(|t| t.is_effectively_sensitive());
        captured.label = Some(Arc::new(policy));
        Ok(captured)
    }

    pub(crate) fn with_label_baseline(mut self, baseline: i32) -> Self {
        if let Some(label) = &mut self.label {
            Arc::make_mut(label).allocated_baseline = (baseline >= 0).then_some(f64::from(baseline));
        }
        self
    }

    pub(crate) fn with_label_font_description(mut self, desc: &TextFontDescription) -> Result<Self, ToolkitError> {
        let label = self.label.as_mut().ok_or_else(|| render_err(ErrorKind::InvalidText, "widget paint: expected label"))?;
        Arc::make_mut(label).base_font_description = Some(normalized_font(desc)?);
        Ok(self)
    }

    pub(crate) fn with_entry_font_description(mut self, desc: &TextFontDescription) -> Result<Self, ToolkitError> {
        if self.entry.is_none() { return Err(render_err(ErrorKind::InvalidArgument, "widget paint: expected entry")); }
        self.entry_font_description = Some(normalized_font(desc)?);
        Ok(self)
    }

    pub(crate) fn capture_progress_bar(progress: &ProgressBar, logical_bounds: PixelRect, metrics: ProgressBarLayoutMetrics) -> Result<Self, ToolkitError> {
        let state = progress.snapshot();
        let mut s = Self::capture(&progress.widget(), logical_bounds, state.display_text().unwrap_or_default())?;
        if s.visible && !logical_bounds.is_empty() {
            s.progress = Some(state.geometry(logical_bounds, metrics)?);
        }
        Ok(s)
    }

    pub(crate) fn capture_entry_with_context(entry: &Entry, logical_bounds: PixelRect, focused: bool, direction: WidgetLayoutDirection) -> Result<Self, ToolkitError> {
        Self::capture_entry_layout(entry, &entry.capture_layout_text(focused, direction)?, logical_bounds)
    }

    pub(crate) fn capture_entry_layout(entry: &Entry, layout: &EntryLayoutSnapshot, logical_bounds: PixelRect) -> Result<Self, ToolkitError> {
        let css = entry.widget().get_style_context().ok().and_then(|c| c.capture().ok()).and_then(|c| c.computed().text_attributes());
        let (source, selection) = (layout.display(), layout.selection());
        let mut s = Self::capture(&entry.widget(), logical_bounds, layout.paint_text().to_owned())?;
        s.entry = Some(EntryPaintState {
            display_revision: entry.presentation_epoch(),
            standard_cursor_byte: layout.standard_cursor_byte()?,
            kind: source.kind,
            direction: source.direction,
            selection_anchor: selection.anchor,
            cursor: selection.cursor,
            scroll_offset: entry.get_scroll_offset(),
            allocated_baseline: None,
            character_count: selection.character_count,
            xalign: source.policy.xalign,
            has_frame: source.policy.has_frame,
            progress: entry.progress_snapshot(),
        });
        s.entry_attributes = styled_label_attributes(css.as_ref(), layout.layout_attributes());
        s.entry_tabs = layout.tabs().cloned();
        Ok(s)
    }

    pub(crate) fn with_entry_progress_style(mut self, geometry: EntryProgressGeometry, style: CssComputedStyle) -> Result<Self, ToolkitError> {
        if self.entry.is_none() { return Err(render_err(ErrorKind::InvalidArgument, "widget paint: expected entry")); }
        style.check_uniform_border_paint()?;
        require_inside(self.bounds, geometry.layout().allocation)?;
        require_inside(self.bounds, geometry.layout().clip)?;
        if !style.box_shadows.is_empty() || !style.border_radii.is_right_angled() {
            return Err(render_err(ErrorKind::Unsupported, "widget paint: entry progress chrome unsupported"));
        }
        self.entry_progress = Some(EntryProgressPaint { geometry, chrome: style });
        Ok(self)
    }

    fn resolve_font(&self, desc: &TextFontDescription) -> Result<Arc<Font>, ToolkitError> {
        Ok(self.font_map.as_ref().ok_or_else(|| render_err(ErrorKind::NotFound, "widget paint: missing font map"))?.resolve(desc)?.font())
    }

    pub(crate) fn with_entry_baseline(mut self, baseline: i32) -> Self {
        if let Some(entry) = &mut self.entry {
            entry.allocated_baseline = (baseline >= 0).then_some(baseline);
        }
        self
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint_label_shaped_with_selection(
        self,
        font: Arc<Font>,
        style: WidgetPaintStyle,
        flatten: FlattenOptions,
        direction: TextShapeDirection,
        configuration: &TextShapingConfig,
        line_spacing: f64,
        policy: WidgetLabelSelectionPolicy,
    ) -> Result<WidgetPaint, ToolkitError> {
        if self.label.is_none() { return Err(render_err(ErrorKind::InvalidText, "widget paint: expected label")); }
        self.paint_text(
            font,
            style,
            flatten,
            PaintTextMode::Shaped { direction, configuration, wrap: ShapedTextWrapMode::None, line_spacing },
            true,
            None,
        )?
        .with_label_selection(policy, flatten)
    }

    pub(crate) fn paint_shaped(
        self,
        font: Arc<Font>,
        style: WidgetPaintStyle,
        flatten: FlattenOptions,
        direction: TextShapeDirection,
        configuration: &TextShapingConfig,
    ) -> Result<WidgetPaint, ToolkitError> {
        self.paint_text(font, style, flatten, PaintTextMode::shaped(direction, configuration), true, None)
    }

    pub(crate) fn paint_entry(
        self,
        font: Arc<Font>,
        style: WidgetPaintStyle,
        flatten: FlattenOptions,
        placeholder_color: ProfiledColor,
    ) -> Result<WidgetPaint, ToolkitError> {
        self.paint_entry_text(font, style, flatten, placeholder_color, PaintTextMode::PLAIN)
    }

    pub(crate) fn paint_entry_shaped(
        self,
        font: Arc<Font>,
        style: WidgetPaintStyle,
        flatten: FlattenOptions,
        placeholder_color: ProfiledColor,
        direction: TextShapeDirection,
        configuration: &TextShapingConfig,
    ) -> Result<WidgetPaint, ToolkitError> {
        self.paint_entry_text(font, style, flatten, placeholder_color, PaintTextMode::shaped(direction, configuration))
    }

    fn paint_entry_text(
        self,
        font: Arc<Font>,
        style: WidgetPaintStyle,
        flatten: FlattenOptions,
        placeholder_color: ProfiledColor,
        mode: PaintTextMode<'_>,
    ) -> Result<WidgetPaint, ToolkitError> {
        if self.entry.is_none() { return Err(render_err(ErrorKind::InvalidArgument, "widget paint: expected entry")); }
        self.paint_text(font, style, flatten, mode, false, Some(placeholder_color))
    }

    fn paint_text(
        self,
        font: Arc<Font>,
        style: WidgetPaintStyle,
        flatten: FlattenOptions,
        mode: PaintTextMode<'_>,
        allow_mnemonics: bool,
        placeholder_color: Option<ProfiledColor>,
    ) -> Result<WidgetPaint, ToolkitError> {
        let show_mnemonics = allow_mnemonics && self.mnemonics_visible && self.label.is_some();
        if self.image.is_some() { return self.paint_image(flatten); }
        if !self.visible || self.bounds.is_empty() { return Ok(WidgetPaint::new(self, Vec::new(), None)); }
        if !self.text.is_empty()
            && matches!(mode, PaintTextMode::Scalar { .. })
            && self.label.as_ref().is_some_and(|l| l.justification == LabelJustification::Fill)
        {
            return Err(render_err(ErrorKind::Unsupported, "widget paint: label fill justification unsupported"));
        }
        flatten.validate()?;
        let has_entries = |a: &Option<LabelAttributes>| a.as_ref().is_some_and(|a| !a.entries().is_empty());
        if self.entry.is_some() && (self.entry_font_description.is_some() || has_entries(&self.entry_attributes)) {
            return self.paint_attributed_entry(font, style, flatten, mode, placeholder_color);
        }
        if let Some(label) = &self.label {
            if has_entries(&label.attributes) || label.base_font_description.is_some() {
                return self.paint_attributed_label(font, style, flatten, mode, show_mnemonics, placeholder_color);
            }
            if label.angle != 0.0 && label.angle != 360.0 {
                return self.paint_rotated_label(font, style, flatten, mode, show_mnemonics, placeholder_color);
            }
        }
        if self.label.as_ref().is_some_and(|l| l.single_line_mode)
            && self.text.chars().any(|c| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}'))
        {
            return Err(render_err(ErrorKind::Unsupported, "widget paint: label single paragraph unsupported"));
        }
        if self.entry.is_some()
            && self.text.chars().any(|c| (c.is_control() && c != '\t') || matches!(c, '\u{2028}' | '\u{2029}'))
        {
            return Err(render_err(ErrorKind::Unsupported, "widget paint: entry single paragraph unsupported"));
        }
        if self.entry.is_some_and(|e| e.progress.visible()) && self.entry_progress.is_none() {
            return Err(render_err(ErrorKind::InvalidGeometry, "widget paint: entry progress geometry required"));
        }
        let placeholder = self.entry.is_some_and(|e| e.kind == EntryDisplayKind::Placeholder);
        if placeholder && !self.text.is_empty() && placeholder_color.is_none() {
            return Err(render_err(ErrorKind::Style, "widget paint: entry placeholder color required"));
        }
        let palette = style.palette(self.sensitive, self.active);
        let text_color = if placeholder { placeholder_color.unwrap_or(palette.text) } else { palette.text };
        let boxed = self.label.is_none();
        let border_width = if boxed && self.entry.is_none_or(|e| e.has_frame) { style.border_width } else { 0 };
        let box_bounds = self.progress.map_or(self.bounds, |p| p.trough);
        let border_inner = inset(box_bounds, WidgetPaintPadding::uniform(border_width))?;
        let content = match self.progress {
            Some(_) if self.text.is_empty() => border_inner,
            Some(p) => inset(p.text.unwrap_or(border_inner), style.padding)?,
            None => inset(border_inner, style.padding)?,
        };
        let mut fills = if boxed {
            framed_box(box_bounds, border_width, palette.background, palette.border, flatten)?
        } else {
            Vec::new()
        };
        let mut clips = None;
        if let Some(fill_bounds) = self.progress.and_then(|p| p.progress.intersection(border_inner)) {
            fills.push(rectangle_fill(fill_bounds, style.palette(self.sensitive, true).background, flatten)?);
        }
        let mut entry_progress_fill = None;
        if let Some(progress) = &self.entry_progress {
            if let Some(rect) = progress.geometry.progress().filter(|r| !r.is_empty()) {
                let clip = VectorClipRect::from_rect(progress.geometry.layout().clip)?;
                let rect = progress.chrome.margin.inner_box(rect)?;
                if !rect.is_empty() {
                    entry_progress_fill = Some(fills.len());
                    let mut added = vec![rectangle_fill(rect, progress.chrome.background, flatten)?];
                    if progress.chrome.border_width != 0 {
                        let inner = inset(rect, WidgetPaintPadding::uniform(progress.chrome.border_width))?;
                        added.push(border_fill(rect, inner, progress.chrome.border, flatten)?);
                    }
                    push_clipped(&mut fills, &mut clips, added, clip);
                }
            }
        }
        if self.focus_visible && (self.entry.is_none() || style.border_width == 0) && !content.is_empty() {
            let outline = WINDOW_FOCUS_OUTLINE_WIDTH.min(content.width() / 2).min(content.height() / 2);
            if outline != 0 {
                let inner = inset(content, WidgetPaintPadding::uniform(outline))?;
                fills.push(border_fill(content, inner, palette.text, flatten)?);
            }
        }
        let text_fill_start = fills.len();
        let text_layout = if self.text.is_empty() && self.entry.is_none() {
            None
        } else {
            let layout = self.build_positioned_layout(font, style, mode, content, placeholder)?;
            let glyph_fills = if let Some(l) = self.label.as_ref().filter(|l| !l.paint_spans.is_empty()) {
                layout.vector_fills_with_foregrounds(flatten, text_color, &l.paint_spans)?
            } else if let Some(spans) = self.entry_paint_spans.as_deref() {
                layout.vector_fills_with_foregrounds(flatten, text_color, spans)?
            } else {
                layout.vector_fills(flatten, text_color)?
            };
            if self.label.is_none() && self.entry.is_none() {
                for fill in &glyph_fills {
                    if let Some(b) = fill.path.bounds() {
                        if b.minimum().x() < content.x() as f64 || b.minimum().y() < content.y() as f64
                            || b.maximum().x() > content.right() as f64 || b.maximum().y() > content.bottom() as f64
                        {
                            return Err(render_err(ErrorKind::Overflow, "widget paint: text outside bounds"));
                        }
                    }
                }
            }
            if self.label.is_some() || self.entry.is_some() {
                let frame = if self.entry.is_some() { content } else { self.bounds };
                push_clipped(&mut fills, &mut clips, glyph_fills, VectorClipRect::from_rect(frame)?);
            } else {
                fills.extend(glyph_fills);
            }
            self.append_label_decorations(&layout, show_mnemonics, palette.text, flatten, &mut fills, &mut clips)?;
            Some(layout)
        };
        let mut paint = WidgetPaint::new(self, fills, clips);
        paint.text_layout = text_layout;
        paint.text_content = Some(content);
        paint.text_fill_start = text_fill_start;
        paint.entry_progress_fill = entry_progress_fill;
        Ok(paint)
    }

    fn build_positioned_layout(
        &self,
        font: Arc<Font>,
        style: WidgetPaintStyle,
        mode: PaintTextMode<'_>,
        content: PixelRect,
        placeholder: bool,
    ) -> Result<PaintTextLayout, ToolkitError> {
        let origin = PathPoint::new(content.x() as f64, content.y() as f64)?;
        let alignment = if self.label.is_some() || self.entry.is_some() {
            TextLineAlignment::Start
        } else {
            match style.horizontal {
                WidgetPaintAlignment::Start => TextLineAlignment::Start,
                WidgetPaintAlignment::Center => TextLineAlignment::Center,
                WidgetPaintAlignment::End => TextLineAlignment::End,
            }
        };
        let mode = if self.entry.is_some() || self.progress.is_some() {
            mode.unwrapped_policy()
        } else {
            self.label.as_ref().map_or(mode, |l| mode.label_policy(l))
        };
        let ellipsis = if placeholder {
            Some(TextEllipsisOptions { mode: TextEllipsizeMode::End, maximum_lines_per_paragraph: Some(1) })
        } else if let Some(progress) = self.progress {
            Some(TextEllipsisOptions {
                mode: match progress.ellipsize {
                    ProgressBarEllipsize::None => TextEllipsizeMode::None,
                    ProgressBarEllipsize::Start => TextEllipsizeMode::Start,
                    ProgressBarEllipsize::Middle => TextEllipsizeMode::Middle,
                    ProgressBarEllipsize::End => TextEllipsizeMode::End,
                },
                maximum_lines_per_paragraph: Some(1),
            })
        } else {
            self.label.as_ref().map(|l| crate::widget::label_ellipsis_options(l.wrap, l.lines, l.ellipsize))
        };
        let layout_width = if self.label.as_ref().is_some_and(|l| !l.wrap && l.ellipsize == TextEllipsizeMode::None) {
            f64::from(crate::layout::MAX_PIXEL_COUNT)
        } else {
            f64::from(content.width())
        };
        let entry_runs = match (self.entry.is_some(), mode) {
            (true, PaintTextMode::Shaped { direction, configuration, .. }) => entry_bidi_runs(
                &self.text,
                self.entry_runs.as_deref().map(<[EntryRunStyle]>::to_vec),
                Some(&EntryRunStyle {
                    bytes: 0..self.text.len(),
                    font: font.clone(),
                    font_size: style.font_size,
                    configuration: configuration.clone(),
                    level: 0,
                }),
                direction,
            )?,
            _ => self.entry_runs.as_deref().map(<[EntryRunStyle]>::to_vec),
        };
        let layout = match (entry_runs, mode) {
            (Some(runs), PaintTextMode::Shaped { direction, .. }) => PaintTextLayout::Pieces(entry_piece_layout(
                &self.text, &runs, layout_width, direction, style.missing_glyphs, self.entry_tabs.as_ref(), origin,
            )?),
            (Some(_), PaintTextMode::Scalar { .. }) => {
                return Err(render_err(ErrorKind::InvalidText, "widget paint: entry text attributes"));
            }
            (None, _) => mode.layout(
                font, &self.text, origin, layout_width, style, alignment, ellipsis,
                self.label.is_some(), self.entry.is_some(), self.entry_tabs.as_ref(),
            )?,
        };
        let layout = if self.label.as_ref().is_some_and(|l| l.justification == LabelJustification::Fill) {
            match layout {
                PaintTextLayout::Shaped(l) => PaintTextLayout::Shaped(l.justified()?),
                _ => return Err(render_err(ErrorKind::Unsupported, "widget paint: label fill justification unsupported")),
            }
        } else {
            layout
        };
        if self.label.is_none() && self.entry.is_none() && layout.height() > f64::from(content.height()) {
            return Err(render_err(ErrorKind::Overflow, "widget paint: text outside bounds"));
        }
        let label_origin = self
            .label
            .as_ref()
            .map(|l| l.layout_origin(layout.width(), layout.height(), layout.ascent(), self.bounds, content))
            .transpose()?;
        let (x, vertical) = if let Some(origin) = label_origin {
            (origin.x(), 0.0)
        } else if let Some(entry) = self.entry {
            let w = layout.width();
            if !w.is_finite() || w < 0.0 {
                return Err(render_err(ErrorKind::Overflow, "widget paint: text outside bounds"));
            }
            let vp = f64::from(content.width());
            let x = if w > vp {
                content.x() as f64 - f64::from(entry.scroll_offset)
            } else {
                content.x() as f64 + (vp - w) * mirrored(f64::from(entry.xalign), entry.direction)
            };
            (x, style.vertical.fraction())
        } else {
            (content.x() as f64, style.vertical.fraction())
        };
        let y = if let Some(baseline) = self.entry.and_then(|e| e.allocated_baseline) {
            let avail = f64::from(content.height()) - layout.height();
            let offset = if avail < 0.0 { avail / 2.0 } else { (f64::from(baseline) - layout.ascent()).clamp(0.0, avail) };
            content.y() as f64 + offset
        } else if let Some(origin) = label_origin {
            origin.y()
        } else {
            content.y() as f64 + (f64::from(content.height()) - layout.height()) * vertical
        };
        let origin = PathPoint::new(x, y)?;
        if let Some(label) = &self.label {
            let w = layout.width();
            layout.positioned_with_line_alignment(origin, w, label.line_alignment())
        } else {
            layout.positioned(origin)
        }
    }

    fn append_label_decorations(
        &self,
        layout: &PaintTextLayout,
        show_mnemonics: bool,
        color: ProfiledColor,
        flatten: FlattenOptions,
        fills: &mut Vec<VectorFill>,
        clips: &mut Option<Vec<Option<VectorClipRect>>>,
    ) -> Result<(), ToolkitError> {
        let Some(label) = self.label.as_deref() else { return Ok(()); };
        let clip = match label.decoration_geometry_clip {
            Some(clip) => clip,
            None => VectorClipRect::from_rect(self.bounds)?,
        };
        if !label.strikethrough_positions.is_empty() {
            let source = TextUnderlineSource::Explicit(label.strikethrough_metrics.ok_or_else(|| {
                render_err(ErrorKind::Unavailable, "widget paint: label strikethrough metrics unavailable")
            })?);
            let strike = label_decoration_paint(layout, Some(label), &label.strikethrough_positions, source, clip, flatten, color)?;
            push_clipped(fills, clips, strike.fills, clip);
        }
        let pattern_positions = label.pattern.as_ref().map(|pattern| {
            pattern.as_bytes().iter().zip(self.text.chars()).enumerate().filter_map(|(i, (b, _))| (*b == b'_').then_some(i)).collect::<Vec<_>>()
        });
        if pattern_positions.is_some() || show_mnemonics {
            let positions = pattern_positions.as_deref().unwrap_or(label.underline_positions.as_slice());
            let source = label.underline_style.map_or(TextUnderlineSource::FontLow, |s| label_underline_source(s, TextUnderlineSource::FontLow));
            let styles = underline_spans(&label.paint_spans, source, color);
            let ul = layout.mnemonic_underlines_styled(positions, source, &styles, clip, flatten, color)?;
            if !ul.fills.is_empty() {
                push_clipped(fills, clips, ul.fills, clip);
            }
        }
        Ok(())
    }

    fn paint_attributed_entry(
        mut self,
        mut font: Arc<Font>,
        mut style: WidgetPaintStyle,
        flatten: FlattenOptions,
        mode: PaintTextMode<'_>,
        placeholder_color: Option<ProfiledColor>,
    ) -> Result<WidgetPaint, ToolkitError> {
        let attributes = self.entry_attributes.take();
        let base_font = self.entry_font_description.take();
        self.entry_paint_spans = None;
        self.entry_runs = None;
        let placeholder = self.entry.is_some_and(|e| e.kind == EntryDisplayKind::Placeholder);
        let (spans, underline, strikethrough, cfg_holder);
        match resolve_entry_paint_attributes(attributes.as_ref(), &self.text, base_font.as_ref(), placeholder) {
            Ok(resolved) => {
                let values = &resolved.values;
                cfg_holder = resolved.shaping_override(mode, render_err(ErrorKind::InvalidText, "widget paint: entry text attributes"))?;
                if resolved.selects_font {
                    let desc = values.font.as_ref().ok_or_else(|| render_err(ErrorKind::InvalidText, "widget paint: entry text attributes"))?;
                    font = self.resolve_font(desc)?;
                }
                style.font_size = label_paint_font_size(style.font_size, values, resolved.size_set)?;
                if let Some(color) = values.foreground.filter(|_| !placeholder) { style.set_text(color); }
                underline = resolved.underline_set.then_some(values.underline);
                strikethrough = resolved.strikethrough_set.then_some(values.strikethrough);
                spans = Arc::<[TextPaintSpan]>::from(resolved.paint_spans);
                if !spans.is_empty() { self.entry_paint_spans = Some(spans.clone()); }
            }
            Err(error) => {
                let Some(description) = base_font.as_ref() else { return Err(error); };
                let PaintTextMode::Shaped { configuration, .. } = mode else { return Err(error); };
                let base = EntryRunBase { description, font: &font, font_size: style.font_size, configuration, font_map: self.font_map.as_ref(), placeholder };
                let runs = entry_attribute_runs(attributes.as_ref(), &self.text, &base)?.ok_or(error)?;
                let mut entries = attributes.as_ref().map_or(Vec::new(), |a| a.entries().to_vec());
                if placeholder { entries.iter_mut().for_each(|e| e.style.set_enabled(TextAttributeKey::Foreground, false)); }
                let sets = |k| entries.iter().any(|e| e.style.is_set(k));
                underline = sets(TextAttributeKey::Underline).then_some(TextUnderline::None);
                strikethrough = sets(TextAttributeKey::Strikethrough).then_some(false);
                spans = Arc::from(text_paint_spans(&entries, &self.text)?);
                self.entry_paint_spans = Some(spans.clone());
                self.entry_runs = Some(Arc::from(runs));
                cfg_holder = None;
            }
        }
        let fg = if placeholder { placeholder_color.unwrap_or(style.palette(self.sensitive, self.active).text) } else { style.palette(self.sensitive, self.active).text };
        let dec_font = font.clone();
        let paint_mode = mode.with_configuration(cfg_holder.as_ref());
        let mut painted = self.paint_text(font, style, flatten, paint_mode, false, placeholder_color)?;
        painted.append_entry_decorations(&dec_font, style.font_size, &spans, underline, strikethrough, flatten, fg)?;
        painted.snapshot.entry_attributes = attributes;
        painted.snapshot.entry_font_description = base_font;
        Ok(painted)
    }

    fn paint_attributed_label(
        mut self,
        font: Arc<Font>,
        mut style: WidgetPaintStyle,
        flatten: FlattenOptions,
        mode: PaintTextMode<'_>,
        show_mnemonics: bool,
        placeholder_color: Option<ProfiledColor>,
    ) -> Result<WidgetPaint, ToolkitError> {
        let original = self.label.as_deref().ok_or_else(|| render_err(ErrorKind::InvalidText, "widget paint: expected label"))?.clone();
        let resolved = resolve_label_paint_attributes(original.attributes.as_ref(), &self.text, original.base_font_description.as_ref())?;
        let values = &resolved.values;
        let cfg = resolved.shaping_override(mode, render_err(ErrorKind::Unsupported, "widget paint: label attributes unsupported"))?;
        let mode = mode.with_configuration(cfg.as_ref());
        let font = if resolved.selects_font {
            self.resolve_font(values.font.as_ref().ok_or_else(|| render_err(ErrorKind::Unsupported, "widget paint: label attributes unsupported"))?)?
        } else {
            font
        };
        style.font_size = label_paint_font_size(style.font_size, values, resolved.size_set)?;
        if let Some(fg) = values.foreground.filter(|_| resolved.paint_spans.is_empty()) { style.set_text(fg); }
        let mut policy = original.clone();
        policy.attributes = None;
        policy.base_font_description = None;
        policy.underline_style = (resolved.underline_set && resolved.paint_spans.is_empty()).then_some(values.underline);
        policy.paint_spans = Arc::from(resolved.paint_spans);
        policy.strikethrough_positions = Arc::from([]);
        policy.strikethrough_metrics = None;
        if resolved.strikethrough_set && style.font_size > 0.0 {
            let pos = label_strikethrough_positions(&policy.paint_spans, &self.text, values.strikethrough)?;
            if !pos.is_empty() {
                policy.strikethrough_metrics = Some(strikethrough_metrics(&font, style.font_size)?);
                policy.strikethrough_positions = Arc::from(pos);
            }
        }
        if policy.paint_spans.iter().any(|s| s.underline.is_some()) {
            policy.pattern = Some(label_underline_pattern(&policy.paint_spans, &self.text, &original, show_mnemonics)?);
        } else if resolved.underline_set {
            policy.pattern = Some(if values.underline == TextUnderline::None { String::new() } else { "_".repeat(self.text.chars().count()) });
        }
        self.label = Some(Arc::new(policy));
        let mut painted = self.paint_text(font, style, flatten, mode, show_mnemonics, placeholder_color)?;
        painted.snapshot.label = Some(Arc::new(original));
        Ok(painted)
    }

    fn paint_rotated_label(
        self,
        font: Arc<Font>,
        style: WidgetPaintStyle,
        flatten: FlattenOptions,
        mode: PaintTextMode<'_>,
        show_mnemonics: bool,
        placeholder_color: Option<ProfiledColor>,
    ) -> Result<WidgetPaint, ToolkitError> {
        let source = self.label.as_deref().ok_or_else(|| render_err(ErrorKind::InvalidText, "widget paint: expected label"))?;
        if source.wrap || source.ellipsize != TextEllipsizeMode::None {
            return Err(render_err(ErrorKind::Unsupported, "widget paint: label rotated layout unsupported"));
        }
        let content = inset(self.bounds, style.padding)?;
        let diagonal = f64::from(content.width()).hypot(f64::from(content.height())).ceil().max(1.0);
        if diagonal > f64::from(i32::MAX) {
            return Err(render_err(ErrorKind::Overflow, "widget paint: text outside bounds"));
        }
        let mut inter = self.clone();
        inter.bounds = PixelRect::new(0, 0, diagonal as u32, diagonal as u32)?;
        let mut policy = source.clone();
        policy.angle = 0.0;
        policy.xalign = mirrored(0.0, source.direction) as f32;
        policy.yalign = 0.0;
        policy.allocated_baseline = None;
        policy.decoration_geometry_clip = Some(VectorClipRect::new(-MAX_VECTOR_GPU_COORDINATE, -MAX_VECTOR_GPU_COORDINATE, MAX_VECTOR_GPU_COORDINATE, MAX_VECTOR_GPU_COORDINATE)?);
        inter.label = Some(Arc::new(policy));
        let mut unrotated = style;
        unrotated.padding = WidgetPaintPadding::default();
        let mut painted = inter.paint_text(font, unrotated, flatten, mode, show_mnemonics, placeholder_color)?;
        let (w, h) = painted.text_layout.as_ref().map_or((0.0, 0.0), |l| (l.width(), l.height()));
        let transform = rotated_label_transform(source, content, w, h, painted.text_layout.as_ref().is_some_and(|l| l.line_count() > 1))?;
        for fill in &mut painted.fills { *fill = fill.transformed(transform)?; }
        painted.clips = Some(vec![Some(VectorClipRect::from_rect(self.bounds)?); painted.fills.len()]);
        painted.text_content = Some(content);
        painted.snapshot = self;
        Ok(painted)
    }
}

fn rotated_label_transform(source: &LabelPaintState, content: PixelRect, width: f64, height: f64, multiline: bool) -> Result<VectorTransform, ToolkitError> {
    let rotation = match source.angle {
        90.0 => VectorTransform::new(0.0, 1.0, -1.0, 0.0, 0.0, 0.0),
        180.0 => VectorTransform::new(-1.0, 0.0, 0.0, -1.0, 0.0, 0.0),
        270.0 => VectorTransform::new(0.0, -1.0, 1.0, 0.0, 0.0, 0.0),
        angle => VectorTransform::rotation(-angle.to_radians()),
    }?;
    let (mut low, mut high) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for (x, y) in [(0.0, 0.0), (width, 0.0), (0.0, height), (width, height)] {
        let p = rotation.apply(PathPoint::new(x, y)?)?;
        low = [low[0].min(p.x()), low[1].min(p.y())];
        high = [high[0].max(p.x()), high[1].max(p.y())];
    }
    let extent = [high[0] - low[0], high[1] - low[1]];
    let mut vert = (f64::from(content.height()) - extent[1]) * f64::from(source.yalign);
    if multiline { vert = vert.max(0.0); }
    Ok(rotation.then(VectorTransform::translation(
        (content.x() as f64 + (f64::from(content.width()) - extent[0]) * source.horizontal_fraction() - low[0]).floor(),
        (content.y() as f64 + vert).floor() - low[1],
    )?)?)
}

pub(crate) fn rotated_label_layout(
    source: &LabelSnapshot,
    direction: WidgetLayoutDirection,
    content: PixelRect,
    layout: ShapedTextLayout,
) -> Result<(ShapedTextLayout, PathPoint), ToolkitError> {
    let policy = LabelPaintState::capture(source, direction)?;
    let wrapped = PaintTextLayout::Shaped(layout);
    let w = wrapped.width();
    let transform = rotated_label_transform(&policy, content, w, wrapped.height(), wrapped.line_count() > 1)?;
    let origin = PathPoint::new(0.0, 0.0)?;
    match wrapped.positioned_with_line_alignment(origin, w, policy.line_alignment())? {
        PaintTextLayout::Shaped(layout) => Ok((layout, transform.apply(origin)?)),
        _ => unreachable!(),
    }
}

pub(crate) fn position_label_shaped_layout(
    source: &LabelSnapshot,
    direction: WidgetLayoutDirection,
    bounds: PixelRect,
    content: PixelRect,
    baseline: i32,
    layout: ShapedTextLayout,
) -> Result<ShapedTextLayout, ToolkitError> {
    let mut policy = LabelPaintState::capture(source, direction)?;
    policy.allocated_baseline = (baseline >= 0).then_some(f64::from(baseline));
    let wrapped = PaintTextLayout::Shaped(layout);
    let w = wrapped.width();
    let origin = policy.layout_origin(w, wrapped.height(), wrapped.ascent(), bounds, content)?;
    match wrapped.positioned_with_line_alignment(origin, w, policy.line_alignment())? {
        PaintTextLayout::Shaped(layout) => Ok(layout),
        _ => unreachable!(),
    }
}

#[derive(Clone, Copy)]
enum PaintTextMode<'a> {
    Scalar { wrap: TextWrapMode, line_spacing: f64 },
    Shaped { direction: TextShapeDirection, configuration: &'a TextShapingConfig, wrap: ShapedTextWrapMode, line_spacing: f64 },
}

enum PaintTextLayout {
    Scalar(TextLayout),
    Shaped(ShapedTextLayout),
    Pieces(ShapedPieceLayout),
}

impl<'a> PaintTextMode<'a> {
    const PLAIN: Self = Self::Scalar { wrap: TextWrapMode::None, line_spacing: 0.0 };

    fn shaped(direction: TextShapeDirection, configuration: &'a TextShapingConfig) -> Self {
        Self::Shaped { direction, configuration, wrap: ShapedTextWrapMode::None, line_spacing: 0.0 }
    }

    fn with_configuration(self, cfg: Option<&'a TextShapingConfig>) -> Self {
        match (self, cfg) {
            (Self::Shaped { direction, wrap, line_spacing, .. }, Some(configuration)) => {
                Self::Shaped { direction, configuration, wrap, line_spacing }
            }
            (mode, _) => mode,
        }
    }

    fn unwrapped_policy(self) -> Self {
        match self {
            Self::Scalar { .. } => Self::PLAIN,
            Self::Shaped { direction, configuration, .. } => Self::shaped(direction, configuration),
        }
    }

    fn label_policy(self, label: &LabelPaintState) -> Self {
        match self {
            Self::Scalar { line_spacing, .. } => Self::Scalar {
                wrap: if !label.wrap { TextWrapMode::None } else {
                    match label.wrap_mode {
                        LabelWrapMode::Word => TextWrapMode::Word,
                        LabelWrapMode::Character => TextWrapMode::Character,
                        LabelWrapMode::WordCharacter => TextWrapMode::WordCharacter,
                    }
                },
                line_spacing,
            },
            Self::Shaped { direction, configuration, line_spacing, .. } => Self::Shaped {
                direction,
                configuration,
                wrap: if !label.wrap { ShapedTextWrapMode::None } else {
                    match label.wrap_mode {
                        LabelWrapMode::Word => ShapedTextWrapMode::Word,
                        LabelWrapMode::Character => ShapedTextWrapMode::Cluster,
                        LabelWrapMode::WordCharacter => ShapedTextWrapMode::WordCluster,
                    }
                },
                line_spacing,
            },
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn layout(
        self,
        font: Arc<Font>,
        text: &str,
        origin: PathPoint,
        width: f64,
        style: WidgetPaintStyle,
        alignment: TextLineAlignment,
        ellipsis: Option<TextEllipsisOptions>,
        retain_ellipsis: bool,
        clip_overflow: bool,
        tabs: Option<&TextTabArray>,
    ) -> Result<PaintTextLayout, ToolkitError> {
        match self {
            Self::Scalar { wrap, line_spacing } => {
                let opts = TextLayoutOptions {
                    origin, width, font_size: style.font_size, missing_glyphs: style.missing_glyphs,
                    kerning: style.kerning, wrap, alignment, line_spacing,
                };
                Ok(PaintTextLayout::Scalar(match ellipsis {
                    Some(e) if retain_ellipsis => TextLayout::from_text_ellipsized_clipped(font, text, opts, e)?,
                    Some(e) => TextLayout::from_text_ellipsized(font, text, opts, e)?,
                    None if clip_overflow => TextLayout::from_text_clipped(font, text, opts)?,
                    None => TextLayout::from_text(font, text, opts)?,
                }))
            }
            Self::Shaped { direction, configuration, wrap, line_spacing } => {
                let opts = ShapedTextLayoutOptions {
                    origin, width, font_size: style.font_size, direction, missing_glyphs: style.missing_glyphs,
                    wrap, alignment, line_spacing,
                };
                Ok(PaintTextLayout::Shaped(if clip_overflow && text.contains('\t') {
                    if ellipsis.is_some_and(|v| v.mode != TextEllipsizeMode::None) {
                        return Err(render_err(ErrorKind::InvalidArgument, "widget paint: entry tab stops"));
                    }
                    ShapedTextLayout::from_text_tabbed_clipped(font, text, opts, configuration, tabs)?
                } else {
                    match ellipsis {
                        Some(e) if retain_ellipsis => ShapedTextLayout::from_text_ellipsized_clipped(font, text, opts, configuration, e)?,
                        Some(e) => ShapedTextLayout::from_text_ellipsized(font, text, opts, configuration, e)?,
                        None if clip_overflow => ShapedTextLayout::from_text_clipped(font, text, opts, configuration)?,
                        None => ShapedTextLayout::from_text(font, text, opts, configuration)?,
                    }
                }))
            }
        }
    }
}

macro_rules! each_layout {
    ($v:expr, $l:ident => $b:expr, $p:ident => $o:expr) => {
        match $v { PaintTextLayout::Scalar($l) => $b, PaintTextLayout::Shaped($l) => $b, PaintTextLayout::Pieces($p) => $o }
    };
}

impl PaintTextLayout {
    fn text(&self) -> &str { each_layout!(self, l => l.text(), p => p.text()) }
    fn ascent(&self) -> f64 { each_layout!(self, l => l.line_metrics().ascent, p => p.line_metrics().ascent) }
    fn line_count(&self) -> usize { each_layout!(self, l => l.lines().len(), _p => 1) }
    fn height(&self) -> f64 { each_layout!(self, l => l.height(), p => p.height()) }
    fn origin(&self) -> PathPoint { each_layout!(self, l => l.options().origin, p => p.origin()) }

    fn width(&self) -> f64 {
        match self {
            Self::Scalar(l) => l.lines().iter().map(|l| l.run().advance()).fold(0.0, f64::max),
            Self::Shaped(l) => l.lines().iter().map(|l| l.width()).fold(0.0, f64::max),
            Self::Pieces(p) => p.width(),
        }
    }

    fn positioned(self, origin: PathPoint) -> Result<Self, ToolkitError> {
        Ok(match self {
            Self::Scalar(l) => Self::Scalar(l.positioned(origin)?),
            Self::Shaped(l) => Self::Shaped(l.positioned(origin)?),
            Self::Pieces(p) => Self::Pieces(p.positioned(origin)?),
        })
    }

    fn positioned_with_line_alignment(self, origin: PathPoint, width: f64, alignment: TextLineAlignment) -> Result<Self, ToolkitError> {
        Ok(match self {
            Self::Scalar(l) => Self::Scalar(l.positioned_with_line_alignment(origin, width, alignment)?),
            Self::Shaped(l) => Self::Shaped(l.positioned_with_line_alignment(origin, width, alignment)?),
            Self::Pieces(_) => return Err(render_err(ErrorKind::InvalidText, "widget paint: entry text attributes")),
        })
    }

    fn vector_fills(&self, flatten: FlattenOptions, color: ProfiledColor) -> Result<Vec<VectorFill>, ToolkitError> {
        Ok(each_layout!(self, l => l.vector_fills(flatten, color), p => p.vector_fills(flatten, color))?)
    }

    fn cursor_positions(&self, byte: usize) -> Result<TextLineCursorGeometry, ToolkitError> {
        Ok(each_layout!(self, l => l.line_cursor_positions(0, byte), p => p.line_cursor_positions(byte))?)
    }

    fn vector_fills_with_foregrounds(&self, flatten: FlattenOptions, default: ProfiledColor, spans: &[TextPaintSpan]) -> Result<Vec<VectorFill>, ToolkitError> {
        let mut fills = Vec::new();
        let mut colored = |offset: usize, line: &ShapedTextLayoutLine| -> Result<(), ToolkitError> {
            let colors = (0..line.run().glyphs().len())
                .map(|i| {
                    let s = line.glyph_source_range(i).ok_or_else(|| render_err(ErrorKind::InvalidText, "widget paint: label attribute source"))?;
                    label_foreground_color(spans, default, offset + s.start..offset + s.end)
                })
                .collect::<Result<Vec<_>, _>>()?;
            fills.extend(line.run().vector_fills_with_colors(flatten, &colors)?);
            Ok(())
        };
        match self {
            Self::Scalar(layout) => {
                for line in layout.lines() {
                    let colors = (0..line.run().glyphs().len())
                        .map(|i| {
                            let s = line.glyph_source_range(i).ok_or_else(|| render_err(ErrorKind::InvalidText, "widget paint: label attribute source"))?;
                            label_foreground_color(spans, default, s)
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    fills.extend(line.run().vector_fills_with_colors(flatten, &colors)?);
                }
            }
            Self::Shaped(layout) => for line in layout.lines() { colored(0, line)?; },
            Self::Pieces(pieces) => for piece in pieces.pieces() {
                for line in piece.layout().lines() { colored(piece.bytes().start, line)?; }
            },
        }
        Ok(fills)
    }

    fn mnemonic_underlines(&self, pos: &[usize], src: TextUnderlineSource, clip: VectorClipRect, flatten: FlattenOptions, color: ProfiledColor) -> Result<TextUnderlinePaint, ToolkitError> {
        match self {
            Self::Scalar(l) => Ok(l.mnemonic_underlines(pos, src, clip, flatten, color)?),
            Self::Shaped(l) => Ok(l.mnemonic_underlines(pos, src, clip, flatten, color)?),
            Self::Pieces(_) => Err(render_err(ErrorKind::InvalidText, "widget paint: entry text attributes")),
        }
    }

    fn mnemonic_underlines_styled(&self, pos: &[usize], src: TextUnderlineSource, styles: &[TextUnderlineSpan], clip: VectorClipRect, flatten: FlattenOptions, color: ProfiledColor) -> Result<TextUnderlinePaint, ToolkitError> {
        match self {
            Self::Scalar(l) => Ok(l.mnemonic_underlines_styled(pos, src, styles, clip, flatten, color)?),
            Self::Shaped(l) => Ok(l.mnemonic_underlines_styled(pos, src, styles, clip, flatten, color)?),
            Self::Pieces(_) => Err(render_err(ErrorKind::InvalidText, "widget paint: entry text attributes")),
        }
    }
}

fn underline_spans(spans: &[TextPaintSpan], source: TextUnderlineSource, fg: ProfiledColor) -> Vec<TextUnderlineSpan> {
    spans.iter().map(|s| TextUnderlineSpan {
        bytes: s.bytes.clone(),
        source: s.underline.map_or(source, |st| label_underline_source(st, source)),
        color: s.color.unwrap_or(fg),
    }).collect()
}

fn strike_spans(spans: &[TextPaintSpan], source: TextUnderlineSource, fg: ProfiledColor) -> Vec<TextUnderlineSpan> {
    spans.iter().map(|s| TextUnderlineSpan { bytes: s.bytes.clone(), source, color: s.color.unwrap_or(fg) }).collect()
}

fn label_underline_source(style: TextUnderline, inherited: TextUnderlineSource) -> TextUnderlineSource {
    match style {
        TextUnderline::Low => TextUnderlineSource::FontLow,
        TextUnderline::Single => TextUnderlineSource::Font,
        TextUnderline::SingleLine => TextUnderlineSource::FontLine,
        TextUnderline::Double => TextUnderlineSource::FontDouble,
        TextUnderline::DoubleLine => TextUnderlineSource::FontDoubleLine,
        TextUnderline::Error => TextUnderlineSource::ToolkitError,
        TextUnderline::ErrorLine => TextUnderlineSource::FontErrorLine,
        _ => inherited,
    }
}

fn label_decoration_paint(
    layout: &PaintTextLayout,
    label: Option<&LabelPaintState>,
    positions: &[usize],
    source: TextUnderlineSource,
    clip: VectorClipRect,
    flatten: FlattenOptions,
    fg: ProfiledColor,
) -> Result<TextUnderlinePaint, ToolkitError> {
    let mut painted = layout.mnemonic_underlines(positions, source, clip, flatten, fg)?;
    if let Some(label) = label.filter(|l| !l.paint_spans.is_empty()) {
        for mark in painted.report.marks.iter().filter(|m| m.kind == TextUnderlineMarkKind::Rendered) {
            let color = label_foreground_color(
                &label.paint_spans,
                fg,
                mark.source_cluster.clone().ok_or_else(|| render_err(ErrorKind::InvalidText, "widget paint: label attribute source"))?,
            )?;
            for fill in painted.fills.get_mut(mark.fills.clone()).ok_or_else(|| render_err(ErrorKind::InvalidText, "widget paint: label attribute source"))? {
                fill.color = color;
            }
        }
    }
    Ok(painted)
}

fn label_foreground_color(spans: &[TextPaintSpan], default: ProfiledColor, source: Range<usize>) -> Result<ProfiledColor, ToolkitError> {
    Ok(label_paint_span(spans, source)?.color.unwrap_or(default))
}

fn label_paint_span(spans: &[TextPaintSpan], source: Range<usize>) -> Result<&TextPaintSpan, ToolkitError> {
    let idx = spans.partition_point(|s| s.bytes.end <= source.start);
    let span = spans.get(idx).filter(|s| s.bytes.start <= source.start).ok_or_else(|| render_err(ErrorKind::InvalidText, "widget paint: label attribute source"))?;
    if source.end > span.bytes.end {
        return Err(ToolkitError::message(ErrorDomain::Render, ErrorKind::InvalidText, format!("widget paint: label attribute cluster (source={source:?})")));
    }
    Ok(span)
}

fn label_underline_pattern(spans: &[TextPaintSpan], text: &str, original: &LabelPaintState, show_mnemonics: bool) -> Result<String, ToolkitError> {
    let mut pattern = vec![b' '; text.chars().count()];
    if let Some(orig) = original.pattern.as_deref() {
        for (dst, src) in pattern.iter_mut().zip(orig.as_bytes()) {
            if *src == b'_' { *dst = b'_'; }
        }
    } else if show_mnemonics {
        for &scalar in &original.underline_positions {
            *pattern.get_mut(scalar).ok_or_else(|| ToolkitError::message(ErrorDomain::Render, ErrorKind::InvalidText, format!("invalid underline mark {scalar}")))? = b'_';
        }
    }
    for (scalar, (byte, ch)) in text.char_indices().enumerate() {
        if let Some(u) = label_paint_span(spans, byte..byte + ch.len_utf8())?.underline {
            pattern[scalar] = if u == TextUnderline::None { b' ' } else { b'_' };
        }
    }
    String::from_utf8(pattern).map_err(|_| render_err(ErrorKind::InvalidText, "widget paint: label attribute source"))
}

fn decorated_positions(spans: &[TextPaintSpan], text: &str, enabled: impl Fn(Option<&TextPaintSpan>) -> bool) -> Result<Vec<usize>, ToolkitError> {
    let mut pos = Vec::new();
    for (scalar, (byte, ch)) in text.char_indices().enumerate() {
        let span = (!spans.is_empty()).then(|| label_paint_span(spans, byte..byte + ch.len_utf8())).transpose()?;
        if enabled(span) { pos.push(scalar); }
    }
    Ok(pos)
}

fn text_underline_positions(spans: &[TextPaintSpan], text: &str, default: TextUnderline) -> Result<Vec<usize>, ToolkitError> {
    decorated_positions(spans, text, |s| s.and_then(|s| s.underline).unwrap_or(default) != TextUnderline::None)
}

fn label_strikethrough_positions(spans: &[TextPaintSpan], text: &str, uniform: bool) -> Result<Vec<usize>, ToolkitError> {
    decorated_positions(spans, text, |s| s.and_then(|s| s.strikethrough).unwrap_or(uniform))
}

fn strikethrough_metrics(font: &Font, font_size: f64) -> Result<TextUnderlineMetrics, ToolkitError> {
    let m = font.strikethrough_metrics()?.ok_or_else(|| render_err(ErrorKind::Unavailable, "widget paint: label strikethrough metrics unavailable"))?;
    let scale = font_size / f64::from(font.units_per_em());
    Ok(TextUnderlineMetrics::new(-f64::from(m.position) * scale, f64::from(m.thickness) * scale)?)
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum WidgetLabelSelectionPolicy {
    #[default]
    Hidden,
    Background(ProfiledColor),
    BackgroundAndForeground { background: ProfiledColor, foreground: ProfiledColor },
}

pub(crate) type WidgetTextSelectionPolicy = WidgetLabelSelectionPolicy;

struct TextSelectionSource {
    selection: LabelSelection,
    enabled: bool,
    direction: WidgetLayoutDirection,
    ellipsize: TextEllipsizeMode,
}

pub(crate) struct WidgetPaint {
    snapshot: WidgetPaintSnapshot,
    fills: Vec<VectorFill>,
    clips: Option<Vec<Option<VectorClipRect>>>,
    text_layout: Option<PaintTextLayout>,
    text_content: Option<PixelRect>,
    text_fill_start: usize,
    entry_progress_fill: Option<usize>,
    selection_painted: bool,
    linear_samples: bool,
}

impl WidgetPaint {
    fn new(snapshot: WidgetPaintSnapshot, fills: Vec<VectorFill>, mut clips: Option<Vec<Option<VectorClipRect>>>) -> Self {
        if let Some(c) = &mut clips { c.resize(fills.len(), None); }
        Self {
            snapshot, fills, clips, text_layout: None, text_content: None,
            text_fill_start: 0, entry_progress_fill: None, selection_painted: false, linear_samples: false,
        }
    }

    fn clip(&self, index: usize) -> Option<VectorClipRect> {
        self.clips.as_ref().and_then(|c| c[index])
    }

    pub(crate) fn with_background_image(self, style: Option<&CssComputedStyle>) -> Result<WidgetBackgroundPaint, ToolkitError> {
        let style = style.filter(|s| s.background_image.is_some());
        if style.is_some() && self.snapshot.entry.is_none() {
            return Err(render_err(ErrorKind::Unsupported, "widget paint: background image unsupported"));
        }
        let mut images = Vec::new();
        if let Some(s) = style.filter(|_| self.snapshot.visible && !self.snapshot.bounds.is_empty()) {
            for ink in s.background_image_layers(logical_rect(self.snapshot.bounds))? { images.push((0, ink)); }
        }
        if let (Some(idx), Some(prog)) = (self.entry_progress_fill, &self.snapshot.entry_progress) {
            if prog.chrome.background_image.is_some() {
                let b = prog.geometry.progress().ok_or_else(|| render_err(ErrorKind::InvalidGeometry, "widget paint: entry progress geometry required"))?;
                for ink in prog.chrome.background_image_layers(logical_rect(prog.chrome.margin.inner_box(b)?))? {
                    images.push((idx, ink));
                }
            }
        }
        let mut paints = Vec::new();
        for (idx, fill) in self.fills.iter().enumerate() {
            let clip = self.clip(idx);
            paints.push(VectorClippedPaintFill { fill: VectorPaintFill::from(fill.clone()), clip });
            for (_, ink) in images.iter().filter(|(s, _)| *s == idx) {
                let area = crate::css_image::css_ink_clip(ink)?;
                paints.push(VectorClippedPaintFill {
                    fill: VectorPaintFill { path: Arc::clone(&fill.path), rule: fill.rule, paint: ink.paint.clone() },
                    clip: Some(clip.map_or(area, |c| c.intersection(area))),
                });
            }
        }
        if images.iter().any(|(i, _)| *i >= self.fills.len()) {
            return Err(render_err(ErrorKind::Unsupported, "widget paint: background image unsupported"));
        }
        Ok(WidgetBackgroundPaint { paints })
    }

    #[allow(clippy::too_many_arguments)]
    fn append_entry_decorations(
        &mut self,
        font: &Font,
        font_size: f64,
        spans: &[TextPaintSpan],
        underline: Option<TextUnderline>,
        strikethrough: Option<bool>,
        flatten: FlattenOptions,
        fg: ProfiledColor,
    ) -> Result<(), ToolkitError> {
        if underline.is_none() && strikethrough.is_none() { return Ok(()); }
        let Some(layout) = self.text_layout.as_ref() else { return Ok(()); };
        let content = VectorClipRect::from_rect(self.text_content.ok_or_else(|| render_err(ErrorKind::Io, "widget paint: entry selection source"))?)?;
        let gclip = VectorClipRect::new(-MAX_VECTOR_GPU_COORDINATE, -MAX_VECTOR_GPU_COORDINATE, MAX_VECTOR_GPU_COORDINATE, MAX_VECTOR_GPU_COORDINATE)?;
        let text = layout.text();
        let underlined = underline.map_or(Ok(Vec::new()), |d| text_underline_positions(spans, text, d))?;
        let struck = strikethrough.map_or(Ok(Vec::new()), |d| label_strikethrough_positions(spans, text, d))?;
        let mut decorations = Vec::new();
        if let PaintTextLayout::Pieces(pieces) = layout {
            let mut first_scalar = 0;
            for piece in pieces.pieces() {
                let bytes = piece.bytes();
                let scalars = first_scalar..first_scalar + text[bytes.clone()].chars().count();
                first_scalar = scalars.end;
                let pl = piece.layout();
                let psize = pl.options().font_size;
                if psize <= 0.0 { continue; }
                let local = |pos: &[usize]| -> Vec<usize> { pos.iter().filter(|p| scalars.contains(p)).map(|p| p - scalars.start).collect() };
                let rebase = |styles: Vec<TextUnderlineSpan>| -> Vec<TextUnderlineSpan> {
                    styles.into_iter().filter_map(|s| {
                        let (a, b) = (s.bytes.start.max(bytes.start), s.bytes.end.min(bytes.end));
                        (a < b).then(|| TextUnderlineSpan { bytes: a - bytes.start..b - bytes.start, ..s })
                    }).collect()
                };
                let upos = local(&underlined);
                if let Some(d) = underline.filter(|_| !upos.is_empty()) {
                    let src = label_underline_source(d, TextUnderlineSource::Font);
                    decorations.push(pl.mnemonic_underlines_styled(&upos, src, &rebase(underline_spans(spans, src, fg)), gclip, flatten, fg)?);
                }
                let spos = local(&struck);
                if !spos.is_empty() {
                    let line = pl.lines().first().ok_or_else(|| render_err(ErrorKind::InvalidText, "widget paint: label attribute source"))?;
                    let src = TextUnderlineSource::Explicit(strikethrough_metrics(line.run().font(), psize)?);
                    decorations.push(pl.mnemonic_underlines_styled(&spos, src, &rebase(strike_spans(spans, src, fg)), gclip, flatten, fg)?);
                }
            }
        } else if font_size > 0.0 {
            if let Some(d) = underline.filter(|_| !underlined.is_empty()) {
                let src = label_underline_source(d, TextUnderlineSource::Font);
                decorations.push(layout.mnemonic_underlines_styled(&underlined, src, &underline_spans(spans, src, fg), gclip, flatten, fg)?);
            }
            if !struck.is_empty() {
                let src = TextUnderlineSource::Explicit(strikethrough_metrics(font, font_size)?);
                decorations.push(layout.mnemonic_underlines_styled(&struck, src, &strike_spans(spans, src, fg), gclip, flatten, fg)?);
            }
        }
        for dec in decorations {
            push_clipped(&mut self.fills, &mut self.clips, dec.fills, content);
        }
        Ok(())
    }

    pub(crate) fn with_entry_scroll_offset(mut self, offset: i32) -> Result<Self, ToolkitError> {
        let policy = self.snapshot.entry.as_mut().ok_or_else(|| render_err(ErrorKind::InvalidArgument, "widget paint: expected entry"))?;
        if self.selection_painted { return Err(render_err(ErrorKind::Io, "widget paint: entry scroll after selection")); }
        policy.scroll_offset = offset;
        if policy.kind == EntryDisplayKind::Placeholder { return Ok(self); }
        let Some(layout) = self.text_layout.take() else { return Ok(self); };
        let content = self.text_content.ok_or_else(|| render_err(ErrorKind::Io, "widget paint: entry selection source"))?;
        if layout.line_count() != 1 { return Err(render_err(ErrorKind::Io, "widget paint: entry selection source")); }
        let prev = layout.origin();
        let origin = PathPoint::new(content.x() as f64 - f64::from(offset), prev.y())?;
        let dx = origin.x() - prev.x();
        if dx != 0.0 {
            let tf = VectorTransform::translation(dx, 0.0)?;
            for fill in &mut self.fills[self.text_fill_start..] { *fill = fill.transformed(tf)?; }
        }
        self.text_layout = Some(if dx != 0.0 { layout.positioned(origin)? } else { layout });
        Ok(self)
    }

    pub(crate) fn entry_cursor_geometry(&self) -> Result<Option<TextLineCursorGeometry>, ToolkitError> {
        let policy = self.snapshot.entry.as_ref().ok_or_else(|| render_err(ErrorKind::InvalidArgument, "widget paint: expected entry"))?;
        let Some(layout) = self.text_layout.as_ref().filter(|_| policy.kind != EntryDisplayKind::Placeholder) else { return Ok(None); };
        if layout.line_count() != 1 { return Err(render_err(ErrorKind::Unsupported, "widget paint: entry single paragraph unsupported")); }
        Ok(Some(layout.cursor_positions(policy.standard_cursor_byte)?))
    }

    pub(crate) fn entry_scroll_geometry(&self) -> Result<EntryScrollGeometry, ToolkitError> {
        let policy = self.snapshot.entry.as_ref().ok_or_else(|| render_err(ErrorKind::InvalidArgument, "widget paint: expected entry"))?;
        let vp_w = i32::try_from(self.text_content.ok_or_else(|| render_err(ErrorKind::Io, "widget paint: entry selection source"))?.width())
            .map_err(|_| render_err(ErrorKind::InvalidArgument, "entry: invalid display metrics"))?;
        let mut geom = EntryScrollGeometry { text_width: 0, viewport_width: vp_w, strong_cursor_x: 0, weak_cursor_x: 0, dragged_selection_bound_x: None };
        if policy.kind == EntryDisplayKind::Placeholder || self.snapshot.text.is_empty() { return Ok(geom); }
        let layout = self.text_layout.as_ref().ok_or_else(|| render_err(ErrorKind::Io, "widget paint: entry selection source"))?;
        if layout.line_count() != 1 { return Err(render_err(ErrorKind::Unsupported, "widget paint: entry single paragraph unsupported")); }
        let c = layout.cursor_positions(policy.standard_cursor_byte)?.scroll_pixels()?;
        geom.text_width = c.line_width;
        geom.strong_cursor_x = c.strong_x;
        geom.weak_cursor_x = c.weak_x;
        Ok(geom)
    }

    fn with_label_selection(self, policy: WidgetLabelSelectionPolicy, flatten: FlattenOptions) -> Result<Self, ToolkitError> {
        let l = self.snapshot.label.as_deref().ok_or_else(|| render_err(ErrorKind::InvalidText, "widget paint: expected label"))?;
        let src = TextSelectionSource { selection: l.selection, enabled: l.selectable, direction: l.direction, ellipsize: l.ellipsize };
        self.with_text_selection(policy, flatten, src)
    }

    pub(crate) fn with_entry_selection(self, policy: WidgetTextSelectionPolicy, flatten: FlattenOptions) -> Result<Self, ToolkitError> {
        let e = self.snapshot.entry.ok_or_else(|| render_err(ErrorKind::InvalidArgument, "widget paint: expected entry"))?;
        if e.selection_anchor > e.character_count || e.cursor > e.character_count {
            return Err(render_err(ErrorKind::Io, "widget paint: entry selection source"));
        }
        let src = TextSelectionSource {
            selection: LabelSelection { anchor: e.selection_anchor, cursor: e.cursor },
            enabled: e.kind != EntryDisplayKind::Placeholder,
            direction: e.direction,
            ellipsize: TextEllipsizeMode::None,
        };
        self.with_text_selection(policy, flatten, src)
    }

    fn with_text_selection(mut self, policy: WidgetTextSelectionPolicy, flatten: FlattenOptions, source: TextSelectionSource) -> Result<Self, ToolkitError> {
        if self.selection_painted { return Err(render_err(ErrorKind::AlreadyAttached, "widget paint: label selection already painted")); }
        self.selection_painted = true;
        let (bg, fg) = match policy {
            WidgetLabelSelectionPolicy::Hidden => return Ok(self),
            WidgetLabelSelectionPolicy::Background(c) => (c, None),
            WidgetLabelSelectionPolicy::BackgroundAndForeground { background, foreground } => (background, Some(foreground)),
        };
        if !source.enabled || source.selection.is_empty() || !self.snapshot.visible || self.snapshot.bounds.is_empty() {
            return Ok(self);
        }
        if source.ellipsize != TextEllipsizeMode::None {
            return Err(render_err(ErrorKind::Unsupported, "widget paint: label selection ellipsis unsupported"));
        }
        let layout = self.text_layout.as_ref().ok_or_else(|| render_err(ErrorKind::InvalidText, "widget paint: label selection source"))?;
        flatten.validate()?;
        let bytes = selection_bytes(layout.text(), source.selection)?;
        let clip = VectorClipRect::from_rect(self.text_content.ok_or_else(|| render_err(ErrorKind::InvalidText, "widget paint: label selection source"))?)?;
        let mut spans = SelectionSpans { clip, spans: Vec::new() };
        match layout {
            PaintTextLayout::Scalar(l) => {
                if source.direction != WidgetLayoutDirection::LeftToRight {
                    return Err(render_err(ErrorKind::Unsupported, "widget paint: label selection direction unsupported"));
                }
                spans.scalar(l, &bytes)?;
            }
            PaintTextLayout::Shaped(l) => spans.shaped(l, &bytes, 0, l.line_metrics())?,
            PaintTextLayout::Pieces(pieces) => for piece in pieces.pieces() {
                let r = piece.bytes();
                let (s, e) = (bytes.start.clamp(r.start, r.end), bytes.end.clamp(r.start, r.end));
                if s < e { spans.shaped(piece.layout(), &(s - r.start..e - r.start), r.start, pieces.line_metrics())?; }
            },
        }
        let regions = spans.regions()?;
        if regions.is_empty() { return Ok(self); }
        let mut fills = self.fills[..self.text_fill_start].to_vec();
        let mut clips: Vec<_> = (0..self.text_fill_start).map(|i| self.clip(i)).collect();
        for region in &regions {
            let [l, t, r, b] = region.bounds();
            fills.push(polygon_fill(&rect_points(l, t, r, b), bg, flatten)?);
            clips.push(Some(if fg.is_some() { *region } else { clip }));
        }
        let mut linear = self.linear_samples;
        for (i, fill) in self.fills.iter().enumerate().skip(self.text_fill_start) {
            match fg {
                None => { fills.push(fill.clone()); clips.push(self.clip(i)); }
                Some(fg) => {
                    let local = self.clip(i).map_or(clip, |c| c.intersection(clip));
                    for (piece, sel) in partition_clip(local, &regions)? {
                        fills.push(VectorFill { path: Arc::clone(&fill.path), color: if sel { fg } else { fill.color }, rule: fill.rule });
                        clips.push(Some(piece));
                        linear = true;
                    }
                }
            }
        }
        self.linear_samples = linear;
        self.fills = fills;
        self.clips = Some(clips);
        Ok(self)
    }

    pub(crate) fn requires_linear_samples(&self) -> bool { self.linear_samples }
    pub(crate) fn fills(&self) -> &[VectorFill] { &self.fills }
    pub(crate) fn clips(&self) -> Option<&[Option<VectorClipRect>]> { self.clips.as_deref() }

    pub(crate) fn shaped_text_layout(&self) -> Option<&ShapedTextLayout> {
        match self.text_layout.as_ref() { Some(PaintTextLayout::Shaped(l)) => Some(l), _ => None }
    }

    pub(crate) fn into_shaped_piece_layout(self) -> Option<ShapedPieceLayout> {
        match self.text_layout {
            Some(PaintTextLayout::Shaped(l)) => Some(ShapedPieceLayout::single(l)),
            Some(PaintTextLayout::Pieces(p)) => Some(p),
            _ => None,
        }
    }

    pub(crate) fn shaped_layout_text(&self) -> Option<&str> {
        match self.text_layout.as_ref() {
            Some(PaintTextLayout::Shaped(l)) => Some(l.text()),
            Some(PaintTextLayout::Pieces(p)) => Some(p.text()),
            _ => None,
        }
    }

    pub(crate) fn shaped_cursor_positions(&self, byte: usize) -> Result<TextLineCursorGeometry, ToolkitError> {
        match self.text_layout.as_ref() {
            Some(PaintTextLayout::Shaped(l)) => Ok(l.line_cursor_positions(0, byte)?),
            Some(PaintTextLayout::Pieces(p)) => Ok(p.line_cursor_positions(byte)?),
            _ => Err(render_err(ErrorKind::Io, "widget paint: entry selection source")),
        }
    }
}

pub(crate) struct WidgetBackgroundPaint {
    pub paints: Vec<VectorClippedPaintFill>,
}

pub(crate) fn styled_label_attributes(css: Option<&TextTagStyle>, attributes: Option<LabelAttributes>) -> Option<LabelAttributes> {
    let Some(css) = css else { return attributes; };
    let mut entries = vec![LabelAttribute { start_byte: 0, end_byte: usize::MAX, style: css.clone() }];
    if let Some(list) = attributes { entries.extend(list.entries().iter().cloned()); }
    Some(LabelAttributes::new(&entries))
}

fn logical_rect(b: PixelRect) -> LogicalRect {
    LogicalRect { x: b.x() as f64, y: b.y() as f64, width: f64::from(b.width()), height: f64::from(b.height()) }
}

pub(crate) fn inset(bounds: PixelRect, p: WidgetPaintPadding) -> Result<PixelRect, ToolkitError> {
    let w = p.left.checked_add(p.right).and_then(|s| bounds.width().checked_sub(s));
    let h = p.top.checked_add(p.bottom).and_then(|s| bounds.height().checked_sub(s));
    let (Some(w), Some(h)) = (w, h) else { return Err(render_err(ErrorKind::InvalidArgument, "widget paint: insets do not fit")); };
    Ok(PixelRect::new(bounds.x() + i64::from(p.left), bounds.y() + i64::from(p.top), w, h)?)
}

fn selection_bytes(text: &str, selection: LabelSelection) -> Result<Range<usize>, ToolkitError> {
    let b = selection.bounds();
    let at = |s: usize| text.char_indices().map(|(i, _)| i).chain([text.len()]).nth(s).ok_or_else(|| render_err(ErrorKind::InvalidText, "widget paint: label selection source"));
    Ok(at(b.start)?..at(b.end)?)
}

fn partition_clip(clip: VectorClipRect, regions: &[VectorClipRect]) -> Result<Vec<(VectorClipRect, bool)>, ToolkitError> {
    if clip.is_empty() { return Ok(Vec::new()); }
    let (mut pieces, mut pending) = (Vec::new(), vec![clip]);
    for region in regions {
        let mut next = Vec::new();
        let mut keep = |[l, t, r, b]: [f64; 4]| -> Result<(), ToolkitError> {
            if l < r && t < b { next.push(VectorClipRect::new(l, t, r, b)?); }
            Ok(())
        };
        for rem in &pending {
            let sel = rem.intersection(*region);
            if sel.is_empty() { keep(rem.bounds())?; continue; }
            pieces.push((sel, true));
            let ([l, t, r, b], [x0, y0, x1, y1]) = (rem.bounds(), sel.bounds());
            for rect in [[l, t, x0, b], [x1, t, r, b], [x0, t, x1, y0], [x0, y1, x1, b]] { keep(rect)?; }
        }
        pending = next;
        if pending.is_empty() { break; }
    }
    pieces.extend(pending.into_iter().map(|r| (r, false)));
    Ok(pieces)
}

struct SelectionSpans { clip: VectorClipRect, spans: Vec<(usize, VectorClipRect)> }

impl SelectionSpans {
    fn append(&mut self, line: usize, [l, t, r, b]: [f64; 4]) -> Result<(), ToolkitError> {
        if !l.is_finite() || !r.is_finite() || l > r { return Err(render_err(ErrorKind::Unsupported, "widget paint: label selection pen unsupported")); }
        if !t.is_finite() || !b.is_finite() || t > b { return Err(render_err(ErrorKind::Unsupported, "widget paint: unsupported text metrics")); }
        let lim = self.clip.bounds();
        let (l, r, t, b) = (l.max(lim[0]), r.min(lim[2]), t.max(lim[1]), b.min(lim[3]));
        if l < r && t < b { self.spans.push((line, VectorClipRect::new(l, t, r, b)?)); }
        Ok(())
    }

    fn regions(mut self) -> Result<Vec<VectorClipRect>, ToolkitError> {
        self.spans.sort_unstable_by(|(ll, l), (rl, r)| {
            ll.cmp(rl).then_with(|| l.bounds()[0].total_cmp(&r.bounds()[0])).then_with(|| l.bounds()[2].total_cmp(&r.bounds()[2]))
        });
        let (mut regions, mut first) = (Vec::new(), 0);
        while first < self.spans.len() {
            let (line, span) = self.spans[first];
            let [l, t, mut r, b] = span.bounds();
            let mut end = first + 1;
            while let Some((nl, next)) = self.spans.get(end) {
                let [nlx, nt, nr, nb] = next.bounds();
                if *nl != line || nlx > r || nt != t || nb != b { break; }
                r = r.max(nr);
                end += 1;
            }
            regions.push(VectorClipRect::new(l, t, r, b)?);
            first = end;
        }
        Ok(regions)
    }

    fn scalar(&mut self, layout: &TextLayout, bytes: &Range<usize>) -> Result<(), ToolkitError> {
        let m = layout.line_metrics();
        for (li, line) in layout.lines().iter().enumerate() {
            if line.ellipsis().is_some() { return Err(render_err(ErrorKind::Unsupported, "widget paint: label selection ellipsis unsupported")); }
            let (mut extent, mut prev): (Option<(f64, f64)>, Option<f64>) = (None, None);
            for (i, g) in line.run().glyphs().iter().enumerate() {
                let (x, end) = (g.baseline.x(), g.baseline.x() + g.advance);
                if !x.is_finite() || !end.is_finite() || g.advance < 0.0 || prev.is_some_and(|p| x < p) {
                    return Err(render_err(ErrorKind::Unsupported, "widget paint: label selection pen unsupported"));
                }
                prev = Some(x);
                let src = line.glyph_source_range(i).ok_or_else(|| render_err(ErrorKind::InvalidText, "widget paint: label selection source"))?;
                if src.start < bytes.end && src.end > bytes.start {
                    extent = Some(extent.map_or((x, end), |(l, r)| (l, r.max(end))));
                }
            }
            if let Some((l, r)) = extent {
                let by = line.run().options().baseline.y();
                self.append(li, [l, by - m.ascent, r, by - m.descent])?;
            }
        }
        Ok(())
    }

    fn shaped(&mut self, layout: &ShapedTextLayout, bytes: &Range<usize>, offset: usize, m: TextLineMetrics) -> Result<(), ToolkitError> {
        for (li, line) in layout.lines().iter().enumerate() {
            if line.ellipsis().is_some() { return Err(render_err(ErrorKind::Unsupported, "widget paint: label selection ellipsis unsupported")); }
            let (run, glyphs) = (line.run(), line.run().glyphs());
            let base = run.options().baseline;
            let (mut i, mut pen) = (0, 0.0f64);
            while i < glyphs.len() {
                let (first, cluster, mut lo, mut hi) = (i, glyphs[i].source.byte_cluster, pen, pen);
                while i < glyphs.len() && glyphs[i].source.byte_cluster == cluster {
                    pen += run.glyph_advance(i).ok_or_else(|| render_err(ErrorKind::Unsupported, "widget paint: label selection pen unsupported"))?[0];
                    if !pen.is_finite() { return Err(render_err(ErrorKind::Unsupported, "widget paint: label selection pen unsupported")); }
                    lo = lo.min(pen);
                    hi = hi.max(pen);
                    i += 1;
                }
                let src = line.glyph_source_range(first).ok_or_else(|| render_err(ErrorKind::InvalidText, "widget paint: label selection source"))?;
                if src.start >= bytes.end || src.end <= bytes.start { continue; }
                if src.start < bytes.start || src.end > bytes.end {
                    return Err(ToolkitError::message(ErrorDomain::Render, ErrorKind::InvalidText, format!(
                        "widget paint: label selection partial cluster (selection={:?}, cluster={:?})",
                        offset + bytes.start..offset + bytes.end, offset + src.start..offset + src.end
                    )));
                }
                self.append(li, [base.x() + lo, base.y() - m.ascent, base.x() + hi, base.y() - m.descent])?;
            }
        }
        Ok(())
    }
}

fn rect_points(l: f64, t: f64, r: f64, b: f64) -> [(f64, f64); 4] { [(l, t), (r, t), (r, b), (l, b)] }
fn pixel_rect_points(b: PixelRect) -> [(f64, f64); 4] { rect_points(b.x() as f64, b.y() as f64, b.right() as f64, b.bottom() as f64) }

fn append_polygon(builder: &mut PathBuilder, points: &[(f64, f64)]) -> Result<(), ToolkitError> {
    for (i, &(x, y)) in points.iter().enumerate() {
        let p = PathPoint::new(x, y)?;
        builder.push(if i == 0 { PathCommand::Move(p) } else { PathCommand::Line(p) })?;
    }
    builder.push(PathCommand::Close)?;
    Ok(())
}

fn finish_fill(builder: PathBuilder, color: ProfiledColor, rule: PathFillRule, flatten: FlattenOptions) -> Result<VectorFill, ToolkitError> {
    Ok(VectorFill { path: Arc::new(builder.snapshot().flatten(flatten)?), color, rule })
}

pub(crate) fn polygon_fill(points: &[(f64, f64)], color: ProfiledColor, flatten: FlattenOptions) -> Result<VectorFill, ToolkitError> {
    let mut b = PathBuilder::new();
    append_polygon(&mut b, points)?;
    finish_fill(b, color, PathFillRule::NonZero, flatten)
}

pub(crate) fn rectangle_fill(bounds: PixelRect, color: ProfiledColor, flatten: FlattenOptions) -> Result<VectorFill, ToolkitError> {
    polygon_fill(&pixel_rect_points(bounds), color, flatten)
}

fn border_fill(outer: PixelRect, inner: PixelRect, color: ProfiledColor, flatten: FlattenOptions) -> Result<VectorFill, ToolkitError> {
    let mut b = PathBuilder::new();
    append_polygon(&mut b, &pixel_rect_points(outer))?;
    if !inner.is_empty() { append_polygon(&mut b, &pixel_rect_points(inner))?; }
    finish_fill(b, color, PathFillRule::EvenOdd, flatten)
}

fn framed_box(bounds: PixelRect, border_width: u32, bg: ProfiledColor, border: ProfiledColor, flatten: FlattenOptions) -> Result<Vec<VectorFill>, ToolkitError> {
    let inner = inset(bounds, WidgetPaintPadding::uniform(border_width))?;
    let mut fills = vec![rectangle_fill(bounds, bg, flatten)?];
    if border_width != 0 { fills.push(border_fill(bounds, inner, border, flatten)?); }
    Ok(fills)
}

fn push_clipped(fills: &mut Vec<VectorFill>, clips: &mut Option<Vec<Option<VectorClipRect>>>, added: Vec<VectorFill>, clip: VectorClipRect) {
    let list = clips.get_or_insert_with(Vec::new);
    list.resize(fills.len(), None);
    list.extend(std::iter::repeat_n(Some(clip), added.len()));
    fills.extend(added);
}

#[derive(Clone, Copy)]
pub(crate) struct CellIndicatorPaint {
    pub kind: WidgetIndicatorKind,
    pub active: bool,
    pub inconsistent: bool,
    pub metrics: WidgetIndicatorMetrics,
}

pub(crate) fn paint_cell_indicator(bounds: PixelRect, mut indicator: CellIndicatorPaint, style: WidgetPaintStyle, flatten: FlattenOptions) -> Result<Vec<VectorFill>, ToolkitError> {
    if bounds.is_empty() { return Ok(Vec::new()); }
    let pal = style.normal;
    let mut fills = framed_box(bounds, style.border_width, pal.background, pal.border, flatten)?;
    let content = inset(inset(bounds, WidgetPaintPadding::uniform(style.border_width))?, style.padding)?;
    if !content.is_empty() {
        let m = content.width().min(content.height());
        indicator.metrics.outline = indicator.metrics.outline.min(m / INDICATOR_CENTER_PARTS);
        indicator.metrics.mark_inset = indicator.metrics.mark_inset.min((m - 1) / INDICATOR_CENTER_PARTS);
        fills.extend(paint_indicator_body(content, indicator, pal, flatten)?);
    }
    Ok(fills)
}

fn paint_indicator_body(bounds: PixelRect, ind: CellIndicatorPaint, pal: WidgetPaintPalette, flatten: FlattenOptions) -> Result<Vec<VectorFill>, ToolkitError> {
    let radio = ind.kind == WidgetIndicatorKind::Radio;
    let mut fills = vec![if radio { circle_fill(bounds, None, pal.background, flatten)? } else { rectangle_fill(bounds, pal.background, flatten)? }];
    if ind.metrics.outline != 0 {
        let inner = inset(bounds, WidgetPaintPadding::uniform(ind.metrics.outline))?;
        fills.push(if radio { circle_fill(bounds, Some(inner), pal.border, flatten)? } else { border_fill(bounds, inner, pal.border, flatten)? });
    }
    if ind.inconsistent || ind.active {
        let mark = inset(bounds, WidgetPaintPadding::uniform(ind.metrics.mark_inset))?;
        fills.push(if ind.inconsistent {
            let h = (mark.height() / INDICATOR_MIXED_THICKNESS_PARTS).max(1);
            let y = mark.y() + i64::from((mark.height() - h) / INDICATOR_CENTER_PARTS);
            rectangle_fill(PixelRect::new(mark.x(), y, mark.width(), h)?, pal.text, flatten)?
        } else if radio {
            circle_fill(mark, None, pal.text, flatten)?
        } else {
            let (w, h) = (f64::from(mark.width()), f64::from(mark.height()));
            let pts = [
                (0.0, h * INDICATOR_HALF), (w * INDICATOR_MARK_THIRD, h), (w, h * INDICATOR_MARK_QUARTER),
                (w * (1.0 - INDICATOR_MARK_SIXTH), 0.0), (w * INDICATOR_MARK_THIRD, h * (1.0 - INDICATOR_MARK_THIRD)),
                (w * INDICATOR_MARK_SIXTH, h * INDICATOR_MARK_THIRD),
            ].map(|(x, y)| (mark.x() as f64 + x, mark.y() as f64 + y));
            polygon_fill(&pts, pal.text, flatten)?
        });
    }
    Ok(fills)
}

fn append_circle(builder: &mut PathBuilder, bounds: PixelRect) -> Result<(), ToolkitError> {
    let (rx, ry) = (f64::from(bounds.width()) * INDICATOR_HALF, f64::from(bounds.height()) * INDICATOR_HALF);
    let (cx, cy) = (bounds.x() as f64 + rx, bounds.y() as f64 + ry);
    let (kx, ky) = (rx * INDICATOR_CIRCLE_CONTROL_RATIO, ry * INDICATOR_CIRCLE_CONTROL_RATIO);
    builder.push(PathCommand::Move(PathPoint::new(cx + rx, cy)?))?;
    for ((x1, y1), (x2, y2), (x, y)) in [
        ((cx + rx, cy + ky), (cx + kx, cy + ry), (cx, cy + ry)),
        ((cx - kx, cy + ry), (cx - rx, cy + ky), (cx - rx, cy)),
        ((cx - rx, cy - ky), (cx - kx, cy - ry), (cx, cy - ry)),
        ((cx + kx, cy - ry), (cx + rx, cy - ky), (cx + rx, cy)),
    ] {
        builder.push(PathCommand::Cubic {
            control_one: PathPoint::new(x1, y1)?,
            control_two: PathPoint::new(x2, y2)?,
            end: PathPoint::new(x, y)?,
        })?;
    }
    builder.push(PathCommand::Close)?;
    Ok(())
}

fn circle_fill(bounds: PixelRect, hole: Option<PixelRect>, color: ProfiledColor, flatten: FlattenOptions) -> Result<VectorFill, ToolkitError> {
    let mut b = PathBuilder::new();
    append_circle(&mut b, bounds)?;
    if let Some(h) = hole.filter(|h| !h.is_empty()) { append_circle(&mut b, h)?; }
    finish_fill(b, color, if hole.is_some() { PathFillRule::EvenOdd } else { PathFillRule::NonZero }, flatten)
}

pub(crate) fn directional_arrow_fill(bounds: PixelRect, orientation: BoxOrientation, backward: bool, color: ProfiledColor, flatten: FlattenOptions) -> Result<VectorFill, ToolkitError> {
    let (x, y, w, h) = (bounds.x() as f64, bounds.y() as f64, f64::from(bounds.width()), f64::from(bounds.height()));
    let (l, r) = (x + w * DIRECTIONAL_ARROW_INSET, x + w * (1.0 - DIRECTIONAL_ARROW_INSET));
    let (t, b) = (y + h * DIRECTIONAL_ARROW_INSET, y + h * (1.0 - DIRECTIONAL_ARROW_INSET));
    let (cx, cy) = (x + w * DIRECTIONAL_ARROW_CENTER, y + h * DIRECTIONAL_ARROW_CENTER);
    let pts = match (orientation, backward) {
        (BoxOrientation::Horizontal, true) => [(l, cy), (r, t), (r, b)],
        (BoxOrientation::Horizontal, false) => [(r, cy), (l, b), (l, t)],
        (BoxOrientation::Vertical, true) => [(cx, t), (l, b), (r, b)],
        (BoxOrientation::Vertical, false) => [(cx, b), (r, t), (l, t)],
    };
    polygon_fill(&pts, color, flatten)
}

fn require_inside(outer: PixelRect, inner: PixelRect) -> Result<(), ToolkitError> {
    if !inner.is_empty() && (inner.x() < outer.x() || inner.y() < outer.y() || inner.right() > outer.right() || inner.bottom() > outer.bottom()) {
        return Err(render_err(ErrorKind::Overflow, "widget paint: text outside bounds"));
    }
    Ok(())
}
