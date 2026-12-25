//! Module: hex_toolkit.text_layout
//! Purpose: Lay out scalar or automatically shaped multiline text.
//! Created: 2026-10-05
//! Architecture: Caller font, width, spacing and alignment drive line flow; wrapped scalar lines
//! reuse mapped glyphs, shaped lines reshape at cluster boundaries with Unicode16 opportunities.
//! Provenance: cursor-edge contract from Pango1.56.4 pango-layout.c, Red Hat Software, LGPL-2.0-or-later.

#![deny(unsafe_code)]

use crate::color::ProfiledColor;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::font::Font;
use crate::text_run::{
    MissingGlyphPolicy, ShapedTextRun, ShapedTextRunOptions, TextKerningPolicy, TextLineMetrics,
    TextRun, TextRunError, TextRunOptions, TextShapeDirection, TextShapeFeature, TextShapingConfig,
};
use crate::vector_path::{FlattenOptions, PathBounds, PathBuilder, PathCommand, PathFillRule, PathPoint};
use crate::vector_render::{VectorClipRect, VectorFill};
use std::ops::Range;
use std::sync::Arc;

fn layout_metrics_err() -> ToolkitError { ToolkitError::new(ErrorDomain::Text, ErrorKind::InvalidArgument, "text layout: invalid metrics") }
fn line_too_wide_err() -> ToolkitError { ToolkitError::new(ErrorDomain::Text, ErrorKind::InvalidArgument, "text layout: line too wide") }
fn underline_metrics_err() -> ToolkitError { ToolkitError::new(ErrorDomain::Text, ErrorKind::InvalidArgument, "text layout: invalid underline metrics") }
fn clip_geom_err() -> ToolkitError { ToolkitError::new(ErrorDomain::Text, ErrorKind::InvalidGeometry, "text clip: invalid geometry") }
fn clip_range_err() -> ToolkitError { ToolkitError::new(ErrorDomain::Text, ErrorKind::InvalidArgument, "text clip: invalid range") }
fn clip_prov_err() -> ToolkitError { ToolkitError::new(ErrorDomain::Text, ErrorKind::InvalidArgument, "text clip: invalid provenance") }
fn clip_cov_err() -> ToolkitError { ToolkitError::new(ErrorDomain::Text, ErrorKind::Native, "text clip: incomplete glyph coverage") }
fn invalid_metrics() -> ItemizedTextError {
    ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("itemized text: layout: {:?}", layout_metrics_err()))
}
fn itemized_wide_err() -> ItemizedTextError {
    ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("itemized text: layout: {:?}", line_too_wide_err()))
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TextScriptRun { pub bytes: Range<usize>, pub script: [u8; 4] }

pub(crate) fn text_script_runs(text: &str) -> Vec<TextScriptRun> {
    let scalars: Vec<char> = text.chars().collect();
    let bytes: Vec<usize> = text.char_indices().map(|(b, _)| b).chain(std::iter::once(text.len())).collect();
    crate::text_boundaries::script_ranges(&scalars).into_iter().map(|(r, s)| TextScriptRun {
        bytes: bytes[r.start]..bytes[r.end],
        script: crate::text_boundaries::script_tag(s),
    }).collect()
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TextItem {
    pub bytes: Range<usize>,
    pub scalars: Range<usize>,
    pub script: [u8; 4],
    pub level: u8,
}

impl TextItem {
    pub fn direction(&self) -> TextShapeDirection {
        if self.level % 2 == 0 { TextShapeDirection::LeftToRight } else { TextShapeDirection::RightToLeft }
    }
}

pub(crate) struct TextItemization {
    bidi: crate::text_bidi::TextBidiParagraph,
    items: Vec<TextItem>,
    cursor: crate::text_boundaries::TextCursorMap,
    line_breaks: crate::text_boundaries::TextLineBreakMap,
}

impl TextItemization {
    pub(crate) fn resolve_with_fallback(
        text: &str, base: Option<crate::text_bidi::TextBidiDirection>, fallback: crate::text_bidi::TextBidiDirection,
    ) -> Result<Self, ToolkitError> {
        let bidi = crate::text_bidi::TextBidiParagraph::resolve_with_fallback(text, base, fallback)
            .map_err(|e| ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("text itemization: bidi: {e:?}")))?;
        Self::from_bidi(text, bidi)
    }

    pub(crate) fn resolve_single_paragraph(
        text: &str, base: Option<crate::text_bidi::TextBidiDirection>, fallback: crate::text_bidi::TextBidiDirection,
    ) -> Result<Self, ToolkitError> {
        let bidi = crate::text_bidi::TextBidiParagraph::resolve_single_paragraph(text, base, fallback)
            .map_err(|e| ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("text itemization: bidi: {e:?}")))?;
        Self::from_bidi(text, bidi)
    }

    fn from_bidi(text: &str, bidi: crate::text_bidi::TextBidiParagraph) -> Result<Self, ToolkitError> {
        let scripts = text_script_runs(text);
        let cur_err = |e| ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("text itemization: cursor: {e:?}"));
        let cursor = crate::text_boundaries::TextCursorMap::for_gtk_paragraph(text, usize::MAX).map_err(cur_err)?;
        let line_breaks = crate::text_boundaries::TextLineBreakMap::new(text, usize::MAX).map_err(cur_err)?;
        let levels = bidi.shaping_levels();
        let mut items = Vec::<TextItem>::with_capacity(levels.len());
        let mut script = 0;
        for (scalar, (&byte, &level)) in bidi.scalar_bytes().iter().zip(&levels).enumerate() {
            while scripts[script].bytes.end <= byte { script += 1; }
            let tag = scripts[script].script;
            let end = bidi.scalar_bytes()[scalar + 1];
            if let Some(last) = items.last_mut() {
                if last.script == tag && last.level == level {
                    last.scalars.end = scalar + 1;
                    last.bytes.end = end;
                    continue;
                }
            }
            items.push(TextItem { bytes: byte..end, scalars: scalar..scalar + 1, script: tag, level });
        }
        Ok(Self { bidi, items, cursor, line_breaks })
    }

    pub fn text(&self) -> &str { self.bidi.text() }
    pub(crate) fn paragraph_direction(&self) -> crate::text_bidi::TextBidiDirection { self.bidi.paragraph_direction() }

    pub(crate) fn visual_items(&self, line: Range<usize>) -> Result<Vec<TextItem>, ToolkitError> {
        let visual = self.bidi.visual_runs(line.clone())
            .map_err(|e| ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("text itemization: bidi: {e:?}")))?;
        let mut output = Vec::with_capacity(line.len());
        for run in visual {
            let first = self.items.partition_point(|i| i.scalars.end <= run.scalars.start);
            let last = self.items.partition_point(|i| i.scalars.start < run.scalars.end);
            let mut append = |idx: usize| {
                let item = &self.items[idx];
                let (s, e) = (item.scalars.start.max(run.scalars.start), item.scalars.end.min(run.scalars.end));
                output.push(TextItem {
                    bytes: self.bidi.scalar_bytes()[s]..self.bidi.scalar_bytes()[e],
                    scalars: s..e, script: item.script, level: run.level,
                });
            };
            if run.level % 2 == 0 { for i in first..last { append(i); } }
            else { for i in (first..last).rev() { append(i); } }
        }
        Ok(output)
    }
}

pub(crate) type ItemizedTextError = crate::error::ToolkitError;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ItemizedTextLineOptions {
    pub origin: PathPoint,
    pub font_size: f64,
    pub base: Option<crate::text_bidi::TextBidiDirection>,
    pub fallback_direction: crate::text_bidi::TextBidiDirection,
    pub missing_glyphs: MissingGlyphPolicy,
    pub auto_script: bool,
    pub width: Option<f64>,
    pub alignment: TextLineAlignment,
}

impl ItemizedTextLineOptions {
    pub fn new(origin: PathPoint, font_size: f64) -> Self {
        Self {
            origin, font_size, base: None, fallback_direction: crate::text_bidi::TextBidiDirection::LeftToRight,
            missing_glyphs: MissingGlyphPolicy::Reject, auto_script: true, width: None, alignment: TextLineAlignment::Start,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ItemizedTextSpan {
    pub bytes: Range<usize>,
    pub description: crate::text_attributes::TextFontDescription,
    pub font_size: f64,
    pub configuration: TextShapingConfig,
    pub rise: f64,
}

#[derive(Clone, Default)]
pub(crate) struct ItemizedControlPolicy {
    pub tabs: Option<TextTabStops>,
    pub separator_boxes: Option<Arc<crate::text_run::TextHexBoxMetrics>>,
    pub control_boxes: Option<Arc<crate::text_run::TextHexBoxMetrics>>,
}

impl ItemizedControlPolicy {
    fn is_control(&self, c: char) -> bool {
        (c == '\t' && self.tabs.is_some())
            || (self.separator_boxes.is_some() && matches!(c, '\r' | '\n' | '\u{2028}' | '\u{2029}'))
            || (self.control_boxes.is_some() && crate::text_run::is_boxed_control(c))
    }
}

pub struct ItemizedTextPart {
    pub item: TextItem,
    pub font_index: usize,
    pub run: ShapedTextRun,
    pub pen_span: [f64; 2],
    pub span: Option<usize>,
    pub ellipsis: bool,
}

pub struct ItemizedTextLine {
    itemization: Arc<TextItemization>,
    scalars: Range<usize>,
    font_map: crate::font_chooser::FontMap,
    parts: Vec<ItemizedTextPart>,
    options: ItemizedTextLineOptions,
    metrics: TextLineMetrics,
    width: f64,
    rises: Vec<f64>,
}

struct ItemizedLineBuilder<'a> {
    itemization: &'a TextItemization,
    font_map: &'a crate::font_chooser::FontMap,
    candidates: Vec<usize>,
    options: ItemizedTextLineOptions,
    configuration: &'a TextShapingConfig,
    spans: &'a [ItemizedTextSpan],
    span_candidates: Vec<Vec<usize>>,
}

fn paragraph_spans(spans: &[ItemizedTextSpan], text: &str, paragraph: Range<usize>) -> Result<Vec<ItemizedTextSpan>, ItemizedTextError> {
    let mut local = Vec::new();
    for span in spans {
        if span.bytes.end <= paragraph.start || span.bytes.start >= paragraph.end { continue; }
        local.push(ItemizedTextSpan {
            bytes: span.bytes.start.max(paragraph.start) - paragraph.start..span.bytes.end.min(paragraph.end) - paragraph.start,
            configuration: copy_shaping_configuration(&span.configuration, text, paragraph.clone())?,
            ..span.clone()
        });
    }
    Ok(local)
}

fn is_missing_glyph(error: &ItemizedTextError) -> bool {
    error.downcast_source::<crate::text_run::TextRunByteOffset>().is_some_and(|o| o.missing)
}

impl<'a> ItemizedLineBuilder<'a> {
    fn new(
        itemization: &'a TextItemization, font_map: &'a crate::font_chooser::FontMap,
        description: &crate::text_attributes::TextFontDescription, options: ItemizedTextLineOptions,
        configuration: &'a TextShapingConfig, spans: &'a [ItemizedTextSpan],
    ) -> Result<Self, ItemizedTextError> {
        let ranked = |d| font_map.ranked_face_indices(d)
            .map_err(|e| ToolkitError::message(ErrorDomain::Text, ErrorKind::Style, format!("itemized text: font: {e:?}")));
        let mut span_candidates = Vec::with_capacity(spans.len());
        for span in spans {
            if !span.font_size.is_finite() || span.font_size < 0.0 || !span.rise.is_finite() {
                return Err(ToolkitError::new(ErrorDomain::Text, ErrorKind::InvalidGeometry, "text run: invalid size"));
            }
            span_candidates.push(ranked(&span.description)?);
        }
        Ok(Self { itemization, font_map, candidates: ranked(description)?, options, configuration, spans, span_candidates })
    }

    fn span_of(&self, byte: usize) -> Option<usize> {
        self.spans.iter().position(|s| s.bytes.start <= byte && byte < s.bytes.end)
            .or_else(|| self.spans.iter().position(|s| s.bytes.start <= byte && byte <= s.bytes.end))
    }

    fn candidates_for(&self, item: &TextItem) -> &[usize] {
        self.span_of(item.bytes.start).map_or(&self.candidates, |s| &self.span_candidates[s])
    }

    fn shape(&self, item: &TextItem, font_index: usize, policy: MissingGlyphPolicy) -> Result<ShapedTextRun, ItemizedTextError> {
        self.shape_with(item, font_index, policy, false)
    }

    fn shape_with(&self, item: &TextItem, font_index: usize, policy: MissingGlyphPolicy, fallback: bool) -> Result<ShapedTextRun, ItemizedTextError> {
        let text = self.itemization.text();
        let span = self.span_of(item.bytes.start).map(|i| &self.spans[i]);
        let mut cfg = copy_shaping_configuration(span.map_or(self.configuration, |s| &s.configuration), text, item.bytes.clone())?;
        if !fallback { cfg.fallback = None; }
        if self.options.auto_script { cfg.script = item.script; }
        let mut opts = ShapedTextRunOptions::new(PathPoint::new(0.0, 0.0)?, span.map_or(self.options.font_size, |s| s.font_size), item.direction());
        opts.missing_glyphs = policy;
        ShapedTextRun::from_text_with_context(
            self.font_map.faces()[font_index].font(), &text[item.bytes.clone()], &text[..item.bytes.start], &text[item.bytes.end..], opts, &cfg,
        )
    }

    fn control_parts(&self, item: TextItem, controls: &ItemizedControlPolicy) -> Result<Vec<ItemizedTextPart>, ItemizedTextError> {
        let text = self.itemization.text();
        if !text[item.bytes.clone()].chars().any(|c| controls.is_control(c)) { return self.parts(item); }
        let sb = self.itemization.bidi.scalar_bytes();
        let at = |s: usize| text[sb[s]..].chars().next().unwrap_or('\0');
        let (mut pieces, mut start) = (Vec::new(), item.scalars.start);
        while start < item.scalars.end {
            let control = controls.is_control(at(start));
            let mut end = start + 1;
            if control {
                if at(start) == '\r' && end < item.scalars.end && at(end) == '\n' { end += 1; }
            } else {
                while end < item.scalars.end && !controls.is_control(at(end)) { end += 1; }
            }
            let piece = TextItem { bytes: sb[start]..sb[end], scalars: start..end, script: item.script, level: item.level };
            pieces.push(if control { vec![self.inert_part(piece, controls)?] } else { self.parts(piece)? });
            start = end;
        }
        if item.level % 2 != 0 { pieces.reverse(); }
        Ok(pieces.into_iter().flatten().collect())
    }

    fn inert_part(&self, item: TextItem, controls: &ItemizedControlPolicy) -> Result<ItemizedTextPart, ItemizedTextError> {
        let span = self.span_of(item.bytes.start);
        let font_index = self.candidates_for(&item)[0];
        let font_size = span.map_or(self.options.font_size, |s| self.spans[s].font_size);
        let raster = span.map_or(self.configuration.raster, |s| self.spans[s].configuration.raster);
        let text = &self.itemization.text()[item.bytes.clone()];
        let boxes = if text == "\t" { None }
            else if text.chars().all(crate::text_run::is_boxed_control) { controls.control_boxes.clone() }
            else { controls.separator_boxes.clone() };
        let opts = ShapedTextRunOptions::new(PathPoint::new(0.0, 0.0)?, font_size, item.direction());
        let run = ShapedTextRun::inert(self.font_map.faces()[font_index].font(), text, opts, raster, boxes)?;
        let pen_span = shaped_pen_span(&run)?;
        Ok(ItemizedTextPart { item, font_index, run, pen_span, span, ellipsis: false })
    }

    fn choose(&self, item: &TextItem, first: usize) -> Result<(usize, ShapedTextRun), ItemizedTextError> {
        let mut missing = None;
        let candidates = self.candidates_for(item);
        for pos in first..candidates.len() {
            let fi = candidates[pos];
            match self.shape(item, fi, MissingGlyphPolicy::Reject) {
                Ok(run) => return Ok((pos, run)),
                Err(e) if is_missing_glyph(&e) => missing = Some((fi, e)),
                Err(e) => return Err(e),
            }
        }
        let pos = first.min(candidates.len() - 1);
        match self.shape_with(item, candidates[pos], self.options.missing_glyphs, true) {
            Ok(run) => return Ok((pos, run)),
            Err(e) if is_missing_glyph(&e) => {}
            Err(e) => return Err(e),
        }
        let (fi, src) = missing.expect("nonempty font candidate suffix");
        Err(ToolkitError::message(ErrorDomain::Text, ErrorKind::NotFound, format!("itemized text: no font (bytes={:?}, font_index={:?}, source={:?})", item.bytes.clone(), fi, Box::new(src))))
    }

    fn parts(&self, item: TextItem) -> Result<Vec<ItemizedTextPart>, ItemizedTextError> {
        let cursor = &self.itemization.cursor;
        let cur_err = |e| ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("itemized text: cursor: {e:?}"));
        if !cursor.is_cursor_position(item.scalars.start).map_err(cur_err)? || !cursor.is_cursor_position(item.scalars.end).map_err(cur_err)? {
            return Err(ToolkitError::message(ErrorDomain::Text, ErrorKind::Unsupported, "itemized text: unsupported: item boundary inside a cursor cluster".to_owned()));
        }
        let span = self.span_of(item.bytes.start).filter(|_| !self.spans.is_empty());
        let primary = self.candidates_for(&item)[0];
        match self.shape(&item, primary, MissingGlyphPolicy::Reject) {
            Ok(run) => {
                let pen_span = shaped_pen_span(&run)?;
                return Ok(vec![ItemizedTextPart { item, font_index: primary, run, pen_span, span, ellipsis: false }]);
            }
            Err(e) if is_missing_glyph(&e) => {}
            Err(e) => return Err(e),
        }
        let boundaries = cursor.boundaries();
        let first = boundaries.partition_point(|b| b.scalar_offset < item.scalars.start);
        let last = boundaries.partition_point(|b| b.scalar_offset <= item.scalars.end);
        let mut groups: Vec<(TextItem, usize)> = Vec::new();
        for i in first..last.saturating_sub(1) {
            let (s, e) = (boundaries[i], boundaries[i + 1]);
            let cluster = TextItem { bytes: s.byte_offset..e.byte_offset, scalars: s.scalar_offset..e.scalar_offset, script: item.script, level: item.level };
            let (cand, _) = self.choose(&cluster, 0)?;
            if let Some((prev, sel)) = groups.last_mut() {
                if *sel == cand && prev.scalars.end == cluster.scalars.start {
                    prev.bytes.end = cluster.bytes.end;
                    prev.scalars.end = cluster.scalars.end;
                    continue;
                }
            }
            groups.push((cluster, cand));
        }
        if item.level % 2 != 0 { groups.reverse(); }
        groups.into_iter().map(|(item, cand)| {
            let (sel, run) = self.choose(&item, cand)?;
            let pen_span = shaped_pen_span(&run)?;
            Ok(ItemizedTextPart { font_index: self.candidates_for(&item)[sel], item, run, pen_span, span, ellipsis: false })
        }).collect()
    }

    fn split_at_spans(&self, item: TextItem) -> Result<Vec<TextItem>, ItemizedTextError> {
        let sb = self.itemization.bidi.scalar_bytes();
        let mut cuts = Vec::new();
        for span in self.spans {
            let edge = span.bytes.start;
            if edge <= item.bytes.start || edge >= item.bytes.end { continue; }
            let mut sc = sb.binary_search(&edge).map_err(|_| invalid_metrics())?;
            while sc > item.scalars.start && !self.itemization.cursor.is_cursor_position(sc)
                .map_err(|e| ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("itemized text: cursor: {e:?}")))?
            { sc -= 1; }
            if sc > item.scalars.start { cuts.push(sc); }
        }
        if cuts.is_empty() { return Ok(vec![item]); }
        cuts.sort_unstable();
        cuts.dedup();
        cuts.push(item.scalars.end);
        let (mut pieces, mut start) = (Vec::with_capacity(cuts.len()), item.scalars.start);
        for end in cuts {
            pieces.push(TextItem { bytes: sb[start]..sb[end], scalars: start..end, script: item.script, level: item.level });
            start = end;
        }
        if item.level % 2 != 0 { pieces.reverse(); }
        Ok(pieces)
    }

