//! View-local Markdown. All ranges remain in the buffer's original character coordinates.
use super::*;
use crate::css::CssFontProperties;
use crate::color::ProfiledColor;
use crate::widget_paint::WidgetPaintPadding;
use crate::text_attributes::{TextFontStyle, TextUnderline, TEXT_FONT_SCALE};
use crate::text_buffer::{TextAttributeRun, TextBufferSnapshot};
use pulldown_cmark::{Event, Options, Parser, Tag};
use std::collections::HashMap;
use std::ops::{Range, RangeInclusive};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LinkMode {
    Disabled,
    /// Style the label without launching or fetching the destination.
    DisplayOnly,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MarkerMode {
    Visible,
    Hidden,
    /// Reveal syntax on the line containing the insertion mark.
    ShowOnActiveLine,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MarkdownOptions {
    headings: u8,
    bold: bool,
    italic: bool,
    tables: bool,
    links: LinkMode,
    markers: MarkerMode,
}

impl Default for MarkdownOptions {
    fn default() -> Self {
        Self::none().headings(1..=6).bold(true).italic(true).tables(true).links(LinkMode::DisplayOnly)
    }
}

impl MarkdownOptions {
    pub const fn none() -> Self {
        Self { headings: 0, bold: false, italic: false, tables: false,
            links: LinkMode::Disabled, markers: MarkerMode::ShowOnActiveLine }
    }
    /// Set the supported heading levels, limited to 1 through 6.
    pub fn headings(mut self, levels: RangeInclusive<u8>) -> Self {
        self.headings = (1..=6).filter(|n| levels.contains(n)).fold(0, |mask,n| mask | (1 << n));
        self
    }
    pub fn bold(mut self, enabled: bool) -> Self { self.bold = enabled; self }
    pub fn italic(mut self, enabled: bool) -> Self { self.italic = enabled; self }
    pub fn tables(mut self, enabled: bool) -> Self { self.tables = enabled; self }
    pub fn links(mut self, mode: LinkMode) -> Self { self.links = mode; self }
    pub fn markers(mut self, mode: MarkerMode) -> Self { self.markers = mode; self }
}

impl TextView {
    /// Enable Markdown with the last configured options. Plain text is the default.
    pub fn set_markdown(&self, enabled: bool) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if self.markdown_enabled() == enabled { return Ok(()); }
        let context = self.widget().get_style_context()?;
        if enabled {
            let weak = self.downgrade();
            let handler = context.connect_changed(move |_| {
                if let Some(view) = weak.upgrade() { view.update_markdown_style(); }
            });
            self.0.markdown.replace(Some(Box::new(Markdown {
                handler, generation: None, lines: HashMap::new(), styles: HashMap::new(),
            })));
        } else if let Some(md) = self.0.markdown.take() {
            context.disconnect_changed(md.handler);
        }
        self.synchronize()
    }
    pub fn markdown_enabled(&self) -> bool { self.0.markdown.borrow().is_some() }
    pub fn markdown_options(&self) -> MarkdownOptions { self.0.markdown_options.get() }
    /// Configure and enable Markdown for this view only. The shared buffer remains unmodified.
    pub fn set_markdown_options(&self, options: MarkdownOptions) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        let previous = self.0.markdown_options.replace(options);
        if !self.markdown_enabled() { return self.set_markdown(true); }
        if previous == options { return Ok(()); }
        if let Some(md) = self.0.markdown.borrow_mut().as_mut() { md.generation = None; }
        self.synchronize()
    }

    // A provider can change just a descendant selector without changing the view's own CSS.
    pub(super) fn update_markdown_style(&self) {
        if self.widget().is_destroyed() { return; }
        {
            let Ok(mut state) = self.0.markdown.try_borrow_mut() else { return; };
            let Some(md) = state.as_mut() else { return; };
            if md.styles.iter().all(|(&role, style)| Style::resolve(self, role).is_ok_and(|new| &new == style)) { return; }
            md.styles.clear();
        }
        self.invalidate_layout();
        let _ = self.0.display.queue_resize();
        let _ = self.queue_text_draw();
    }

    pub(super) fn markers_changed(&self, change: &crate::text_buffer::TextBufferChange) -> bool {
        if self.markdown_options().markers != MarkerMode::ShowOnActiveLine || !self.get_editable() { return false; }
        let cache = self.0.markdown.borrow();
        let Some(md) = cache.as_ref() else { return false; };
        let line = |s: &TextBufferSnapshot| s.iter_at_mark(s.insert_mark()).and_then(|i| i.get_line(s)).ok();
        let (old, new) = (line(&change.before), line(&change.after));
        old != new && [old,new].into_iter().flatten().any(|n| md.lines.contains_key(&n))
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Role { Heading(u8), Strong, Emphasis, Link, Header, Cell, Marker }

#[derive(PartialEq)]
struct Style {
    font: CssFontProperties,
    size: Option<f64>,
    foreground: Option<ProfiledColor>,
    background: Option<ProfiledColor>,
    padding: WidgetPaintPadding,
}

impl Style {
    fn resolve(view: &TextView, role: Role) -> Result<Self, ToolkitError> {
        let root = view.widget().get_style_context()?.capture()?;
        let base = root.computed();
        let flags = crate::widget_path::WidgetPathState::from_bits(view.widget().get_state_flags().bits()).map_err(|_| invalid())?;
        let node = match role {
            Role::Heading(n) => root.child("heading", &[&format!("h{n}")], flags)?,
            Role::Strong => root.child("strong", &[], flags)?,
            Role::Emphasis => root.child("emphasis", &[], flags)?,
            Role::Link => root.child("link", &[], flags)?,
            Role::Header | Role::Cell => root.child("table", &[], flags)?.child(if role == Role::Header { "th" } else { "td" }, &[], flags)?,
            Role::Marker => unreachable!(),
        };
        let mut font = node.font_properties()?.pop().unwrap_or_default();
        if matches!(role, Role::Heading(_) | Role::Strong | Role::Header) { font.weight.get_or_insert(700); }
        if role == Role::Emphasis { font.style.get_or_insert(TextFontStyle::Italic); }
        let css = node.computed();
        Ok(Self {
            font, padding: css.padding,
            size: (css.font_size != base.font_size).then_some(css.font_size),
            foreground: (css.color != base.color).then_some(css.color),
            background: (css.background.alpha() > 0.0 && css.background != base.background).then_some(css.background),
        })
    }

    fn apply(&self, role: Role, v: &mut TextAttributesValues) {
        let desc = v.font.get_or_insert_with(Default::default);
        self.font.apply(desc);
        if let Some(size) = self.size {
            desc.size = (size * f64::from(TEXT_FONT_SCALE)).round() as i32;
            desc.absolute_size = true;
        } else if let Role::Heading(level) = role {
            v.font_scale *= [1.75,1.5,1.3,1.2,1.1,1.0][usize::from(level - 1)];
        }
        if self.foreground.is_some() { v.foreground = self.foreground; }
        if role == Role::Link { v.underline = TextUnderline::Single; }
        if self.background.is_some() {
            if matches!(role, Role::Header | Role::Cell | Role::Heading(_)) {
                v.paragraph_background = self.background;
            } else {
                v.background = self.background;
                v.draw_background = true;
            }
        }
    }
}

pub(super) struct Markdown {
    handler: HandlerId,
    pub(super) generation: Option<u64>,
    lines: HashMap<usize, Line>,
    styles: HashMap<Role, Style>,
}

#[derive(Default)]
struct Line {
    spans: Vec<(Range<usize>, Role)>,
    columns: usize,
    pipes: Vec<usize>,
    padding: WidgetPaintPadding,
}

impl Markdown {
    pub(super) fn padding(&self, paragraph: usize) -> WidgetPaintPadding {
        self.lines.get(&paragraph).map(|line| line.padding).unwrap_or_default()
    }

    fn parse(&mut self, image: &TextBufferSnapshot, opts: MarkdownOptions) -> Result<(), ToolkitError> {
        let text = image.text();
        let offsets = image.byte_offsets();
        let offset = |byte| offsets.partition_point(|&b| b < byte);
        let line = |byte| image.iter_at_offset(offset(byte) as i64).and_then(|i| i.get_line(image)).map_err(source);
        let mut options = Options::empty();
        options.set(Options::ENABLE_TABLES, opts.tables);
        self.lines.clear();
        let mut columns = 0;
        for (event, r) in Parser::new_ext(text, options).into_offset_iter() {
            let Event::Start(tag) = event else { continue; };
            let raw = &text[r.clone()];
            let (role, left, right) = match tag {
                Tag::Heading {level, ..} if opts.headings & (1 << level as u8) != 0 => {
                    let trimmed = raw.trim_end();
                    let (content, end) = if trimmed.starts_with('#') {
                        let body = raw.trim_start_matches('#').trim_start();
                        let suffix = trimmed.trim_end_matches('#');
                        (raw.len() - body.len(),
                         if suffix.ends_with([' ', '\t']) || body.is_empty() { suffix.trim_end().len() } else { trimmed.len() })
                    } else {
                        (0, trimmed.rfind(['\r','\n']).unwrap_or(trimmed.len()))
                    };
                    (Role::Heading(level as u8), content, raw.len() - end)
                }
                Tag::Strong if opts.bold => (Role::Strong, 2, 2),
                Tag::Emphasis if opts.italic => (Role::Emphasis, 1, 1),
                Tag::Link {..} if opts.links == LinkMode::DisplayOnly => {
                    let close = raw.find("](").or_else(|| raw.find("][")).unwrap_or(raw.len()-1);
                    (Role::Link, 1, raw.len()-close)
                }
                Tag::Table(cols) => { columns = cols.len(); continue; }
                Tag::TableHead | Tag::TableRow => {
                    let n = line(r.start)?;
                    let header = matches!(tag, Tag::TableHead);
                    self.lines.entry(n).or_default().columns = columns;
                    if header && let Some(delimiter) = text[r.end..].lines().next() {
                        self.lines.entry(n+1).or_default().spans.push((offset(r.end)..offset(r.end+delimiter.len()),Role::Marker));
                    }
                    let body = raw.trim();
                    (if header {Role::Header} else {Role::Cell}, usize::from(body.starts_with('|')), raw.len()-raw.trim_end().len()+usize::from(body.ends_with('|')))
                }
                Tag::TableCell if !r.is_empty() => {
                    let row = self.lines.entry(line(r.start)?).or_default();
                    if text.as_bytes().get(r.end) == Some(&b'|') && row.pipes.len()+1 < row.columns {
                        row.pipes.push(offset(r.end));
                    }
                    (Role::Marker, raw.len()-raw.trim_start().len(), raw.len()-raw.trim_end().len())
                }
                _ => continue,
            };
            let (a,b) = (offset(r.start), offset(r.end));
            let (open,close) = (offset(r.start+left), offset(r.end-right));
            for n in line(r.start)?..=line(r.end.saturating_sub(1))? {
                let spans = &mut self.lines.entry(n).or_default().spans;
                if role != Role::Marker { spans.push((a..b,role)); }
                if a < open { spans.push((a..open,Role::Marker)); }
                if close < b { spans.push((close..b,Role::Marker)); }
            }
        }
        self.generation = Some(image.text_generation());
        Ok(())
    }

    pub(super) fn format(&mut self, view: &TextView, image: &TextBufferSnapshot, paragraph: usize,
        active: bool, values: &mut TextAttributesValues, runs: &mut Vec<TextAttributeRun>, width: f64,
    ) -> Result<Vec<usize>, ToolkitError> {
        let opts = view.markdown_options();
        if self.generation != Some(image.text_generation()) { self.parse(image, opts)?; }
        let Some(row) = self.lines.get_mut(&paragraph) else { return Ok(Vec::new()); };
        let hide = opts.markers == MarkerMode::Hidden || (opts.markers == MarkerMode::ShowOnActiveLine && (!active || !view.get_editable()));
        // Use a common horizontal inset for both rows so column stops always agree.
        let mut common = WidgetPaintPadding::default();
        if row.columns > 0 {
            for role in [Role::Header, Role::Cell] {
                if let std::collections::hash_map::Entry::Vacant(e) = self.styles.entry(role) {
                    e.insert(Style::resolve(view, role)?);
                }
                let p = self.styles[&role].padding;
                common.left = common.left.max(p.left);
                common.right = common.right.max(p.right);
            }
        }
        let mut spans = Vec::new();
        for (range,role) in &row.spans {
            if *role == Role::Marker {
                if !hide { continue; }
            } else {
                if let std::collections::hash_map::Entry::Vacant(e) = self.styles.entry(*role) {
                    e.insert(Style::resolve(view,*role)?);
                }
                if matches!(role, Role::Heading(_) | Role::Header | Role::Cell) {
                    let style = &self.styles[role];
                    style.apply(*role,values);
                    let mut p = style.padding;
                    p.left = p.left.max(common.left);
                    p.right = p.right.max(common.right);
                    row.padding = p;
                    values.left_margin = values.left_margin.saturating_add_unsigned(p.left);
                    values.right_margin = values.right_margin.saturating_add_unsigned(p.right);
                    values.pixels_above_lines = values.pixels_above_lines.saturating_add_unsigned(p.top);
                    values.pixels_below_lines = values.pixels_below_lines.saturating_add_unsigned(p.bottom);
                }
            }
            spans.push((range,*role));
        }
        // Split only at style boundaries. Nested emphasis composes with existing buffer tags.
        spans.sort_by_key(|(r,_)| r.start);
        let mut remaining = spans.as_slice();
        let mut current = Vec::new();
        for run in std::mem::take(runs) {
            let mut start = run.range.start;
            while start < run.range.end {
                current.retain(|(r,_): &(&Range<usize>,Role)| r.end > start);
                while let Some((&item,tail)) = remaining.split_first() {
                    if item.0.start > start { break; }
                    if item.0.end > start { current.push(item); }
                    remaining = tail;
                }
                let mut piece = run.clone();
                let mut end = remaining.first().map_or(run.range.end, |(r,_)| run.range.end.min(r.start));
                for (r, role) in &current {
                    end = end.min(r.end);
                    if *role == Role::Marker { piece.values.invisible = true; }
                    else { self.styles[role].apply(*role,&mut piece.values); }
                }
                piece.range.start = start;
                piece.range.end = end;
                runs.push(piece);
                start = end;
            }
        }
        // Retain a hit target for a hidden table delimiter or setext underline.
        if hide && runs.iter().all(|r| r.values.invisible) { values.font_scale *= 0.22; }
        if hide && row.columns > 0 {
            values.wrap_mode = TextAttributeWrap::None;
            let step = ((width - f64::from(values.left_margin) - f64::from(values.right_margin)) / row.columns as f64).max(48.0);
            values.tabs = Some(TextTabArray::pixels((1..row.columns).map(|i| (i as f64 * step).round() as i32).collect()));
            return Ok(row.pipes.clone());
        }
        Ok(Vec::new())
    }
}