    fn forced_script_items(&self, visual: Vec<TextItem>) -> Vec<TextItem> {
        let mut forced: Vec<TextItem> = Vec::with_capacity(visual.len());
        for mut item in visual {
            item.script = self.configuration.script;
            if let Some(last) = forced.last_mut() {
                if last.level == item.level {
                    if item.level % 2 == 0 && last.scalars.end == item.scalars.start {
                        last.scalars.end = item.scalars.end; last.bytes.end = item.bytes.end; continue;
                    }
                    if item.level % 2 != 0 && last.scalars.start == item.scalars.end {
                        last.scalars.start = item.scalars.start; last.bytes.start = item.bytes.start; continue;
                    }
                }
            }
            forced.push(item);
        }
        forced
    }
}

impl ItemizedTextLine {
    pub fn from_text(
        font_map: &crate::font_chooser::FontMap, description: &crate::text_attributes::TextFontDescription,
        text: &str, options: ItemizedTextLineOptions, configuration: &TextShapingConfig,
    ) -> Result<Self, ItemizedTextError> {
        let itemization = Arc::new(TextItemization::resolve_with_fallback(text, options.base, options.fallback_direction)?);
        let scalars = 0..itemization.bidi.classes().len();
        Self::from_resolved(font_map, description, itemization, scalars, options, configuration, &[], &ItemizedControlPolicy::default(), false)
    }

    #[allow(clippy::too_many_arguments)]
    fn from_resolved(
        font_map: &crate::font_chooser::FontMap, description: &crate::text_attributes::TextFontDescription,
        itemization: Arc<TextItemization>, scalars: Range<usize>, options: ItemizedTextLineOptions,
        configuration: &TextShapingConfig, spans: &[ItemizedTextSpan], controls: &ItemizedControlPolicy,
        collapse_final_space: bool,
    ) -> Result<Self, ItemizedTextError> {
        if !options.font_size.is_finite() || options.font_size < 0.0 {
            return Err(ToolkitError::new(ErrorDomain::Text, ErrorKind::InvalidGeometry, "text run: invalid size"));
        }
        if options.width.is_some_and(|w| !w.is_finite() || w < 0.0) { return Err(invalid_metrics()); }
        if scalars.start > scalars.end || scalars.end > itemization.bidi.classes().len() {
            return Err(ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("text itemization: bidi: {:?}", ToolkitError::new(ErrorDomain::Text, ErrorKind::InvalidArgument, "text bidi: invalid range"))));
        }
        let builder = ItemizedLineBuilder::new(&itemization, font_map, description, options, configuration, spans)?;
        let mut visual = itemization.visual_items(scalars.clone())?;
        if !options.auto_script { visual = builder.forced_script_items(visual); }
        let mut parts = Vec::new();
        for item in visual {
            for piece in builder.split_at_spans(item)? { parts.extend(builder.control_parts(piece, controls)?); }
        }
        if parts.is_empty() {
            let byte = itemization.bidi.scalar_bytes()[scalars.start];
            let item = TextItem {
                bytes: byte..byte, scalars: scalars.start..scalars.start, script: *b"Zyyy",
                level: u8::from(itemization.paragraph_direction() == crate::text_bidi::TextBidiDirection::RightToLeft),
            };
            let span = builder.span_of(item.bytes.start);
            let font_index = builder.candidates_for(&item)[0];
            let run = builder.shape(&item, font_index, options.missing_glyphs)?;
            parts.push(ItemizedTextPart { item, font_index, run, pen_span: [0.0; 2], span, ellipsis: false });
        }
        if collapse_final_space {
            for part in &mut parts {
                if part.item.scalars.end == scalars.end { part.run.collapse_final_space_in_place()?; }
            }
        }
        Self::assemble(itemization, scalars, font_map, parts, options, spans, controls)
    }

    fn assemble(
        itemization: Arc<TextItemization>, scalars: Range<usize>, font_map: &crate::font_chooser::FontMap,
        mut parts: Vec<ItemizedTextPart>, options: ItemizedTextLineOptions, spans: &[ItemizedTextSpan],
        controls: &ItemizedControlPolicy,
    ) -> Result<Self, ItemizedTextError> {
        let mut line: Vec<_> = parts.iter_mut().filter(|p| !p.ellipsis)
            .map(|p| crate::text_run::TextLineItem::Glyphs { run: &mut p.run, source_byte: p.item.bytes.start }).collect();
        let direction = match itemization.paragraph_direction() {
            crate::text_bidi::TextBidiDirection::LeftToRight => TextShapeDirection::LeftToRight,
            crate::text_bidi::TextBidiDirection::RightToLeft => TextShapeDirection::RightToLeft,
        };
        crate::text_run::space_shaped_line(itemization.text(), &mut line, direction)?;
        drop(line);
        let (mut pen, mut tab_index) = (0.0, 0);
        for part in &mut parts {
            if let Some(tabs) = controls.tabs.as_ref().filter(|_| part.run.is_inert_tab() && part.run.collapsed_space_glyph().is_none()) {
                let placement = tabs.placement(pen, 0.0, tab_index)
                    .map_err(|e| ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("itemized text: layout: {e:?}")))?;
                tab_index = placement.index;
                part.run.widen_inert_tab(placement.advance)?;
            }
            part.pen_span = shaped_pen_span(&part.run)?;
            pen += part.pen_span[1] - part.pen_span[0];
        }
        let (mut ascent, mut descent, mut gap) = (f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
        let rises: Vec<f64> = parts.iter().map(|p| p.span.and_then(|s| spans.get(s)).map_or(0.0, |s| s.rise)).collect();
        for (part, &rise) in parts.iter().zip(&rises) {
            let m = part.run.line_metrics();
            ascent = ascent.max(m.ascent + rise);
            descent = descent.min(m.descent + rise);
            gap = gap.max(m.line_gap);
        }
        let width: f64 = parts.iter().map(|p| p.pen_span[1] - p.pen_span[0]).sum();
        if !ascent.is_finite() || !descent.is_finite() || !gap.is_finite() || ascent < descent || !width.is_finite() {
            return Err(invalid_metrics());
        }
        let mut line = Self {
            itemization, scalars, font_map: font_map.clone(), parts, options,
            metrics: TextLineMetrics { ascent, descent, line_gap: gap, baseline_stride: ascent - descent + gap },
            width, rises,
        };
        line.place_parts(options.width.unwrap_or(width))?;
        Ok(line)
    }

    fn place_parts(&mut self, box_width: f64) -> Result<(), ItemizedTextError> {
        let mut pen = self.options.origin.x() + (box_width - self.width) * self.options.alignment.fraction();
        let y = self.options.origin.y() + self.metrics.ascent;
        for (i, part) in std::mem::take(&mut self.parts).into_iter().enumerate() {
            let rise = self.rises.get(i).copied().unwrap_or(0.0);
            let baseline = PathPoint::new(pen - part.pen_span[0], y - rise)?;
            pen += part.pen_span[1] - part.pen_span[0];
            self.parts.push(ItemizedTextPart { run: part.run.reposition(baseline)?, ..part });
        }
        Ok(())
    }

    pub fn text(&self) -> &str { &self.itemization.text()[self.paragraph_byte_range()] }
    pub(crate) fn paragraph_byte_range(&self) -> Range<usize> {
        self.itemization.bidi.scalar_bytes()[self.scalars.start]..self.itemization.bidi.scalar_bytes()[self.scalars.end]
    }
    pub(crate) fn paragraph_direction(&self) -> crate::text_bidi::TextBidiDirection { self.itemization.paragraph_direction() }
    pub fn font_map(&self) -> &crate::font_chooser::FontMap { &self.font_map }
    pub fn parts(&self) -> &[ItemizedTextPart] { &self.parts }
    pub fn width(&self) -> f64 { self.width }
    pub fn height(&self) -> f64 { self.metrics.ascent - self.metrics.descent }
    pub(crate) fn line_metrics(&self) -> TextLineMetrics { self.metrics }
    pub fn options(&self) -> ItemizedTextLineOptions { self.options }

    fn align_in_place(&mut self, width: f64, alignment: TextLineAlignment) -> Result<(), ItemizedTextError> {
        if !width.is_finite() || width < 0.0 { return Err(invalid_metrics()); }
        self.options.width = Some(width);
        self.options.alignment = alignment;
        self.place_parts(width)
    }

    fn justify_in_place(&mut self, width: f64) -> Result<(), ItemizedTextError> {
        if !width.is_finite() || width < 0.0 { return Err(invalid_metrics()); }
        let mut runs: Vec<_> = self.parts.iter_mut().filter(|p| !p.ellipsis)
            .map(|p| crate::text_run::TextLineItem::Glyphs { run: &mut p.run, source_byte: p.item.bytes.start }).collect();
        crate::text_run::justify_shaped_line(self.itemization.text(), &mut runs, width - self.width)?;
        drop(runs);
        self.width = 0.0;
        for part in &mut self.parts {
            part.pen_span = shaped_pen_span(&part.run)?;
            self.width += part.pen_span[1] - part.pen_span[0];
        }
        self.options.width = Some(width);
        self.place_parts(width)
    }

    pub fn vector_fills(&self, flatten: FlattenOptions, color: ProfiledColor) -> Result<Vec<VectorFill>, ItemizedTextError> {
        let mut fills = Vec::new();
        for part in &self.parts { fills.extend(part.run.vector_fills(flatten, color)?); }
        Ok(fills)
    }
}

struct ItemizedLineFlow<'a> {
    font_map: &'a crate::font_chooser::FontMap,
    description: &'a crate::text_attributes::TextFontDescription,
    itemization: Arc<TextItemization>,
    configuration: &'a TextShapingConfig,
    options: ItemizedTextLineOptions,
    wrap: ShapedTextWrapMode,
    retain_overflow: bool,
    spans: &'a [ItemizedTextSpan],
    controls: &'a ItemizedControlPolicy,
}

impl ItemizedLineFlow<'_> {
    fn shape(&self, range: Range<usize>, soft_end: bool) -> Result<ItemizedTextLine, ItemizedTextError> {
        if soft_end && self.itemization.text()[..self.itemization.bidi.scalar_bytes()[range.end]].ends_with('\u{00AD}') {
            return Err(ToolkitError::message(ErrorDomain::Text, ErrorKind::Unsupported, "itemized text: unsupported: discretionary hyphen glyph insertion".to_owned()));
        }
        ItemizedTextLine::from_resolved(self.font_map, self.description, self.itemization.clone(), range, self.options, self.configuration, self.spans, self.controls, soft_end)
    }

    fn cuts(&self, range: Range<usize>, words: bool) -> Result<Vec<usize>, ItemizedTextError> {
        let mut cuts = Vec::new();
        for b in self.itemization.cursor.boundaries() {
            let off = b.scalar_offset;
            if off <= range.start || off > range.end { continue; }
            if !words || off == range.end || self.itemization.line_breaks.at(off)
                .map_err(|e| ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("itemized text: cursor: {e:?}")))?.opportunity != crate::text_boundaries::TextLineBreak::Prohibited
            { cuts.push(off); }
        }
        Ok(cuts)
    }

    fn safe_prefix_width(&self, full: &ItemizedTextLine, end: usize) -> Option<f64> {
        if !self.configuration.features.is_empty() || self.configuration.letter_spacing.is_some() || !self.spans.is_empty() { return None; }
        let [part] = full.parts() else { return None; };
        if part.item.level != 0 || part.item.bytes != full.paragraph_byte_range() || part.run.text() != full.text() || part.run.shaping_configuration().is_none() {
            return None;
        }
        if !Arc::ptr_eq(&self.font_map.resolve(self.description).ok()?.font(), part.run.font()) { return None; }
        let byte = self.itemization.bidi.scalar_bytes().get(end)?.checked_sub(part.item.bytes.start)?;
        let prefix = part.run.text().get(..byte)?;
        let glyphs = part.run.glyphs();
        let count = glyphs.partition_point(|g| g.source.byte_cluster < byte);
        if count == 0 || glyphs.get(count)?.source.byte_cluster != byte
            || glyphs[count..].iter().take_while(|g| g.source.byte_cluster == byte).any(|g| g.source.unsafe_to_break)
            || glyphs[..count].iter().any(|g| g.byte_end > byte)
        { return None; }
        let (last_byte, last_sc) = prefix.char_indices().next_back()?;
        let last = &glyphs[count - 1];
        let collapse = last_sc.is_whitespace() && last.source.byte_cluster == last_byte && last.byte_end == byte
            && (count == 1 || glyphs[count - 2].source.byte_cluster != last.source.byte_cluster);
        let mut width = 0.0;
        for i in 0..count {
            let [adv, vert] = part.run.glyph_advance(i)?;
            if adv < 0.0 || !adv.is_finite() || vert != 0.0 { return None; }
            if !collapse || i + 1 != count { width += adv; }
        }
        width.is_finite().then_some(width)
    }

    fn choose(&self, range: Range<usize>, cuts: &[usize], full: &ItemizedTextLine) -> Result<Option<ItemizedTextLine>, ItemizedTextError> {
        let width = self.options.width.expect("wrapped line has a width");
        for &end in cuts.iter().rev().filter(|&&e| e < range.end) {
            if self.safe_prefix_width(full, end).is_some_and(|w| w > width) { continue; }
            let line = self.shape(range.start..end, true)?;
            if line.width() <= width { return Ok(Some(line)); }
        }
        Ok(None)
    }

    fn cluster_widths(&self, full: &ItemizedTextLine, range: Range<usize>) -> Result<Vec<(Range<usize>, f64)>, ItemizedTextError> {
        let sb = self.itemization.bidi.scalar_bytes();
        let (mut clusters, mut start) = (Vec::new(), range.start);
        for b in self.itemization.cursor.boundaries() {
            if b.scalar_offset > range.start && b.scalar_offset <= range.end {
                clusters.push((start..b.scalar_offset, 0.0));
                start = b.scalar_offset;
            }
        }
        for part in full.parts() {
            for (i, g) in part.run.glyphs().iter().enumerate() {
                let sc = sb.partition_point(|&v| v <= part.item.bytes.start + g.source.byte_cluster) - 1;
                let cl = clusters.partition_point(|(s, _)| s.end <= sc);
                let adv = part.run.glyph_advance(i).ok_or_else(invalid_metrics)?[0];
                if let Some((_, w)) = clusters.get_mut(cl) { *w += adv; }
            }
        }
        Ok(clusters)
    }

    fn ellipsis_part(&self, omitted: Range<usize>) -> Result<ItemizedTextPart, ItemizedTextError> {
        let builder = ItemizedLineBuilder::new(&self.itemization, self.font_map, self.description, self.options, self.configuration, self.spans)?;
        let sb = self.itemization.bidi.scalar_bytes();
        let level = u8::from(self.itemization.paragraph_direction() == crate::text_bidi::TextBidiDirection::RightToLeft);
        let item = TextItem { bytes: sb[omitted.start]..sb[omitted.end], scalars: omitted, script: *b"Zyyy", level };
        let span = builder.span_of(item.bytes.start);
        let font_index = builder.candidates_for(&item)[0];
        let mut opts = ShapedTextRunOptions::new(PathPoint::new(0.0, 0.0)?, span.map_or(self.options.font_size, |s| self.spans[s].font_size), item.direction());
        opts.missing_glyphs = self.options.missing_glyphs;
        let cfg = TextShapingConfig { fallback: self.configuration.fallback.clone(), ..TextShapingConfig::new(*b"Zyyy") };
        let run = ShapedTextRun::from_text_with_context(self.font_map.faces()[font_index].font(), ELLIPSIS_MARKER, "", "", opts, &cfg)?;
        let pen_span = shaped_pen_span(&run)?;
        Ok(ItemizedTextPart { item, font_index, run, pen_span, span, ellipsis: true })
    }

    fn ellipsis_cut(clusters: &[(Range<usize>, f64)], mode: TextEllipsizeMode, available: f64, dropped: usize) -> (usize, usize) {
        let count = clusters.len();
        let width = |r: Range<usize>| clusters[r].iter().map(|(_, w)| w).sum::<f64>();
        match mode {
            TextEllipsizeMode::Start => {
                let mut first = 0;
                while first < count && width(first..count) > available { first += 1; }
                (0, (first + dropped).min(count))
            }
            TextEllipsizeMode::Middle => {
                let (mut low, mut high) = (count / 2, count / 2);
                while (width(0..low) + width(high..count) > available || high - low < dropped) && (low > 0 || high < count) {
                    if low > 0 && (high == count || width(0..low) >= width(high..count)) { low -= 1; } else { high += 1; }
                }
                (low, high)
            }
            _ => {
                let mut last = count;
                while last > 0 && width(0..last) > available { last -= 1; }
                (last.saturating_sub(dropped), count)
            }
        }
    }

    fn ellipsized(&self, range: Range<usize>, mode: TextEllipsizeMode) -> Result<ItemizedTextLine, ItemizedTextError> {
        let full = self.shape(range.clone(), false)?;
        let width = self.options.width.ok_or_else(invalid_metrics)?;
        if full.width() <= width || range.is_empty() { return Ok(full); }
        let clusters = self.cluster_widths(&full, range.clone())?;
        let probe = self.ellipsis_part(range.start..range.start)?;
        let available = (width - (probe.pen_span[1] - probe.pen_span[0])).max(0.0);
        let mut dropped = 0;
        loop {
            let (low, high) = Self::ellipsis_cut(&clusters, mode, available, dropped);
            let prefix_end = low.checked_sub(1).map_or(range.start, |l| clusters[l].0.end);
            let suffix_start = clusters.get(high).map_or(range.end, |(s, _)| s.start);
            let line = self.ellipsized_line(range.clone(), prefix_end..suffix_start)?;
            if line.width() <= width || (low == 0 && high == clusters.len()) { return Ok(line); }
            dropped += 1;
        }
    }

    fn ellipsized_line(&self, range: Range<usize>, omitted: Range<usize>) -> Result<ItemizedTextLine, ItemizedTextError> {
        let mut pieces = Vec::new();
        for kept in [range.start..omitted.start, omitted.end..range.end] {
            if kept.is_empty() { pieces.push(Vec::new()); continue; }
            pieces.push(ItemizedTextLine::from_resolved(
                self.font_map, self.description, self.itemization.clone(), kept, self.options, self.configuration, self.spans, self.controls, false,
            )?.parts);
        }
        let marker = self.ellipsis_part(omitted)?;
        let suffix = pieces.pop().unwrap_or_default();
        let prefix = pieces.pop().unwrap_or_default();
        let rtl = self.itemization.paragraph_direction() == crate::text_bidi::TextBidiDirection::RightToLeft;
        let mut parts = Vec::with_capacity(prefix.len() + suffix.len() + 1);
        if rtl { parts.extend(suffix); parts.push(marker); parts.extend(prefix); }
        else { parts.extend(prefix); parts.push(marker); parts.extend(suffix); }
        ItemizedTextLine::assemble(self.itemization.clone(), range, self.font_map, parts, self.options, self.spans, self.controls)
    }

    fn line(&self, range: Range<usize>) -> Result<ItemizedTextLine, ItemizedTextError> {
        let full = self.shape(range.clone(), false)?;
        if self.options.width.is_none_or(|w| full.width() <= w) { return Ok(full); }
        if self.wrap == ShapedTextWrapMode::None {
            return if self.retain_overflow { Ok(full) } else { Err(itemized_wide_err()) };
        }
        let mut first = range.end;
        if matches!(self.wrap, ShapedTextWrapMode::Word | ShapedTextWrapMode::WordCluster) {
            let words = self.cuts(range.clone(), true)?;
            first = words.first().copied().unwrap_or(range.end);
            if let Some(line) = self.choose(range.clone(), &words, &full)? { return Ok(line); }
        }
        if matches!(self.wrap, ShapedTextWrapMode::Cluster | ShapedTextWrapMode::WordCluster) {
            let clusters = self.cuts(range.clone(), false)?;
            first = clusters.first().copied().unwrap_or(range.end);
            if let Some(line) = self.choose(range.clone(), &clusters, &full)? { return Ok(line); }
        }
        if !self.retain_overflow { return Err(itemized_wide_err()); }
        if first == range.end { Ok(full) } else { self.shape(range.start..first, true) }
    }
}

#[derive(Default)]
struct ItemizedAttributes {
    spans: Vec<ItemizedTextSpan>,
    ellipsis: Option<TextEllipsisOptions>,
    controls: ItemizedControlPolicy,
}

pub struct ItemizedTextLayoutLine {
    pub source: Range<usize>,
    pub hard_break: Option<Range<usize>>,
    pub soft_break: bool,
    pub width_overflow: bool,
    pub body: ItemizedTextLine,
}

pub struct ItemizedTextLayout {
    text: String,
    lines: Vec<ItemizedTextLayoutLine>,
    options: ItemizedTextLineOptions,
    height: f64,
    width: f64,
}

impl ItemizedTextLayout {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn from_attributed_text(
        font_map: &crate::font_chooser::FontMap, description: &crate::text_attributes::TextFontDescription,
        text: &str, spans: &[ItemizedTextSpan], options: ItemizedTextLineOptions, line_spacing: f64,
        wrap: ShapedTextWrapMode, ellipsis: Option<TextEllipsisOptions>, configuration: &TextShapingConfig,
    ) -> Result<Self, ItemizedTextError> {
        Self::from_attributed_text_with_controls(
            font_map, description, text, spans, options, line_spacing, wrap, ellipsis, configuration, ItemizedControlPolicy::default(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn from_attributed_text_with_controls(
        font_map: &crate::font_chooser::FontMap, description: &crate::text_attributes::TextFontDescription,
        text: &str, spans: &[ItemizedTextSpan], options: ItemizedTextLineOptions, line_spacing: f64,
        wrap: ShapedTextWrapMode, ellipsis: Option<TextEllipsisOptions>, configuration: &TextShapingConfig,
        controls: ItemizedControlPolicy,
    ) -> Result<Self, ItemizedTextError> {
        let mut next = 0;
        for span in spans {
            if span.bytes.start != next || span.bytes.end < span.bytes.start || span.bytes.end > text.len() || !text.is_char_boundary(span.bytes.end) {
                return Err(invalid_metrics());
            }
            next = span.bytes.end;
        }
        if next != text.len() && !spans.is_empty() { return Err(invalid_metrics()); }
        if let Some(e) = ellipsis {
            e.validate(options.width.unwrap_or(f64::NAN), true)
                .map_err(|err| ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("itemized text: layout: {err:?}")))?;
        }
        let attrs = ItemizedAttributes {
            spans: spans.to_vec(),
            ellipsis: ellipsis.filter(|e| e.mode != TextEllipsizeMode::None),
            controls,
        };
        Self::build(font_map, description, text, options, line_spacing, wrap, true, configuration, &attrs)
    }

    pub(crate) fn from_text_wrapped_clipped(
        font_map: &crate::font_chooser::FontMap, description: &crate::text_attributes::TextFontDescription,
        text: &str, options: ItemizedTextLineOptions, line_spacing: f64, wrap: ShapedTextWrapMode,
        configuration: &TextShapingConfig,
    ) -> Result<Self, ItemizedTextError> {
        Self::build(font_map, description, text, options, line_spacing, wrap, true, configuration, &ItemizedAttributes::default())
    }

    #[allow(clippy::too_many_arguments)]
    fn build(
        font_map: &crate::font_chooser::FontMap, description: &crate::text_attributes::TextFontDescription,
        text: &str, options: ItemizedTextLineOptions, line_spacing: f64, wrap: ShapedTextWrapMode,
        retain_overflow: bool, configuration: &TextShapingConfig, attributes: &ItemizedAttributes,
    ) -> Result<Self, ItemizedTextError> {
        if !line_spacing.is_finite() || line_spacing < 0.0 { return Err(invalid_metrics()); }
        let (mut lines, mut top, mut width, mut paragraph_start) = (Vec::new(), options.origin.y(), 0.0f64, 0);
        let mut fallback = crate::text_bidi::layout_base_direction(text).unwrap_or(options.fallback_direction);
        let single_paragraph = attributes.controls.separator_boxes.is_some();
        loop {
            let (paragraph_end, separator) = if single_paragraph { (text.len(), None) } else { next_text_break(text, paragraph_start, false) };
            let bytes = paragraph_start..paragraph_end;
            let paragraph = &text[bytes.clone()];
            let in_para = |src| ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("itemized text: paragraph (bytes={:?}, source={:?})", bytes.clone(), Box::new(src)));
            let para_cfg = copy_shaping_configuration(configuration, text, bytes.clone())?;
            let detected = options.base.unwrap_or_else(|| crate::text_bidi::layout_base_direction(paragraph).unwrap_or(fallback));
            let itemization = Arc::new(
                if single_paragraph { TextItemization::resolve_single_paragraph(paragraph, Some(detected), detected) }
                else { TextItemization::resolve_with_fallback(paragraph, Some(detected), detected) }
                .map_err(in_para)?,
            );
            if options.base.is_none() { fallback = detected; }
            let spans = paragraph_spans(&attributes.spans, text, bytes.clone())?;
            let mut flow = ItemizedLineFlow {
                font_map, description, itemization: itemization.clone(), configuration: &para_cfg,
                options, wrap, retain_overflow, spans: &spans, controls: &attributes.controls,
            };
            let (mut line_start, mut paragraph_lines) = (0, 0);
            loop {
                let forced_end = paragraph[line_start..].find('\u{2028}').filter(|_| !single_paragraph).map_or(paragraph.len(), |o| line_start + o);
                let sb = itemization.bidi.scalar_bytes();
                let sc_start = sb.binary_search(&line_start).map_err(|_| invalid_metrics())?;
                let sc_end = sb.binary_search(&forced_end).map_err(|_| invalid_metrics())?;
                flow.options.origin = PathPoint::new(options.origin.x(), top)?;
                paragraph_lines += 1;
                let last_permitted = attributes.ellipsis.is_some_and(|e| e.maximum_lines_per_paragraph.is_some_and(|m| paragraph_lines >= m));
                let body = match attributes.ellipsis {
                    Some(e) if last_permitted => flow.ellipsized(sc_start..sb.len() - 1, e.mode),
                    _ => flow.line(sc_start..sc_end),
                }.map_err(in_para)?;
                let line_end = body.paragraph_byte_range().end;
                let soft_break = line_end < forced_end && !last_permitted;
                width = width.max(body.width());
                top += body.height() + body.line_metrics().line_gap.max(0.0) + line_spacing;
                if !top.is_finite() { return Err(invalid_metrics()); }
                let hard_break = if soft_break || (last_permitted && line_end < paragraph.len()) { None }
                    else if line_end < paragraph.len() { Some(paragraph_start + line_end..paragraph_start + line_end + '\u{2028}'.len_utf8()) }
                    else { separator.clone() };
                let next = hard_break.as_ref().map(|r| r.end - paragraph_start);
                lines.push(ItemizedTextLayoutLine {
                    source: paragraph_start + line_start..paragraph_start + line_end, hard_break, soft_break,
                    width_overflow: options.width.is_some_and(|w| body.width() > w), body,
                });
                if line_end == paragraph.len() || last_permitted { break; }
                line_start = next.unwrap_or(line_end);
            }
            if let Some(sep) = separator { paragraph_start = sep.end; } else { break; }
        }
        if options.width.is_none() && options.alignment != TextLineAlignment::Start {
            for line in &mut lines { line.body.align_in_place(width, options.alignment)?; }
        }
        let last = lines.last().ok_or_else(invalid_metrics)?;
        let height = last.body.options().origin.y() - options.origin.y() + last.body.height();
        Ok(Self { text: text.to_owned(), lines, options, height, width })
    }

    pub fn text(&self) -> &str { &self.text }
    pub fn lines(&self) -> &[ItemizedTextLayoutLine] { &self.lines }
    pub fn width(&self) -> f64 { self.width }
    pub fn height(&self) -> f64 { self.height }

    pub(crate) fn justified(mut self) -> Result<Self, ItemizedTextError> {
        let Some(width) = self.options.width else { return Ok(self); };
        for line in &mut self.lines {
            if line.soft_break {
                line.body.justify_in_place(width)?;
                line.width_overflow = line.body.width() > width;
            }
        }
        self.width = self.lines.iter().map(|l| l.body.width()).fold(0.0, f64::max);
        Ok(self)
    }

    pub fn vector_fills(&self, flatten: FlattenOptions, color: ProfiledColor) -> Result<Vec<VectorFill>, ItemizedTextError> {
        let mut fills = Vec::new();
        for line in &self.lines { fills.extend(line.body.vector_fills(flatten, color)?); }
        Ok(fills)
    }
}

fn next_text_break(text: &str, start: usize, include_line_separator: bool) -> (usize, Option<Range<usize>>) {
    let delim = text[start..].char_indices().find(|(_, s)| matches!(s, '\n' | '\r' | '\u{2029}') || (include_line_separator && *s == '\u{2028}'));
    let end = delim.map_or(text.len(), |(off, _)| start + off);
    let sep = delim.map(|(_, s)| {
        let mut after = end + s.len_utf8();
        if s == '\r' && text.as_bytes().get(after) == Some(&b'\n') { after += 1; }
        end..after
    });
    (end, sep)
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TextEllipsizeMode { #[default] None, Start, Middle, End }

const ELLIPSIS_MARKER: &str = "\u{2026}";
pub(crate) const TEXT_TAB_DEFAULT_SPACES: &str = "        ";
pub(crate) const TEXT_TAB_FALLBACK_INTERVAL: f64 = 50.0;
const TEXT_TAB_DEFAULT_SPACE_COUNT: f64 = 8.0;
const TEXT_TAB_EXPLICIT_MINIMUM_GAP: f64 = 1.0 / crate::text_run::TEXT_LAYOUT_UNITS as f64;

fn measure_default_tab_interval(font: &Arc<Font>, options: ShapedTextLayoutOptions, configuration: &TextShapingConfig) -> Result<f64, ToolkitError> {
    let mut measure = configuration.clone();
    measure.letter_spacing = None;
    measure.features.clear();
    let zero = PathPoint::new(0.0, 0.0).map_err(|e| ToolkitError::message(ErrorDomain::Text, ErrorKind::Io, format!("text run: path: {e:?}")))?;
    let opts = ShapedTextRunOptions { baseline: zero, font_size: options.font_size, direction: TextShapeDirection::LeftToRight, missing_glyphs: options.missing_glyphs };
    Ok(ShapedTextRun::from_text(font.clone(), TEXT_TAB_DEFAULT_SPACES, opts, &measure)?.advance()[0])
}

#[derive(Clone, Debug)]
pub(crate) struct TextTabStops {
    positions: Vec<f64>,
    details: Vec<crate::text_attributes::TextTabDetail>,
    default_interval: f64,
    explicit: bool,
    default_decimal: Option<char>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TextTabPlacement {
    pub position: f64, pub advance: f64, pub index: usize,
    pub alignment: crate::text_attributes::TextTabAlignment, pub decimal: Option<char>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TextTabAdjustment { pub before: f64, pub after: f64 }

#[derive(Clone, Copy, Debug)]
pub(crate) struct TextTabField { placement: TextTabPlacement, consumed: f64, advance: f64, active: bool }

impl TextTabField {
    pub fn new(placement: TextTabPlacement) -> Result<Self, ToolkitError> {
        let consumed = placement.position - placement.advance;
        if !placement.position.is_finite() || !placement.advance.is_finite() || placement.advance < 0.0 || !consumed.is_finite() {
            return Err(layout_metrics_err());
        }
        if placement.alignment == crate::text_attributes::TextTabAlignment::Decimal && placement.decimal.is_none() {
            return Err(ToolkitError::new(ErrorDomain::Text, ErrorKind::Unavailable, "text layout: tab decimal unavailable"));
        }
        Ok(Self { placement, consumed, advance: placement.advance, active: placement.advance != 0.0 })
    }

    pub fn advance(&self) -> f64 { self.advance }
    pub(crate) fn is_aligned(&self) -> bool { self.placement.alignment != crate::text_attributes::TextTabAlignment::Left }

    pub(crate) fn push_run(&mut self, run: &ShapedTextRun) -> Result<TextTabAdjustment, ToolkitError> {
        if run.advance()[1] != 0.0 {
            return Err(ToolkitError::new(ErrorDomain::Text, ErrorKind::InvalidArgument, "text layout: invalid shaped flow"));
        }
        let prefix = if self.active && self.placement.alignment == crate::text_attributes::TextTabAlignment::Decimal {
            Some(run.decimal_prefix(self.placement.decimal.ok_or_else(|| ToolkitError::new(ErrorDomain::Text, ErrorKind::Unavailable, "text layout: tab decimal unavailable"))?)?)
        } else { None };
        self.push(run.advance()[0], prefix)
    }

    pub(crate) fn push_object(&mut self, scalar: char, advance: f64) -> Result<TextTabAdjustment, ToolkitError> {
        let prefix = if self.placement.decimal == Some(scalar) {
            crate::text_run::TextDecimalPrefix {
                advance: (crate::text_run::text_layout_units(advance)? / 2) as f64 / f64::from(crate::text_run::TEXT_LAYOUT_UNITS),
                found: true,
            }
        } else {
            crate::text_run::TextDecimalPrefix { advance, found: false }
        };
        self.push(advance, Some(prefix))
    }

    fn push(&mut self, width: f64, prefix: Option<crate::text_run::TextDecimalPrefix>) -> Result<TextTabAdjustment, ToolkitError> {
        let before = self.advance;
        if !self.active { return Ok(TextTabAdjustment { before, after: before }); }
        use crate::text_attributes::TextTabAlignment as A;
        let mut found = false;
        let contrib = match self.placement.alignment {
            A::Left => 0.0,
            A::Right => width,
            A::Center => (crate::text_run::text_layout_units(width)? / 2) as f64 / f64::from(crate::text_run::TEXT_LAYOUT_UNITS),
            A::Decimal => { let p = prefix.ok_or_else(layout_metrics_err)?; found = p.found; p.advance }
        };
        let consumed = self.consumed + contrib;
        let advance = (self.placement.position - consumed).max(0.0);
        if !width.is_finite() || !consumed.is_finite() || !advance.is_finite() { return Err(layout_metrics_err()); }
        self.consumed = consumed;
        self.advance = advance;
        self.active = !found && advance != 0.0;
        Ok(TextTabAdjustment { before, after: advance })
    }
}

impl TextTabStops {
    pub(crate) fn default_for_font(font: &Arc<Font>, font_size: f64, missing_glyphs: MissingGlyphPolicy, configuration: &TextShapingConfig) -> Result<Self, ToolkitError> {
        let mut opts = ShapedTextLayoutOptions::new(PathPoint::new(0.0, 0.0)?, 0.0, font_size, TextShapeDirection::LeftToRight);
        opts.missing_glyphs = missing_glyphs;
        Self::from_array(None, measure_default_tab_interval(font, opts, configuration)?)
    }

    pub(crate) fn from_array(array: Option<&crate::text_attributes::TextTabArray>, measured_eight_spaces: f64) -> Result<Self, ToolkitError> {
        let mut stops = Self::from_array_with_decimal(array, measured_eight_spaces, None)?;
        if stops.details.iter().any(|d| d.alignment == crate::text_attributes::TextTabAlignment::Decimal && d.decimal.is_none()) {
            stops.default_decimal = Some(crate::localization::runtime_decimal_point()
                .map_err(|e| ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("text layout: locale: {e:?}")))?);
        }
        Ok(stops)
    }

    pub(crate) fn from_array_with_decimal(array: Option<&crate::text_attributes::TextTabArray>, measured_eight_spaces: f64, default_decimal: Option<char>) -> Result<Self, ToolkitError> {
        let positions = array.map(|a| {
            let div = if a.positions_in_pixels { 1.0 } else { f64::from(crate::text_attributes::TEXT_FONT_SCALE) };
            a.positions.iter().map(|&p| f64::from(p) / div).collect::<Vec<_>>()
        });
        let mut stops = Self::new(positions.as_deref(), measured_eight_spaces)?;
        stops.default_decimal = default_decimal.filter(|&d| d != '\0');
        if let Some(a) = array { stops.details.extend((0..a.positions.len()).map(|i| a.detail(i))); }
        Ok(stops)
    }

    pub fn new(positions: Option<&[f64]>, measured_eight_spaces: f64) -> Result<Self, ToolkitError> {
        if !measured_eight_spaces.is_finite() || positions.is_some_and(|p| p.iter().any(|&v| !v.is_finite() || v < 0.0)) {
            return Err(layout_metrics_err());
        }
        Ok(Self {
            positions: positions.unwrap_or_default().to_vec(), details: Vec::new(), explicit: positions.is_some(), default_decimal: None,
            default_interval: if measured_eight_spaces > 0.0 { measured_eight_spaces } else { TEXT_TAB_FALLBACK_INTERVAL },
        })
    }

    pub fn placement(&self, current: f64, indent: f64, first_index: usize) -> Result<TextTabPlacement, ToolkitError> {
        if !current.is_finite() || !indent.is_finite() || indent < 0.0 { return Err(layout_metrics_err()); }
        let minimum = current + indent + if self.explicit { TEXT_TAB_EXPLICIT_MINIMUM_GAP } else { self.default_interval / TEXT_TAB_DEFAULT_SPACE_COUNT };
        if !minimum.is_finite() { return Err(layout_metrics_err()); }
        for i in first_index..self.positions.len() {
            if self.positions[i] >= minimum { return Ok(self.describe_placement(i, self.positions[i] - indent, current)); }
        }
        let (origin, gap, base) = match self.positions.as_slice() {
            [] => (0.0, self.default_interval, 0),
            pos => {
                let last = pos[pos.len() - 1];
                let prev = if pos.len() > 1 { pos[pos.len() - 2] } else { 0.0 };
                (last, if last > prev { last - prev } else { self.default_interval }, pos.len() - 1)
            }
        };
        let steps = ((minimum - origin) / gap).ceil().max(0.0);
        if !steps.is_finite() || steps > usize::MAX as f64 { return Err(layout_metrics_err()); }
        let mut index = base.saturating_add(steps as usize).max(first_index).max(self.positions.len());
        let mut position = origin + (index - base) as f64 * gap;
        if position < minimum { index += 1; position = origin + (index - base) as f64 * gap; }
        if !position.is_finite() || position - indent - current <= 0.0 { return Err(layout_metrics_err()); }
        Ok(self.describe_placement(index, position - indent, current))
    }

    fn describe_placement(&self, index: usize, position: f64, current: f64) -> TextTabPlacement {
        let d = self.details.get(index).copied().or_else(|| self.details.last().copied()).unwrap_or_default();
        TextTabPlacement { position, advance: position - current, index, alignment: d.alignment, decimal: d.decimal.or(self.default_decimal) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TextEllipsisOptions { pub mode: TextEllipsizeMode, pub maximum_lines_per_paragraph: Option<usize> }

#[derive(Clone, Copy)]
struct LayoutFit { ellipsis: Option<TextEllipsisOptions>, retain_overflow: bool }

impl LayoutFit {
    const STRICT: Self = Self { ellipsis: None, retain_overflow: false };
    const CLIPPED: Self = Self { ellipsis: None, retain_overflow: true };
}

impl TextEllipsisOptions {
    fn validate(self, width: f64, retain_marker: bool) -> Result<(), ToolkitError> {
        if self.mode != TextEllipsizeMode::None
            && (!width.is_finite() || width < 0.0 || (!retain_marker && width == 0.0) || self.maximum_lines_per_paragraph == Some(0))
        { return Err(layout_metrics_err()); }
        Ok(())
    }
    fn fit(self, retain_overflow: bool) -> LayoutFit {
        LayoutFit { ellipsis: (self.mode != TextEllipsizeMode::None).then_some(self), retain_overflow }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TextEllipsisSegment { pub display: Range<usize>, pub source: Option<Range<usize>> }

#[derive(Clone, Debug, PartialEq)]
pub struct TextLineEllipsis {
    pub mode: TextEllipsizeMode,
    pub original: Range<usize>,
    pub omitted: Range<usize>,
    pub segments: Vec<TextEllipsisSegment>,
    pub marker_overflow: bool,
    pub measured_candidates: usize,
    pub search_limited: bool,
}

pub(crate) const MAX_ELLIPSIS_REFINEMENTS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TextUnderlineMetrics { top_offset: f64, thickness: f64 }

impl TextUnderlineMetrics {
    pub fn new(top_offset: f64, thickness: f64) -> Result<Self, ToolkitError> {
        if !top_offset.is_finite() || !thickness.is_finite() || thickness <= 0.0 { return Err(underline_metrics_err()); }
        Ok(Self { top_offset, thickness })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum TextUnderlineSource {
    Font, FontLow, FontDouble, ToolkitError, FontLine, FontDoubleLine, FontErrorLine, Explicit(TextUnderlineMetrics),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TextUnderlineSpan { pub bytes: Range<usize>, pub source: TextUnderlineSource, pub color: ProfiledColor }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TextUnderlineMarkKind { NotDisplayed, MixedCluster, ZeroAdvance, Clipped, Rendered }

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TextUnderlineMark {
    pub scalar_index: usize,
    pub source: Range<usize>,
    pub line: Option<usize>,
    pub display_cluster: Option<Range<usize>>,
    pub source_cluster: Option<Range<usize>>,
    pub fills: Range<usize>,
    pub kind: TextUnderlineMarkKind,
    pub underline_source: Option<TextUnderlineSource>,
    pub metrics: Option<TextUnderlineMetrics>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TextUnderlineReport {
    pub source: TextUnderlineSource,
    pub metrics: Option<TextUnderlineMetrics>,
    pub clip: VectorClipRect,
    pub marks: Vec<TextUnderlineMark>,
}

#[derive(Debug)]
pub(crate) struct TextUnderlinePaint { pub fills: Vec<VectorFill>, pub report: TextUnderlineReport }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TextWrapMode { #[default] None, Character, Word, WordCharacter }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TextLineAlignment { #[default] Start, Center, End }

impl TextLineAlignment {
    fn fraction(self) -> f64 { match self { Self::Start => 0.0, Self::Center => 0.5, Self::End => 1.0 } }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TextLayoutOptions {
    pub origin: PathPoint,
    pub width: f64,
    pub font_size: f64,
    pub missing_glyphs: MissingGlyphPolicy,
    pub kerning: TextKerningPolicy,
    pub wrap: TextWrapMode,
    pub alignment: TextLineAlignment,
    pub line_spacing: f64,
}

impl TextLayoutOptions {
    pub const fn new(origin: PathPoint, width: f64, font_size: f64) -> Self {
        Self {
            origin, width, font_size, missing_glyphs: MissingGlyphPolicy::Reject, kerning: TextKerningPolicy::Disabled,
            wrap: TextWrapMode::None, alignment: TextLineAlignment::Start, line_spacing: 0.0,
        }
    }
}

pub(crate) struct TextLayoutLine {
    run: TextRun,
    source: Range<usize>,
    hard_break: Option<Range<usize>>,
    ellipsis: Option<TextLineEllipsis>,
}

impl TextLayoutLine {
    pub fn run(&self) -> &TextRun { &self.run }
    pub fn ellipsis(&self) -> Option<&TextLineEllipsis> { self.ellipsis.as_ref() }
    pub(crate) fn glyph_source_range(&self, index: usize) -> Option<Range<usize>> {
        let g = self.run.glyphs().get(index)?;
        cluster_original(self.ellipsis.as_ref(), self.source.start, g.byte_start..g.byte_end)
    }
}

pub(crate) struct TextLayout {
    text: String,
    options: TextLayoutOptions,
    alignment_width: f64,
    metrics: TextLineMetrics,
    stride: f64,
    height: f64,
    lines: Vec<TextLayoutLine>,
}

impl TextLayout {
    pub fn from_text(font: Arc<Font>, text: &str, options: TextLayoutOptions) -> Result<Self, ToolkitError> {
        Self::build(font, text, options, LayoutFit::STRICT)
    }
    pub(crate) fn from_text_clipped(font: Arc<Font>, text: &str, options: TextLayoutOptions) -> Result<Self, ToolkitError> {
        Self::build(font, text, options, LayoutFit::CLIPPED)
    }
    pub(crate) fn from_text_ellipsized(font: Arc<Font>, text: &str, options: TextLayoutOptions, ellipsis: TextEllipsisOptions) -> Result<Self, ToolkitError> {
        ellipsis.validate(options.width, false)?;
        Self::build(font, text, options, ellipsis.fit(false))
    }
    pub(crate) fn from_text_ellipsized_clipped(font: Arc<Font>, text: &str, options: TextLayoutOptions, ellipsis: TextEllipsisOptions) -> Result<Self, ToolkitError> {
        ellipsis.validate(options.width, true)?;
        Self::build(font, text, options, ellipsis.fit(true))
    }

    fn build(font: Arc<Font>, text: &str, options: TextLayoutOptions, fit: LayoutFit) -> Result<Self, ToolkitError> {
        if !options.width.is_finite() || options.width < 0.0 || !options.line_spacing.is_finite() || options.line_spacing < 0.0 {
            return Err(layout_metrics_err());
        }
        let run_opts = TextRunOptions { baseline: PathPoint::new(0.0, 0.0)?, font_size: options.font_size, missing_glyphs: options.missing_glyphs, kerning: options.kerning };
        let empty = TextRun::from_text(font.clone(), "", run_opts)?;
        let (metrics, line_height, stride) = line_box_metrics(empty.line_metrics(), options.line_spacing)?;
        let (mut lines, mut start) = (Vec::new(), 0);
        loop {
            let (end, sep) = next_text_break(text, start, true);
            let para = TextRun::from_text(font.clone(), &text[start..end], run_opts).map_err(|e| source_error(e, start))?;
            append_paragraph(&mut lines, &para, start, options, &font, fit)?;
            lines.last_mut().expect("one paragraph line").hard_break = sep.clone();
            if let Some(s) = sep { start = s.end; } else { break; }
        }
        let height = line_height + (lines.len() - 1) as f64 * stride;
        if !height.is_finite() { return Err(layout_metrics_err()); }
        Self { text: text.to_owned(), options, alignment_width: options.width, metrics, stride, height, lines }.positioned(options.origin)
    }

    pub fn text(&self) -> &str { &self.text }
    pub const fn options(&self) -> TextLayoutOptions { self.options }
    pub fn lines(&self) -> &[TextLayoutLine] { &self.lines }
    pub const fn line_metrics(&self) -> TextLineMetrics { self.metrics }
    pub const fn height(&self) -> f64 { self.height }

    pub(crate) fn mnemonic_underlines(&self, positions: &[usize], source: TextUnderlineSource, clip: VectorClipRect, flatten: FlattenOptions, color: ProfiledColor) -> Result<TextUnderlinePaint, ToolkitError> {
        self.mnemonic_underlines_styled(positions, source, &[], clip, flatten, color)
    }

    pub(crate) fn mnemonic_underlines_styled(&self, positions: &[usize], source: TextUnderlineSource, styles: &[TextUnderlineSpan], clip: VectorClipRect, flatten: FlattenOptions, color: ProfiledColor) -> Result<TextUnderlinePaint, ToolkitError> {
        let mut op = UnderlineOperation::new(&self.text, positions, source, styles, self.lines[0].run.font(), self.options.font_size, clip, flatten, color)?;
        for (li, line) in self.lines.iter().enumerate() {
            for (i, g) in line.run.glyphs().iter().enumerate() {
                op.cluster(li, g.byte_start..g.byte_end, line.glyph_source_range(i), line.ellipsis.as_ref(),
                    [g.baseline.x(), g.baseline.x() + g.advance], line.run.options().baseline.y(), || line.run.glyph_range_ink_bounds(i..i + 1))?;
            }
        }
        op.finish()
    }

    pub fn positioned(self, origin: PathPoint) -> Result<Self, ToolkitError> {
        let (w, a) = (self.alignment_width, self.options.alignment);
        self.position_lines(origin, w, a)
    }

    pub(crate) fn positioned_with_line_alignment(self, origin: PathPoint, width: f64, alignment: TextLineAlignment) -> Result<Self, ToolkitError> {
        if !width.is_finite() || width < 0.0 { return Err(layout_metrics_err()); }
        if self.lines.iter().any(|l| l.run.advance() > width) { return Err(line_too_wide_err()); }
        self.position_lines(origin, width, alignment)
    }

    fn position_lines(mut self, origin: PathPoint, width: f64, alignment: TextLineAlignment) -> Result<Self, ToolkitError> {
        let mut moved = Vec::with_capacity(self.lines.len());
        for (i, line) in self.lines.into_iter().enumerate() {
            let bl = PathPoint::new(origin.x() + (width - line.run.advance()) * alignment.fraction(), origin.y() + self.metrics.ascent + i as f64 * self.stride)?;
            moved.push(TextLayoutLine { run: line.run.reposition(bl)?, ..line });
        }
        self.lines = moved;
        self.options.origin = origin;
        self.options.alignment = alignment;
        self.alignment_width = width;
        Ok(self)
    }

    pub fn vector_fills(&self, flatten: FlattenOptions, color: ProfiledColor) -> Result<Vec<VectorFill>, ToolkitError> {
        let mut fills = Vec::new();
        for line in &self.lines { fills.extend(line.run.vector_fills(flatten, color)?); }
        Ok(fills)
    }

    pub fn line_cursor_positions(&self, line: usize, byte: usize) -> Result<TextLineCursorGeometry, ToolkitError> {
        TextClipLayout::Scalar(self).cursor_positions(line, byte)
    }
}

fn line_box_metrics(metrics: TextLineMetrics, line_spacing: f64) -> Result<(TextLineMetrics, f64, f64), ToolkitError> {
    let lh = metrics.ascent - metrics.descent;
    let stride = lh + metrics.line_gap.max(0.0) + line_spacing;
    if !metrics.ascent.is_finite() || !metrics.descent.is_finite() || !metrics.line_gap.is_finite() || !lh.is_finite() || lh < 0.0 || !stride.is_finite() {
        return Err(layout_metrics_err());
    }
    Ok((metrics, lh, stride))
}

pub(crate) fn source_error(error: TextRunError, origin: usize) -> TextRunError {
    if let Some(off) = error.downcast_source::<crate::text_run::TextRunByteOffset>().copied() {
        return crate::text_run::text_run_offset_error(origin + off.byte_offset, off.character, off.missing);
    }
    error
}

fn cluster_original(ellipsis: Option<&TextLineEllipsis>, origin: usize, display: Range<usize>) -> Option<Range<usize>> {
    if let Some(e) = ellipsis {
        let seg = e.segments.iter().find(|s| s.display.start <= display.start && s.display.end >= display.end)?;
        let src = seg.source.as_ref()?;
        Some(src.start + display.start - seg.display.start..src.start + display.end - seg.display.start)
    } else {
        Some(origin + display.start..origin + display.end)
    }
}

struct UnderlineCluster { matching: Range<usize>, display: Range<usize>, source: Range<usize> }

struct PendingUnderlineRun {
    line: usize, baseline_y: f64, interval: [f64; 2], ink: Option<PathBounds>, last_source: Range<usize>,
    color: ProfiledColor, source: TextUnderlineSource, metrics: TextUnderlineMetrics, clusters: Vec<UnderlineCluster>,
}

struct UnderlineOperation<'a> {
    font: &'a Font, font_size: f64, clip: VectorClipRect, flatten: FlattenOptions, color: ProfiledColor,
    styles: &'a [TextUnderlineSpan], order: Vec<usize>, fills: Vec<VectorFill>,
    font_metrics: Option<TextUnderlineMetrics>, metrics_seen: bool, metrics_uniform: bool,
    pending: Option<PendingUnderlineRun>, report: TextUnderlineReport,
}

impl<'a> UnderlineOperation<'a> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        text: &str, positions: &[usize], source: TextUnderlineSource, styles: &'a [TextUnderlineSpan],
        font: &'a Font, font_size: f64, clip: VectorClipRect, flatten: FlattenOptions, color: ProfiledColor,
    ) -> Result<Self, ToolkitError> {
        let mut end = 0;
        for s in styles {
            if s.bytes.start < end || s.bytes.start >= s.bytes.end || s.bytes.end > text.len()
                || !text.is_char_boundary(s.bytes.start) || !text.is_char_boundary(s.bytes.end)
            {
                return Err(ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("text layout: invalid underline span (source={:?})", s.bytes.clone())));
            }
            end = s.bytes.end;
        }
        flatten.validate()?;
        let bounds: Vec<usize> = text.char_indices().map(|(b, _)| b).chain(std::iter::once(text.len())).collect();
        let (mut marks, mut order) = (Vec::with_capacity(positions.len()), Vec::with_capacity(positions.len()));
        for (i, &sc) in positions.iter().enumerate() {
            if sc >= bounds.len() - 1 {
                return Err(ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("text layout: invalid underline mark (scalar_index={sc:?})")));
            }
            marks.push(TextUnderlineMark {
                scalar_index: sc, source: bounds[sc]..bounds[sc + 1], line: None, display_cluster: None,
                source_cluster: None, fills: 0..0, kind: TextUnderlineMarkKind::NotDisplayed, underline_source: None, metrics: None,
            });
            order.push(i);
        }
        order.sort_unstable_by_key(|&i| marks[i].source.start);
        Ok(Self {
            font, font_size, clip, flatten, color, styles, order, fills: Vec::new(), font_metrics: None,
            metrics_seen: false, metrics_uniform: true, pending: None,
            report: TextUnderlineReport { source, metrics: None, clip, marks },
        })
    }

    fn matching(&self, source: &Range<usize>) -> Range<usize> {
        let first = self.order.partition_point(|&i| self.report.marks[i].source.end <= source.start);
        let end = self.order.partition_point(|&i| self.report.marks[i].source.start < source.end);
        first..end
    }

    #[allow(clippy::too_many_arguments)]
    fn record(&mut self, matching: Range<usize>, line: usize, display: &Range<usize>, source: Option<&Range<usize>>, fills: Range<usize>, kind: TextUnderlineMarkKind, resolved: Option<(TextUnderlineSource, TextUnderlineMetrics)>) {
        if let Some((_, m)) = resolved {
            if self.metrics_seen && self.report.metrics != Some(m) { self.metrics_uniform = false; }
            if !self.metrics_seen { self.report.metrics = Some(m); }
            self.metrics_seen = true;
        }
        for &i in &self.order[matching] {
            let mark = &mut self.report.marks[i];
            mark.line = Some(line);
            mark.display_cluster = Some(display.clone());
            mark.source_cluster = source.cloned();
            mark.fills = fills.clone();
            mark.kind = kind;
            mark.underline_source = resolved.map(|v| v.0);
            mark.metrics = resolved.map(|v| v.1);
        }
    }

    fn style(&self, source: &Range<usize>) -> Result<(TextUnderlineSource, ProfiledColor), ToolkitError> {
        let idx = self.styles.partition_point(|s| s.bytes.end <= source.start);
        if let Some(s) = self.styles.get(idx).filter(|s| s.bytes.start < source.end) {
            if s.bytes.start > source.start || s.bytes.end < source.end {
                return Err(ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("text layout: invalid underline span (source={:?})", source.clone())));
            }
            return Ok((s.source, s.color));
        }
        Ok((self.report.source, self.color))
    }

    fn metrics(&mut self, source: TextUnderlineSource) -> Result<TextUnderlineMetrics, ToolkitError> {
        if let TextUnderlineSource::Explicit(m) = source { return Ok(m); }
        if let Some(m) = self.font_metrics { return Ok(m); }
        let raw = self.font.underline_metrics()?.ok_or_else(|| ToolkitError::new(ErrorDomain::Text, ErrorKind::Unavailable, "text layout: underline metrics unavailable"))?;
        let scale = self.font_size / f64::from(self.font.units_per_em());
        let m = TextUnderlineMetrics::new(-f64::from(raw.position) * scale, f64::from(raw.thickness) * scale)?;
        self.font_metrics = Some(m);
        Ok(m)
    }

    #[allow(clippy::too_many_arguments)]
    fn cluster(&mut self, line: usize, display: Range<usize>, source: Option<Range<usize>>, ellipsis: Option<&TextLineEllipsis>, interval: [f64; 2], baseline_y: f64, ink: impl FnOnce() -> Result<Option<PathBounds>, TextRunError>) -> Result<(), ToolkitError> {
        let Some(source) = source else {
            self.flush_underline()?;
            if let Some(e) = ellipsis {
                for seg in &e.segments {
                    let Some(orig) = &seg.source else { continue };
                    let (s, e) = (display.start.max(seg.display.start), display.end.min(seg.display.end));
                    if s < e {
                        let r = orig.start + s - seg.display.start..orig.start + e - seg.display.start;
                        self.record(self.matching(&r), line, &display, None, 0..0, TextUnderlineMarkKind::MixedCluster, None);
                    }
                }
            }
            return Ok(());
        };
        let matching = self.matching(&source);
        if matching.is_empty() { return self.flush_underline(); }
        if interval.iter().any(|v| !v.is_finite()) || !baseline_y.is_finite() { return Err(layout_metrics_err()); }
        let (policy, color) = self.style(&source)?;
        if self.clip.is_empty() {
            self.flush_underline()?;
            self.record(matching, line, &display, Some(&source), 0..0, TextUnderlineMarkKind::Clipped, None);
            return Ok(());
        }
        let ink = if matches!(policy, TextUnderlineSource::Explicit(_)) { None } else { ink()? };
        if interval[0] == interval[1] && ink.is_none() {
            self.flush_underline()?;
            self.record(matching, line, &display, Some(&source), 0..0, TextUnderlineMarkKind::ZeroAdvance, None);
            return Ok(());
        }
        let metrics = self.metrics(policy)?;
        let join = self.pending.as_ref().is_some_and(|p| {
            p.line == line && p.baseline_y == baseline_y && p.color == color && p.source == policy && p.metrics == metrics
                && (p.last_source.end == source.start || p.last_source.start == source.end)
        });
        if !join {
            self.flush_underline()?;
            self.pending = Some(PendingUnderlineRun {
                line, baseline_y, interval: [interval[0].min(interval[1]), interval[0].max(interval[1])],
                ink: None, last_source: source.clone(), color, source: policy, metrics, clusters: Vec::new(),
            });
        }
        let p = self.pending.as_mut().expect("underline run admitted");
        p.interval[0] = p.interval[0].min(interval[0]).min(interval[1]);
        p.interval[1] = p.interval[1].max(interval[0]).max(interval[1]);
        if let Some(ink) = ink { p.ink = Some(p.ink.map_or(ink, |c| c.union(ink))); }
        p.last_source = source.clone();
        p.clusters.push(UnderlineCluster { matching, display, source });
        Ok(())
    }

    fn flush_underline(&mut self) -> Result<(), ToolkitError> {
        let Some(p) = self.pending.take() else { return Ok(()) };
        let (mut left, mut width) = (p.interval[0], p.interval[1] - p.interval[0]);
        if let Some(ink) = p.ink {
            left = left.min(ink.minimum().x());
            width = width.max(ink.maximum().x() - ink.minimum().x());
        }
        let top = if p.source == TextUnderlineSource::FontLow {
            p.ink.map_or(p.baseline_y, |i| i.maximum().y()) + p.metrics.thickness
        } else { p.baseline_y + p.metrics.top_offset };
        let metrics = TextUnderlineMetrics::new(top - p.baseline_y, p.metrics.thickness)?;
        let first = self.fills.len();
        let (fills, kind) = if width == 0.0 {
            (0..0, TextUnderlineMarkKind::ZeroAdvance)
        } else if matches!(p.source, TextUnderlineSource::ToolkitError | TextUnderlineSource::FontErrorLine) {
            self.error_ribbon([left, left + width], top, metrics.thickness, p.color)?
        } else {
            if matches!(p.source, TextUnderlineSource::FontDouble | TextUnderlineSource::FontDoubleLine) {
                self.rectangle([left, left + width], top + metrics.thickness * crate::text_attributes::DOUBLE_UNDERLINE_SEPARATION, metrics.thickness, p.color)?;
            }
            self.rectangle([left, left + width], top, metrics.thickness, p.color)?;
            if self.fills.len() == first { (0..0, TextUnderlineMarkKind::Clipped) } else { (first..self.fills.len(), TextUnderlineMarkKind::Rendered) }
        };
        for cl in p.clusters {
            self.record(cl.matching, p.line, &cl.display, Some(&cl.source), fills.clone(), kind, Some((p.source, metrics)));
        }
        Ok(())
    }

    fn error_ribbon(&mut self, interval: [f64; 2], top: f64, thickness: f64, color: ProfiledColor) -> Result<(Range<usize>, TextUnderlineMarkKind), ToolkitError> {
        let fill = crate::text_attributes::error_underline_fill(
            interval[0], top, interval[1] - interval[0], thickness * crate::text_attributes::ERROR_UNDERLINE_THICKNESS_MULTIPLIER, color, self.flatten,
        ).map_err(|e| ToolkitError::message(ErrorDomain::Text, ErrorKind::Io, format!("text layout: decoration: {e:?}")))?;
        let b = self.clip.bounds();
        let clip = PathBounds::from_corners(PathPoint::new(b[0], b[1])?, PathPoint::new(b[2], b[3])?).ok_or_else(underline_metrics_err)?;
        let path = fill.path.clipped_fill(clip)?;
        if path.bounds().is_none() { return Ok((0..0, TextUnderlineMarkKind::Clipped)); }
        Ok(self.push_fill(path, color, fill.rule))
    }

    fn rectangle(&mut self, interval: [f64; 2], top: f64, thickness: f64, color: ProfiledColor) -> Result<(Range<usize>, TextUnderlineMarkKind), ToolkitError> {
        let bottom = top + thickness;
        if !top.is_finite() || !bottom.is_finite() || interval.iter().any(|v| !v.is_finite()) { return Err(underline_metrics_err()); }
        let c = self.clip.bounds();
        let (l, r, t, b) = (interval[0].min(interval[1]).max(c[0]), interval[0].max(interval[1]).min(c[2]), top.max(c[1]), bottom.min(c[3]));
        if l >= r || t >= b { return Ok((0..0, TextUnderlineMarkKind::Clipped)); }
        let mut builder = PathBuilder::new();
        for cmd in [
            PathCommand::Move(PathPoint::new(l, t)?), PathCommand::Line(PathPoint::new(r, t)?),
            PathCommand::Line(PathPoint::new(r, b)?), PathCommand::Line(PathPoint::new(l, b)?), PathCommand::Close,
        ] { builder.push(cmd)?; }
        Ok(self.push_fill(builder.snapshot().flatten(self.flatten)?, color, PathFillRule::NonZero))
    }

    fn push_fill(&mut self, path: crate::vector_path::FlattenedPath, color: ProfiledColor, rule: PathFillRule) -> (Range<usize>, TextUnderlineMarkKind) {
        self.fills.push(VectorFill { path: Arc::new(path), color, rule });
        let last = self.fills.len();
        (last - 1..last, TextUnderlineMarkKind::Rendered)
    }

    fn finish(mut self) -> Result<TextUnderlinePaint, ToolkitError> {
        self.flush_underline()?;
        if !self.metrics_uniform { self.report.metrics = None; }
        Ok(TextUnderlinePaint { fills: self.fills, report: self.report })
    }
}

fn append_paragraph(lines: &mut Vec<TextLayoutLine>, paragraph: &TextRun, origin: usize, options: TextLayoutOptions, font: &Arc<Font>, fit: LayoutFit) -> Result<(), ToolkitError> {
    let glyphs = paragraph.glyphs();
    let (mut start, initial_lines) = (0, lines.len());
    loop {
        let (mut end, mut next, mut width, mut ws_start, mut last_break) = (glyphs.len(), glyphs.len(), 0.0, None, None);
        let final_slot = fit.ellipsis.and_then(|e| e.maximum_lines_per_paragraph).is_some_and(|m| lines.len() - initial_lines + 1 == m);
        if options.wrap != TextWrapMode::None && !final_slot {
            for i in start..glyphs.len() {
                let g = glyphs[i];
                width += (if i == start { 0.0 } else { g.kerning_before }) + g.advance;
                if !width.is_finite() { return Err(layout_metrics_err()); }
                if g.character.is_whitespace() {
                    last_break = Some((*ws_start.get_or_insert(i), i + 1));
                } else { ws_start = None; }
                if width <= options.width { continue; }
                if options.wrap != TextWrapMode::Character {
                    if let Some((de, ce)) = last_break.filter(|(de, _)| *de > start) {
                        end = de; next = ce;
                        while next < glyphs.len() && glyphs[next].character.is_whitespace() { next += 1; }
                        break;
                    }
                    if options.wrap == TextWrapMode::Word { continue; }
                }
                end = if i == start { i + 1 } else { i };
                next = end;
                break;
            }
        }
        let at = |i: usize| glyphs.get(i).map_or(paragraph.text().len(), |g| g.byte_start);
        let (bs, be, bn) = (at(start), at(end), at(next));
        let payload_fits = bn != be && paragraph.slice_for_layout(bs..be)?.advance() <= options.width;
        let mut run = paragraph.slice_for_layout(bs..bn)?;
        if next < glyphs.len() { run = run.collapse_final_space_for_layout()?; }
        if !run.advance().is_finite() || run.advance() < 0.0 { return Err(layout_metrics_err()); }
        let provenance = if run.advance() > options.width && !payload_fits {
            if let Some(e) = fit.ellipsis {
                let (collapsed, prov) = scalar_ellipsis(font, &paragraph.text()[bs..bn], origin + bs, run.advance(), options, e.mode, fit.retain_overflow)?;
                run = collapsed;
                Some(prov)
            } else if fit.retain_overflow { None } else { return Err(line_too_wide_err()); }
        } else { None };
        lines.push(TextLayoutLine { run, source: origin + bs..origin + bn, hard_break: None, ellipsis: provenance });
        if next == glyphs.len() { break; }
        start = next;
    }
    Ok(())
}

fn ellipsis_candidate(text: &str, origin: usize, boundaries: &[usize], mode: TextEllipsizeMode, retained: usize) -> Result<(String, TextLineEllipsis), ToolkitError> {
    let units = boundaries.len() - 1;
    let (prefix, suffix) = match mode {
        TextEllipsizeMode::Start => (0, retained),
        TextEllipsizeMode::Middle => (retained.div_ceil(2), retained / 2),
        TextEllipsizeMode::End => (retained, 0),
        TextEllipsizeMode::None => return Err(layout_metrics_err()),
    };
    let (left, right) = (boundaries[prefix], boundaries[units - suffix]);
    let mut display = String::with_capacity(left + ELLIPSIS_MARKER.len() + text.len() - right);
    let mut segments = Vec::new();
    display.push_str(&text[..left]);
    if left != 0 { segments.push(TextEllipsisSegment { display: 0..left, source: Some(origin..origin + left) }); }
    display.push_str(ELLIPSIS_MARKER);
    segments.push(TextEllipsisSegment { display: left..display.len(), source: None });
    if right != text.len() {
        let s = display.len();
        display.push_str(&text[right..]);
        segments.push(TextEllipsisSegment { display: s..display.len(), source: Some(origin + right..origin + text.len()) });
    }
    Ok((display, TextLineEllipsis { mode, original: origin..origin + text.len(), omitted: origin + left..origin + right, segments, marker_overflow: false, measured_candidates: 0, search_limited: false }))
}

fn scalar_ellipsis(font: &Arc<Font>, text: &str, origin: usize, original_width: f64, options: TextLayoutOptions, mode: TextEllipsizeMode, retain_marker: bool) -> Result<(TextRun, TextLineEllipsis), ToolkitError> {
    let boundaries: Vec<usize> = text.char_indices().map(|(b, _)| b).chain(std::iter::once(text.len())).collect();
    let run_opts = TextRunOptions { baseline: PathPoint::new(0.0, 0.0)?, font_size: options.font_size, missing_glyphs: options.missing_glyphs, kerning: options.kerning };
    let cand = EllipsisCandidate { text, origin, boundaries: &boundaries, mode, original_width, available: options.width, retain_marker };
    cand.search(|display, prov| {
        let run = TextRun::from_text(font.clone(), display, run_opts)
            .map_err(|e| ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("text layout: ellipsis run (error={e:?}, provenance={:?})", prov.clone())))?;
        let w = run.advance();
        if !w.is_finite() || w < 0.0 { return Err(layout_metrics_err()); }
        Ok((run, w))
    })
}

struct EllipsisCandidate<'a> { text: &'a str, origin: usize, boundaries: &'a [usize], mode: TextEllipsizeMode, original_width: f64, available: f64, retain_marker: bool }

impl EllipsisCandidate<'_> {
    fn search<T>(&self, mut measure: impl FnMut(&str, &TextLineEllipsis) -> Result<(T, f64), ToolkitError>) -> Result<(T, TextLineEllipsis), ToolkitError> {
        let mut search = EllipsisSearch { lower: 0, upper: self.boundaries.len() - 1, proposed: 0, started: false, marker_width: 0.0, original_width: self.original_width, refinements: 0, limited: false };
        let (mut best, mut measured) = (None, 0);
        while let Some(retained) = search.next() {
            let (display, mut prov) = ellipsis_candidate(self.text, self.origin, self.boundaries, self.mode, retained)?;
            let (value, width) = measure(&display, &prov)?;
            measured += 1;
            if retained == 0 && width > self.available {
                if self.retain_marker { prov.marker_overflow = true; prov.measured_candidates = measured; return Ok((value, prov)); }
                return Err(line_too_wide_err());
            }
            if width <= self.available { best = Some((value, prov)); }
            search.observe(retained, width, self.available);
        }
        let (value, mut prov) = best.ok_or_else(line_too_wide_err)?;
        prov.measured_candidates = measured;
        prov.search_limited = search.limited;
        Ok((value, prov))
    }
}

struct EllipsisSearch { lower: usize, upper: usize, proposed: usize, started: bool, marker_width: f64, original_width: f64, refinements: usize, limited: bool }

impl EllipsisSearch {
    fn next(&mut self) -> Option<usize> {
        if !self.started { self.started = true; return Some(0); }
        if self.upper <= self.lower + 1 { return None; }
        if self.refinements == MAX_ELLIPSIS_REFINEMENTS { self.limited = true; return None; }
        self.refinements += 1;
        Some(self.proposed.clamp(self.lower + 1, self.upper - 1))
    }

    fn observe(&mut self, retained: usize, width: f64, available: f64) {
        if retained == 0 { self.marker_width = width; }
        else if width <= available { self.lower = retained; }
        else { self.upper = retained; }
        let extra = width - self.marker_width;
        self.proposed = if retained == 0 && self.original_width > 0.0 {
            (self.upper as f64 * (available - self.marker_width).max(0.0) / self.original_width).floor() as usize
        } else if extra > 0.0 {
            (retained as f64 * (available - self.marker_width).max(0.0) / extra).floor() as usize
        } else {
            self.lower + (self.upper - self.lower) / 2
        };
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ShapedTextWrapMode { #[default] None, Cluster, Word, WordCluster }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapedTextLayoutOptions {
    pub origin: PathPoint,
    pub width: f64,
    pub font_size: f64,
    pub direction: TextShapeDirection,
    pub missing_glyphs: MissingGlyphPolicy,
    pub wrap: ShapedTextWrapMode,
    pub alignment: TextLineAlignment,
    pub line_spacing: f64,
}

impl ShapedTextLayoutOptions {
    pub const fn new(origin: PathPoint, width: f64, font_size: f64, direction: TextShapeDirection) -> Self {
        Self {
            origin, width, font_size, direction, missing_glyphs: MissingGlyphPolicy::Reject,
            wrap: ShapedTextWrapMode::None, alignment: TextLineAlignment::Start, line_spacing: 0.0,
        }
    }
}

pub struct ShapedTextLayoutLine {
    run: ShapedTextRun,
    source: Range<usize>,
    hard_break: Option<Range<usize>>,
    pen_span: [f64; 2],
    ellipsis: Option<TextLineEllipsis>,
}

impl ShapedTextLayoutLine {
    pub fn run(&self) -> &ShapedTextRun { &self.run }
    pub(crate) fn source_range(&self) -> Range<usize> { self.source.clone() }
    pub const fn pen_span(&self) -> [f64; 2] { self.pen_span }
    pub fn width(&self) -> f64 { self.pen_span[1] - self.pen_span[0] }
    pub fn ellipsis(&self) -> Option<&TextLineEllipsis> { self.ellipsis.as_ref() }
    pub(crate) fn glyph_source_range(&self, index: usize) -> Option<Range<usize>> {
        let g = self.run.glyphs().get(index)?;
        cluster_original(self.ellipsis.as_ref(), self.source.start, g.source.byte_cluster..g.byte_end)
    }
}

struct ShapedFlow {
    fit: LayoutFit, indent: f64, paragraph_above: f64, paragraph_below: f64,
    tabs: Option<TextTabStops>, logical_advance_width: bool,
}

impl ShapedFlow {
    fn new(fit: LayoutFit) -> Self {
        Self { fit, indent: 0.0, paragraph_above: 0.0, paragraph_below: 0.0, tabs: None, logical_advance_width: false }
    }
}

fn line_indent(indent: f64, first_line: bool) -> f64 {
    if indent >= 0.0 { if first_line { indent } else { 0.0 } }
    else if !first_line { -indent } else { 0.0 }
}

pub struct ShapedTextLayout {
    text: String,
    options: ShapedTextLayoutOptions,
    alignment_width: f64,
    retain_width_overflow: bool,
    logical_advance_width: bool,
    configuration: TextShapingConfig,
    metrics: TextLineMetrics,
    stride: f64,
    height: f64,
    lines: Vec<ShapedTextLayoutLine>,
    indent: f64,
    paragraph_spacing: f64,
    paragraph_above: f64,
}

impl ShapedTextLayout {
    fn validate_input(o: ShapedTextLayoutOptions) -> Result<(), ToolkitError> {
        if !o.width.is_finite() || o.width < 0.0 || !o.line_spacing.is_finite() || o.line_spacing < 0.0 {
            return Err(layout_metrics_err());
        }
        Ok(())
    }

    pub fn from_text(font: Arc<Font>, text: &str, options: ShapedTextLayoutOptions, configuration: &TextShapingConfig) -> Result<Self, ToolkitError> {
        Self::build(font, text, options, configuration, ShapedFlow::new(LayoutFit::STRICT))
    }

    pub(crate) fn from_text_clipped(font: Arc<Font>, text: &str, options: ShapedTextLayoutOptions, configuration: &TextShapingConfig) -> Result<Self, ToolkitError> {
        Self::build(font, text, options, configuration, ShapedFlow::new(LayoutFit::CLIPPED))
    }

    pub(crate) fn from_text_tabbed_clipped(
        font: Arc<Font>, text: &str, options: ShapedTextLayoutOptions, configuration: &TextShapingConfig,
        array: Option<&crate::text_attributes::TextTabArray>,
    ) -> Result<Self, ToolkitError> {
        if options.wrap != ShapedTextWrapMode::None { return Err(layout_metrics_err()); }
        Self::validate_input(options)?;
        let mut flow = ShapedFlow::new(LayoutFit::CLIPPED);
        flow.tabs = Some(TextTabStops::from_array(array, measure_default_tab_interval(&font, options, configuration)?)?);
        Self::build(font, text, options, configuration, flow)
    }

    pub(crate) fn from_text_ellipsized(font: Arc<Font>, text: &str, options: ShapedTextLayoutOptions, configuration: &TextShapingConfig, ellipsis: TextEllipsisOptions) -> Result<Self, ToolkitError> {
        ellipsis.validate(options.width, false)?;
        Self::build(font, text, options, configuration, ShapedFlow::new(ellipsis.fit(false)))
    }

    pub(crate) fn from_text_ellipsized_clipped(font: Arc<Font>, text: &str, options: ShapedTextLayoutOptions, configuration: &TextShapingConfig, ellipsis: TextEllipsisOptions) -> Result<Self, ToolkitError> {
        ellipsis.validate(options.width, true)?;
        Self::build(font, text, options, configuration, ShapedFlow::new(ellipsis.fit(true)))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn from_text_with_paragraph_advance_metrics(
        font: Arc<Font>, text: &str, options: ShapedTextLayoutOptions, configuration: &TextShapingConfig,
        indent: f64, paragraph_above: f64, paragraph_below: f64, tabs: Option<&crate::text_attributes::TextTabArray>,
    ) -> Result<Self, ToolkitError> {
        Self::validate_input(options)?;
        let mut flow = ShapedFlow::new(LayoutFit::CLIPPED);
        flow.indent = indent;
        flow.paragraph_above = paragraph_above;
        flow.paragraph_below = paragraph_below;
        flow.logical_advance_width = true;
        if text.contains('\t') {
            flow.tabs = Some(TextTabStops::from_array(tabs, measure_default_tab_interval(&font, options, configuration)?)?);
        }
        Self::build(font, text, options, configuration, flow)
    }

    fn build(font: Arc<Font>, text: &str, options: ShapedTextLayoutOptions, configuration: &TextShapingConfig, flow: ShapedFlow) -> Result<Self, ToolkitError> {
        let ShapedFlow { fit, indent, paragraph_above, paragraph_below, tabs, logical_advance_width } = flow;
        if !indent.is_finite() || !paragraph_above.is_finite() || !paragraph_below.is_finite() || paragraph_above < 0.0 || paragraph_below < 0.0 {
            return Err(layout_metrics_err());
        }
        let paragraph_spacing = paragraph_above + paragraph_below;
        Self::validate_input(options)?;
        let configuration = copy_shaping_configuration(configuration, text, 0..text.len())?;
        let zero = PathPoint::new(0.0, 0.0)?;
        let empty = TextRun::from_text(font.clone(), "", TextRunOptions {
            baseline: zero, font_size: options.font_size, missing_glyphs: options.missing_glyphs, kerning: TextKerningPolicy::Disabled,
        })?;
        let (metrics, line_height, stride) = line_box_metrics(empty.line_metrics().hinted(configuration.raster), options.line_spacing)?;
        let (mut paragraphs, mut start) = (Vec::new(), 0);
        loop {
            let (end, sep) = next_text_break(text, start, true);
            let next = sep.as_ref().map(|s| s.end);
            paragraphs.push((start..end, sep));
            if let Some(n) = next { start = n; } else { break; }
        }
        const PARALLEL_THRESHOLD: usize = 16;
        let mut lines = Vec::new();
        let workers = crate::concurrency::cpu_pool_workers();
        if paragraphs.len() >= PARALLEL_THRESHOLD && workers > 1 {
            let (shared_text, shared_cfg, shared_tabs): (Arc<str>, _, _) = (Arc::from(text), Arc::new(configuration.clone()), Arc::new(tabs));
            let chunk_count = workers.min(paragraphs.len());
            let chunk_size = paragraphs.len().div_ceil(chunk_count);
            let slots: Arc<std::sync::Mutex<Vec<Option<Result<Vec<ShapedTextLayoutLine>, ToolkitError>>>>> =
                Arc::new(std::sync::Mutex::new((0..chunk_count).map(|_| None).collect()));
            let mut jobs: Vec<Box<dyn FnOnce() + Send>> = Vec::with_capacity(chunk_count);
            for (slot_idx, chunk) in paragraphs.chunks(chunk_size).enumerate() {
                let (batch, font, shared_text, shared_cfg, shared_tabs, slots) =
                    (chunk.to_vec(), font.clone(), shared_text.clone(), shared_cfg.clone(), shared_tabs.clone(), slots.clone());
                jobs.push(Box::new(move || {
                    let mut op = ShapedLayoutOperation {
                        font: &font, text: &shared_text, options, logical_advance_width, tab_indent: 0.0,
                        configuration: &shared_cfg, zero, tabs: shared_tabs.as_ref().as_ref(), fit, indent,
                    };
                    let mut local = Vec::with_capacity(batch.len());
                    let mut outcome = Ok(());
                    for (range, sep) in batch {
                        if let Err(err) = op.append_paragraph(&mut local, range) { outcome = Err(err); break; }
                        if let Some(last) = local.last_mut() { last.hard_break = sep; }
                    }
                    slots.lock().unwrap_or_else(|e| e.into_inner())[slot_idx] = Some(outcome.map(|()| local));
                }));
            }
            let _ = crate::concurrency::run_cpu_parallel(jobs);
            for slot in slots.lock().unwrap_or_else(|e| e.into_inner()).iter_mut() {
                if let Some(res) = slot.take() { lines.extend(res?); }
            }
        } else {
            let mut op = ShapedLayoutOperation {
                font: &font, text, options, logical_advance_width, tab_indent: 0.0,
                configuration: &configuration, zero, tabs: tabs.as_ref(), fit, indent,
            };
            for (range, sep) in paragraphs {
                op.append_paragraph(&mut lines, range)?;
                lines.last_mut().expect("one shaped paragraph line").hard_break = sep;
            }
        }
        let para_gaps = lines.iter().filter(|l| l.hard_break.is_some()).count();
        let height = line_height + (lines.len() - 1) as f64 * stride + (para_gaps + 1) as f64 * paragraph_spacing;
        if !height.is_finite() { return Err(layout_metrics_err()); }
        Self {
            text: text.to_owned(), options, alignment_width: options.width, retain_width_overflow: fit.retain_overflow,
            logical_advance_width, configuration, metrics, stride, height, lines, indent, paragraph_spacing, paragraph_above,
        }.positioned(options.origin)
    }

    pub fn text(&self) -> &str { &self.text }
    pub const fn options(&self) -> ShapedTextLayoutOptions { self.options }
    pub(crate) fn shaping_configuration(&self) -> &TextShapingConfig { &self.configuration }
    pub fn lines(&self) -> &[ShapedTextLayoutLine] { &self.lines }
    pub(crate) const fn line_metrics(&self) -> TextLineMetrics { self.metrics }
    pub const fn baseline_stride(&self) -> f64 { self.stride }
    pub const fn height(&self) -> f64 { self.height }

    pub(crate) fn single_line_run_mut(&mut self) -> Result<&mut ShapedTextRun, ToolkitError> {
        if self.lines.len() != 1 { return Err(layout_metrics_err()); }
        Ok(&mut self.lines[0].run)
    }

    pub(crate) fn refresh_justified_span(&mut self) -> Result<f64, ToolkitError> {
        if self.lines.len() != 1 { return Err(layout_metrics_err()); }
        self.lines[0].pen_span = shaped_pen_span(&self.lines[0].run)?;
        Ok(self.lines[0].width())
    }

    pub(crate) fn justified(mut self) -> Result<Self, ToolkitError> {
        let last = self.lines.len().saturating_sub(1);
        let mut para_line = 0;
        for (i, line) in self.lines.iter_mut().enumerate() {
            let available = (self.alignment_width - line_indent(self.indent, para_line == 0)).max(0.0);
            if (i != last && line.hard_break.is_none()) || line.ellipsis.is_some() {
                let text = line.run.text().to_owned();
                let rem = available - shaped_flow_width(&line.run, line.pen_span, self.logical_advance_width);
                crate::text_run::justify_shaped_line(&text, &mut [crate::text_run::TextLineItem::Glyphs { run: &mut line.run, source_byte: 0 }], rem)?;
                line.pen_span = shaped_pen_span(&line.run)?;
            }
            para_line = if line.hard_break.is_some() { 0 } else { para_line + 1 };
        }
        let origin = self.options.origin;
        self.positioned(origin)
    }

    pub(crate) fn mnemonic_underlines(&self, positions: &[usize], source: TextUnderlineSource, clip: VectorClipRect, flatten: FlattenOptions, color: ProfiledColor) -> Result<TextUnderlinePaint, ToolkitError> {
        self.mnemonic_underlines_styled(positions, source, &[], clip, flatten, color)
    }

    pub(crate) fn mnemonic_underlines_styled(&self, positions: &[usize], source: TextUnderlineSource, styles: &[TextUnderlineSpan], clip: VectorClipRect, flatten: FlattenOptions, color: ProfiledColor) -> Result<TextUnderlinePaint, ToolkitError> {
        let mut op = UnderlineOperation::new(&self.text, positions, source, styles, self.lines[0].run.font(), self.options.font_size, clip, flatten, color)?;
        for (li, line) in self.lines.iter().enumerate() {
            let glyphs = line.run.glyphs();
            let (mut i, mut pen) = (0, 0.0f64);
            while i < glyphs.len() {
                let first = i;
                let start = glyphs[first].source.byte_cluster;
                let (mut min_p, mut max_p) = (pen, pen);
                while i < glyphs.len() && glyphs[i].source.byte_cluster == start {
                    pen += line.run.glyph_advance(i).ok_or_else(layout_metrics_err)?[0];
                    if !pen.is_finite() { return Err(layout_metrics_err()); }
                    min_p = min_p.min(pen);
                    max_p = max_p.max(pen);
                    i += 1;
                }
                let bl = line.run.options().baseline;
                op.cluster(li, start..glyphs[first].byte_end, line.glyph_source_range(first), line.ellipsis.as_ref(),
                    [bl.x() + min_p, bl.x() + max_p], bl.y(), || line.run.glyph_range_ink_bounds(first..i))?;
            }
        }
        op.finish()
    }

    pub fn positioned(self, origin: PathPoint) -> Result<Self, ToolkitError> {
        let (w, a) = (self.alignment_width, self.options.alignment);
        self.position_lines(origin, w, a)
    }

    pub(crate) fn positioned_with_line_alignment(self, origin: PathPoint, width: f64, alignment: TextLineAlignment) -> Result<Self, ToolkitError> {
        if !width.is_finite() || width < 0.0 { return Err(layout_metrics_err()); }
        if !self.retain_width_overflow && self.lines.iter().any(|l| shaped_flow_width(&l.run, l.pen_span, self.logical_advance_width) > width) {
            return Err(line_too_wide_err());
        }
        self.position_lines(origin, width, alignment)
    }

    fn position_lines(mut self, origin: PathPoint, width: f64, alignment: TextLineAlignment) -> Result<Self, ToolkitError> {
        let mut moved = Vec::with_capacity(self.lines.len());
        let (mut para_line, mut para_offset) = (0, 0.0);
        for (i, line) in self.lines.into_iter().enumerate() {
            let indent = line_indent(self.indent, para_line == 0);
            let available = (width - indent).max(0.0);
            let flow_w = shaped_flow_width(&line.run, line.pen_span, self.logical_advance_width);
            if flow_w > available && !self.retain_width_overflow { return Err(line_too_wide_err()); }
            let leading = if self.options.direction == TextShapeDirection::RightToLeft { 0.0 } else { indent };
            let x = origin.x() + leading + (available - flow_w) * alignment.fraction() - if self.logical_advance_width { 0.0 } else { line.pen_span[0] };
            let y = origin.y() + self.paragraph_above + self.metrics.ascent + i as f64 * self.stride + para_offset;
            if line.hard_break.is_some() { para_line = 0; para_offset += self.paragraph_spacing; } else { para_line += 1; }
            moved.push(ShapedTextLayoutLine { run: line.run.reposition(PathPoint::new(x, y)?)?, ..line });
        }
        self.lines = moved;
        self.options.origin = origin;
        self.options.alignment = alignment;
        self.alignment_width = width;
        Ok(self)
    }

    pub fn vector_fills(&self, flatten: FlattenOptions, color: ProfiledColor) -> Result<Vec<VectorFill>, ToolkitError> {
        let mut fills = Vec::new();
        for line in &self.lines { fills.extend(line.run.vector_fills(flatten, color)?); }
        Ok(fills)
    }

    pub fn line_cursor_positions(&self, line: usize, byte: usize) -> Result<TextLineCursorGeometry, ToolkitError> {
        TextClipLayout::Shaped(self).cursor_positions(line, byte)
    }

    pub(crate) fn get_source_clip_region(&self, ranges: &[Range<i32>]) -> Result<crate::gdk_window::GdkWindowRegion, ToolkitError> {
        TextClipLayout::Shaped(self).region(None, 0, 0, ranges, false)
    }
}

pub(crate) fn copy_shaping_configuration(configuration: &TextShapingConfig, text: &str, range: Range<usize>) -> Result<TextShapingConfig, ToolkitError> {
    let mut features = Vec::with_capacity(configuration.features.len());
    for f in &configuration.features {
        let bytes = match &f.bytes {
            Some(b) => {
                if b.start > b.end || b.end > text.len() || !text.is_char_boundary(b.start) || !text.is_char_boundary(b.end) {
                    return Err(ToolkitError::message(ErrorDomain::Text, ErrorKind::Io, "text run: shaping configuration: feature range is not an original document UTF8 range".to_owned()));
                }
                Some(b.start.clamp(range.start, range.end) - range.start..b.end.clamp(range.start, range.end) - range.start)
            }
            None => None,
        };
        features.push(TextShapeFeature { tag: f.tag, value: f.value, bytes });
    }
    Ok(TextShapingConfig { features, ..configuration.clone() })
}

#[derive(Clone, Copy)]
struct ShapedBoundary { byte: usize, unsafe_to_break: bool }

struct ShapedLayoutOperation<'a> {
    font: &'a Arc<Font>, text: &'a str, options: ShapedTextLayoutOptions, logical_advance_width: bool,
    tab_indent: f64, configuration: &'a TextShapingConfig, zero: PathPoint,
    tabs: Option<&'a TextTabStops>, fit: LayoutFit, indent: f64,
}

impl ShapedLayoutOperation<'_> {
    fn shape(&mut self, source: Range<usize>) -> Result<(ShapedTextRun, [f64; 2]), ToolkitError> {
        let text = &self.text[source.clone()];
        let tabbed = self.tabs.is_some() && text.contains('\t');
        let cfg = copy_shaping_configuration(self.configuration, self.text, source.clone())?;
        let opts = ShapedTextRunOptions { baseline: self.zero, font_size: self.options.font_size, direction: self.options.direction, missing_glyphs: self.options.missing_glyphs };
        let mut run = if tabbed {
            ShapedTextRun::from_text_with_tabs(self.font.clone(), text, opts, &cfg, self.tabs.ok_or_else(layout_metrics_err)?, self.tab_indent, !self.logical_advance_width)
        } else {
            ShapedTextRun::from_text(self.font.clone(), text, opts, &cfg)
        }.map_err(|e| source_error(e, source.start))?;
        if self.logical_advance_width && !tabbed { run.retain_item_letter_spacing(self.text, source.start)?; }
        let span = shaped_pen_span(&run)?;
        Ok((run, span))
    }

    fn collapse(&mut self, source: Range<usize>, original: &ShapedTextRun, mode: TextEllipsizeMode) -> Result<(ShapedTextRun, [f64; 2], TextLineEllipsis), ToolkitError> {
        let raw = &self.text[source.clone()];
        let boundaries: Vec<usize> = shaped_boundaries(original).into_iter()
            .filter(|b| b.byte == 0 || b.byte == raw.len() || !b.unsafe_to_break)
            .map(|b| b.byte).collect();
        let orig_span = shaped_pen_span(original)?;
        let cand = EllipsisCandidate {
            text: raw, origin: source.start, boundaries: &boundaries, mode,
            original_width: shaped_flow_width(original, orig_span, self.logical_advance_width),
            available: self.options.width, retain_marker: self.fit.retain_overflow,
        };
        let run_opts = ShapedTextRunOptions { baseline: self.zero, font_size: self.options.font_size, direction: self.options.direction, missing_glyphs: self.options.missing_glyphs };
        let ((run, span), prov) = cand.search(|display, prov| {
            let cfg = ellipsis_configuration(self.configuration, self.text, prov)?;
            let run = ShapedTextRun::from_text(self.font.clone(), display, run_opts, &cfg)
                .map_err(|e| ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("text layout: ellipsis run (error={e:?}, provenance={:?})", prov.clone())))?;
            let span = shaped_pen_span(&run)?;
            let w = shaped_flow_width(&run, span, self.logical_advance_width);
            Ok(((run, span), w))
        })?;
        Ok((run, span, prov))
    }

    fn append_paragraph(&mut self, lines: &mut Vec<ShapedTextLayoutLine>, paragraph: Range<usize>) -> Result<(), ToolkitError> {
        let word_breaks = matches!(self.options.wrap, ShapedTextWrapMode::Word | ShapedTextWrapMode::WordCluster)
            .then(|| crate::text_boundaries::TextLineBreakMap::for_gtk_paragraph(&self.text[paragraph.clone()], usize::MAX)
                .map_err(|e| ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("text layout: boundary: {e:?}"))))
            .transpose()?;
        let (mut start, initial_lines, para_width) = (paragraph.start, lines.len(), self.options.width);
        loop {
            let indent = line_indent(self.indent, lines.len() == initial_lines);
            self.options.width = (para_width - indent).max(0.0);
            self.tab_indent = if self.options.alignment == TextLineAlignment::Center { 0.0 } else { indent };
            let (full, full_span) = self.shape(start..paragraph.end)?;
            let whole = paragraph.end - start;
            let final_slot = self.fit.ellipsis.and_then(|e| e.maximum_lines_per_paragraph).is_some_and(|m| lines.len() - initial_lines + 1 == m);
            let (mut run, mut span, selected, provenance) =
                if shaped_flow_width(&full, full_span, self.logical_advance_width) <= self.options.width {
                    (full, full_span, whole, None)
                } else if self.options.wrap == ShapedTextWrapMode::None || final_slot {
                    if let Some(e) = self.fit.ellipsis {
                        let (r, s, p) = self.collapse(start..paragraph.end, &full, e.mode)?;
                        (r, s, whole, Some(p))
                    } else if self.fit.retain_overflow { (full, full_span, whole, None) } else { return Err(line_too_wide_err()); }
                } else {
                    let boundaries = shaped_boundaries(&full);
                    let remaining = &self.text[start..paragraph.end];
                    let full_w = shaped_flow_width(&full, full_span, self.logical_advance_width);
                    let (mut selected, mut first_word, mut first_cluster) = (None, None, None);
                    if matches!(self.options.wrap, ShapedTextWrapMode::Word | ShapedTextWrapMode::WordCluster) {
                        let words = shaped_word_breaks(remaining, &boundaries, word_breaks.as_ref().ok_or_else(layout_metrics_err)?, start - paragraph.start);
                        first_word = words.first().copied();
                        selected = self.choose(start, &words, full_w, paragraph.end)?;
                    }
                    if selected.is_none() && matches!(self.options.wrap, ShapedTextWrapMode::Cluster | ShapedTextWrapMode::WordCluster) {
                        let cuts: Vec<usize> = boundaries.iter().filter(|b| b.byte != 0 && b.byte != remaining.len() && !b.unsafe_to_break).map(|b| b.byte).collect();
                        first_cluster = cuts.first().copied();
                        selected = self.choose(start, &cuts, full_w, paragraph.end)?;
                    }
                    if let Some((r, s, sel)) = selected { (r, s, sel, None) }
                    else if let Some(e) = self.fit.ellipsis {
                        let sel = first_word.unwrap_or(whole);
                        let (r, s, p) = if sel == whole { self.collapse(start..start + sel, &full, e.mode)? }
                            else { let (w, _) = self.shape(start..start + sel)?; self.collapse(start..start + sel, &w, e.mode)? };
                        (r, s, sel, Some(p))
                    } else if self.fit.retain_overflow {
                        let sel = if self.options.wrap == ShapedTextWrapMode::Word { first_word.unwrap_or(whole) } else { first_cluster.unwrap_or(whole) };
                        let (r, s) = if sel == whole { (full, full_span) } else { self.shape_wrap_candidate(start, sel, paragraph.end)? };
                        (r, s, sel, None)
                    } else { return Err(line_too_wide_err()); }
                };
            if self.logical_advance_width && provenance.is_none() {
                crate::text_run::space_shaped_line(self.text, &mut [crate::text_run::TextLineItem::Glyphs { run: &mut run, source_byte: start }], self.options.direction)?;
                span = shaped_pen_span(&run)?;
            }
            lines.push(ShapedTextLayoutLine { run, source: start..start + selected, hard_break: None, pen_span: span, ellipsis: provenance });
            start += selected;
            if start == paragraph.end { self.options.width = para_width; return Ok(()); }
        }
    }

    fn shape_wrap_candidate(&mut self, start: usize, candidate: usize, paragraph_end: usize) -> Result<(ShapedTextRun, [f64; 2]), ToolkitError> {
        let end = start + candidate;
        if end > paragraph_end { return Err(layout_metrics_err()); }
        let (mut run, _) = self.shape(start..end)?;
        if end < paragraph_end {
            run = run.collapse_final_space_for_layout()?;
            if !self.logical_advance_width {
                let dir = run.options().direction;
                crate::text_run::space_shaped_line(self.text, &mut [crate::text_run::TextLineItem::Glyphs { run: &mut run, source_byte: start }], dir)?;
            }
        }
        let span = shaped_pen_span(&run)?;
        Ok((run, span))
    }

    fn choose(&mut self, start: usize, candidates: &[usize], original_width: f64, paragraph_end: usize) -> Result<Option<(ShapedTextRun, [f64; 2], usize)>, ToolkitError> {
        if self.fit.ellipsis.is_some() { return self.choose_estimated(start, candidates, original_width, paragraph_end); }
        for &cand in candidates.iter().rev() {
            let (run, span) = self.shape_wrap_candidate(start, cand, paragraph_end)?;
            if shaped_flow_width(&run, span, self.logical_advance_width) <= self.options.width { return Ok(Some((run, span, cand))); }
        }
        Ok(None)
    }

    fn choose_estimated(&mut self, start: usize, candidates: &[usize], original_width: f64, paragraph_end: usize) -> Result<Option<(ShapedTextRun, [f64; 2], usize)>, ToolkitError> {
        let (mut lower, mut upper, mut best) = (0, candidates.len(), None);
        let mut est = candidates.last().map_or(0, |&c| (c as f64 * self.options.width / original_width).floor() as usize);
        while lower < upper {
            let idx = candidates.partition_point(|&c| c <= est).saturating_sub(1).clamp(lower, upper - 1);
            let cand = candidates[idx];
            let (run, span) = self.shape_wrap_candidate(start, cand, paragraph_end)?;
            let w = shaped_flow_width(&run, span, self.logical_advance_width);
            if w <= self.options.width { lower = idx + 1; best = Some((run, span, cand)); } else { upper = idx; }
            est = if w > 0.0 { (cand as f64 * self.options.width / w).floor() as usize } else { candidates.last().copied().unwrap_or(0) };
        }
        Ok(best)
    }
}

fn shaped_flow_width(run: &ShapedTextRun, span: [f64; 2], logical_advance: bool) -> f64 {
    if logical_advance { run.advance()[0] } else { span[1] - span[0] }
}

fn shaped_pen_span(run: &ShapedTextRun) -> Result<[f64; 2], ToolkitError> {
    let (mut pen, mut min_p, mut max_p) = (0.0f64, 0.0f64, 0.0f64);
    for (i, g) in run.glyphs().iter().enumerate() {
        if g.source.y_advance != 0 { return Err(ToolkitError::new(ErrorDomain::Text, ErrorKind::InvalidArgument, "text layout: invalid shaped flow")); }
        pen += run.glyph_advance(i).ok_or_else(layout_metrics_err)?[0];
        if !pen.is_finite() { return Err(layout_metrics_err()); }
        min_p = min_p.min(pen);
        max_p = max_p.max(pen);
    }
    if !min_p.is_finite() || !max_p.is_finite() || !(max_p - min_p).is_finite() { return Err(layout_metrics_err()); }
    Ok([min_p, max_p])
}

fn ellipsis_configuration(configuration: &TextShapingConfig, text: &str, provenance: &TextLineEllipsis) -> Result<TextShapingConfig, ToolkitError> {
    let mut result = copy_shaping_configuration(configuration, text, 0..text.len())?;
    result.features.clear();
    for f in &configuration.features {
        if let Some(range) = &f.bytes {
            if range.is_empty() {
                let offset = provenance.segments.iter().find_map(|s| {
                    let src = s.source.as_ref()?;
                    (range.start >= src.start && range.start <= src.end).then(|| s.display.start + range.start - src.start)
                }).unwrap_or_else(|| provenance.segments.iter().find(|s| s.source.is_none()).expect("marker segment").display.start);
                result.features.push(TextShapeFeature { tag: f.tag, value: f.value, bytes: Some(offset..offset) });
            } else {
                for s in &provenance.segments {
                    if let Some(src) = &s.source {
                        let (st, en) = (range.start.max(src.start), range.end.min(src.end));
                        if st < en {
                            result.features.push(TextShapeFeature { tag: f.tag, value: f.value, bytes: Some(s.display.start + st - src.start..s.display.start + en - src.start) });
                        }
                    }
                }
            }
        } else {
            result.features.push(TextShapeFeature { tag: f.tag, value: f.value, bytes: None });
        }
    }
    Ok(result)
}

fn shaped_boundaries(run: &ShapedTextRun) -> Vec<ShapedBoundary> {
    let mut bounds = Vec::with_capacity(run.glyphs().len() + 2);
    bounds.push(ShapedBoundary { byte: 0, unsafe_to_break: false });
    for g in run.glyphs() { bounds.push(ShapedBoundary { byte: g.source.byte_cluster, unsafe_to_break: g.source.unsafe_to_break }); }
    bounds.push(ShapedBoundary { byte: run.text().len(), unsafe_to_break: false });
    bounds.sort_unstable_by_key(|b| b.byte);
    let mut write = 0;
    for read in 0..bounds.len() {
        let e = bounds[read];
        if write != 0 && bounds[write - 1].byte == e.byte { bounds[write - 1].unsafe_to_break |= e.unsafe_to_break; }
        else { bounds[write] = e; write += 1; }
    }
    bounds.truncate(write);
    bounds
}

fn shaped_word_breaks(text: &str, boundaries: &[ShapedBoundary], opportunities: &crate::text_boundaries::TextLineBreakMap, start: usize) -> Vec<usize> {
    let admitted = |byte| boundaries.binary_search_by_key(&byte, |b| b.byte).ok().is_some_and(|i| !boundaries[i].unsafe_to_break);
    let mut cuts = Vec::new();
    let first = opportunities.boundaries().partition_point(|b| b.position.byte_offset <= start);
    for b in &opportunities.boundaries()[first..] {
        let byte = b.position.byte_offset - start;
        if byte > text.len() { break; }
        if b.opportunity != crate::text_boundaries::TextLineBreak::Prohibited && admitted(byte) { cuts.push(byte); }
    }
    cuts
}

const TEXT_CLIP_UNITS_PER_PIXEL: i64 = 1024;
const TEXT_CLIP_HALF_PIXEL: i64 = TEXT_CLIP_UNITS_PER_PIXEL / 2;
const TEXT_CLIP_MAX_PIXELS: f64 = (i32::MAX / TEXT_CLIP_UNITS_PER_PIXEL as i32) as f64;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextLineCursorGeometry {
    pub line_x: f64, pub line_width: f64, pub strong_x: f64, pub weak_x: f64, pub top: f64, pub height: f64,
}

pub(crate) struct TextLineCursorPixels { pub line_width: i32, pub strong_x: i32, pub weak_x: i32 }

impl TextLineCursorGeometry {
    pub(crate) fn scroll_pixels(&self) -> Result<TextLineCursorPixels, ToolkitError> {
        let px = |v| i32::try_from(v).map_err(|_| clip_geom_err());
        Ok(TextLineCursorPixels {
            line_width: px(text_clip_pixels(text_clip_units(self.line_width)?)?)?,
            strong_x: px(text_clip_units(self.strong_x - self.line_x)? / TEXT_CLIP_UNITS_PER_PIXEL)?,
            weak_x: px(text_clip_units(self.weak_x - self.line_x)? / TEXT_CLIP_UNITS_PER_PIXEL)?,
        })
    }
}

fn validate_clip_ranges(text: &str, ranges: &[Range<i32>]) -> Result<(), ToolkitError> {
    for r in ranges {
        if r.start > r.end || [r.start, r.end].iter().any(|&i| i >= 0 && (i as usize) < text.len() && !text.is_char_boundary(i as usize)) {
            return Err(clip_range_err());
        }
    }
    Ok(())
}

struct TextClipSpan { source: Range<usize>, horizontal: [f64; 2], glyphs: Range<usize>, pen_before: f64 }

struct TextClipLine {
    source: Range<usize>, spans: Vec<TextClipSpan>, logical_x: f64, logical_width: f64,
    baseline: f64, ascent: f64, height: f64, layout_edges: [f64; 2], rtl: bool,
}

#[derive(Clone, Copy)]
enum TextClipLayout<'a> { Scalar(&'a TextLayout), Shaped(&'a ShapedTextLayout) }

impl TextClipLayout<'_> {
    fn text(&self) -> &str { match self { Self::Scalar(l) => l.text(), Self::Shaped(l) => l.text() } }
    fn line_count(&self) -> usize { match self { Self::Scalar(l) => l.lines.len(), Self::Shaped(l) => l.lines.len() } }
    fn line_source(&self, i: usize) -> Range<usize> { match self { Self::Scalar(l) => l.lines[i].source.clone(), Self::Shaped(l) => l.lines[i].source.clone() } }
    fn line_font(&self, i: usize) -> &Font { match self { Self::Scalar(l) => l.lines[i].run.font().as_ref(), Self::Shaped(l) => l.lines[i].run.font().as_ref() } }

    fn line(&self, index: usize) -> Result<TextClipLine, ToolkitError> {
        let mut spans = Vec::new();
        let (source, metrics, baseline, logical_x, logical_width, layout_edges, rtl) = match self {
            Self::Scalar(layout) => {
                let line = &layout.lines[index];
                let (run, bl, glyphs) = (line.run(), line.run().options().baseline, line.run().glyphs());
                for (i, g) in glyphs.iter().enumerate() {
                    let end = glyphs.get(i + 1).map_or(bl.x() + run.advance(), |n| n.baseline.x());
                    spans.push(TextClipSpan {
                        source: text_clip_source_range(g.byte_start..g.byte_end, line.source.start, line.ellipsis.as_ref())?,
                        horizontal: [g.baseline.x(), end], glyphs: i..i + 1, pen_before: g.baseline.x() - bl.x(),
                    });
                }
                (line.source.clone(), layout.metrics, bl.y(), bl.x(), run.advance(), [layout.options.origin.x(), layout.options.origin.x() + layout.alignment_width], false)
            }
            Self::Shaped(layout) => {
                let line = &layout.lines[index];
                let (run, bl, glyphs) = (line.run(), line.run().options().baseline, line.run().glyphs());
                let (mut i, mut pen) = (0, 0.0f64);
                while i < glyphs.len() {
                    let (first, cluster, start_pen) = (i, glyphs[i].source.byte_cluster, pen);
                    while i < glyphs.len() && glyphs[i].source.byte_cluster == cluster {
                        let adv = run.glyph_advance(i).ok_or_else(clip_geom_err)?;
                        if adv[1] != 0.0 { return Err(ToolkitError::new(ErrorDomain::Text, ErrorKind::Unsupported, "text clip: unsupported vertical run")); }
                        pen += adv[0];
                        if !pen.is_finite() { return Err(clip_geom_err()); }
                        i += 1;
                    }
                    let edges = if run.options().direction == TextShapeDirection::RightToLeft { [pen, start_pen] } else { [start_pen, pen] };
                    spans.push(TextClipSpan {
                        source: text_clip_source_range(cluster..glyphs[first].byte_end, line.source.start, line.ellipsis.as_ref())?,
                        horizontal: [bl.x() + edges[0], bl.x() + edges[1]], glyphs: first..i, pen_before: start_pen,
                    });
                }
                spans.sort_unstable_by_key(|s| s.source.start);
                (line.source.clone(), layout.metrics, bl.y(), bl.x() + line.pen_span[0], line.width(), [layout.options.origin.x(), layout.options.origin.x() + layout.alignment_width], run.options().direction == TextShapeDirection::RightToLeft)
            }
        };
        if !logical_width.is_finite() || logical_width < 0.0 || metrics.ascent < metrics.descent { return Err(clip_geom_err()); }
        let mut covered = source.start;
        for s in &spans {
            if s.source.start != covered || s.source.end > source.end { return Err(clip_cov_err()); }
            covered = s.source.end;
        }
        if covered != source.end { return Err(clip_cov_err()); }
        Ok(TextClipLine { source, spans, logical_x, logical_width, baseline, ascent: metrics.ascent, height: metrics.ascent - metrics.descent, layout_edges, rtl })
    }

    fn cursor_positions(&self, line: usize, byte: usize) -> Result<TextLineCursorGeometry, ToolkitError> {
        if line >= self.line_count() { return Err(ToolkitError::new(ErrorDomain::Text, ErrorKind::InvalidArgument, "text clip: invalid line")); }
        let synthetic = match self { Self::Scalar(l) => l.lines[line].ellipsis.is_some(), Self::Shaped(l) => l.lines[line].ellipsis.is_some() };
        if synthetic { return Err(clip_prov_err()); }
        let text = self.text();
        if !text.is_char_boundary(byte) { return Err(clip_range_err()); }
        let geom = self.line(line)?;
        if byte < geom.source.start || byte > geom.source.end { return Err(clip_range_err()); }
        let cursor = crate::text_boundaries::TextCursorMap::for_gtk_text(text, usize::MAX)
            .map_err(|e| ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("text clip: cursor: {e:?}")))?;
        let boundaries = cursor.boundaries();
        let next = boundaries.partition_point(|b| b.byte_offset < byte);
        let after = boundaries.get(next).ok_or_else(clip_range_err)?.byte_offset;
        let before = if after == byte { byte } else { boundaries.get(next.checked_sub(1).ok_or_else(clip_range_err)?).ok_or_else(clip_range_err)?.byte_offset };
        if before < geom.source.start || after > geom.source.end { return Err(clip_cov_err()); }
        let mut font_carets = TextClipFontCarets::new(self.line_font(line));
        let mut edge = |byte| -> Result<f64, ToolkitError> {
            if byte == geom.source.start { return Ok(geom.logical_x + if geom.rtl { geom.logical_width } else { 0.0 }); }
            if byte == geom.source.end { return Ok(geom.logical_x + if geom.rtl { 0.0 } else { geom.logical_width }); }
            for span in &geom.spans {
                if byte == span.source.start { return Ok(span.horizontal[0]); }
                if byte == span.source.end { return Ok(span.horizontal[1]); }
                if byte > span.source.start && byte < span.source.end {
                    let next = boundaries.partition_point(|b| b.byte_offset <= byte);
                    let end = boundaries.get(next).ok_or_else(clip_range_err)?.byte_offset.min(span.source.end);
                    let (s, e) = (i32::try_from(byte).map_err(|_| clip_range_err())?, i32::try_from(end).map_err(|_| clip_range_err())?);
                    return Ok(span.selected_edges(*self, line, &(s..e), &cursor, &mut font_carets)?[0]);
                }
            }
            Err(clip_cov_err())
        };
        let result = TextLineCursorGeometry {
            line_x: geom.logical_x, line_width: geom.logical_width, strong_x: edge(before)?, weak_x: edge(after)?,
            top: geom.baseline - geom.ascent, height: geom.height,
        };
        for v in [result.line_x, result.line_width, result.strong_x, result.weak_x, result.top, result.height] { text_clip_units(v)?; }
        Ok(result)
    }

    fn region(&self, line: Option<usize>, x_origin: i32, y_origin: i32, ranges: &[Range<i32>], extend_line_edges: bool) -> Result<crate::gdk_window::GdkWindowRegion, ToolkitError> {
        if line.is_some_and(|i| i >= self.line_count()) { return Err(ToolkitError::new(ErrorDomain::Text, ErrorKind::InvalidArgument, "text clip: invalid line")); }
        let text = self.text();
        validate_clip_ranges(text, ranges)?;
        let mut region = crate::gdk_window::GdkWindowRegion::default();
        if ranges.iter().all(|r| r.start == r.end) { return Ok(region); }
        let cursor = crate::text_boundaries::TextCursorMap::for_gtk_text(text, usize::MAX)
            .map_err(|e| ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("text clip: cursor: {e:?}")))?;
        for index in line.map_or(0..self.line_count(), |i| i..i + 1) {
            let source = self.line_source(index);
            let intersects = |r: &Range<i32>| r.start != r.end && i64::from(r.end) >= source.start as i64 && i64::from(r.start) < source.end as i64;
            if !ranges.iter().any(intersects) { continue; }
            let geom = self.line(index)?;
            let mut font_carets = TextClipFontCarets::new(self.line_font(index));
            let (ux, ub, ut, uh) = (text_clip_units(geom.logical_x)?, text_clip_units(geom.baseline)?, text_clip_units(geom.baseline - geom.ascent)?, text_clip_units(geom.height)?);
            let y_off = text_clip_pixels(ub - ut)?;
            let height = text_clip_pixels(ub - ut + uh)? - y_off;
            let origin_x = i64::from(x_origin) + if line.is_none() { text_clip_pixels(ux)? } else { 0 };
            let origin_y = i64::from(y_origin) + if line.is_none() { text_clip_pixels(ub)? } else { 0 };
            let mut append = |edges: [f64; 2]| -> Result<(), ToolkitError> {
                let left = text_clip_pixels(text_clip_units(edges[0].min(edges[1]))? - ux)?;
                let right = text_clip_pixels(text_clip_units(edges[0].max(edges[1]))? - ux)?;
                let rect = crate::geometry::PixelRect::new(
                    origin_x + left, origin_y - y_off,
                    u32::try_from(right - left).map_err(|_| clip_geom_err())?, u32::try_from(height).map_err(|_| clip_geom_err())?,
                ).map_err(|_| clip_geom_err())?;
                region.union_rectangle(rect);
                Ok(())
            };
            for range in ranges.iter().filter(|r| intersects(r)) {
                let (before, after) = (i64::from(range.start) < geom.source.start as i64, i64::from(range.end) > geom.source.end as i64);
                if extend_line_edges && (if geom.rtl { after } else { before }) && geom.logical_x > geom.layout_edges[0] {
                    append([geom.layout_edges[0], geom.logical_x])?;
                }
                let mut run_edges: Option<[f64; 2]> = None;
                for span in &geom.spans {
                    if i64::from(range.start) < span.source.end as i64 && i64::from(range.end) > span.source.start as i64 {
                        let e = span.selected_edges(*self, index, range, &cursor, &mut font_carets)?;
                        if let Some(run) = run_edges.as_mut() { run[1] = e[1]; } else { run_edges = Some(e); }
                    }
                }
                if let Some(e) = run_edges { append(e)?; }
                let right = geom.logical_x + geom.logical_width;
                if extend_line_edges && (if geom.rtl { before } else { after }) && right < geom.layout_edges[1] {
                    append([right, geom.layout_edges[1]])?;
                }
            }
        }
        Ok(region)
    }
}

struct TextClipFontCarets<'a> { font: &'a Font, definitions: Option<Option<crate::font::FontGlyphDefinitions<'a>>> }

impl<'a> TextClipFontCarets<'a> {
    fn new(font: &'a Font) -> Self { Self { font, definitions: None } }
    fn font_err(e: impl std::fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Text, ErrorKind::Style, format!("text clip: font: {e:?}")) }
    fn definitions(&mut self) -> Result<Option<&crate::font::FontGlyphDefinitions<'a>>, ToolkitError> {
        if self.definitions.is_none() { self.definitions = Some(self.font.glyph_definitions().map_err(Self::font_err)?); }
        Ok(self.definitions.as_ref().expect("queried GDEF metadata").as_ref())
    }
    fn glyph_class(&mut self, glyph: crate::font::GlyphId) -> Result<crate::font::FontGlyphClass, ToolkitError> {
        match self.definitions()? { Some(d) => d.glyph_class(glyph).map_err(Self::font_err), None => Ok(crate::font::FontGlyphClass::Unclassified) }
    }
    fn coordinate(&mut self, glyph: crate::font::GlyphId, index: usize) -> Result<Option<crate::font::FontLigatureCaret>, ToolkitError> {
        let Some(d) = self.definitions()? else { return Ok(None); };
        match d.ligature_carets(glyph).map_err(Self::font_err)? { Some(c) => c.get(index, None).map_err(Self::font_err), None => Ok(None) }
    }
}

impl TextClipSpan {
    fn selected_edges<'a>(&self, layout: TextClipLayout<'a>, line: usize, range: &Range<i32>, cursor: &crate::text_boundaries::TextCursorMap, font_carets: &mut TextClipFontCarets<'a>) -> Result<[f64; 2], ToolkitError> {
        let all = cursor.boundaries();
        let bounds = &all[all.partition_point(|b| b.byte_offset < self.source.start)..all.partition_point(|b| b.byte_offset < self.source.end)];
        if bounds.is_empty() { return Ok([self.horizontal[0]; 2]); }
        let start = usize::try_from(i64::from(range.start).max(self.source.start as i64)).map_err(|_| clip_range_err())?;
        let end = usize::try_from(i64::from(range.end).min(self.source.end as i64)).map_err(|_| clip_range_err())?;
        let prev = layout.text().get(..end).and_then(|p| p.char_indices().next_back()).map(|(i, _)| i).ok_or_else(clip_range_err)?;
        let leading = bounds.partition_point(|b| b.byte_offset < start);
        let trailing = (bounds.partition_point(|b| b.byte_offset < prev) + 1).min(bounds.len());
        let mut edge = |offset| -> Result<f64, ToolkitError> {
            if offset == 0 { return Ok(self.horizontal[0]); }
            if offset == bounds.len() { return Ok(self.horizontal[1]); }
            let pos = match layout {
                TextClipLayout::Shaped(l) => self.font_caret(&l.lines[line], offset - 1, font_carets)?,
                TextClipLayout::Scalar(l) => {
                    let run = l.lines[line].run();
                    let g = run.glyphs().get(self.glyphs.start).ok_or_else(clip_geom_err)?;
                    font_carets.coordinate(g.glyph, offset - 1)?.map(|c| {
                        self.horizontal[0] + c.design_units * run.options().font_size / f64::from(run.font().units_per_em()) + f64::from(c.device_pixels)
                    })
                }
            };
            if let Some(p) = pos { text_clip_units(p)?; return Ok(p); }
            let (first, last, count, off) = (i128::from(text_clip_units(self.horizontal[0])?), i128::from(text_clip_units(self.horizontal[1])?), bounds.len() as i128, offset as i128);
            let units = i64::try_from(((count - off) * first + off * last) / count).map_err(|_| clip_geom_err())?;
            Ok(units as f64 / TEXT_CLIP_UNITS_PER_PIXEL as f64)
        };
        Ok([edge(leading)?, edge(trailing)?])
    }

    fn font_caret(&self, line: &ShapedTextLayoutLine, caret: usize, cache: &mut TextClipFontCarets<'_>) -> Result<Option<f64>, ToolkitError> {
        let run = line.run();
        let font = run.font();
        if !std::ptr::eq(font.as_ref(), cache.font) { return Err(clip_geom_err()); }
        if self.glyphs.clone().any(|i| !Arc::ptr_eq(run.glyph_font(i), font)) { return Ok(None); }
        let (mut selected, mut selected_pen, mut pen) = (None, 0.0, self.pen_before);
        for i in self.glyphs.clone() {
            if run.glyph_is_tab(i) { return Ok(None); }
            let g = &run.glyphs()[i];
            if self.glyphs.len() == 1 || cache.glyph_class(g.source.glyph)? != crate::font::FontGlyphClass::Mark {
                if selected.is_some() { return Ok(None); }
                selected = Some(i);
                selected_pen = pen;
            }
            pen += run.glyph_advance(i).ok_or_else(clip_geom_err)?[0];
            if !pen.is_finite() { return Err(clip_geom_err()); }
        }
        let Some(idx) = selected else { return Ok(None); };
        let g = &run.glyphs()[idx];
        let Some(caret) = cache.coordinate(g.source.glyph, caret)? else { return Ok(None); };
        let scale = run.options().font_size / f64::from(font.units_per_em());
        let base = if run.options().direction == TextShapeDirection::RightToLeft { self.horizontal[1] } else { self.horizontal[0] };
        let pos = base + caret.design_units * scale + (g.baseline.x() - run.options().baseline.x() - selected_pen) + f64::from(caret.device_pixels);
        text_clip_units(pos)?;
        Ok(Some(pos))
    }
}

fn text_clip_source_range(display: Range<usize>, origin: usize, ellipsis: Option<&TextLineEllipsis>) -> Result<Range<usize>, ToolkitError> {
    let Some(ellipsis) = ellipsis else { return Ok(origin + display.start..origin + display.end); };
    let boundary = |pos: usize| -> Result<usize, ToolkitError> {
        for seg in &ellipsis.segments {
            if pos < seg.display.start || pos > seg.display.end { continue; }
            if let Some(src) = &seg.source { return Ok(src.start + pos - seg.display.start); }
            if pos == seg.display.start { return Ok(ellipsis.omitted.start); }
            if pos == seg.display.end { return Ok(ellipsis.omitted.end); }
            return Err(clip_prov_err());
        }
        Err(clip_prov_err())
    };
    let (start, end) = (boundary(display.start)?, boundary(display.end)?);
    if start > end || start < ellipsis.original.start || end > ellipsis.original.end { return Err(clip_prov_err()); }
    Ok(start..end)
}

fn text_clip_units(value: f64) -> Result<i64, ToolkitError> {
    if !value.is_finite() || value.abs() > TEXT_CLIP_MAX_PIXELS { return Err(clip_geom_err()); }
    Ok((value * TEXT_CLIP_UNITS_PER_PIXEL as f64 + 0.5).floor() as i64)
}

fn text_clip_pixels(units: i64) -> Result<i64, ToolkitError> {
    units.checked_add(TEXT_CLIP_HALF_PIXEL).map(|r| r.div_euclid(TEXT_CLIP_UNITS_PER_PIXEL)).ok_or_else(clip_geom_err)
}

fn itemized_line_extents(line: &ItemizedTextLayoutLine, text: &str) -> Result<Vec<(Range<usize>, [f64; 2])>, ToolkitError> {
    let body = &line.body;
    let offset = line.source.start.checked_sub(body.paragraph_byte_range().start).ok_or_else(clip_prov_err)?;
    let mut extents = Vec::new();
    for part in body.parts() {
        let (base, origin) = (offset + part.item.bytes.start, part.run.options().baseline.x());
        if part.ellipsis {
            extents.push((offset + part.item.bytes.start..offset + part.item.bytes.end, [origin + part.pen_span[0], origin + part.pen_span[1]]));
            continue;
        }
        let scale = part.run.options().font_size / f64::from(part.run.font().units_per_em());
        let rtl = part.item.level % 2 != 0;
        for (i, g) in part.run.glyphs().iter().enumerate() {
            let adv = part.run.glyph_advance(i).ok_or_else(clip_geom_err)?[0];
            let x = g.baseline.x() - f64::from(g.source.x_offset) * scale;
            let (start, end) = (base + g.source.byte_cluster, base + g.byte_end);
            let cluster = text.get(start..end).ok_or_else(clip_prov_err)?;
            let count = cluster.chars().count().max(1);
            let share = adv / count as f64;
            for (pos, (b, sc)) in cluster.char_indices().enumerate() {
                let left = x + share * (if rtl { count - 1 - pos } else { pos }) as f64;
                extents.push((start + b..start + b + sc.len_utf8(), [left, left + share]));
            }
        }
    }
    Ok(extents)
}

impl ItemizedTextLayout {
    pub(crate) fn get_clip_region(&self, x_origin: i32, y_origin: i32, ranges: &[Range<i32>]) -> Result<crate::gdk_window::GdkWindowRegion, ToolkitError> {
        let text = self.text.as_str();
        validate_clip_ranges(text, ranges)?;
        let mut region = crate::gdk_window::GdkWindowRegion::default();
        let origin = self.options.origin;
        let layout_edges = [origin.x(), origin.x() + self.options.width.unwrap_or(self.width)];
        for line in &self.lines {
            let source = &line.source;
            let intersects = |r: &Range<i32>| r.start != r.end && i64::from(r.end) >= source.start as i64 && i64::from(r.start) < source.end as i64;
            if !ranges.iter().any(intersects) { continue; }
            let body = &line.body;
            let top = body.options().origin.y();
            let baseline = top + body.line_metrics().ascent;
            let logical_x = body.parts().first().map_or(origin.x(), |p| p.run.options().baseline.x() + p.pen_span[0]);
            let (ux, ub, ut, uh) = (text_clip_units(logical_x)?, text_clip_units(baseline)?, text_clip_units(top)?, text_clip_units(body.height())?);
            let y_off = text_clip_pixels(ub - ut)?;
            let height = text_clip_pixels(ub - ut + uh)? - y_off;
            let ox = i64::from(x_origin) + text_clip_pixels(ux - text_clip_units(origin.x())?)?;
            let oy = i64::from(y_origin) + text_clip_pixels(ub - text_clip_units(origin.y())?)?;
            let mut append = |edges: [f64; 2]| -> Result<(), ToolkitError> {
                let left = text_clip_pixels(text_clip_units(edges[0].min(edges[1]))? - ux)?;
                let right = text_clip_pixels(text_clip_units(edges[0].max(edges[1]))? - ux)?;
                if right <= left { return Ok(()); }
                let rect = crate::geometry::PixelRect::new(
                    ox + left, oy - y_off,
                    u32::try_from(right - left).map_err(|_| clip_geom_err())?, u32::try_from(height).map_err(|_| clip_geom_err())?,
                ).map_err(|_| clip_geom_err())?;
                region.union_rectangle(rect);
                Ok(())
            };
            let extents = itemized_line_extents(line, text)?;
            let rtl = body.paragraph_direction() == crate::text_bidi::TextBidiDirection::RightToLeft;
            let right = logical_x + body.width();
            for range in ranges.iter().filter(|r| intersects(r)) {
                let (before, after) = (i64::from(range.start) < source.start as i64, i64::from(range.end) > source.end as i64);
                if (if rtl { after } else { before }) && logical_x > layout_edges[0] { append([layout_edges[0], logical_x])?; }
                let mut sel: Vec<[f64; 2]> = extents.iter()
                    .filter(|(b, _)| i64::from(range.start) < b.end as i64 && i64::from(range.end) > b.start as i64)
                    .map(|(_, e)| *e).collect();
                sel.sort_by(|a, b| a[0].total_cmp(&b[0]));
                let mut merged: Option<[f64; 2]> = None;
                for e in sel {
                    match merged.as_mut() {
                        Some(cur) if e[0] <= cur[1] => cur[1] = cur[1].max(e[1]),
                        _ => if let Some(prev) = merged.replace(e) { append(prev)?; },
                    }
                }
                if let Some(last) = merged { append(last)?; }
                if (if rtl { before } else { after }) && right < layout_edges[1] { append([right, layout_edges[1]])?; }
            }
        }
        Ok(region)
    }
}

pub struct ShapedTextPiece { bytes: Range<usize>, level: u8, layout: ShapedTextLayout }

impl ShapedTextPiece {
    pub fn new(bytes: Range<usize>, level: u8, layout: ShapedTextLayout) -> Result<Self, ToolkitError> {
        if (layout.options().direction == TextShapeDirection::RightToLeft) != (level % 2 == 1) { return Err(layout_metrics_err()); }
        Ok(Self { bytes, level, layout })
    }
    pub fn bytes(&self) -> Range<usize> { self.bytes.clone() }
    pub fn level(&self) -> u8 { self.level }
    pub fn direction(&self) -> TextShapeDirection { self.layout.options().direction }
    pub fn layout(&self) -> &ShapedTextLayout { &self.layout }
    fn left(&self) -> f64 { self.layout.lines().first().map_or(self.layout.options().origin.x(), |l| l.run().options().baseline.x() + l.pen_span()[0]) }
    fn width(&self) -> f64 { self.layout.lines().iter().map(|l| l.width()).fold(0.0, f64::max) }
    fn edge_x(&self, byte: usize) -> Result<f64, ToolkitError> { Ok(self.layout.line_cursor_positions(0, byte - self.bytes.start)?.strong_x) }
}

pub struct ShapedPieceLayout {
    text: String, pieces: Vec<ShapedTextPiece>, direction: TextShapeDirection,
    origin: PathPoint, metrics: TextLineMetrics, height: f64,
}

impl ShapedPieceLayout {
    pub fn new(text: &str, pieces: Vec<ShapedTextPiece>, direction: TextShapeDirection, origin: PathPoint) -> Result<Self, ToolkitError> {
        let mut next = 0;
        for p in &pieces {
            if p.bytes.start != next || text.get(p.bytes.clone()) != Some(p.layout.text()) || p.layout.lines().len() != 1 {
                return Err(layout_metrics_err());
            }
            next = p.bytes.end;
        }
        if pieces.is_empty() || next != text.len() { return Err(layout_metrics_err()); }
        let ascent = pieces.iter().map(|p| p.layout.line_metrics().ascent).fold(f64::MIN, f64::max);
        let descent = pieces.iter().map(|p| p.layout.line_metrics().descent).fold(f64::MAX, f64::min);
        let line_gap = pieces.iter().map(|p| p.layout.line_metrics().line_gap).fold(f64::MIN, f64::max);
        let height = pieces.iter().map(|p| ascent - p.layout.line_metrics().ascent + p.layout.height()).fold(ascent - descent, f64::max);
        Self {
            text: text.to_owned(), pieces, direction, origin,
            metrics: TextLineMetrics { ascent, descent, line_gap, baseline_stride: ascent - descent + line_gap }, height,
        }.positioned(origin)
    }

    pub fn single(layout: ShapedTextLayout) -> Self {
        let opts = layout.options();
        Self {
            text: layout.text().to_owned(), direction: opts.direction, origin: opts.origin,
            metrics: layout.line_metrics(), height: layout.height(),
            pieces: vec![ShapedTextPiece { bytes: 0..layout.text().len(), level: u8::from(opts.direction == TextShapeDirection::RightToLeft), layout }],
        }
    }

    pub fn text(&self) -> &str { &self.text }
    pub fn pieces(&self) -> &[ShapedTextPiece] { &self.pieces }
    pub fn direction(&self) -> TextShapeDirection { self.direction }
    pub fn origin(&self) -> PathPoint { self.origin }
    pub(crate) fn line_metrics(&self) -> TextLineMetrics { self.metrics }
    pub fn width(&self) -> f64 { self.pieces.iter().map(ShapedTextPiece::width).sum() }
    pub fn height(&self) -> f64 { self.height }

    pub(crate) fn visual_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.pieces.len()).collect();
        let highest = self.pieces.iter().map(|p| p.level).max();
        let lowest_odd = self.pieces.iter().map(|p| p.level).filter(|l| l % 2 == 1).min();
        if let (Some(hi), Some(lo)) = (highest, lowest_odd) {
            for floor in (lo..=hi).rev() {
                let mut pos = 0;
                while pos < order.len() {
                    if self.pieces[order[pos]].level < floor { pos += 1; continue; }
                    let start = pos;
                    while pos < order.len() && self.pieces[order[pos]].level >= floor { pos += 1; }
                    order[start..pos].reverse();
                }
            }
        }
        order
    }

    pub fn positioned(mut self, origin: PathPoint) -> Result<Self, ToolkitError> {
        let order = self.visual_order();
        let baseline = origin.y() + self.metrics.ascent;
        let mut pieces: Vec<_> = std::mem::take(&mut self.pieces).into_iter().map(Some).collect();
        let mut x = origin.x();
        for idx in order {
            let piece = pieces[idx].take().ok_or_else(layout_metrics_err)?;
            let w = piece.width();
            let top = baseline - piece.layout.line_metrics().ascent;
            let layout = piece.layout.positioned(PathPoint::new(x, top)?)?;
            pieces[idx] = Some(ShapedTextPiece { layout, ..piece });
            x += w;
        }
        self.pieces = pieces.into_iter().flatten().collect();
        self.origin = origin;
        Ok(self)
    }

    pub(crate) fn piece_at_x(&self, x: f64) -> &ShapedTextPiece {
        let order = self.visual_order();
        let mut found = order[0];
        for i in order { if self.pieces[i].left() <= x { found = i; } }
        &self.pieces[found]
    }

    pub fn vector_fills(&self, flatten: FlattenOptions, color: ProfiledColor) -> Result<Vec<VectorFill>, ToolkitError> {
        let mut fills = Vec::new();
        for p in &self.pieces { fills.extend(p.layout.vector_fills(flatten, color)?); }
        Ok(fills)
    }

    fn piece_index_at(&self, byte: usize) -> usize {
        self.pieces.iter().position(|p| byte < p.bytes.end).unwrap_or(self.pieces.len() - 1)
    }

    pub fn line_cursor_positions(&self, byte: usize) -> Result<TextLineCursorGeometry, ToolkitError> {
        if byte > self.text.len() || !self.text.is_char_boundary(byte) { return Err(clip_range_err()); }
        if self.pieces.len() == 1 { return self.pieces[0].layout.line_cursor_positions(0, byte); }
        let line_x = self.pieces.iter().map(ShapedTextPiece::left).fold(f64::INFINITY, f64::min);
        let line_width = self.width();
        let rtl = self.direction == TextShapeDirection::RightToLeft;
        let (start_edge, end_edge) = if rtl { (line_x + line_width, line_x) } else { (line_x, line_x + line_width) };
        let (before_rtl, trailing) = match self.text[..byte].char_indices().next_back() {
            None => (rtl, start_edge),
            Some((prev, _)) => {
                let p = &self.pieces[self.piece_index_at(prev)];
                (p.direction() == TextShapeDirection::RightToLeft, p.edge_x(byte)?)
            }
        };
        let leading = if byte == self.text.len() { end_edge } else { self.pieces[self.piece_index_at(byte)].edge_x(byte)? };
        let (strong_x, weak_x) = if before_rtl == rtl { (trailing, leading) } else { (leading, trailing) };
        Ok(TextLineCursorGeometry { line_x, line_width, strong_x, weak_x, top: self.origin.y(), height: self.metrics.ascent - self.metrics.descent })
    }
}
