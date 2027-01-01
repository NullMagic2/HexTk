//! Module: hex_toolkit::widget::label
//! Purpose: Concrete Label widget, its class, services, render and measurement types.
//! Created: 2026-10-05
//! Architecture: Label wraps a WidgetState body in LabelInner and paints through
//! LabelRenderServices; mnemonic registration uses the focus module.

use super::*;
use crate::accessibility::AccessibleRole;
use crate::accelerator::{
    ACCEL_ALT, ACCEL_CONTROL, ACCEL_HYPER, ACCEL_META, ACCEL_MOD4, ACCEL_SHIFT, ACCEL_SUPER,
};
use crate::clipboard::{Clipboard, ClipboardClear, ClipboardFuture, ClipboardGet, ClipboardOwner};
use crate::color::ProfiledColor;
use crate::css::CssComputedStyle;
use crate::entry::EntryMovementStep;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::font::Font;
use crate::font_chooser::FontMap;
use crate::gdk_drag::{GdkDragAction, GdkDragActions};
use crate::gdk_event::{GDK_BUTTON_PRIMARY, GdkEvent, GdkEventPoint};
use crate::gdk_window::GdkWindowRegion;
use crate::geometry::{GdkRectangle, PixelRect};
use crate::gesture::{
    EventSequenceState, GESTURE_ANY_BUTTON, Gesture, GestureDrag, GestureMultiPress, GesturePress,
};
use crate::keysym::{KEYVAL_VOID_SYMBOL, lower_keyval, unicode_to_keyval};
use crate::label_decoration::{
    LabelAlignment, LabelDecoration, LabelDecorationInsets, LabelDecorationLayout,
    LabelDecorationStyle, LabelRole, LabelRuleStyle, ResolvedLabelDecorationStyle,
    SECTION_HEADING_STYLE_CLASS, paint_label_decoration,
};
use crate::menu::Menu;
use crate::scaling::ScaleFactor;
use crate::selection_data::{SelectionData, SelectionTarget, SharedTargetList, TEXT_ENCODING_TARGETS};
use crate::style_context::StyleCapture;
use crate::text_attributes::{
    TEXT_FONT_SCALE, TextAttributeKey, TextAttributeSpanBox, TextAttributesValues,
    TextDecorationMetrics, TextFontDescription, TextTagStyle, TextUnderline, TextUnderlineLine,
    resolve_text_attributes,
};
use crate::text_bidi::{BidiClass, TextBidiDirection, TextBidiParagraph, bidi_class};
use crate::text_boundaries::{TextCursorMap, TextWordDefaults, TextWordMap};
use crate::text_layout::{
    ItemizedControlPolicy, ItemizedTextLayout, ItemizedTextLineOptions, ItemizedTextSpan,
    ShapedTextLayout, ShapedTextLayoutOptions, ShapedTextWrapMode, TextEllipsisOptions,
    TextLineAlignment, TextTabStops,
};
use crate::text_markup::{TextMarkup, TextMarkupOptions};
use crate::text_run::{
    HEX_BOX_MONOSPACE_FAMILY, MissingGlyphPolicy, TextHexBoxMetrics, TextKerningPolicy,
    TextShapeDirection, TextShapingConfig, is_boxed_control,
};
use crate::vector_path::{FlattenOptions, PathBuilder, PathCommand, PathFillRule, PathPoint};
use crate::vector_render::{VectorClipRect, VectorClippedFill, VectorCompositing, VectorFill};
use crate::vector_transform::VectorTransform;
use crate::widget_layout::{
    NO_WIDGET_BASELINE, WidgetAxisSize, WidgetBaselines, WidgetLayoutDirection, WidgetRequestMode,
};
use crate::widget_paint::{
    WidgetLabelSelectionPolicy, WidgetPaintAlignment, WidgetPaintPadding, WidgetPaintPalette,
    WidgetPaintSnapshot, WidgetPaintStyle,
};
use crate::widget_path::{WidgetPathState, WidgetPathTypes};
use crate::window::{WeakWindow, Window};
use std::ops::Range;

#[inline] fn err_overflow() -> ToolkitError { ToolkitError::new(ErrorDomain::Label, ErrorKind::Overflow, "label render: overflow") }
#[inline] fn err_sel_bounds() -> ToolkitError { ToolkitError::new(ErrorDomain::Label, ErrorKind::Overflow, "label policy: selection bounds invalid") }
#[inline] fn err_missing_svc() -> ToolkitError { ToolkitError::new(ErrorDomain::Label, ErrorKind::Unavailable, "label class: missing service") }
#[inline] fn err_missing_font() -> ToolkitError { ToolkitError::new(ErrorDomain::Label, ErrorKind::NotFound, "label render: missing font description") }
#[inline] fn unsupported_policy(detail: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Label, ErrorKind::Unsupported, detail) }

fn stage<E: std::error::Error + 'static>(name: &'static str) -> impl FnOnce(E) -> ToolkitError {
    move |err| ToolkitError::message(ErrorDomain::Label, ErrorKind::InvalidArgument, format!("label render: stage (stage={name:?}, source={:?})", Rc::new(err)))
}

fn label_render_pixels(value: f64) -> Result<u32, ToolkitError> {
    if !value.is_finite() || value < 0.0 || value > f64::from(MAX_PIXEL_COUNT) { return Err(err_overflow()); }
    Ok(value.ceil() as u32)
}

pub(super) struct TextState {
    pub(super) widget: WidgetState,
    pub(super) text: RefCell<String>,
    pub(super) changed: Signal<PropertyChange<String>>,
}

impl TextState {
    pub(super) fn get(&self) -> String { self.text.borrow().clone() }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LabelWrapMode { #[default] Word, Character, WordCharacter }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LabelJustification { #[default] Left, Right, Center, Fill }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LabelSelection { pub anchor: usize, pub cursor: usize }

impl LabelSelection {
    pub fn bounds(self) -> Range<usize> { self.anchor.min(self.cursor)..self.anchor.max(self.cursor) }
    pub const fn is_empty(self) -> bool { self.anchor == self.cursor }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LabelSelectionAction {
    SelectAll,
    Clear,
    Move { count: i32, extend: bool },
    Start { extend: bool },
    End { extend: bool },
    Cursor { step: EntryMovementStep, count: i32, extend: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub struct LabelAttribute { pub start_byte: usize, pub end_byte: usize, pub style: TextTagStyle }

#[derive(Clone, Debug)]
pub struct LabelAttributes(pub(super) Arc<[LabelAttribute]>);

impl PartialEq for LabelAttributes {
    fn eq(&self, other: &Self) -> bool { Arc::ptr_eq(&self.0, &other.0) }
}

impl LabelAttributes {
    pub fn new(attributes: &[LabelAttribute]) -> Self { Self(Arc::from(attributes)) }
    pub fn entries(&self) -> &[LabelAttribute] { &self.0 }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LabelLink { pub bytes: Range<usize>, pub uri: String, pub title: Option<String>, pub visited: bool }

#[derive(Clone, Copy, Default)]
struct LabelPointer { target: Option<usize>, clicked: bool }

#[derive(Clone)]
pub(crate) struct LabelLinkPaintState { active: Option<usize>, pressed: bool, inherited: WidgetStateFlags }

impl LabelLinkPaintState {
    pub(crate) fn flags(&self, index: usize, visited: bool) -> WidgetPathState {
        let mut state = WidgetPathState::from_bits(self.inherited.bits())
            .expect("Widget and path state flags share their validated domain")
            .union(if visited { WidgetPathState::VISITED } else { WidgetPathState::LINK });
        if self.active == Some(index) {
            state = state.union(if self.pressed { WidgetPathState::ACTIVE } else { WidgetPathState::PRELIGHT });
        }
        state
    }
}

struct LabelLinkGeometry {
    source: Rc<LabelSnapshot>,
    allocation: GdkRectangle,
    regions: Vec<(usize, GdkWindowRegion)>,
}

impl LabelLinkGeometry {
    fn hit(&self, point: GdkEventPoint) -> Option<usize> {
        let (x, y) = (point.x + f64::from(self.allocation.x), point.y + f64::from(self.allocation.y));
        self.regions
            .iter()
            .find(|(_, r)| r.rectangles().iter().any(|b| x >= b.x() as f64 && x < b.right() as f64 && y >= b.y() as f64 && y < b.bottom() as f64))
            .map(|(i, _)| *i)
    }
}

pub(crate) fn label_ellipsis_options(wrap: bool, lines: i32, mode: TextEllipsizeMode) -> TextEllipsisOptions {
    TextEllipsisOptions { mode, maximum_lines_per_paragraph: Some(if wrap && lines > 0 { lines as usize } else { 1 }) }
}

const LABEL_PARAGRAPH_SEPARATORS: [char; 4] = ['\r', '\n', '\u{2028}', '\u{2029}'];

fn label_shows_separator_boxes(source: &LabelSnapshot) -> bool {
    source.single_line_mode && source.text.contains(LABEL_PARAGRAPH_SEPARATORS)
}

fn label_paragraph_starts(text: &str, single_paragraph: bool) -> Vec<usize> {
    let mut starts = vec![0];
    if single_paragraph { return starts; }
    let mut scalars = text.chars().enumerate().peekable();
    while let Some((index, scalar)) = scalars.next() {
        let next = scalars.peek().map(|(_, n)| *n);
        let ends = matches!(scalar, '\n' | '\u{2029}') || (scalar == '\r' && next != Some('\n'));
        if ends && next.is_some() { starts.push(index + 1); }
    }
    starts
}

fn label_move_logically(source: &LabelSnapshot, offset: usize, count: i32) -> Result<usize, ToolkitError> {
    let map = if source.single_line_mode {
        TextCursorMap::for_gtk_paragraph(&source.text, usize::MAX)?
    } else {
        TextCursorMap::for_gtk_text(&source.text, usize::MAX)?
    };
    Ok(map.move_cursor(offset, i64::from(count))?.scalar_offset)
}

fn label_move_words(source: &LabelSnapshot, offset: usize, count: i32) -> Result<usize, ToolkitError> {
    let starts = label_paragraph_starts(&source.text, source.single_line_mode);
    let languages = vec![None; starts.len()];
    let map = TextWordMap::for_gtk_paragraph_starts_with_defaults(
        &source.text, usize::MAX, &starts, &languages, None, &TextWordDefaults::default(),
    )?;
    let length = map.scalar_count();
    let mut pos = offset.min(length);
    for _ in 0..count.max(0) {
        if pos == length { break; }
        pos += 1;
        while pos < length && !map.flags_at(pos)?.end { pos += 1; }
    }
    for _ in count.min(0)..0 {
        if pos == 0 { break; }
        pos -= 1;
        while pos > 0 && !map.flags_at(pos)?.start { pos -= 1; }
    }
    Ok(pos)
}

fn scalar_byte(text: &str, scalar: usize) -> Option<usize> {
    text.char_indices().map(|(b, _)| b).chain([text.len()]).nth(scalar)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LabelMarkupAttributeOrigin { Parsed, Pattern }

#[derive(Clone, Debug, PartialEq)]
pub struct LabelSnapshot {
    pub label: Rc<str>,
    pub text: Rc<str>,
    pub use_underline: bool,
    pub use_markup: bool,
    pub track_visited_links: bool,
    pub links: Rc<[LabelLink]>,
    pub markup_attributes: Option<LabelAttributes>,
    pub markup_attribute_origin: LabelMarkupAttributeOrigin,
    pub angle: f64,
    pub pattern: Option<Rc<str>>,
    pub attributes: Option<LabelAttributes>,
    pub underline_positions: Rc<[usize]>,
    pub mnemonic: Option<char>,
    pub mnemonic_keyval: u32,
    pub xalign: f32,
    pub physical_xalign: bool,
    pub yalign: f32,
    pub wrap: bool,
    pub wrap_mode: LabelWrapMode,
    pub single_line_mode: bool,
    pub selectable: bool,
    pub selection: LabelSelection,
    pub ellipsize: TextEllipsizeMode,
    pub lines: i32,
    pub width_chars: i32,
    pub max_width_chars: i32,
    pub justification: LabelJustification,
    pub role: LabelRole,
    pub decoration: LabelDecoration,
    pub rule_style: LabelRuleStyle,
    pub decoration_style: LabelDecorationStyle,
}

impl LabelSnapshot {
    pub(crate) fn horizontal_fraction(&self, direction: WidgetLayoutDirection) -> f64 {
        let x = f64::from(self.xalign);
        if !self.physical_xalign && direction == WidgetLayoutDirection::RightToLeft { 1.0 - x } else { x }
    }

    fn link_at(&self, byte: usize) -> Option<usize> {
        self.links.iter().position(|l| l.bytes.start <= byte && byte <= l.bytes.end)
    }

    fn focus_link(&self) -> Option<usize> {
        self.selection.is_empty().then(|| self.link_at(scalar_byte(&self.text, self.selection.cursor)?)).flatten()
    }

    pub(crate) fn styled_attributes(&self, css: Option<&TextTagStyle>) -> Option<LabelAttributes> {
        crate::widget_paint::styled_label_attributes(css, self.effective_attributes())
    }

    pub fn effective_attributes(&self) -> Option<LabelAttributes> {
        let markup = self.markup_attributes.as_ref().filter(|l| !l.0.is_empty());
        let user = self.attributes.as_ref().filter(|l| !l.0.is_empty());
        match (markup, user) {
            (None, _) => self.attributes.clone(),
            (Some(m), None) => Some(m.clone()),
            (Some(m), Some(u)) => Some(LabelAttributes(m.0.iter().chain(u.0.iter()).cloned().collect())),
        }
    }

    pub fn effective_angle(&self) -> f64 {
        if self.selectable || !self.links.is_empty() { 0.0 } else { self.angle }
    }

    pub fn rotated_extents(&self, width: f64, height: f64) -> Result<(f64, f64), ToolkitError> {
        if !width.is_finite() || !height.is_finite() || width < 0.0 || height < 0.0 {
            return Err(ToolkitError::new(ErrorDomain::Label, ErrorKind::InvalidGeometry, "label policy: invalid width metrics"));
        }
        let (sin, cos) = match self.effective_angle() {
            0.0 | 360.0 => (0.0, 1.0),
            90.0 => (1.0, 0.0),
            180.0 => (0.0, -1.0),
            270.0 => (-1.0, 0.0),
            a => a.to_radians().sin_cos(),
        };
        let res = (width * cos.abs() + height * sin.abs(), width * sin.abs() + height * cos.abs());
        if !res.0.is_finite() || !res.1.is_finite() {
            return Err(ToolkitError::new(ErrorDomain::Label, ErrorKind::Overflow, "label policy: width overflow"));
        }
        Ok(res)
    }

    pub fn selected_text(&self) -> Result<Option<String>, ToolkitError> {
        if !self.selectable || self.selection.is_empty() { return Ok(None); }
        let b = self.selection.bounds();
        match (scalar_byte(&self.text, b.start), scalar_byte(&self.text, b.end)) {
            (Some(s), Some(e)) => Ok(Some(self.text[s..e].to_owned())),
            _ => Err(err_sel_bounds()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LabelChange { pub before: Rc<LabelSnapshot>, pub after: Rc<LabelSnapshot> }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LabelWidthMetrics { pub approximate_character_width: f64, pub approximate_digit_width: f64 }

const LABEL_WIDTH_SAMPLE_TEXT: &str = "The quick brown fox jumps over the lazy dog.";
const LABEL_WIDTH_SAMPLE_DIGITS: &str = "0123456789";

impl LabelWidthMetrics {
    pub fn from_font(
        font: Arc<Font>,
        font_size: f64,
        shaping: &TextShapingConfig,
        missing_glyphs: MissingGlyphPolicy,
    ) -> Result<Self, ToolkitError> {
        type Measured = (std::sync::Weak<Font>, u64, TextShapingConfig, MissingGlyphPolicy, LabelWidthMetrics);
        const LIMIT: usize = 32;
        static MEASURED: std::sync::OnceLock<std::sync::RwLock<Vec<Measured>>> =
            std::sync::OnceLock::new();
        let store = MEASURED.get_or_init(|| std::sync::RwLock::new(Vec::new()));
        let known = {
            let guard = store.read().unwrap_or_else(|e| e.into_inner());
            guard
                .iter()
                .find(|(f, sz, cfg, pol, _)| {
                    f.as_ptr() == Arc::as_ptr(&font)
                        && *sz == font_size.to_bits()
                        && *pol == missing_glyphs
                        && cfg == shaping
                })
                .map(|entry| entry.4)
        };
        if let Some(metrics) = known { return Ok(metrics); }
        let measure = |text: &str| -> Result<f64, ToolkitError> {
            let mut opts = ShapedTextLayoutOptions::new(
                PathPoint::new(0.0, 0.0).map_err(stage("width metric origin"))?,
                f64::from(MAX_PIXEL_COUNT),
                font_size,
                TextShapeDirection::LeftToRight,
            );
            opts.missing_glyphs = missing_glyphs;
            let layout = ShapedTextLayout::from_text_clipped(font.clone(), text, opts, shaping).map_err(stage("width metric sample"))?;
            Ok(LabelRender::layout_width(&layout))
        };
        let mut digit = 0.0_f64;
        for i in 0..LABEL_WIDTH_SAMPLE_DIGITS.len() {
            digit = digit.max(measure(&LABEL_WIDTH_SAMPLE_DIGITS[i..=i])?);
        }
        let metrics = Self {
            approximate_character_width: measure(LABEL_WIDTH_SAMPLE_TEXT)? / LABEL_WIDTH_SAMPLE_TEXT.chars().count() as f64,
            approximate_digit_width: digit,
        };
        {
            let mut m = store.write().unwrap_or_else(|e| e.into_inner());
            m.retain(|(f, ..)| f.strong_count() > 0);
            if m.len() >= LIMIT { m.remove(0); }
            m.push((Arc::downgrade(&font), font_size.to_bits(), shaping.clone(), missing_glyphs, metrics));
        }
        Ok(metrics)
    }
}

pub trait LabelServices {
    fn copy_text(&self, text: &str) -> Result<(), ToolkitError>;
    fn open_uri(&self, uri: &str) -> Result<bool, ToolkitError>;
}

#[derive(Clone)]
pub enum LabelAction {
    ActivateCurrentLink,
    CopyClipboard,
    MoveCursor(LabelSelectionAction),
    PopulatePopup(Menu),
}

#[derive(Clone)]
pub struct LabelMnemonicTarget(pub(super) Option<WidgetState>);

impl LabelMnemonicTarget {
    pub fn new(widget: Option<&WidgetState>) -> Self { Self(widget.cloned()) }
    pub fn widget(&self) -> Option<&WidgetState> { self.0.as_ref() }
}

impl PartialEq for LabelMnemonicTarget {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (None, None) => true,
            (Some(l), Some(r)) => l.shares_state_with(r),
            _ => false,
        }
    }
}
impl Eq for LabelMnemonicTarget {}

impl std::fmt::Debug for LabelMnemonicTarget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("LabelMnemonicTarget").field(&self.0.as_ref().map(|w| Rc::as_ptr(&w.inner))).finish()
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum LabelCommit { Value, Source, Attributes, Justification, HorizontalAlignment }

const LABEL_CANONICAL_NOTIFY_DETAILS: &[&str] = &[
    "label", "use-markup", "use-underline", "mnemonic-keyval", "mnemonic-widget",
    "track-visited-links", "angle", "pattern", "attributes", "xalign", "yalign",
    "wrap", "wrap-mode", "single-line-mode", "selectable", "cursor-position",
    "selection-bound", "ellipsize", "lines", "width-chars", "max-width-chars", "justify",
];

const LABEL_TRAILING_NOTIFY_DETAILS: [&str; 11] = [
    "mnemonic-keyval", "track-visited-links", "angle", "wrap", "wrap-mode",
    "single-line-mode", "ellipsize", "lines", "width-chars", "max-width-chars", "justify",
];

fn snapshot_prop_changed(a: &LabelSnapshot, b: &LabelSnapshot, name: &str) -> bool {
    let ep = |s: &LabelSnapshot, v: usize| if s.selectable { v } else { 0 };
    match name {
        "label" => a.label != b.label,
        "mnemonic-keyval" => a.mnemonic_keyval != b.mnemonic_keyval,
        "use-underline" => a.use_underline != b.use_underline,
        "use-markup" => a.use_markup != b.use_markup,
        "track-visited-links" => a.track_visited_links != b.track_visited_links,
        "angle" => a.angle != b.angle,
        "pattern" => a.pattern != b.pattern,
        "attributes" => a.attributes != b.attributes,
        "xalign" => a.xalign != b.xalign || a.physical_xalign != b.physical_xalign,
        "yalign" => a.yalign != b.yalign,
        "wrap" => a.wrap != b.wrap,
        "wrap-mode" => a.wrap_mode != b.wrap_mode,
        "single-line-mode" => a.single_line_mode != b.single_line_mode,
        "selectable" => a.selectable != b.selectable,
        "cursor-position" => ep(a, a.selection.cursor) != ep(b, b.selection.cursor),
        "selection-bound" => ep(a, a.selection.anchor) != ep(b, b.selection.anchor),
        "ellipsize" => a.ellipsize != b.ellipsize,
        "lines" => a.lines != b.lines,
        "width-chars" => a.width_chars != b.width_chars,
        "max-width-chars" => a.max_width_chars != b.max_width_chars,
        "justify" => a.justification != b.justification,
        _ => false,
    }
}

impl Label {
    pub fn activate_link(&self, uri: &str) -> Result<bool, ToolkitError> {
        let uri = uri.to_owned();
        if self.inner.activate_link.emit_handled(&uri).is_some() { return Ok(true); }
        self.activate_link_default(&uri)
    }

    pub fn activate_current_link(&self) -> Result<(), ToolkitError> {
        self.emit_label_action(LabelAction::ActivateCurrentLink)
    }

    pub fn get_current_uri(&self) -> Option<String> {
        let source = self.snapshot();
        let ptr = self.inner.pointer.get();
        let index = if ptr.clicked { ptr.target } else { source.focus_link() };
        index.and_then(|i| source.links.get(i)).map(|l| l.uri.clone())
    }

    pub(crate) fn link_paint_state(&self) -> LabelLinkPaintState {
        let ptr = self.inner.pointer.get();
        LabelLinkPaintState { active: ptr.target, pressed: ptr.clicked, inherited: self.widget().get_state_flags() }
    }

    pub fn update_link_pointer(&self, byte: Option<usize>) -> Result<bool, ToolkitError> {
        let source = self.snapshot();
        if byte.is_some_and(|b| !source.text.is_char_boundary(b)) { return Err(err_sel_bounds()); }
        let target = byte.filter(|_| source.selection.is_empty()).and_then(|b| source.link_at(b));
        if self.inner.pointer.get().target != target {
            self.inner.pointer.set(LabelPointer { target, clicked: false });
            self.widget().queue_draw()?;
        }
        Ok(target.is_some())
    }

    pub fn set_link_pointer_pressed(&self, pressed: bool) -> Result<bool, ToolkitError> {
        let mut ptr = self.inner.pointer.get();
        if pressed && ptr.target.is_none() { return Ok(false); }
        ptr.clicked = pressed;
        self.inner.pointer.set(ptr);
        self.widget().queue_draw()?;
        Ok(true)
    }

    pub fn release_link_pointer(&self) -> Result<bool, ToolkitError> {
        let source = self.snapshot();
        let ptr = self.inner.pointer.get();
        let Some(index) = ptr.target.filter(|_| ptr.clicked) else { return Ok(false); };
        if !source.selection.is_empty() { return Ok(false); }
        let result = self.activate_link(&source.links[index].uri).and_then(|handled| {
            self.finish_link_activation(&source, index, handled)?;
            Ok(handled)
        });
        let mut ptr = self.inner.pointer.get();
        ptr.clicked = false;
        self.inner.pointer.set(ptr);
        if !self.widget().is_destroyed() { let _ = self.widget().queue_draw(); }
        result
    }

    pub fn set_link_cursor(&self, index: usize) -> Result<(), ToolkitError> {
        let source = self.snapshot();
        let cursor = source.links.get(index).and_then(|l| source.text.get(..l.bytes.start)).ok_or_else(err_sel_bounds)?.chars().count();
        let mut next = (*source).clone();
        next.selection = LabelSelection { anchor: cursor, cursor };
        self.commit(next)
    }

    pub(crate) fn activate_current_link_default(&self) -> Result<(), ToolkitError> {
        let source = self.snapshot();
        if let Some(index) = source.focus_link() {
            let handled = self.activate_link(&source.links[index].uri)?;
            return self.finish_link_activation(&source, index, handled);
        }
        let Some(window) = self.widget().containing_window()? else { return Ok(()); };
        let default = window.get_default_widget().map(|t| t.widget_state());
        let is_default = default.as_ref().is_some_and(|t| t.shares_state_with(self.widget()));
        let is_focus = window.get_focus().is_some_and(|t| t.widget_state().shares_state_with(self.widget()));
        if !is_default && !(is_focus && default.as_ref().is_none_or(|t| !t.is_effectively_sensitive())) {
            window.activate_default();
        }
        Ok(())
    }

    fn finish_link_activation(&self, source: &LabelSnapshot, index: usize, handled: bool) -> Result<(), WidgetError> {
        let current = self.snapshot();
        if !handled
            || self.widget().is_destroyed()
            || !current.track_visited_links
            || !Rc::ptr_eq(&source.text, &current.text)
            || !Rc::ptr_eq(&source.links, &current.links)
            || source.links.get(index).is_none_or(|l| l.visited)
        {
            return Ok(());
        }
        let mut links = current.links.to_vec();
        links[index].visited = true;
        let mut next = (*current).clone();
        next.links = Rc::from(links);
        self.commit(next)
    }

    pub fn activate_link_default(&self, _uri: &str) -> Result<bool, ToolkitError> { Err(err_missing_svc()) }

    pub(crate) fn copy_clipboard_default(&self) -> Result<(), ToolkitError> {
        if self.selected_text()?.is_some() { return Err(err_missing_svc()); }
        Ok(())
    }

    pub fn emit_label_action(&self, action: LabelAction) -> Result<(), ToolkitError> {
        match action {
            LabelAction::ActivateCurrentLink => self.activate_current_link_default(),
            LabelAction::CopyClipboard => self.copy_clipboard_default(),
            LabelAction::MoveCursor(a) => self.selection_action(a),
            LabelAction::PopulatePopup(_) => Ok(()),
        }
    }

    pub fn connect_activate_link(&self, cb: impl Fn(&String) -> bool + 'static) -> HandlerId {
        self.inner.activate_link.connect(cb)
    }

    pub fn connect_property_notify(&self, cb: impl Fn(&'static str) + 'static) -> HandlerId {
        self.widget().connect_notify_details(LABEL_CANONICAL_NOTIFY_DETAILS, move |e| cb(e.name))
    }
}

pub struct LabelRenderServices {
    pub shaping: TextShapingConfig,
    pub width_metrics: Option<LabelRenderWidthMetrics>,
    pub flatten: FlattenOptions,
    pub missing_glyphs: MissingGlyphPolicy,
    pub selection: WidgetLabelSelectionPolicy,
}

pub type WidgetTextRenderServices = LabelRenderServices;

pub struct LabelRenderWidthMetrics {
    pub font: Arc<Font>,
    pub font_size: f64,
    pub metrics: LabelWidthMetrics,
}

impl LabelRenderServices {
    pub fn new(shaping: TextShapingConfig) -> Self {
        Self {
            shaping,
            width_metrics: None,
            flatten: FlattenOptions::default(),
            missing_glyphs: MissingGlyphPolicy::Reject,
            selection: WidgetLabelSelectionPolicy::Hidden,
        }
    }
}

pub enum LabelLayout {
    Shaped(ShapedTextLayout),
    Itemized(ItemizedTextLayout),
}

#[derive(Default)]
struct LabelLayoutCache {
    natural: Option<MeasuredLabel>,
    constrained: Option<MeasuredLabel>,
    paint: Option<Rc<PaintedLabel>>,
}

struct MeasuredLabel {
    source: Rc<LabelSnapshot>,
    font: Arc<Font>,
    shaping: TextShapingConfig,
    layout: Rc<ShapedTextLayout>,
}

struct PaintedLabel {
    source: Rc<LabelSnapshot>,
    services: Arc<LabelRenderServices>,
    font: Arc<Font>,
    base_font: Arc<Font>,
    description: TextFontDescription,
    css: CssComputedStyle,
    bounds: PixelRect,
    baseline: i32,
    direction: WidgetLayoutDirection,
    scale: ScaleFactor,
    flags: WidgetStateFlags,
    fills: Vec<VectorClippedFill>,
    linear: bool,
    text_rect: Option<[f64; 4]>,
    theme_gen: u64,
    effects_gen: u64,
}

struct LabelRender {
    label: Label,
    source: Rc<LabelSnapshot>,
    services: Arc<LabelRenderServices>,
    style: StyleCapture,
    base_font_description: TextFontDescription,
    base_font: Arc<Font>,
    base_font_size: f64,
    font: Arc<Font>,
    font_size: f64,
    shaping: TextShapingConfig,
    direction: TextShapeDirection,
    rich: Option<LabelRichText>,
}

impl LabelRender {
    fn new(label: Label) -> Result<Self, ToolkitError> {
        let source = label.snapshot();
        let services = label.effective_render_services()?.ok_or_else(|| {
            ToolkitError::new(ErrorDomain::Label, ErrorKind::Unavailable, "label render: missing services")
        })?;
        if source.text.contains('\0') { return Err(unsupported_policy("embedded NUL")); }
        let widget = label.widget();
        widget.validate_pending_style().and_then(|()| widget.ensure_style()).map_err(stage("style admission"))?;
        let context = widget.get_style_context().map_err(stage("style context"))?;
        let (description, style) = context.font_and_capture(context.get_state(), true).map_err(stage("font description"))?;
        let description = description.ok_or_else(err_missing_font)?;
        let font_map = widget.effective_font_map()?.ok_or_else(|| {
            ToolkitError::new(ErrorDomain::Label, ErrorKind::NotFound, "label render: missing font map")
        })?;
        let base_font = font_map.resolve(&description).map_err(stage("font catalog"))?.font();
        let base_font_size = f64::from(description.size) / f64::from(TEXT_FONT_SCALE);
        if !description.absolute_size || !base_font_size.is_finite() || base_font_size <= 0.0 {
            return Err(unsupported_policy("unresolved logical font size"));
        }
        let resolved = crate::widget_paint::resolve_label_paint_attributes(
            source.styled_attributes(style.computed().text_attributes().as_ref()).as_ref(),
            &source.text,
            Some(&description),
        );
        let direction = widget_text_render_direction(&source.text, widget.direction());
        let rotated = source.effective_angle() != 0.0;
        let attributed = resolved.as_ref().is_err_and(|e| {
            let s = format!("{e:?}");
            s.contains("LabelAttributesUnsupported") || s.contains("label attributes unsupported")
        }) || direction.as_ref().is_err_and(|e| e.is(ErrorKind::Unsupported))
            || rotated && (source.wrap || source.ellipsize != TextEllipsizeMode::None)
            || (!source.links.is_empty() || source.selectable) && source.ellipsize != TextEllipsizeMode::None
            || source.text.contains('\t')
            || source.text.contains(is_boxed_control)
            || label_shows_separator_boxes(&source);
        if attributed {
            let rich = LabelRichText::new(&label, &source, &description, base_font_size, font_map, &services)?;
            return Ok(Self {
                label, source, style, base_font_description: description, font: base_font.clone(),
                base_font, base_font_size, font_size: base_font_size, shaping: services.shaping.clone(),
                services, direction: TextShapeDirection::LeftToRight, rich: Some(rich),
            });
        }
        let resolved = resolved.map_err(stage("text attributes"))?;
        let direction = direction?;
        let font = if resolved.selects_font {
            font_map.resolve(resolved.values.font.as_ref().ok_or_else(err_missing_font)?).map_err(stage("attribute font catalog"))?.font()
        } else {
            base_font.clone()
        };
        let font_size = crate::widget_paint::label_paint_font_size(base_font_size, &resolved.values, resolved.size_set)
            .map_err(stage("attribute font size"))?;
        let shaping = resolved.values.shaping_configuration(&services.shaping);
        Ok(Self {
            label, source, services, style, base_font_description: description,
            base_font, base_font_size, font, font_size, shaping, direction, rich: None,
        })
    }

    fn decoration_resolved(&self) -> ResolvedLabelDecorationStyle {
        ResolvedLabelDecorationStyle::current(self.source.role, &self.source.decoration_style)
    }

    fn decoration_insets(&self) -> LabelDecorationInsets {
        if self.source.decoration.is_none() {
            return LabelDecorationInsets::default();
        }
        let resolved = self.decoration_resolved();
        LabelDecorationInsets::for_decoration(self.source.decoration, self.source.rule_style, &resolved)
    }

    fn insets(&self) -> Result<[i32; 4], ToolkitError> {
        let css = self.style.computed();
        let deco = self.decoration_insets();
        let deco_sides = [deco.left, deco.top, deco.right, deco.bottom];
        let mut out = [0; 4];
        for ((dst, pad), extra) in out
            .iter_mut()
            .zip([css.padding.left, css.padding.top, css.padding.right, css.padding.bottom])
            .zip(deco_sides)
        {
            *dst = pad
                .checked_add(css.border_width)
                .and_then(|v| i32::try_from(v).ok())
                .and_then(|v| v.checked_add(extra))
                .ok_or_else(err_overflow)?;
        }
        Ok(out)
    }

    fn padding(&self) -> Result<WidgetPaintPadding, ToolkitError> {
        let [left, top, right, bottom] = self.insets()?;
        Ok(WidgetPaintPadding { left: left as u32, top: top as u32, right: right as u32, bottom: bottom as u32 })
    }

    fn bounds(&self) -> Result<PixelRect, ToolkitError> {
        let a = self.label.widget().allocation();
        let ext = |v: i32| u32::try_from(v).map_err(|_| err_overflow());
        PixelRect::new(i64::from(a.x), i64::from(a.y), ext(a.width)?, ext(a.height)?).map_err(stage("allocation bounds"))
    }

    fn measured_layout(&self, width: Option<f64>) -> Result<Rc<ShapedTextLayout>, ToolkitError> {
        let width = width.filter(|_| self.source.wrap || self.source.ellipsize != TextEllipsizeMode::None);
        let cache = &self.label.inner.layouts;
        {
            let slots = cache.borrow();
            let slot = if width.is_some() { &slots.constrained } else { &slots.natural };
            if let Some(entry) = slot {
                let o = entry.layout.options();
                if Rc::ptr_eq(&entry.source, &self.source)
                    && Arc::ptr_eq(&entry.font, &self.font)
                    && entry.shaping == self.shaping
                    && o.width == width.unwrap_or(f64::from(MAX_PIXEL_COUNT))
                    && o.font_size == self.font_size
                    && o.direction == self.direction
                    && o.missing_glyphs == self.services.missing_glyphs
                {
                    return Ok(entry.layout.clone());
                }
            }
        }
        let layout = Rc::new(self.layout(width)?);
        let entry = MeasuredLabel { source: self.source.clone(), font: self.font.clone(), shaping: self.shaping.clone(), layout: layout.clone() };
        let mut slots = cache.borrow_mut();
        if width.is_some() { slots.constrained = Some(entry); } else { slots.natural = Some(entry); }
        Ok(layout)
    }

    fn wrap_mode(&self, has_width: bool) -> ShapedTextWrapMode {
        if !self.source.wrap || !has_width { return ShapedTextWrapMode::None; }
        match self.source.wrap_mode {
            LabelWrapMode::Word => ShapedTextWrapMode::Word,
            LabelWrapMode::Character => ShapedTextWrapMode::Cluster,
            LabelWrapMode::WordCharacter => ShapedTextWrapMode::WordCluster,
        }
    }

    fn layout(&self, width: Option<f64>) -> Result<ShapedTextLayout, ToolkitError> {
        let flexible = self.source.wrap || self.source.ellipsize != TextEllipsizeMode::None;
        let origin = PathPoint::new(0.0, 0.0).map_err(stage("layout origin"))?;
        let mut options = ShapedTextLayoutOptions::new(origin, width.filter(|_| flexible).unwrap_or(f64::from(MAX_PIXEL_COUNT)), self.font_size, self.direction);
        options.missing_glyphs = self.services.missing_glyphs;
        options.wrap = self.wrap_mode(width.is_some());
        let layout = if width.is_some() && self.source.ellipsize != TextEllipsizeMode::None {
            let ellipsis = label_ellipsis_options(self.source.wrap, self.source.lines, self.source.ellipsize);
            ShapedTextLayout::from_text_ellipsized_clipped(self.font.clone(), &self.source.text, options, &self.shaping, ellipsis)
        } else {
            ShapedTextLayout::from_text_clipped(self.font.clone(), &self.source.text, options, &self.shaping)
        }
        .map_err(stage("text layout"))?;
        if self.source.justification == LabelJustification::Fill {
            return layout.justified().map_err(stage("fill justification"));
        }
        Ok(layout)
    }

    fn layout_width(layout: &ShapedTextLayout) -> f64 {
        layout.lines().iter().map(|l| l.width()).fold(0.0, f64::max)
    }

    fn horizontal(&self) -> Result<RequestedSize, ToolkitError> {
        let metrics = match &self.services.width_metrics {
            Some(m) if Arc::ptr_eq(&m.font, &self.base_font) && m.font_size == self.base_font_size => m.metrics,
            _ if self.source.width_chars < 0 && self.source.max_width_chars < 0 => LabelWidthMetrics { approximate_character_width: 0.0, approximate_digit_width: 0.0 },
            _ => LabelWidthMetrics::from_font(self.base_font.clone(), self.base_font_size, &self.services.shaping, self.services.missing_glyphs)?,
        };
        self.label
            .horizontal_request(metrics, |w| Ok::<f64, ToolkitError>(Self::layout_width(self.measured_layout(w)?.as_ref())))
            .map_err(stage("horizontal request"))
    }

    fn measure(&self, axis: WidgetLayoutAxis, for_size: i32) -> Result<(WidgetAxisSize, i32), ToolkitError> {
        if for_size < -1 { return Err(unsupported_policy("negative constraint")); }
        if let Some(rich) = &self.rich { return self.rich_measure(rich, axis, for_size); }
        let [left, top, right, bottom] = self.insets()?;
        let css = self.style.computed();
        if self.source.effective_angle() != 0.0 {
            let horizontal = self.horizontal()?;
            let height = self.measured_layout(None)?.height();
            let extents = |w: u32| self.source.rotated_extents(f64::from(w), height).map_err(stage("rotated extents"));
            let (min_e, nat_e) = (extents(horizontal.minimum())?, extents(horizontal.natural())?);
            let (min_v, nat_v, css_min, insets) = match axis {
                WidgetLayoutAxis::Horizontal => (min_e.0, nat_e.0, css.minimum_width, left.checked_add(right)),
                WidgetLayoutAxis::Vertical => (min_e.1, nat_e.1, css.minimum_height, top.checked_add(bottom)),
            };
            let insets = insets.ok_or_else(err_overflow)?;
            let sz = |v| i32::try_from(label_render_pixels(v)?.max(css_min)).ok().and_then(|v| v.checked_add(insets)).ok_or_else(err_overflow);
            return Ok((WidgetAxisSize { minimum: sz(min_v)?, natural: sz(nat_v)? }, NO_WIDGET_BASELINE));
        }
        let (minimum, natural, css_min, along, baseline) = match axis {
            WidgetLayoutAxis::Horizontal => {
                let horizontal = self.horizontal()?;
                (horizontal.minimum(), horizontal.natural(), css.minimum_width, left.checked_add(right), -1)
            }
            WidgetLayoutAxis::Vertical => {
                // A height request doesn't need another minimum-width layout.
                // Only wrap or ellipsize if the natural lines don't fit.
                let natural = self.measured_layout(None)?;
                let flexible = self.source.wrap || self.source.ellipsize != TextEllipsizeMode::None;
                let width = if flexible && for_size >= 0 {
                    Some(f64::from(for_size.saturating_sub(left).saturating_sub(right).max(0)))
                } else if flexible && self.source.max_width_chars >= 0 {
                    Some(f64::from(self.horizontal()?.natural()))
                } else { None };
                let layout = match width {
                    Some(w) if w < Self::layout_width(&natural) => self.measured_layout(Some(w))?,
                    _ => natural,
                };
                let height = label_render_pixels(layout.height())?;
                let baseline = label_render_pixels(layout.line_metrics().ascent.floor())?
                    .checked_add(top as u32)
                    .and_then(|v| i32::try_from(v).ok())
                    .ok_or_else(err_overflow)?;
                (height, height, css.minimum_height, top.checked_add(bottom), baseline)
            }
        };
        let along = along.ok_or_else(err_overflow)?;
        let add = |v: u32| i32::try_from(v.max(css_min)).ok().and_then(|v| v.checked_add(along)).ok_or_else(err_overflow);
        let mut size = WidgetAxisSize { minimum: add(minimum)?, natural: add(natural)? };
        if axis == WidgetLayoutAxis::Vertical {
            let deco_min = self.decoration_insets().min_height;
            if deco_min > 0 {
                let min_h = i32::try_from(deco_min).map_err(|_| err_overflow())?;
                size.minimum = size.minimum.max(min_h);
                size.natural = size.natural.max(min_h);
            }
        }
        Ok((size, baseline))
    }

    fn link_regions(&self, layout: Option<&ShapedTextLayout>) -> Result<Vec<(usize, GdkWindowRegion)>, ToolkitError> {
        if self.source.effective_angle() != 0.0 { return Err(unsupported_policy("rotated hyperlink hit geometry")); }
        let Some(layout) = layout else {
            return if self.source.text.is_empty() { Ok(Vec::new()) } else { Err(unsupported_policy("missing shaped hyperlink layout")) };
        };
        if layout.lines().iter().any(|l| l.ellipsis().is_some()) {
            return Err(unsupported_policy("ellipsized hyperlink hit geometry"));
        }
        let mut regions = Vec::with_capacity(self.source.links.len());
        for (index, link) in self.source.links.iter().enumerate() {
            let start = i32::try_from(link.bytes.start).map_err(|_| err_overflow())?;
            let end = i32::try_from(link.bytes.end).map_err(|_| err_overflow())?;
            regions.push((index, layout.get_source_clip_region(&[start..end]).map_err(stage("hyperlink layout region"))?));
        }
        Ok(regions)
    }

    fn geometry(&self, regions: Vec<(usize, GdkWindowRegion)>) -> LabelLinkGeometry {
        LabelLinkGeometry { source: self.source.clone(), allocation: self.label.widget().allocation(), regions }
    }

    fn content(&self) -> Result<(PixelRect, PixelRect), ToolkitError> {
        self.style.computed().check_uniform_border_paint().map_err(stage("layout border geometry"))?;
        let bounds = self.bounds()?;
        let content = crate::widget_paint::inset(bounds, self.padding()?).map_err(stage("layout content"))?;
        Ok((bounds, content))
    }

    fn placed_layout(&self) -> Result<ShapedTextLayout, ToolkitError> {
        let (bounds, content) = self.content()?;
        let layout = self.layout(Some(f64::from(content.width())))?;
        crate::widget_paint::position_label_shaped_layout(
            &self.source, self.label.widget().direction(), bounds, content, self.label.widget().allocated_baseline(), layout,
        )
        .map_err(stage("layout placement"))
    }

    fn located_layout(&self) -> Result<(ShapedTextLayout, PathPoint), ToolkitError> {
        let origin = PathPoint::new(0.0, 0.0).map_err(stage("layout origin"))?;
        if self.rich.is_some() { return Err(unsupported_policy("single-run layout of attributed text")); }
        if self.source.effective_angle() == 0.0 {
            let placed = self.placed_layout()?;
            let device = placed.options().origin;
            return Ok((placed.positioned(origin).map_err(stage("layout origin"))?, device));
        }
        let (_, content) = self.content()?;
        let layout = self.layout(Some(f64::from(content.width())))?;
        crate::widget_paint::rotated_label_layout(&self.source, self.label.widget().direction(), content, layout)
            .map_err(stage("rotated layout placement"))
    }

    fn link_geometry(&self) -> Result<LabelLinkGeometry, ToolkitError> {
        if let Some(rich) = &self.rich {
            let placement = self.rich_placement(rich)?;
            return Ok(self.geometry(self.rich_link_regions(&placement)?));
        }
        if self.source.effective_angle() != 0.0 {
            return self.link_regions(None).map(|r| self.geometry(r));
        }
        let layout = self.placed_layout()?;
        Ok(self.geometry(self.link_regions(Some(&layout))?))
    }

    fn fallback_text_rect(&self, bounds: PixelRect) -> Result<[f64; 4], ToolkitError> {
        let content = crate::widget_paint::inset(bounds, self.padding()?).map_err(stage("layout content"))?;
        let xalign = self.source.horizontal_fraction(self.label.widget().direction());
        let x = content.x() as f64 + f64::from(content.width()) * xalign;
        let y = content.y() as f64 + f64::from(content.height()) * f64::from(self.source.yalign);
        Ok([x, y, 0.0, 0.0])
    }

    fn decoration_layout(&self) -> Result<Option<LabelDecorationLayout>, ToolkitError> {
        if self.source.decoration.is_none() || self.source.effective_angle() != 0.0 {
            return Ok(None);
        }
        let bounds = self.bounds()?;
        if bounds.is_empty() {
            return Ok(None);
        }
        let [tx, ty, tw, th] = if let Some(rich) = &self.rich {
            let placement = self.rich_placement(rich)?;
            let [lx, lw, lh] = Self::rich_extents(&placement.layout);
            [placement.origin.0 as f64 + lx, placement.origin.1 as f64, lw, lh]
        } else if self.source.text.is_empty() {
            self.fallback_text_rect(bounds)?
        } else {
            let placed = self.placed_layout()?;
            let origin = placed.options().origin;
            [origin.x(), origin.y(), Self::layout_width(&placed), placed.height()]
        };
        let resolved = self.decoration_resolved();
        Ok(Some(LabelDecorationLayout::compute(
            self.source.decoration,
            self.label.widget().direction(),
            bounds,
            tx,
            ty,
            tw,
            th,
            self.source.rule_style,
            &resolved,
        )))
    }

    fn paint_frame(
        &self,
        draw: &WidgetDraw,
        bounds: PixelRect,
        text_rect: Option<[f64; 4]>,
        text: &[VectorClippedFill],
        linear: bool,
    ) -> Result<(), ToolkitError> {
        let css = self.style.computed();
        let context = WidgetDrawContext {
            clip: draw.context.clip.intersection(bounds).expect("visible bounds were checked above"),
            ..draw.context.clone()
        };
        let has_bg = css.background.alpha() > 0.0 || css.background_image.is_some();
        let has_border = css.border_width != 0 && css.border.alpha() > 0.0;
        let mut fills = Vec::new();
        if has_bg || has_border {
            if !css.border_radii.is_right_angled() || css.background_image.is_some() {
                crate::css_paint::paint_css_box(&css, &context, bounds).map_err(stage("background paint"))?;
            } else {
                let fill = |rect, color| crate::widget_paint::rectangle_fill(rect, color, self.services.flatten).map(|fill| VectorClippedFill { fill, clip: None });
                if css.background.alpha() > 0.0 { fills.push(fill(bounds, css.background).map_err(stage("background paint"))?); }
                if has_border {
                    for edge in crate::css_paint::border_strip_rects(bounds, css.border_width).map_err(stage("border bounds"))?.into_iter().flatten() {
                        fills.push(fill(edge, css.border).map_err(stage("border paint"))?);
                    }
                }
            }
        }
        let has_deco = !self.source.decoration.is_none() && self.source.effective_angle() == 0.0;
        if has_deco {
            if !fills.is_empty() {
                context
                    .paint_vector_fills_with_compositing(&fills, VectorCompositing::QuantizedLayers)
                    .map_err(stage("background paint"))?;
                fills.clear();
            }
            let [tx, ty, tw, th] = match text_rect {
                Some(rect) => rect,
                None => self.fallback_text_rect(bounds)?,
            };
            let resolved = self.decoration_resolved();
            let deco_layout = LabelDecorationLayout::compute(
                self.source.decoration,
                self.label.widget().direction(),
                bounds,
                tx,
                ty,
                tw,
                th,
                self.source.rule_style,
                &resolved,
            );
            paint_label_decoration(&context, &deco_layout, self.source.rule_style, &resolved)
                .map_err(stage("label decoration"))?;
        }
        if !linear && context.paint_text_masks(&fills, text).map_err(stage("grayscale text"))? {
            return Ok(());
        }
        fills.extend_from_slice(text);
        let mode = if linear { VectorCompositing::LinearSamples } else { VectorCompositing::QuantizedLayers };
        context.paint_vector_fills_with_compositing(&fills, mode).map_err(stage("vector paint"))
    }

    fn draw(&self, draw: &WidgetDraw, ink: Option<ProfiledColor>) -> Result<(), ToolkitError> {
        let bounds = self.bounds()?;
        if bounds.is_empty() || draw.context.clip.intersection(bounds).is_none() { return Ok(()); }
        let mut css = self.style.computed();
        if let Some(color) = ink { css.color = color; }
        css.check_uniform_border_paint().map_err(stage("border colors"))?;
        let palette = WidgetPaintPalette { background: css.background, border: css.border, text: css.color };
        let style = WidgetPaintStyle {
            normal: palette, disabled: palette, active: palette, active_disabled: palette,
            border_width: 0, padding: self.padding()?, font_size: self.base_font_size,
            horizontal: WidgetPaintAlignment::Start, vertical: WidgetPaintAlignment::Start,
            missing_glyphs: self.services.missing_glyphs, kerning: TextKerningPolicy::Disabled,
        };
        if let Some(rich) = &self.rich {
            let placement = self.rich_placement(rich)?;
            let [lx, lw, lh] = Self::rich_extents(&placement.layout);
            let text_rect = Some([placement.origin.0 as f64 + lx, placement.origin.1 as f64, lw, lh]);
            let (text, linear) = self.rich_fills(rich, &placement)?;
            let geometry = (!self.source.links.is_empty()).then(|| self.rich_link_regions(&placement).ok().map(|r| self.geometry(r))).flatten();
            self.paint_frame(draw, bounds, text_rect, &text, linear)?;
            self.label.inner.link_geometry.replace(geometry);
            return Ok(());
        }
        let widget = self.label.widget();
        let theme_gen = crate::theme::theme_generation();
        let effects_gen = crate::effects::effect_generation();
        let reusable = !self.source.selectable && self.source.links.is_empty();
        if reusable
            && let Some(last) = self.label.inner.layouts.borrow().paint.clone()
            && Rc::ptr_eq(&last.source, &self.source)
            && Arc::ptr_eq(&last.services, &self.services)
            && Arc::ptr_eq(&last.font, &self.font)
            && Arc::ptr_eq(&last.base_font, &self.base_font)
            && last.bounds == bounds
            && last.baseline == widget.allocated_baseline()
            && last.direction == widget.direction()
            && last.flags == widget.get_state_flags()
            && last.scale == draw.context.device_scale()
            && last.description == self.base_font_description
            && last.css == css
            && (self.source.decoration.is_none() || (last.theme_gen == theme_gen && last.effects_gen == effects_gen))
        {
            return self.paint_frame(draw, bounds, last.text_rect, &last.fills, last.linear);
        }
        let painted = WidgetPaintSnapshot::capture_label_with_direction(&self.label, bounds, widget.direction())
            .map_err(stage("paint capture"))?
            .with_label_baseline(if self.source.effective_angle() == 0.0 { widget.allocated_baseline() } else { NO_WIDGET_BASELINE })
            .with_label_font_description(&self.base_font_description)
            .map_err(stage("paint font description"))?
            .paint_label_shaped_with_selection(
                self.font.clone(), style, self.services.flatten, self.direction, &self.services.shaping, 0.0, self.selection_policy()?,
            )
            .map_err(stage("text paint"))?;
        let text_rect = painted.shaped_text_layout().map(|layout| {
            let origin = layout.options().origin;
            [origin.x(), origin.y(), Self::layout_width(layout), layout.height()]
        });
        let text: Vec<_> = painted
            .fills()
            .iter()
            .enumerate()
            .map(|(i, f)| VectorClippedFill { fill: f.clone(), clip: painted.clips().and_then(|c| c.get(i)).copied().flatten() })
            .collect();
        let linear = painted.requires_linear_samples();
        self.paint_frame(draw, bounds, text_rect, &text, linear)?;
        if reusable {
            self.label.inner.layouts.borrow_mut().paint = Some(Rc::new(PaintedLabel {
                source: self.source.clone(), services: self.services.clone(), font: self.font.clone(),
                base_font: self.base_font.clone(), description: self.base_font_description.clone(),
                css, bounds, baseline: widget.allocated_baseline(), direction: widget.direction(),
                scale: draw.context.device_scale(), flags: widget.get_state_flags(), fills: text, linear,
                text_rect, theme_gen, effects_gen,
            }));
        }
        let geometry = (!self.source.links.is_empty())
            .then(|| self.link_regions(painted.shaped_text_layout()).ok().map(|r| self.geometry(r)))
            .flatten();
        self.label.inner.link_geometry.replace(geometry);
        Ok(())
    }
}

const ROTATION_ELLIPSIZE_PADDING: f64 = 2.0;
const FALLBACK_UNDERLINE_EMS: f64 = 14.0;
const FALLBACK_STRIKETHROUGH_EMS: f64 = 4.0;
const RIGHT_ANGLE_TOLERANCE: f64 = 0.01;

struct LabelRichText {
    font_map: FontMap,
    intervals: Vec<(Range<usize>, TextAttributesValues)>,
    spans: Vec<ItemizedTextSpan>,
    controls: ItemizedControlPolicy,
}

impl LabelRichText {
    fn new(
        label: &Label,
        source: &LabelSnapshot,
        description: &TextFontDescription,
        base_font_size: f64,
        font_map: FontMap,
        services: &LabelRenderServices,
    ) -> Result<Self, ToolkitError> {
        let text: &str = &source.text;
        let css = label.widget().get_style_context().ok().and_then(|c| c.capture().ok()).and_then(|c| c.computed().text_attributes());
        let attributes = source.styled_attributes(css.as_ref());
        let entries = attributes.as_ref().map_or(&[][..], |l| l.entries());
        let mut cuts = vec![0, text.len()];
        let mut styles = Vec::new();
        for entry in entries {
            let (start, end) = (entry.start_byte.min(text.len()), entry.end_byte.min(text.len()));
            if start >= end { continue; }
            if !text.is_char_boundary(start) || !text.is_char_boundary(end) {
                return Err(unsupported_policy("attribute range outside UTF-8"));
            }
            cuts.extend([start, end]);
            styles.push((start..end, Rc::new(entry.style.clone())));
        }
        let mut mnemonic_bytes = Vec::new();
        if label.mnemonics_visible() && label.widget().setting_boolean("gtk-enable-mnemonics", true) && label.widget().is_effectively_sensitive() {
            let scalar_bytes: Vec<_> = text.char_indices().map(|(b, ch)| b..b + ch.len_utf8()).collect();
            for &pos in source.underline_positions.iter() {
                if let Some(bytes) = scalar_bytes.get(pos) {
                    cuts.extend([bytes.start, bytes.end]);
                    mnemonic_bytes.push(bytes.clone());
                }
            }
        }
        cuts.sort_unstable();
        cuts.dedup();
        let base = TextAttributesValues { font: Some(description.clone()), ..TextAttributesValues::default() };
        let (mut intervals, mut spans) = (Vec::new(), Vec::new());
        if !text.is_empty() {
            for pair in cuts.windows(2) {
                let bytes = pair[0]..pair[1];
                let active: Vec<_> = styles.iter().filter(|(r, _)| r.start <= bytes.start && r.end >= bytes.end).map(|(_, s)| s.clone()).collect();
                let mut values = resolve_text_attributes(&base, &active).map_err(stage("text attributes"))?;
                if mnemonic_bytes.contains(&bytes) { values.underline = TextUnderline::Low; }
                let size_set = active.iter().any(|s| s.is_set(TextAttributeKey::Size));
                let font_size = crate::widget_paint::label_paint_font_size(base_font_size, &values, size_set).map_err(stage("attribute font size"))?;
                spans.push(ItemizedTextSpan {
                    bytes: bytes.clone(),
                    description: values.font.clone().unwrap_or_else(|| description.clone()),
                    font_size,
                    configuration: values.shaping_configuration(&services.shaping),
                    rise: f64::from(values.rise) / f64::from(TEXT_FONT_SCALE),
                });
                intervals.push((bytes, values));
            }
        }
        let controls = label_control_policy(source, description, base_font_size, &font_map, services)?;
        Ok(Self { font_map, intervals, spans, controls })
    }

    fn values_at(&self, byte: usize) -> Option<&TextAttributesValues> {
        let index = self.intervals.partition_point(|(b, _)| b.end <= byte).min(self.intervals.len().checked_sub(1)?);
        self.intervals.get(index).map(|(_, v)| v)
    }
}

fn label_control_policy(
    source: &LabelSnapshot,
    description: &TextFontDescription,
    font_size: f64,
    font_map: &FontMap,
    services: &LabelRenderServices,
) -> Result<ItemizedControlPolicy, ToolkitError> {
    let mut controls = ItemizedControlPolicy::default();
    let (tabs, boxes, boxed) = (source.text.contains('\t'), label_shows_separator_boxes(source), source.text.contains(is_boxed_control));
    if !tabs && !boxes && !boxed { return Ok(controls); }
    let font = font_map.resolve(description).map_err(stage("font catalog"))?.font();
    if tabs {
        controls.tabs = Some(TextTabStops::default_for_font(&font, font_size, services.missing_glyphs, &services.shaping).map_err(stage("tab stops"))?);
    }
    if boxes || boxed {
        let mono = TextFontDescription { family: Some(HEX_BOX_MONOSPACE_FAMILY.to_owned()), ..description.clone() };
        let mini = font_map.resolve(&mono).map_or_else(|_| font.clone(), |f| f.font());
        let metrics = Arc::new(TextHexBoxMetrics::new(&font, font_size, mini, services.shaping.raster).map_err(stage("hex box metrics"))?);
        controls.control_boxes = boxed.then(|| metrics.clone());
        controls.separator_boxes = boxes.then_some(metrics);
    }
    Ok(controls)
}

fn label_decorations(font: &Font, font_size: f64, values: &TextAttributesValues) -> Result<TextDecorationMetrics, ToolkitError> {
    let t = (font_size / FALLBACK_UNDERLINE_EMS).max(f64::MIN_POSITIVE);
    TextDecorationMetrics::new(t, t, -font_size / FALLBACK_STRIKETHROUGH_EMS, t)
        .and_then(|fb| fb.for_font(font, font_size, values.underline != TextUnderline::None, values.strikethrough))
        .map_err(stage("decoration metrics"))
}

fn label_rectangle([x, y, w, h]: [f64; 4], color: ProfiledColor, flatten: FlattenOptions) -> Result<VectorFill, ToolkitError> {
    let pt = |px, py| PathPoint::new(px, py).map_err(stage("rectangle geometry"));
    let mut path = PathBuilder::new();
    for cmd in [PathCommand::Move(pt(x, y)?), PathCommand::Line(pt(x + w, y)?), PathCommand::Line(pt(x + w, y + h)?), PathCommand::Line(pt(x, y + h)?), PathCommand::Close] {
        path.push(cmd).map_err(stage("rectangle geometry"))?;
    }
    Ok(VectorFill { path: Arc::new(path.snapshot().flatten(flatten).map_err(stage("rectangle geometry"))?), color, rule: PathFillRule::NonZero })
}

struct LabelRichPlacement {
    layout: ItemizedTextLayout,
    transform: VectorTransform,
    origin: (i32, i32),
}

impl LabelRender {
    fn rich_alignment(&self) -> TextLineAlignment {
        let rtl = self.label.widget().direction() == WidgetLayoutDirection::RightToLeft;
        match self.source.justification {
            LabelJustification::Center => TextLineAlignment::Center,
            LabelJustification::Right if !rtl => TextLineAlignment::End,
            LabelJustification::Left | LabelJustification::Fill if rtl => TextLineAlignment::End,
            _ => TextLineAlignment::Start,
        }
    }

    fn rich_layout(&self, rich: &LabelRichText, width: Option<f64>) -> Result<ItemizedTextLayout, ToolkitError> {
        let flexible = self.source.wrap || self.source.ellipsize != TextEllipsizeMode::None;
        let mut options = ItemizedTextLineOptions::new(PathPoint::new(0.0, 0.0).map_err(stage("layout origin"))?, self.base_font_size);
        options.fallback_direction = match self.label.widget().direction() {
            WidgetLayoutDirection::LeftToRight => TextBidiDirection::LeftToRight,
            WidgetLayoutDirection::RightToLeft => TextBidiDirection::RightToLeft,
        };
        options.missing_glyphs = self.services.missing_glyphs;
        options.width = width.filter(|_| flexible).map(|w| w.max(0.0));
        options.alignment = self.rich_alignment();
        let wrap = self.wrap_mode(options.width.is_some());
        let ellipsis = (options.width.is_some() && self.source.ellipsize != TextEllipsizeMode::None)
            .then(|| label_ellipsis_options(self.source.wrap, self.source.lines, self.source.ellipsize));
        let layout = ItemizedTextLayout::from_attributed_text_with_controls(
            &rich.font_map, &self.base_font_description, &self.source.text, &rich.spans,
            options, 0.0, wrap, ellipsis, &self.services.shaping, rich.controls.clone(),
        )
        .map_err(stage("attributed layout"))?;
        if self.source.justification == LabelJustification::Fill {
            return layout.justified().map_err(stage("fill justification"));
        }
        Ok(layout)
    }

    fn rich_extents(layout: &ItemizedTextLayout) -> [f64; 3] {
        let left = layout.lines().iter()
            .filter_map(|l| l.body.parts().first().map(|p| p.run.options().baseline.x() + p.pen_span[0]))
            .fold(f64::INFINITY, f64::min);
        [if left.is_finite() { left } else { 0.0 }, layout.width(), layout.height()]
    }

    fn rich_measure(&self, rich: &LabelRichText, axis: WidgetLayoutAxis, for_size: i32) -> Result<(WidgetAxisSize, i32), ToolkitError> {
        let [left, top, right, bottom] = self.insets()?;
        let horizontal = || {
            let flexible = self.source.wrap || self.source.ellipsize != TextEllipsizeMode::None;
            let metrics = if self.source.width_chars > 0 || (flexible && self.source.max_width_chars > 0) {
                LabelWidthMetrics::from_font(self.base_font.clone(), self.base_font_size, &self.services.shaping, self.services.missing_glyphs)?
            } else {
                LabelWidthMetrics { approximate_character_width: 0.0, approximate_digit_width: 0.0 }
            };
            self.label.horizontal_request(metrics, |w| Ok::<f64, ToolkitError>(self.rich_layout(rich, w)?.width())).map_err(stage("horizontal request"))
        };
        let css = self.style.computed();
        let angle = self.source.effective_angle();
        let (css_min, insets) = match axis {
            WidgetLayoutAxis::Horizontal => (css.minimum_width, left.checked_add(right)),
            WidgetLayoutAxis::Vertical => (css.minimum_height, top.checked_add(bottom)),
        };
        let insets = insets.ok_or_else(err_overflow)?;
        let sz = |v: f64| i32::try_from(label_render_pixels(v)?.max(css_min)).ok().and_then(|v| v.checked_add(insets)).ok_or_else(err_overflow);
        let pair = |min: f64, nat: f64| Ok::<_, ToolkitError>(WidgetAxisSize { minimum: sz(min)?, natural: sz(nat)? });
        if angle != 0.0 {
            if self.source.wrap && matches!(angle, 90.0 | 270.0) && axis == WidgetLayoutAxis::Horizontal && for_size >= 0 {
                let avail = for_size.saturating_sub(top).saturating_sub(bottom).max(1);
                let h = self.rich_layout(rich, Some(f64::from(avail)))?.height();
                return Ok((pair(h, h)?, NO_WIDGET_BASELINE));
            }
            let h = horizontal()?;
            let rect = |w: u32| -> Result<(f64, f64), ToolkitError> {
                let height = self.rich_layout(rich, Some(f64::from(w)))?.height();
                let (mut x, mut y) = self.source.rotated_extents(f64::from(w), height).map_err(stage("rotated extents"))?;
                if self.source.ellipsize != TextEllipsizeMode::None && !matches!(angle, 90.0 | 180.0 | 270.0) {
                    x += ROTATION_ELLIPSIZE_PADDING * 2.0;
                    y += ROTATION_ELLIPSIZE_PADDING * 2.0;
                }
                Ok((x, y))
            };
            let (min_e, nat_e) = (rect(h.minimum())?, rect(h.natural())?);
            let req = match axis {
                WidgetLayoutAxis::Horizontal => pair(min_e.0, nat_e.0)?,
                WidgetLayoutAxis::Vertical => pair(min_e.1, nat_e.1)?,
            };
            return Ok((req, NO_WIDGET_BASELINE));
        }
        match axis {
            WidgetLayoutAxis::Horizontal => {
                let h = horizontal()?;
                Ok((pair(f64::from(h.minimum()), f64::from(h.natural()))?, -1))
            }
            WidgetLayoutAxis::Vertical => {
                let flexible = self.source.wrap || self.source.ellipsize != TextEllipsizeMode::None;
                let width = if !flexible {
                    None
                } else if for_size >= 0 {
                    Some(f64::from(for_size.saturating_sub(left).saturating_sub(right).max(0)))
                } else {
                    Some(f64::from(horizontal()?.natural()))
                };
                let layout = self.rich_layout(rich, width)?;
                let ascent = layout.lines().first().map_or(0.0, |l| l.body.line_metrics().ascent);
                let baseline = label_render_pixels(ascent.floor())?.checked_add(top as u32).and_then(|v| i32::try_from(v).ok()).ok_or_else(err_overflow)?;
                let h = layout.height();
                let mut size = pair(h, h)?;
                let deco_min = self.decoration_insets().min_height;
                if deco_min > 0 {
                    let min_h = i32::try_from(deco_min).map_err(|_| err_overflow())?;
                    size.minimum = size.minimum.max(min_h);
                    size.natural = size.natural.max(min_h);
                }
                Ok((size, baseline))
            }
        }
    }

    fn rotated_wrap_width(&self, rich: &LabelRichText, content: PixelRect) -> Result<Option<f64>, ToolkitError> {
        let (width, height) = (f64::from(content.width()), f64::from(content.height()));
        let (dy, dx) = self.source.effective_angle().to_radians().sin_cos();
        let natural = self.rich_layout(rich, None)?.width();
        if dy.abs() < RIGHT_ANGLE_TOLERANCE { return Ok((natural > width).then_some(width)); }
        if dx.abs() < RIGHT_ANGLE_TOLERANCE { return Ok((natural > height).then_some(height)); }
        let mut x0 = width / 2.0;
        let mut y0 = x0 * dy / dx;
        let vertical = y0.abs() > height / 2.0;
        if vertical { y0 = height / 2.0; x0 = y0 * dx / dy; }
        let length = 2.0 * x0.hypot(y0);
        let cy = self.rich_layout(rich, Some(length.round()))?.height();
        let (x1, y1) = (dy * cy / 2.0, -dx * cy / 2.0);
        if vertical { y0 = height / 2.0 + y1 - y0; x0 = -y0 * dx / dy; } else { x0 = width / 2.0 + x1 - x0; y0 = -x0 * dy / dx; }
        Ok(Some((length - x0.hypot(y0) * 2.0).round().max(0.0)))
    }

    fn rich_placement(&self, rich: &LabelRichText) -> Result<LabelRichPlacement, ToolkitError> {
        let (bounds, content) = self.content()?;
        let angle = self.source.effective_angle();
        let width = if angle == 0.0 { Some(f64::from(content.width())) } else { self.rotated_wrap_width(rich, content)? };
        let layout = self.rich_layout(rich, width)?;
        let [lx, lw, lh] = Self::rich_extents(&layout);
        let xalign = self.source.horizontal_fraction(self.label.widget().direction());
        let yalign = f64::from(self.source.yalign);
        let (transform, low) = if angle == 0.0 {
            (VectorTransform::translation(0.0, 0.0).map_err(stage("label transform"))?, [lx, 0.0])
        } else {
            let rot = match angle {
                90.0 => VectorTransform::new(0.0, 1.0, -1.0, 0.0, 0.0, 0.0),
                180.0 => VectorTransform::new(-1.0, 0.0, 0.0, -1.0, 0.0, 0.0),
                270.0 => VectorTransform::new(0.0, -1.0, 1.0, 0.0, 0.0, 0.0),
                a => VectorTransform::rotation(-a.to_radians()),
            }
            .map_err(stage("label rotation"))?;
            let mut low = [f64::INFINITY; 2];
            for (px, py) in [(lx, 0.0), (lx + lw, 0.0), (lx, lh), (lx + lw, lh)] {
                let pt = rot.apply(PathPoint::new(px, py).map_err(stage("rotation"))?).map_err(stage("rotation"))?;
                low = [low[0].min(pt.x()), low[1].min(pt.y())];
            }
            (rot, low)
        };
        let (ew, eh) = if angle == 0.0 { (lw, lh) } else { self.source.rotated_extents(lw, lh).map_err(stage("rotated extents"))? };
        let x = (content.x() as f64 + (f64::from(content.width()) - ew) * xalign - low[0]).floor();
        let baseline = self.label.widget().allocated_baseline();
        let y = if angle == 0.0 && baseline >= 0 {
            let ascent = layout.lines().first().map_or(0.0, |l| l.body.line_metrics().ascent);
            (bounds.y() as f64 + f64::from(baseline) - ascent).floor()
        } else {
            let slack = (f64::from(content.height()) - eh) * yalign;
            let slack = if layout.lines().len() > 1 { slack.max(0.0) } else { slack };
            (content.y() as f64 + slack).floor() - low[1]
        };
        let transform = transform.then(VectorTransform::translation(x, y).map_err(stage("label translation"))?).map_err(stage("label translation"))?;
        let px = |v: f64| (v.is_finite() && v.abs() <= f64::from(i32::MAX)).then_some(v as i32).ok_or_else(err_overflow);
        Ok(LabelRichPlacement { layout, transform, origin: (px(x)?, px(y)?) })
    }

    fn rich_link_regions(&self, placement: &LabelRichPlacement) -> Result<Vec<(usize, GdkWindowRegion)>, ToolkitError> {
        if self.source.effective_angle() != 0.0 { return Err(unsupported_policy("rotated hyperlink hit geometry")); }
        let (x, y) = placement.origin;
        let mut regions = Vec::with_capacity(self.source.links.len());
        for (i, link) in self.source.links.iter().enumerate() {
            let s = i32::try_from(link.bytes.start).map_err(|_| err_overflow())?;
            let e = i32::try_from(link.bytes.end).map_err(|_| err_overflow())?;
            regions.push((i, placement.layout.get_clip_region(x, y, &[s..e]).map_err(stage("hyperlink layout region"))?));
        }
        Ok(regions)
    }

    fn rich_fills(&self, rich: &LabelRichText, placement: &LabelRichPlacement) -> Result<(Vec<VectorClippedFill>, bool), ToolkitError> {
        let flatten = self.services.flatten;
        let foreground = self.style.computed().color;
        let layout = &placement.layout;
        let (mut backgrounds, mut glyphs, mut decorations, mut selected_glyphs) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let policy = self.selection_policy()?;
        let selection = self.rich_selection(layout, placement.origin, policy)?;
        for line in layout.lines() {
            let body = &line.body;
            let offset = line.source.start - body.paragraph_byte_range().start;
            let top = body.options().origin.y();
            let mut underline = TextUnderlineLine::new();
            for part in body.parts() {
                let values = rich.values_at(offset + part.item.bytes.start).cloned().unwrap_or_default();
                let color = values.foreground.unwrap_or(foreground);
                let baseline = part.run.options().baseline;
                let left = baseline.x() + part.pen_span[0];
                let width = part.pen_span[1] - part.pen_span[0];
                if let Some(bg) = values.background {
                    backgrounds.push(label_rectangle([left, top, width, body.height()], bg, flatten)?);
                }
                glyphs.extend(part.run.vector_fills(flatten, color).map_err(stage("glyph paint"))?);
                if let Some((_, sel)) = &selection {
                    selected_glyphs.extend(part.run.vector_fills(flatten, *sel).map_err(stage("selected glyph paint"))?);
                }
                let fs = part.run.options().font_size;
                let metrics = label_decorations(part.run.font(), fs, &values)?;
                let upem = f64::from(part.run.font().units_per_em());
                let ascent = f64::from(part.run.font().metrics().ascent) * fs / upem;
                let descent = f64::from(part.run.font().metrics().descent) * fs / upem;
                let span_box = TextAttributeSpanBox {
                    x: left, top: baseline.y() - ascent, width, height: ascent - descent, baseline: baseline.y(),
                    ink: if values.underline == TextUnderline::None { None } else { part.run.ink_bounds().map_err(stage("underline ink"))? },
                };
                underline.push(&values, span_box, color, metrics, flatten, &mut decorations).map_err(stage("underline paint"))?;
                if values.strikethrough {
                    decorations.push(label_rectangle(
                        [left, baseline.y() + metrics.strikethrough_top, width, metrics.strikethrough_thickness],
                        values.strikethrough_color.unwrap_or(color),
                        flatten,
                    )?);
                }
            }
            underline.finish(flatten, &mut decorations).map_err(stage("underline paint"))?;
        }
        let xform = |f: VectorFill| f.transformed(placement.transform).map_err(stage("label transform"));
        let mut out = Vec::new();
        for f in backgrounds { out.push(VectorClippedFill { fill: xform(f)?, clip: None }); }
        let (mut linear, mut clips) = (false, Vec::new());
        if let Some((region, _)) = &selection {
            let bg = match policy {
                WidgetLabelSelectionPolicy::Background(c) | WidgetLabelSelectionPolicy::BackgroundAndForeground { background: c, .. } => Some(c),
                WidgetLabelSelectionPolicy::Hidden => None,
            };
            for rect in region.rectangles() {
                if let Some(color) = bg {
                    out.push(VectorClippedFill { fill: crate::widget_paint::rectangle_fill(*rect, color, flatten).map_err(stage("selection paint"))?, clip: None });
                }
                clips.push(VectorClipRect::from_rect(*rect).map_err(stage("selection clip"))?);
            }
        }
        for f in glyphs.into_iter().chain(decorations) { out.push(VectorClippedFill { fill: xform(f)?, clip: None }); }
        if selection.is_some() && matches!(policy, WidgetLabelSelectionPolicy::BackgroundAndForeground { .. }) {
            linear = true;
            for clip in &clips {
                for f in &selected_glyphs {
                    out.push(VectorClippedFill { fill: xform(f.clone())?, clip: Some(*clip) });
                }
            }
        }
        Ok((out, linear))
    }

    fn selection_policy(&self) -> Result<WidgetLabelSelectionPolicy, ToolkitError> {
        let policy = self.services.selection;
        if policy != WidgetLabelSelectionPolicy::Hidden || !self.source.selectable || self.source.selection.is_empty() {
            return Ok(policy);
        }
        let widget = self.label.widget();
        let flags = WidgetPathState::from_bits(widget.get_state_flags().bits()).map_err(|_| unsupported_policy("selection state flags"))?;
        let css = widget.get_style_context().map_err(stage("selection style context"))?
            .capture()
            .and_then(|c| c.child("selection", &[], flags))
            .map_err(stage("selection style"))?
            .computed();
        Ok(WidgetLabelSelectionPolicy::BackgroundAndForeground { background: css.background, foreground: css.color })
    }

    fn cluster_regions(&self) -> Result<Vec<(Range<usize>, bool, GdkWindowRegion)>, ToolkitError> {
        if self.source.effective_angle() != 0.0 { return Err(unsupported_policy("rotated selection hit geometry")); }
        let cursor = TextCursorMap::for_gtk_text(&self.source.text, usize::MAX).map_err(stage("selection clusters"))?;
        let boundaries: Vec<usize> = cursor.boundaries().iter().map(|b| b.byte_offset).collect();
        let placement = self.rich.as_ref().map(|r| self.rich_placement(r)).transpose()?;
        let plain = if placement.is_some() { None } else { Some(self.placed_layout()?) };
        let rtl = self.direction == TextShapeDirection::RightToLeft;
        let mut clusters = Vec::new();
        for pair in boundaries.windows(2) {
            let range = i32::try_from(pair[0]).map_err(|_| err_overflow())?..i32::try_from(pair[1]).map_err(|_| err_overflow())?;
            let (region, is_rtl) = match (&placement, &plain) {
                (Some(p), _) => (p.layout.get_clip_region(p.origin.0, p.origin.1, &[range]).map_err(stage("selection hit region"))?, rich_byte_is_rtl(&p.layout, pair[0])),
                (None, Some(l)) => (l.get_source_clip_region(&[range]).map_err(stage("selection hit region"))?, rtl),
                (None, None) => return Err(ToolkitError::new(ErrorDomain::Label, ErrorKind::Stale, "label render: stale")),
            };
            if !region.rectangles().is_empty() { clusters.push((pair[0]..pair[1], is_rtl, region)); }
        }
        Ok(clusters)
    }

    fn scalar_at(&self, point: GdkEventPoint) -> Result<usize, ToolkitError> {
        let text = &self.source.text;
        if text.is_empty() { return Ok(0); }
        let alloc = self.label.widget().allocation();
        let (x, y) = (point.x + f64::from(alloc.x), point.y + f64::from(alloc.y));
        let gap = |v: f64, lo: i64, hi: i64| if v < lo as f64 { lo as f64 - v } else if v >= hi as f64 { v - hi as f64 } else { 0.0 };
        let mut best: Option<((f64, f64), usize)> = None;
        for (bytes, rtl, region) in self.cluster_regions()? {
            for rect in region.rectangles() {
                let key = (gap(y, rect.y(), rect.bottom()), gap(x, rect.x(), rect.right()));
                if best.is_some_and(|(cur, _)| cur <= key) { continue; }
                let center = (rect.x() + rect.right()) as f64 / 2.0;
                let trailing = if rtl { x < center } else { x >= center };
                best = Some((key, if trailing { bytes.end } else { bytes.start }));
            }
        }
        Ok(text[..best.map_or(0, |(_, b)| b)].chars().count())
    }

    fn omitted_scalars(&self) -> Result<Vec<Range<usize>>, ToolkitError> {
        let Some(rich) = &self.rich else { return Ok(Vec::new()); };
        let placement = self.rich_placement(rich)?;
        let text = &self.source.text;
        let scalar = |b: usize| text.get(..b).map_or(0, |p| p.chars().count());
        let mut omitted = Vec::new();
        for line in placement.layout.lines() {
            let base = line.source.start - line.body.paragraph_byte_range().start;
            for part in line.body.parts().iter().filter(|p| p.ellipsis) {
                omitted.push(scalar(base + part.item.bytes.start)..scalar(base + part.item.bytes.end));
            }
        }
        Ok(omitted)
    }

    fn line_starts(&self) -> Result<Vec<usize>, ToolkitError> {
        if let Some(rich) = &self.rich {
            return Ok(self.rich_placement(rich)?.layout.lines().iter().map(|l| l.source.start).collect());
        }
        Ok(self.located_layout()?.0.lines().iter().map(|l| l.source_range().start).collect())
    }

    fn rich_selection(
        &self,
        layout: &ItemizedTextLayout,
        (x, y): (i32, i32),
        policy: WidgetLabelSelectionPolicy,
    ) -> Result<Option<(GdkWindowRegion, ProfiledColor)>, ToolkitError> {
        let sel = self.source.selection;
        if !self.source.selectable || sel.is_empty() { return Ok(None); }
        let fg = match policy {
            WidgetLabelSelectionPolicy::Hidden => return Ok(None),
            WidgetLabelSelectionPolicy::Background(_) => self.style.computed().color,
            WidgetLabelSelectionPolicy::BackgroundAndForeground { foreground, .. } => foreground,
        };
        let text = layout.text();
        let byte = |sc: usize| text.char_indices().nth(sc).map_or(text.len(), |(b, _)| b);
        let b = sel.bounds();
        let range = i32::try_from(byte(b.start)).map_err(|_| err_overflow())?..i32::try_from(byte(b.end)).map_err(|_| err_overflow())?;
        Ok(Some((layout.get_clip_region(x, y, &[range]).map_err(stage("selection region"))?, fg)))
    }
}

fn rich_byte_is_rtl(layout: &ItemizedTextLayout, byte: usize) -> bool {
    layout.lines().iter().any(|l| {
        let base = l.source.start - l.body.paragraph_byte_range().start;
        l.body.parts().iter().any(|p| (base + p.item.bytes.start..base + p.item.bytes.end).contains(&byte) && p.item.level % 2 != 0)
    })
}

pub(crate) fn widget_text_render_direction(text: &str, fallback: WidgetLayoutDirection) -> Result<TextShapeDirection, ToolkitError> {
    let fallback = match fallback {
        WidgetLayoutDirection::LeftToRight => TextBidiDirection::LeftToRight,
        WidgetLayoutDirection::RightToLeft => TextBidiDirection::RightToLeft,
    };
    let mut selected = None;
    for paragraph in text.split(LABEL_PARAGRAPH_SEPARATORS).filter(|s| !s.is_empty()) {
        if paragraph.chars().any(|c| matches!(
            bidi_class(c),
            BidiClass::Lre | BidiClass::Rle | BidiClass::Lro | BidiClass::Rlo | BidiClass::Pdf
                | BidiClass::Lri | BidiClass::Rli | BidiClass::Fsi | BidiClass::Pdi
        )) {
            return Err(unsupported_policy("bidi control itemization"));
        }
        let dir = paragraph.chars().find_map(|c| bidi_class(c).strong_direction()).unwrap_or(fallback);
        let resolved = TextBidiParagraph::resolve(paragraph, Some(dir)).map_err(stage("bidi admission"))?;
        let expected = match dir { TextBidiDirection::LeftToRight => 0, TextBidiDirection::RightToLeft => 1 };
        if resolved.shaping_levels().iter().any(|&l| l != expected) || selected.is_some_and(|p| p != dir) {
            return Err(unsupported_policy("mixed visual-run itemization"));
        }
        selected = Some(dir);
    }
    Ok(match selected.unwrap_or(fallback) {
        TextBidiDirection::LeftToRight => TextShapeDirection::LeftToRight,
        TextBidiDirection::RightToLeft => TextShapeDirection::RightToLeft,
    })
}

const LABEL_KEY_LEFT: u32 = 0xff51;
const LABEL_KEY_RIGHT: u32 = 0xff53;
const LABEL_KEY_HOME: u32 = 0xff50;
const LABEL_KEY_END: u32 = 0xff57;
const LABEL_KEY_KP_LEFT: u32 = 0xff96;
const LABEL_KEY_KP_RIGHT: u32 = 0xff98;
const LABEL_KEY_KP_HOME: u32 = 0xff95;
const LABEL_KEY_KP_END: u32 = 0xff9c;
const LABEL_KEY_A: u32 = 0x61;
const LABEL_KEY_B: u32 = 0x62;
const LABEL_KEY_C: u32 = 0x63;
const LABEL_KEY_F: u32 = 0x66;
const LABEL_KEY_SLASH: u32 = 0x2f;
const LABEL_KEY_BACKSLASH: u32 = 0x5c;

fn label_key_bindings(keyval: u32, modifiers: u32) -> Vec<LabelAction> {
    use EntryMovementStep as Step;
    let cursor = |step, count, extend| LabelAction::MoveCursor(LabelSelectionAction::Cursor { step, count, extend });
    match (keyval, modifiers) {
        (LABEL_KEY_A | LABEL_KEY_SLASH, ACCEL_CONTROL) => return vec![cursor(Step::ParagraphEnds, -1, false), cursor(Step::ParagraphEnds, 1, true)],
        (LABEL_KEY_A, m) if m == ACCEL_CONTROL | ACCEL_SHIFT => return vec![cursor(Step::ParagraphEnds, 0, false)],
        (LABEL_KEY_BACKSLASH, ACCEL_CONTROL) => return vec![cursor(Step::ParagraphEnds, 0, false)],
        (LABEL_KEY_C, ACCEL_CONTROL) => return vec![LabelAction::CopyClipboard],
        (key, 0) if LABEL_ACTIVATE_LINK_KEYS.contains(&key) => return vec![LabelAction::ActivateCurrentLink],
        _ => {}
    }
    let extend = modifiers & ACCEL_SHIFT != 0;
    let (step, count) = match (keyval, modifiers & !ACCEL_SHIFT) {
        (LABEL_KEY_RIGHT | LABEL_KEY_KP_RIGHT, 0) => (Step::VisualPositions, 1),
        (LABEL_KEY_LEFT | LABEL_KEY_KP_LEFT, 0) => (Step::VisualPositions, -1),
        (LABEL_KEY_F, ACCEL_CONTROL) => (Step::LogicalPositions, 1),
        (LABEL_KEY_B, ACCEL_CONTROL) => (Step::LogicalPositions, -1),
        (LABEL_KEY_RIGHT | LABEL_KEY_KP_RIGHT, ACCEL_CONTROL) | (LABEL_KEY_F, ACCEL_ALT) => (Step::Words, 1),
        (LABEL_KEY_LEFT | LABEL_KEY_KP_LEFT, ACCEL_CONTROL) | (LABEL_KEY_B, ACCEL_ALT) => (Step::Words, -1),
        (LABEL_KEY_HOME | LABEL_KEY_KP_HOME, 0) => (Step::DisplayLineEnds, -1),
        (LABEL_KEY_END | LABEL_KEY_KP_END, 0) => (Step::DisplayLineEnds, 1),
        (LABEL_KEY_HOME | LABEL_KEY_KP_HOME, ACCEL_CONTROL) => (Step::BufferEnds, -1),
        (LABEL_KEY_END | LABEL_KEY_KP_END, ACCEL_CONTROL) => (Step::BufferEnds, 1),
        _ => return Vec::new(),
    };
    vec![cursor(step, count, extend)]
}

const LABEL_PRIMARY_SELECTION: &str = "PRIMARY";
const LABEL_SELECT_ON_FOCUS_SETTING: &str = "gtk-label-select-on-focus";
const LABEL_WORD_PRESS: u32 = 2;
const LABEL_ALL_PRESS: u32 = 3;

#[derive(Clone, Copy, Default)]
struct LabelPointerSelection { select_words: bool, in_drag: bool, in_click: bool, drag_start: GdkEventPoint }

struct LabelSelectionInput { drag: GestureDrag, press: GestureMultiPress, handlers: [HandlerId; 4] }

impl Drop for LabelSelectionInput {
    fn drop(&mut self) {
        let [begin, update, pressed, released] = self.handlers;
        self.drag.disconnect(begin);
        self.drag.disconnect(update);
        self.press.disconnect(pressed);
        self.press.disconnect(released);
        let _ = self.drag.controller().detach();
        let _ = self.press.controller().detach();
    }
}

struct LabelPrimaryOwner(WeakLabel);
struct LabelWidgetClass(Weak<LabelInner>);

impl LabelWidgetClass {
    fn label(&self) -> Option<Label> { self.0.upgrade().map(|inner| Label { inner }) }
    fn measure(&self, axis: WidgetLayoutAxis, for_size: i32) -> (WidgetAxisSize, i32) {
        self.label()
            .and_then(|l| l.render_with(|r| r.measure(axis, for_size)).ok())
            .unwrap_or((WidgetAxisSize { minimum: -1, natural: -1 }, -1))
    }
}

impl WidgetClass for LabelWidgetClass {

    fn retire_signal_handlers(&self, _widget: &WidgetState) {
        if let Some(label) = self.label() { label.inner.activate_link.disconnect_all(); }
    }

    fn query_tooltip(&self, query: &WidgetTooltipQuery) -> Result<bool, ToolkitError> {
        let label = self.label().ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget tooltip: stale"))?;
        let source = label.snapshot();
        let index = if source.links.is_empty() {
            None
        } else if query.keyboard {
            source.focus_link()
        } else {
            label.hit_link(GdkEventPoint { x: f64::from(query.x), y: f64::from(query.y) }).map_err(ToolkitError::from_source)?
        };
        if let Some(title) = index.and_then(|i| source.links[i].title.as_deref()) {
            query.tooltip.set_markup(Some(title))
                .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("widget tooltip: content: {e:?}")))?;
            return Ok(true);
        }
        query.widget.query_tooltip_default(query)
    }

    fn hierarchy_changed(&self, _event: &WidgetParentEvent) {
        if let Some(label) = self.label() { let _ = label.synchronize_mnemonic_registration(); }
    }

    fn drag_data_get(&self, request: &WidgetDragDataRequest) {
        let Some(label) = self.label() else { return; };
        let Ok(Some(text)) = label.selected_text() else { return; };
        if let Ok(mut data) = request.data() && data.set_text(&text).is_ok() { let _ = request.set_data(data); }
    }

    fn destroy(&self, _widget: &WidgetState) {
        if let Some(label) = self.label() {
            label.inner.link_geometry.replace(None);
            label.clear_mnemonic_registration();
            let _ = label.link_mnemonic_widget(None);
        }
    }

    fn grab_focus(&self, widget: &WidgetState) -> Result<bool, WidgetError> {
        let acquired = widget.grab_focus_default()?;
        if let Some(label) = self.label().filter(|_| acquired) {
            let source = label.snapshot();
            let result = if label.inner.pointer_selection.get().in_click || widget.is_destroyed() {
                Ok(())
            } else if source.selectable {
                if widget.setting_boolean(LABEL_SELECT_ON_FOCUS_SETTING, true) { label.select_region(0, -1) } else { Ok(()) }
            } else {
                match source.links.iter().position(|l| !l.visited) {
                    Some(i) => label.set_link_cursor(i),
                    None => Ok(()),
                }
            };
            if let Err(err) = result { label.inner.action_error.replace(Some(err)); }
        }
        Ok(acquired)
    }

    fn motion_notify_event(&self, event: &WidgetEvent) -> bool {
        if let Some(label) = self.label() && let Err(err) = label.track_link_pointer(&event.event) {
            label.inner.render_error.replace(Some(err));
        }
        event.widget.button_event_default(event)
    }

    fn leave_notify_event(&self, event: &WidgetEvent) -> bool {
        if let Some(label) = self.label() {
            let source = label.snapshot();
            if !label.widget().is_destroyed() && (source.selectable || !source.links.is_empty()) {
                let mut ptr = label.inner.pointer.get();
                ptr.target = None;
                label.inner.pointer.set(ptr);
                let _ = label.widget().queue_draw();
            }
        }
        event.widget.button_event_default(event)
    }

    fn key_press_event(&self, event: &WidgetEvent) -> bool {
        if event.widget.key_event_default(event) { return true; }
        let mask = ACCEL_SHIFT | ACCEL_CONTROL | ACCEL_ALT | ACCEL_MOD4 | ACCEL_SUPER | ACCEL_HYPER | ACCEL_META;
        let modifiers = event.event.get_state().unwrap_or(0) & mask;
        let (Some(keyval), Some(label)) = (event.event.get_keyval(), self.label()) else { return false; };
        let actions = label_key_bindings(lower_keyval(keyval), modifiers);
        if actions.is_empty() { return false; }
        for action in actions {
            if let Err(err) = label.emit_label_action(action) { label.inner.action_error.replace(Some(err)); }
        }
        true
    }

    fn get_request_mode(&self, _widget: &WidgetState) -> WidgetRequestMode {
        match self.label().map(|l| l.snapshot()) {
            Some(s) if s.wrap && matches!(s.angle, 90.0 | 270.0) => WidgetRequestMode::WidthForHeight,
            Some(s) if s.wrap => WidgetRequestMode::HeightForWidth,
            _ => WidgetRequestMode::ConstantSize,
        }
    }

    fn preferred_size(&self, _w: &WidgetState, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize { self.measure(axis, for_size).0 }
    fn has_baseline_support(&self, _w: &WidgetState) -> bool { true }

    fn get_preferred_height_and_baseline_for_width(&self, _w: &WidgetState, width: i32) -> (WidgetAxisSize, WidgetBaselines) {
        let (size, baseline) = self.measure(WidgetLayoutAxis::Vertical, width);
        (size, WidgetBaselines { minimum: baseline, natural: baseline })
    }

    fn draw(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        self.label()
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Label, ErrorKind::Stale, "label render: stale"))
            .and_then(|l| l.render_with(|r| r.draw(draw, None)))
            .map(|()| false)
            .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidText, format!("widget class: label render: {:?}", Box::new(e))))
    }
}

impl Label {
    fn render_with<T>(&self, op: impl FnOnce(&LabelRender) -> Result<T, ToolkitError>) -> Result<T, ToolkitError> {
        let result = LabelRender::new(self.clone()).and_then(|r| op(&r));
        if let Err(err) = &result { self.inner.render_error.replace(Some(err.clone())); }
        result
    }

    /// Paint an allocated caption in a composite control without changing its style or layout.
    pub(crate) fn draw_caption(&self, context: &WidgetDrawContext, ink: ProfiledColor) -> Result<(), ToolkitError> {
        let draw = WidgetDraw { widget: self.widget().clone(), context: context.clone() };
        self.render_with(|r| r.draw(&draw, Some(ink)))
    }

    pub(crate) fn rendered_text_width(&self) -> Result<u32, ToolkitError> {
        self.render_with(|r| match &r.rich {
            Some(rich) => label_render_pixels(r.rich_layout(rich, None)?.width()),
            None => label_render_pixels(LabelRender::layout_width(r.measured_layout(None)?.as_ref())),
        })
    }

    fn hit_link(&self, point: GdkEventPoint) -> Result<Option<usize>, ToolkitError> {
        let alloc = self.widget().allocation();
        if !(0.0..f64::from(alloc.width)).contains(&point.x) || !(0.0..f64::from(alloc.height)).contains(&point.y) {
            return Ok(None);
        }
        let source = self.snapshot();
        if let Some(geom) = self.inner.link_geometry.borrow().as_ref()
            && Rc::ptr_eq(&geom.source, &source)
            && geom.allocation == alloc
        {
            return Ok(geom.hit(point));
        }
        let geom = self.render_with(LabelRender::link_geometry)?;
        let hit = geom.hit(point);
        self.inner.link_geometry.replace(Some(geom));
        Ok(hit)
    }

    fn track_link_pointer(&self, event: &GdkEvent) -> Result<(), ToolkitError> {
        let source = self.snapshot();
        if source.links.is_empty() { return Ok(()); }
        let byte = if source.selection.is_empty() {
            let coords = self.widget().event_coordinates().map_err(stage("link event coordinate domain"))?
                .ok_or_else(|| unsupported_policy("missing hyperlink event coordinates"))?;
            let point = coords.point(event, self.widget()).map_err(stage("link event coordinates"))?;
            self.hit_link(point)?.map(|i| source.links[i].bytes.start)
        } else {
            None
        };
        self.update_link_pointer(byte).map_err(stage("link pointer update"))?;
        Ok(())
    }

    pub fn effective_render_services(&self) -> Result<Option<Arc<LabelRenderServices>>, ToolkitError> {
        if let Some(s) = self.inner.render_services.borrow().as_ref() { return Ok(Some(s.clone())); }
        self.widget().effective_label_render_services()
    }

    pub fn set_render_services(&self, services: Option<LabelRenderServices>) -> Result<(), ToolkitError> {
        self.inner.render_services.replace(services.map(Arc::new));
        self.inner.link_geometry.replace(None);
        self.widget().queue_resize()?;
        self.widget().queue_draw()
    }

    pub fn take_render_error(&self) -> Option<ToolkitError> { self.inner.render_error.borrow_mut().take() }

    pub fn get_layout(&self) -> Result<LabelLayout, ToolkitError> {
        self.render_with(|r| match &r.rich {
            Some(rich) => Ok(LabelLayout::Itemized(r.rich_placement(rich)?.layout)),
            None => r.located_layout().map(|(l, _)| LabelLayout::Shaped(l)),
        })
    }

    pub fn get_layout_offsets(&self) -> Result<(i32, i32), ToolkitError> {
        if let Some(origin) = self.render_with(|r| r.rich.as_ref().map(|rich| r.rich_placement(rich).map(|p| p.origin)).transpose())? {
            return Ok(origin);
        }
        let (_, origin) = self.render_with(LabelRender::located_layout)?;
        let px = |v: f64| {
            let v = v.floor();
            if !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&v) { Err(err_overflow()) } else { Ok(v as i32) }
        };
        Ok((px(origin.x())?, px(origin.y())?))
    }
}

#[doc(hidden)]
pub struct LabelInner {
    pub(super) widget: WidgetState,
    snapshot: RefCell<Rc<LabelSnapshot>>,
    changed: Signal<LabelChange>,
    text_changed: Signal<PropertyChange<String>>,
    action_error: RefCell<Option<ToolkitError>>,
    activate_link: Signal<String, bool>,
    pointer: Cell<LabelPointer>,
    link_geometry: RefCell<Option<LabelLinkGeometry>>,
    pub(super) mnemonic_widget: RefCell<Option<WeakWidgetState>>,
    mnemonics_visible: Cell<bool>,
    mnemonic_window: RefCell<Option<WeakWindow>>,
    mnemonic_registration: RefCell<Option<LabelMnemonicRegistration>>,
    last_markup_error: RefCell<Option<ToolkitError>>,
    render_services: RefCell<Option<Arc<LabelRenderServices>>>,
    layouts: RefCell<LabelLayoutCache>,
    render_error: RefCell<Option<ToolkitError>>,
    selection_input: RefCell<Option<LabelSelectionInput>>,
    pointer_selection: Cell<LabelPointerSelection>,
    primary_owner: RefCell<Option<ClipboardOwner>>,
}

impl Drop for LabelInner {
    fn drop(&mut self) {
        if let Some(reg) = self.mnemonic_registration.get_mut().take() {
            let win = reg.window.clone();
            drop(reg);
            invalidate_mnemonic_window(win);
        }
        if let Some(target) = self.mnemonic_widget.get_mut().take().and_then(|t| t.upgrade()) {
            target.unlink_mnemonic_label(self as *const LabelInner);
        }
        self.widget.destroy();
    }
}

#[derive(Clone)]
pub struct Label { pub(super) inner: Rc<LabelInner> }

crate::impl_rc_handle!(Label => LabelInner, inner);
pub type WeakLabel = crate::handle::WeakHandle<Label>;

impl Label {
    pub fn new(text: impl Into<String>) -> Self {
        let text = Rc::<str>::from(text.into());
        let snapshot = LabelSnapshot {
            label: text.clone(), text, use_underline: false, use_markup: false, track_visited_links: true,
            links: Rc::from([]), markup_attributes: None, markup_attribute_origin: LabelMarkupAttributeOrigin::Parsed,
            angle: 0.0, pattern: None, attributes: None, underline_positions: Rc::from([]),
            mnemonic: None, mnemonic_keyval: KEYVAL_VOID_SYMBOL,
            xalign: LABEL_CENTER_ALIGNMENT, physical_xalign: false, yalign: LABEL_CENTER_ALIGNMENT,
            wrap: false, wrap_mode: LabelWrapMode::Word, single_line_mode: false,
            selectable: false, selection: LabelSelection::default(), ellipsize: TextEllipsizeMode::None,
            lines: LABEL_DEFAULT_LINES, width_chars: LABEL_DEFAULT_WIDTH_CHARS,
            max_width_chars: LABEL_DEFAULT_WIDTH_CHARS, justification: LabelJustification::Left,
            role: LabelRole::Label, decoration: LabelDecoration::None,
            rule_style: LabelRuleStyle::Single, decoration_style: LabelDecorationStyle::default(),
        };
        let label = Self {
            inner: Rc::new_cyclic(|weak| LabelInner {
                widget: WidgetState::with_builtin_class(Rc::new(LabelWidgetClass(weak.clone())), "GtkLabel", "label"),
                snapshot: RefCell::new(Rc::new(snapshot)),
                changed: Signal::new(), text_changed: Signal::new(), activate_link: Signal::new(),
                action_error: RefCell::new(None), pointer: Cell::new(LabelPointer::default()),
                link_geometry: RefCell::new(None), mnemonic_widget: RefCell::new(None),
                mnemonics_visible: Cell::new(true), mnemonic_window: RefCell::new(None),
                mnemonic_registration: RefCell::new(None), last_markup_error: RefCell::new(None),
                render_services: RefCell::new(None), layouts: RefCell::default(),
                render_error: RefCell::new(None), selection_input: RefCell::new(None),
                pointer_selection: Cell::new(LabelPointerSelection::default()), primary_owner: RefCell::new(None),
            }),
        };
        let widget = label.widget();
        widget.set_has_window(false).expect("fresh windowless Label");
        widget.style_class().set_accessible_role(AccessibleRole::LABEL);
        let body = label.downgrade();
        widget.set_owned_body_capture(move || body.upgrade().map(OwnedWidget::new)).expect("fresh label body capture");
        widget.inner.label_body.replace(Some(label.downgrade()));
        label
    }

    pub(crate) fn new_css_subnode(text: impl Into<String>, type_name: &str, css_name: &str) -> Self {
        let label = Self::new(text);
        let widget = label.widget();
        let types = WidgetPathTypes::new();
        let class = WidgetStyleClass::new(&types, type_name, css_name, Some(&widget.style_class()))
            .expect("fixed composite subnode CSS identity");
        class.0.frozen.set(true);
        widget.inner.styling.class.replace(Some(class));
        widget.inner.styling.builtin_class.set(false);
        label
    }

    pub fn new_with_mnemonic(text: impl Into<String>) -> Result<Self, WidgetError> {
        let label = Self::new("");
        let text = text.into();
        if !text.is_empty() { label.set_text_with_mnemonic(text)?; }
        Ok(label)
    }

    pub fn widget(&self) -> &WidgetState { &self.inner.widget }
    pub fn snapshot(&self) -> Rc<LabelSnapshot> { self.inner.snapshot.borrow().clone() }
    pub fn text(&self) -> String { self.snapshot().text.to_string() }
    pub fn label(&self) -> String { self.snapshot().label.to_string() }
    pub fn use_underline(&self) -> bool { self.snapshot().use_underline }
    pub fn use_markup(&self) -> bool { self.snapshot().use_markup }
    pub fn track_visited_links(&self) -> bool { self.snapshot().track_visited_links }
    pub fn attributes(&self) -> Option<LabelAttributes> { self.snapshot().attributes.clone() }
    pub fn angle(&self) -> f64 { self.snapshot().angle }
    pub fn mnemonic(&self) -> Option<char> { self.snapshot().mnemonic }
    pub fn mnemonic_keyval(&self) -> u32 { self.snapshot().mnemonic_keyval }
    pub fn xalign(&self) -> f32 { self.snapshot().xalign }
    pub fn yalign(&self) -> f32 { self.snapshot().yalign }
    pub fn line_wrap(&self) -> bool { self.snapshot().wrap }
    pub fn line_wrap_mode(&self) -> LabelWrapMode { self.snapshot().wrap_mode }
    pub fn single_line_mode(&self) -> bool { self.snapshot().single_line_mode }
    pub fn selectable(&self) -> bool { self.snapshot().selectable }
    pub fn selection(&self) -> LabelSelection { self.snapshot().selection }
    pub fn cursor_position(&self) -> usize { let s = self.snapshot(); if s.selectable { s.selection.cursor } else { 0 } }
    pub fn selection_bound(&self) -> usize { let s = self.snapshot(); if s.selectable { s.selection.anchor } else { 0 } }
    pub fn selection_bounds(&self) -> Option<Range<usize>> { let s = self.snapshot(); (s.selectable && !s.selection.is_empty()).then(|| s.selection.bounds()) }
    pub fn selected_text(&self) -> Result<Option<String>, ToolkitError> { self.snapshot().selected_text() }
    pub fn ellipsize(&self) -> TextEllipsizeMode { self.snapshot().ellipsize }
    pub fn lines(&self) -> i32 { self.snapshot().lines }
    pub fn width_chars(&self) -> i32 { self.snapshot().width_chars }
    pub fn max_width_chars(&self) -> i32 { self.snapshot().max_width_chars }
    pub fn justify(&self) -> LabelJustification { self.snapshot().justification }
    pub fn role(&self) -> LabelRole { self.snapshot().role }
    pub fn decoration(&self) -> LabelDecoration { self.snapshot().decoration }
    pub fn rule_style(&self) -> LabelRuleStyle { self.snapshot().rule_style }
    pub fn decoration_style(&self) -> LabelDecorationStyle { self.snapshot().decoration_style }
    pub fn alignment(&self) -> LabelAlignment {
        let s = self.snapshot();
        if !s.physical_xalign { return LabelAlignment::from_xalign(s.xalign); }
        if s.xalign == 0.0 { LabelAlignment::Left } else { LabelAlignment::Right }
    }

    pub fn decoration_layout(&self) -> Result<Option<LabelDecorationLayout>, ToolkitError> {
        self.render_with(LabelRender::decoration_layout)
    }

    pub fn set_role(&self, role: LabelRole) {
        if self.widget().is_destroyed() { return; }
        let widget = self.widget();
        if let Ok(ctx) = widget.get_style_context() {
            match role {
                LabelRole::SectionHeading => { let _ = ctx.add_class(SECTION_HEADING_STYLE_CLASS); }
                LabelRole::Label => ctx.remove_class(SECTION_HEADING_STYLE_CLASS),
            }
        }
        let acc_role = role.accessible_role();
        widget.style_class().set_accessible_role(acc_role);
        if let Some(acc) = widget.inner.styling.accessible.borrow().clone() {
            acc.set_role(acc_role);
        }
        let _ = self.update(|n| n.role = role);
    }

    pub fn set_decoration(&self, decoration: LabelDecoration) {
        if self.widget().is_destroyed() { return; }
        let _ = self.update(|n| n.decoration = decoration);
    }

    pub fn set_rule_style(&self, style: LabelRuleStyle) {
        if self.widget().is_destroyed() { return; }
        let _ = self.update(|n| n.rule_style = style);
    }

    pub fn set_decoration_style(&self, style: LabelDecorationStyle) {
        if self.widget().is_destroyed() { return; }
        let _ = self.update(|n| n.decoration_style = style);
    }

    pub fn set_alignment(&self, alignment: LabelAlignment) {
        self.set_horizontal_alignment(alignment.to_xalign(), matches!(alignment, LabelAlignment::Left | LabelAlignment::Right));
    }

    pub fn set_attributes(&self, attributes: Option<&LabelAttributes>) -> Result<(), WidgetError> {
        let mut next = (*self.snapshot()).clone();
        next.attributes = attributes.cloned();
        self.commit_policy(next, LabelCommit::Attributes)
    }

    pub fn set_angle(&self, angle: f64) {
        if self.widget().is_destroyed() { return; }
        let _ = self.update(|n| n.angle = normalize_angle_f64(angle));
    }

    fn notify(&self, name: &'static str) { self.widget().notify_property(name); }

    fn notify_changed(&self, before: &LabelSnapshot, after: &LabelSnapshot, names: &[&'static str]) {
        for &name in names {
            if snapshot_prop_changed(before, after, name) { self.notify(name); }
        }
    }

    fn notify_endpoint_properties(&self, before: &LabelSnapshot, after: &LabelSnapshot) {
        let selectable = before.selectable != after.selectable;
        let cursor = snapshot_prop_changed(before, after, "cursor-position");
        let bound = snapshot_prop_changed(before, after, "selection-bound");
        if !selectable && !cursor && !bound { return; }
        let _freeze = self.widget().freeze_property_notify();
        if selectable {
            for name in ["selectable", "cursor-position", "selection-bound"] { self.notify(name); }
            return;
        }
        if bound { self.notify("selection-bound"); }
        if cursor { self.notify("cursor-position"); }
    }

    fn commit(&self, next: LabelSnapshot) -> Result<(), WidgetError> { self.commit_policy(next, LabelCommit::Value) }

    fn commit_policy(&self, mut next: LabelSnapshot, policy: LabelCommit) -> Result<(), WidgetError> {
        self.widget().ensure_live()?;
        let before = self.snapshot();
        if (!next.selectable && (before.selectable || next.links.is_empty())) || before.text != next.text {
            next.selection = LabelSelection::default();
        }
        if *before == next {
            if policy == LabelCommit::Source { self.notify("label"); }
            if policy == LabelCommit::Attributes { self.notify("attributes"); }
            return Ok(());
        }
        let display = (before.text != next.text).then(|| PropertyChange { previous: before.text.to_string(), current: next.text.to_string() });
        let deco_resize = before.role != next.role
            || ((before.decoration != next.decoration
                || before.rule_style != next.rule_style
                || before.decoration_style != next.decoration_style)
                && {
                    let prev_res = ResolvedLabelDecorationStyle::current(before.role, &before.decoration_style);
                    let next_res = ResolvedLabelDecorationStyle::current(next.role, &next.decoration_style);
                    LabelDecorationInsets::for_decoration(before.decoration, before.rule_style, &prev_res)
                        != LabelDecorationInsets::for_decoration(next.decoration, next.rule_style, &next_res)
                });
        let resize = before.label != next.label || before.text != next.text || before.use_underline != next.use_underline
            || before.use_markup != next.use_markup || before.markup_attributes != next.markup_attributes
            || before.links != next.links || before.angle != next.angle
            || before.pattern != next.pattern || before.attributes != next.attributes
            || before.wrap != next.wrap || before.wrap_mode != next.wrap_mode
            || before.single_line_mode != next.single_line_mode || before.ellipsize != next.ellipsize
            || before.lines != next.lines || before.width_chars != next.width_chars
            || before.max_width_chars != next.max_width_chars || before.justification != next.justification
            || deco_resize;
        let after = Rc::new(next);
        self.inner.snapshot.replace(after.clone());
        if policy == LabelCommit::Justification { self.notify("justify"); }
        if policy == LabelCommit::Attributes { self.notify("attributes"); }
        if policy == LabelCommit::Source || before.label != after.label { self.notify("label"); }
        self.notify_changed(&before, &after, &["use-markup", "use-underline"]);
        if before.mnemonic_keyval != after.mnemonic_keyval { self.synchronize_mnemonic_registration()?; }
        let same_links = Rc::ptr_eq(&before.text, &after.text)
            && before.links.len() == after.links.len()
            && before.links.iter().zip(after.links.iter()).all(|(a, b)| a.bytes == b.bytes && a.uri == b.uri && a.title == b.title);
        if !same_links {
            let mut ptr = self.inner.pointer.get();
            ptr.target = None;
            self.inner.pointer.set(ptr);
        }
        if before.selectable != after.selectable || before.links.is_empty() != after.links.is_empty() {
            let interactive = after.selectable || !after.links.is_empty();
            self.widget().set_can_focus(interactive)?;
            self.synchronize_selection_input(interactive);
        }
        if resize { self.widget().queue_resize()?; }
        // A logical and physical alignment can resolve to the same pixels.
        if policy != LabelCommit::HorizontalAlignment
            || before.horizontal_fraction(self.widget().direction()) != after.horizontal_fraction(self.widget().direction())
        {
            self.widget().queue_draw()?;
        }
        if (before.selection != after.selection || before.text != after.text || before.selectable != after.selectable)
            && (before.selectable || after.selectable)
        {
            self.update_primary_selection(&after);
        }
        self.notify_endpoint_properties(&before, &after);
        self.notify_changed(&before, &after, &["xalign", "yalign"]);
        let event = LabelChange { before, after };
        self.inner.changed.emit(&event);
        let trailing = if policy == LabelCommit::Justification {
            &LABEL_TRAILING_NOTIFY_DETAILS[..LABEL_TRAILING_NOTIFY_DETAILS.len() - 1]
        } else {
            &LABEL_TRAILING_NOTIFY_DETAILS[..]
        };
        self.notify_changed(&event.before, &event.after, trailing);
        if let Some(display) = display { self.inner.text_changed.emit(&display); }
        Ok(())
    }

    fn recalculate(&self, mut next: LabelSnapshot, raw_notify: bool) -> Result<(), WidgetError> {
        self.widget().ensure_live()?;
        let _freeze = self.widget().freeze_property_notify();
        let previous = self.snapshot();
        let decoded = if next.use_markup {
            let opts = TextMarkupOptions { accelerator_marker: next.use_underline.then_some('_'), allow_links: true };
            TextMarkup::parse_with_options(&next.label, opts).map(|markup| {
                let attrs: Vec<_> = markup.runs().iter().filter(|r| !r.style.is_empty())
                    .map(|r| LabelAttribute { start_byte: r.bytes.start, end_byte: r.bytes.end, style: (*r.style).clone() })
                    .collect();
                let links: Vec<_> = markup.links().iter().map(|l| LabelLink {
                    bytes: l.bytes.clone(), uri: l.uri.clone(), title: l.title.clone(),
                    visited: next.track_visited_links && previous.links.iter().find(|o| o.uri == l.uri).is_some_and(|o| o.visited),
                }).collect();
                (markup.text().to_owned(), markup.underline_positions().to_vec(), markup.accelerator(), (!attrs.is_empty()).then(|| LabelAttributes::new(&attrs)), links)
            })
        } else {
            let (display, positions, mnemonic) = label_parse(&next.label, next.use_underline);
            Ok((display, positions, mnemonic, None, Vec::new()))
        };
        let invalid = match decoded {
            Ok((display, positions, mnemonic, attributes, links)) => {
                next.text = Rc::from(display);
                next.underline_positions = Rc::from(positions);
                next.mnemonic = mnemonic;
                next.mnemonic_keyval = mnemonic.map(|c| lower_keyval(unicode_to_keyval(c))).unwrap_or(KEYVAL_VOID_SYMBOL);
                if next.use_markup || next.pattern.is_none() {
                    next.markup_attributes = attributes;
                    next.markup_attribute_origin = LabelMarkupAttributeOrigin::Parsed;
                } else {
                    next.markup_attributes = previous.markup_attributes.clone();
                    next.markup_attribute_origin = previous.markup_attribute_origin;
                }
                next.links = Rc::from(links);
                self.inner.last_markup_error.replace(None);
                false
            }
            Err(error) => {
                next.links = Rc::from([]);
                if !next.use_underline { next.mnemonic = None; next.mnemonic_keyval = KEYVAL_VOID_SYMBOL; }
                self.inner.last_markup_error.replace(Some(error));
                true
            }
        };
        if !invalid && next.use_markup && !next.links.is_empty() {
            self.widget().set_has_tooltip(next.links.iter().any(|l| l.title.is_some()))?;
        }
        self.commit_policy(next, if raw_notify { LabelCommit::Source } else { LabelCommit::Value })?;
        if invalid { Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidText, "widget: invalid markup")) } else { Ok(()) }
    }

    fn set_source(&self, text: String, use_underline: bool, use_markup: bool) -> Result<(), WidgetError> {
        let before = self.snapshot();
        let text = text.split('\0').next().unwrap_or_default();
        if before.label.as_ref() == text && before.use_underline == use_underline
            && before.use_markup == use_markup && self.inner.last_markup_error.borrow().is_none()
        {
            self.widget().ensure_live()?;
            self.notify("label");
            return Ok(());
        }
        let mut next = (*before).clone();
        next.label = Rc::from(text);
        next.use_underline = use_underline;
        next.use_markup = use_markup;
        self.recalculate(next, true)
    }

    pub fn set_text(&self, text: impl Into<String>) -> Result<(), WidgetError> { self.set_source(text.into(), false, false) }
    pub fn set_label(&self, text: impl Into<String>) -> Result<(), WidgetError> { let s = self.snapshot(); self.set_source(text.into(), s.use_underline, s.use_markup) }
    pub fn set_markup(&self, text: impl Into<String>) -> Result<(), WidgetError> { self.set_source(text.into(), false, true) }
    pub fn set_markup_with_mnemonic(&self, text: impl Into<String>) -> Result<(), WidgetError> { self.set_source(text.into(), true, true) }
    pub fn set_text_with_mnemonic(&self, text: impl Into<String>) -> Result<(), WidgetError> { self.set_source(text.into(), true, false) }

    fn set_flag(&self, enabled: bool, field: impl FnOnce(&mut LabelSnapshot) -> &mut bool) -> Result<(), WidgetError> {
        let mut next = (*self.snapshot()).clone();
        let flag = field(&mut next);
        if *flag == enabled { return Ok(()); }
        *flag = enabled;
        self.recalculate(next, false)
    }

    pub fn set_use_markup(&self, enabled: bool) -> Result<(), WidgetError> { self.set_flag(enabled, |s| &mut s.use_markup) }
    pub fn set_use_underline(&self, enabled: bool) -> Result<(), WidgetError> { self.set_flag(enabled, |s| &mut s.use_underline) }
    pub fn set_track_visited_links(&self, enabled: bool) -> Result<(), WidgetError> { self.set_flag(enabled, |s| &mut s.track_visited_links) }

    fn update(&self, change: impl FnOnce(&mut LabelSnapshot)) -> Result<(), WidgetError> {
        let mut next = (*self.snapshot()).clone();
        change(&mut next);
        self.commit(next)
    }

    pub fn set_xalign(&self, v: f32) {
        self.set_horizontal_alignment(clamp_unit_f32(v), false);
    }
    fn set_horizontal_alignment(&self, x: f32, physical: bool) {
        let mut next = (*self.snapshot()).clone();
        next.xalign = x;
        next.physical_xalign = physical;
        let _ = self.commit_policy(next, LabelCommit::HorizontalAlignment);
    }
    pub fn set_yalign(&self, v: f32) { let v = clamp_unit_f32(v); let _ = self.update(|n| n.yalign = v); }
    pub fn set_line_wrap(&self, enabled: bool) -> Result<(), WidgetError> { self.update(|n| n.wrap = enabled) }
    pub fn set_line_wrap_mode(&self, mode: LabelWrapMode) -> Result<(), WidgetError> { self.update(|n| n.wrap_mode = mode) }
    pub fn set_single_line_mode(&self, enabled: bool) -> Result<(), WidgetError> { self.update(|n| n.single_line_mode = enabled) }
    pub fn set_ellipsize(&self, mode: TextEllipsizeMode) -> Result<(), WidgetError> { self.update(|n| n.ellipsize = mode) }
    pub fn set_lines(&self, lines: i32) { let l = lines.max(LABEL_DEFAULT_LINES); let _ = self.update(|n| n.lines = l); }
    pub fn set_width_chars(&self, w: i32) { let w = w.max(-1); let _ = self.update(|n| n.width_chars = w); }
    pub fn set_max_width_chars(&self, w: i32) { let w = w.max(-1); let _ = self.update(|n| n.max_width_chars = w); }

    pub fn set_justify(&self, justification: LabelJustification) -> Result<(), WidgetError> {
        let mut next = (*self.snapshot()).clone();
        next.justification = justification;
        self.commit_policy(next, LabelCommit::Justification)
    }

    pub fn set_selectable(&self, selectable: bool) -> Result<(), WidgetError> {
        if !selectable && self.selectable() { self.update(|n| n.selection = LabelSelection::default())?; }
        self.update(|n| n.selectable = selectable)
    }

    fn selection_scalars(source: &LabelSnapshot) -> usize { source.text.chars().count() }

    fn select_scalars(&self, anchor: usize, cursor: usize) -> Result<(), ToolkitError> {
        let source = self.snapshot();
        if !source.selectable { return Ok(()); }
        let count = Self::selection_scalars(&source);
        let (mut anchor, mut cursor) = (anchor.min(count), cursor.min(count));
        if source.ellipsize != TextEllipsizeMode::None {
            let anchor_low = anchor <= cursor;
            for run in self.render_with(LabelRender::omitted_scalars).unwrap_or_default() {
                let (low, high) = if anchor_low { (&mut anchor, &mut cursor) } else { (&mut cursor, &mut anchor) };
                if run.start < *low && *low < run.end { *low = run.start; }
                if run.start < *high && *high < run.end { *high = run.end; }
            }
        }
        let mut next = (*source).clone();
        next.selection = LabelSelection { anchor, cursor };
        self.commit(next)
    }

    pub fn select_region(&self, start_offset: i32, end_offset: i32) -> Result<(), ToolkitError> {
        let source = self.snapshot();
        if !source.selectable { return Ok(()); }
        let count = Self::selection_scalars(&source);
        let off = |o: i32| usize::try_from(o).map_or(count, |v| v.min(count));
        self.select_scalars(off(start_offset), off(end_offset))
    }

    pub fn selection_action(&self, action: LabelSelectionAction) -> Result<(), ToolkitError> {
        let source = self.snapshot();
        if let LabelSelectionAction::Cursor { step, count, extend } = action {
            return self.move_cursor_step(&source, step, count, extend);
        }
        if !source.selectable || matches!(action, LabelSelectionAction::Move { count: 0, .. }) { return Ok(()); }
        let count = Self::selection_scalars(&source);
        let sel = source.selection;
        let next = match action {
            LabelSelectionAction::SelectAll => LabelSelection { anchor: 0, cursor: count },
            LabelSelectionAction::Clear => LabelSelection { anchor: sel.cursor, cursor: sel.cursor },
            LabelSelectionAction::Move { count: dist, extend } => {
                let cursor = if !extend && !sel.is_empty() {
                    if dist < 0 { sel.bounds().start } else { sel.bounds().end }
                } else if dist < 0 {
                    sel.cursor.saturating_sub(dist.unsigned_abs() as usize)
                } else {
                    sel.cursor.saturating_add(dist as usize).min(count)
                };
                LabelSelection { anchor: if extend { sel.anchor } else { cursor }, cursor }
            }
            LabelSelectionAction::Start { extend } => LabelSelection { anchor: if extend { sel.anchor } else { 0 }, cursor: 0 },
            LabelSelectionAction::End { extend } => LabelSelection { anchor: if extend { sel.anchor } else { count }, cursor: count },
            LabelSelectionAction::Cursor { .. } => return Ok(()),
        };
        self.select_scalars(next.anchor, next.cursor)
    }

    fn move_cursor_step(&self, source: &LabelSnapshot, step: EntryMovementStep, count: i32, extend: bool) -> Result<(), ToolkitError> {
        use EntryMovementStep as Step;
        if !source.selectable && source.links.is_empty() { return Ok(()); }
        let length = source.text.chars().count();
        let sel = source.selection;
        let old = sel.cursor;
        let (mut new, mut failed, mut bell) = (old, None, false);
        if !sel.is_empty() && !extend {
            let b = sel.bounds();
            new = match step {
                Step::VisualPositions => if (count < 0) == self.cursor_is_left_of_anchor(source)? { sel.cursor } else { sel.anchor },
                Step::LogicalPositions | Step::Words if count < 0 => b.start,
                Step::LogicalPositions | Step::Words => b.end,
                Step::DisplayLineEnds | Step::ParagraphEnds | Step::BufferEnds if count < 0 => 0,
                Step::DisplayLineEnds | Step::ParagraphEnds | Step::BufferEnds => length,
                Step::DisplayLines | Step::Paragraphs | Step::Pages | Step::HorizontalPages => old,
            };
        } else {
            match step {
                Step::LogicalPositions => new = label_move_logically(source, old, count)?,
                Step::VisualPositions => {
                    let rtl = self.visual_direction(source)? == TextShapeDirection::RightToLeft;
                    new = label_move_logically(source, old, if rtl { -count } else { count })?;
                    if new == old && !extend {
                        failed = Some(if count > 0 { WidgetFocusDirection::Right } else { WidgetFocusDirection::Left });
                    }
                    bell = new == old && extend;
                }
                Step::Words => { new = label_move_words(source, old, count)?; bell = new == old; }
                Step::DisplayLineEnds | Step::ParagraphEnds | Step::BufferEnds => { new = if count < 0 { 0 } else { length }; bell = new == old; }
                Step::DisplayLines | Step::Paragraphs | Step::Pages | Step::HorizontalPages => {}
            }
        }
        if let Some(dir) = failed && !self.widget().keynav_failed(dir)? {
            self.widget().get_toplevel()?.child_focus(dir)?;
        }
        if bell { let _ = self.widget().request_error_bell(); }
        if !source.selectable { return Ok(()); }
        self.select_scalars(if extend { sel.anchor } else { new }, new)
    }

    fn visual_direction(&self, source: &LabelSnapshot) -> Result<TextShapeDirection, ToolkitError> {
        widget_text_render_direction(&source.text, self.widget().direction())
            .map_err(|_| unsupported_policy("label policy: visual order unsupported"))
    }

    fn cursor_is_left_of_anchor(&self, source: &LabelSnapshot) -> Result<bool, ToolkitError> {
        let sel = source.selection;
        if self.visual_direction(source)? == TextShapeDirection::LeftToRight { return Ok(sel.cursor < sel.anchor); }
        let byte = |sc| scalar_byte(&source.text, sc).ok_or_else(err_sel_bounds);
        let (cursor, anchor) = (byte(sel.cursor)?, byte(sel.anchor)?);
        let starts: Vec<usize> = if source.wrap {
            self.render_with(LabelRender::line_starts).map_err(|_| ToolkitError::new(ErrorDomain::Label, ErrorKind::NotFound, "label policy: missing layout"))?
        } else {
            label_paragraph_starts(&source.text, source.single_line_mode).into_iter().filter_map(|sc| scalar_byte(&source.text, sc)).collect()
        };
        let line = |b| starts.partition_point(|&s| s <= b);
        let (cl, al) = (line(cursor), line(anchor));
        Ok(if cl != al { cl < al } else { sel.cursor > sel.anchor })
    }

    pub fn horizontal_request<E: std::fmt::Debug>(
        &self,
        metrics: LabelWidthMetrics,
        mut provider: impl FnMut(Option<f64>) -> Result<f64, E>,
    ) -> Result<RequestedSize, ToolkitError> {
        let policy = |err| ToolkitError::message(ErrorDomain::Label, ErrorKind::InvalidArgument, format!("label measure: policy: {err:?}"));
        let (ch, dig) = (metrics.approximate_character_width, metrics.approximate_digit_width);
        if [ch, dig].iter().any(|&m| !m.is_finite() || m < 0.0) {
            return Err(policy(ToolkitError::new(ErrorDomain::Label, ErrorKind::InvalidGeometry, "label policy: invalid width metrics")));
        }
        let source = self.snapshot();
        let flexible = source.wrap || source.ellipsize != TextEllipsizeMode::None;
        let metric = ch.max(dig);
        let min_hint = metric * f64::from(source.width_chars.max(0));
        let nat_hint = (flexible && source.max_width_chars >= 0).then(|| metric * f64::from(source.max_width_chars));
        let mut measure = |w: Option<f64>| -> Result<f64, ToolkitError> {
            let m = provider(w).map_err(|e| ToolkitError::message(ErrorDomain::Label, ErrorKind::InvalidArgument, format!("label measure: provider: {e:?}")))?;
            if !m.is_finite() || m < 0.0 {
                return Err(ToolkitError::message(ErrorDomain::Label, ErrorKind::InvalidGeometry, format!("label measure: invalid width: {m:?}")));
            }
            Ok(m.max(min_hint))
        };
        let mut natural = measure(None)?;
        let mut minimum = natural;
        if flexible {
            minimum = measure(Some(min_hint))?;
            if let Some(hint) = nat_hint.filter(|&h| natural > h) { natural = measure(Some(minimum.max(hint)))?; }
            minimum = minimum.min(natural);
        }
        RequestedSize::new(minimum.ceil() as u32, natural.ceil() as u32)
            .map_err(|_| policy(ToolkitError::new(ErrorDomain::Label, ErrorKind::Overflow, "label policy: width overflow")))
    }

    crate::signal_methods! {
        pub connect connect_changed(&LabelChange) => [inner.changed];
        pub disconnect disconnect_changed => [inner.changed];
        pub connect connect_text_changed(&PropertyChange<String>) => [inner.text_changed];
        pub disconnect disconnect_text_changed => [inner.text_changed];
    }

    pub fn downgrade(&self) -> WeakLabel { crate::handle::RcHandle::downgrade(self) }
}

impl Label {
    fn synchronize_selection_input(&self, wanted: bool) {
        if !wanted { drop(self.inner.selection_input.take()); return; }
        if self.inner.selection_input.borrow().is_some() { return; }
        let widget = self.widget();
        let (Ok(drag), Ok(press)) = (GestureDrag::new(widget), GestureMultiPress::new(widget)) else { return; };
        drag.set_exclusive(true);
        press.set_button(GESTURE_ANY_BUTTON);
        press.set_exclusive(true);
        let (wl, wd, wp) = (self.downgrade(), drag.downgrade(), press.downgrade());
        let (wl1, wd1) = (wl.clone(), wd.clone());
        let begin = drag.connect_drag_begin(move |s| { if let (Some(l), Some(g)) = (wl1.upgrade(), wd1.upgrade()) { l.record_action(l.selection_drag_begin(&g, *s)); } });
        let wl2 = wl.clone();
        let update = drag.connect_drag_update(move |o| { if let (Some(l), Some(g)) = (wl2.upgrade(), wd.upgrade()) { l.record_action(l.selection_drag_update(&g, *o)); } });
        let (wl3, wp1) = (wl.clone(), wp.clone());
        let pressed = press.connect_pressed(move |p| { if let (Some(l), Some(g)) = (wl3.upgrade(), wp1.upgrade()) { l.record_action(l.selection_pressed(&g, p)); } });
        let released = press.connect_released(move |p| { if let (Some(l), Some(g)) = (wl.upgrade(), wp.upgrade()) { l.record_action(l.selection_released(&g, p)); } });
        self.inner.selection_input.replace(Some(LabelSelectionInput { drag, press, handlers: [begin, update, pressed, released] }));
    }

    fn record_action(&self, result: Result<(), ToolkitError>) {
        if let Err(err) = result { self.inner.action_error.replace(Some(err)); }
    }

    fn set_pointer_selection(&self, change: impl FnOnce(&mut LabelPointerSelection)) {
        let mut s = self.inner.pointer_selection.get();
        change(&mut s);
        self.inner.pointer_selection.set(s);
    }

    fn scalar_at(&self, point: GdkEventPoint) -> Result<usize, ToolkitError> { self.render_with(|r| r.scalar_at(point)) }

    fn selection_pressed(&self, gesture: &Gesture, press: &GesturePress) -> Result<(), ToolkitError> {
        let (seq, button, source) = (gesture.get_current_sequence(), gesture.get_current_button(), self.snapshot());
        let link = self.hit_link(press.position).ok().flatten().map(|i| source.links[i].bytes.start);
        self.update_link_pointer(link)?;
        let _ = gesture.set_sequence_state(seq, EventSequenceState::Claimed);
        if link.is_some() && button == GDK_BUTTON_PRIMARY { self.set_link_pointer_pressed(true)?; }
        if !source.selectable {
            if link.is_none() { let _ = gesture.set_state(EventSequenceState::Denied); }
            return Ok(());
        }
        if button != GDK_BUTTON_PRIMARY { return Ok(()); }
        if !self.widget().has_focus() {
            self.set_pointer_selection(|s| s.in_click = true);
            let focused = self.widget().grab_focus();
            self.set_pointer_selection(|s| s.in_click = false);
            focused?;
        }
        match press.count {
            LABEL_ALL_PRESS => self.select_scalars(0, Self::selection_scalars(&self.snapshot()))?,
            LABEL_WORD_PRESS => { self.set_pointer_selection(|s| s.select_words = true); self.select_word()?; }
            _ => self.set_pointer_selection(|s| s.select_words = false),
        }
        Ok(())
    }

    fn selection_released(&self, gesture: &Gesture, press: &GesturePress) -> Result<(), ToolkitError> {
        if !gesture.handles_sequence(gesture.get_current_sequence()) || press.count != 1 { return Ok(()); }
        if self.inner.pointer_selection.get().in_drag {
            self.set_pointer_selection(|s| s.in_drag = false);
            let index = self.scalar_at(press.position)?;
            return self.select_scalars(index, index);
        }
        self.release_link_pointer().map(|_| ())
    }

    fn selection_drag_begin(&self, gesture: &Gesture, start: GdkEventPoint) -> Result<(), ToolkitError> {
        let source = self.snapshot();
        if !source.selectable { let _ = gesture.set_state(EventSequenceState::Denied); return Ok(()); }
        let index = self.scalar_at(start)?;
        let bounds = source.selection.bounds();
        let (mut min, mut max) = (bounds.start, bounds.end);
        let shift = gesture.get_last_event(gesture.get_current_sequence()).and_then(|e| e.get_state()).is_some_and(|s| s & ACCEL_SHIFT != 0);
        if !source.selection.is_empty() && shift {
            if index > min && index < max {
                if index - min > max - index { max = index; } else { min = index; }
            } else {
                min = min.min(index);
                max = max.max(index);
            }
            if index == min { std::mem::swap(&mut min, &mut max); }
            return self.select_scalars(min, max);
        }
        if min < max && (min..=max).contains(&index) {
            self.set_pointer_selection(|s| { s.in_drag = !s.select_words; s.drag_start = start; });
            return Ok(());
        }
        self.select_scalars(index, index)
    }

    fn selection_drag_update(&self, gesture: &Gesture, offset: GdkEventPoint) -> Result<(), ToolkitError> {
        let Some(start) = gesture.get_start_point() else { return Ok(()); };
        let point = GdkEventPoint { x: start.x + offset.x, y: start.y + offset.y };
        let state = self.inner.pointer_selection.get();
        if state.in_drag {
            if self.widget().drag_check_threshold(state.drag_start.x as i32, state.drag_start.y as i32, point.x as i32, point.y as i32)? {
                self.set_pointer_selection(|s| s.in_drag = false);
                self.begin_selection_drag(gesture, state.drag_start);
            }
            return Ok(());
        }
        let index = self.scalar_at(point)?;
        let source = self.snapshot();
        let sel = source.selection;
        if !state.select_words { return self.select_scalars(sel.anchor, index); }
        let (min, max) = (label_move_words(&source, index, -1)?, label_move_words(&source, index, 1)?);
        let (mut anchor, mut end, b) = (sel.anchor, sel.cursor, sel.bounds());
        if min < b.start { anchor = min; end = b.end; }
        else if b.end < max { anchor = max; end = b.start; }
        else if anchor == b.start { if anchor != min { anchor = max; } }
        else if anchor != max { anchor = min; }
        self.select_scalars(anchor, end)
    }

    fn begin_selection_drag(&self, gesture: &Gesture, start: GdkEventPoint) {
        let widget = self.widget().clone();
        let Some(runtime) = widget.current_event_runtime().ok().flatten() else { return; };
        let targets = SharedTargetList::new(&[]);
        if targets.add_text_targets(0, None).is_err() { return; }
        let event = gesture.get_last_event(gesture.get_current_sequence());
        let actions = GdkDragActions::new([GdkDragAction::Copy]);
        let _ = runtime.context().spawn_local(async move {
            let _ = widget.drag_begin_with_coordinates(Some(&targets), actions, GDK_BUTTON_PRIMARY, event.as_ref(), start.x as i32, start.y as i32).await;
        });
    }

    fn select_word(&self) -> Result<(), ToolkitError> {
        let source = self.snapshot();
        let sel = source.selection;
        let (start, end, b) = (label_move_words(&source, sel.cursor, -1)?, label_move_words(&source, sel.cursor, 1)?, sel.bounds());
        self.select_scalars(b.start.min(start), b.end.max(end))
    }

    fn primary_clipboard(&self) -> Option<Clipboard> {
        self.widget().get_clipboard(SelectionTarget::new(LABEL_PRIMARY_SELECTION).ok()?).ok()
    }

    fn primary_owner(&self) -> ClipboardOwner {
        self.inner.primary_owner.borrow_mut().get_or_insert_with(|| ClipboardOwner::new(LabelPrimaryOwner(self.downgrade()))).clone()
    }

    fn owns_primary(&self, clipboard: &Clipboard) -> bool {
        clipboard.get_owner().is_some_and(|o| {
            o.downcast_ref::<LabelPrimaryOwner>().and_then(|o| o.0.upgrade()).is_some_and(|l| Rc::ptr_eq(&l.inner, &self.inner))
        })
    }

    fn update_primary_selection(&self, source: &LabelSnapshot) {
        let Some(clipboard) = self.primary_clipboard() else { return; };
        let future = if source.selectable && !source.selection.is_empty() {
            let Ok(targets) = TEXT_ENCODING_TARGETS.iter().map(|n| SelectionTarget::new(n)).collect::<Result<Vec<_>, _>>() else { return; };
            let codec = |e: &dyn std::fmt::Debug| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("clipboard: codec: {:?}", format!("{e:?}")));
            let weak = self.downgrade();
            let get: ClipboardGet = Rc::new(move |cb, target, _| {
                let label = weak.upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "clipboard: closed"))?;
                let mut data = SelectionData::new(cb.get_selection(), target.clone());
                if let Some(text) = label.selected_text().map_err(|e| codec(&e))? { data.set_text(&text).map_err(|e| codec(&e))?; }
                Ok(data)
            });
            let weak = self.downgrade();
            let clear: ClipboardClear = Rc::new(move |_| { if let Some(l) = weak.upgrade() { l.collapse_lost_selection(); } });
            let claim = clipboard.set_with_owner(targets, get, Some(clear), &self.primary_owner());
            Box::pin(async move { claim.await.map(|_| ()) }) as ClipboardFuture<()>
        } else if self.owns_primary(&clipboard) {
            clipboard.clear()
        } else {
            return;
        };
        let _ = clipboard.main_context().spawn_local(async move { let _ = future.await; });
    }

    fn collapse_lost_selection(&self) {
        let source = self.snapshot();
        if source.selection.is_empty() { return; }
        let mut next = (*source).clone();
        next.selection.anchor = next.selection.cursor;
        self.inner.snapshot.replace(Rc::new(next));
        let _ = self.widget().queue_draw();
    }
}

pub(super) fn label_parse(source: &str, enabled: bool) -> (String, Vec<usize>, Option<char>) {
    if !enabled { return (source.to_owned(), Vec::new(), None); }
    let (mut text, mut positions, mut pending, mut mnemonic, mut index) = (String::with_capacity(source.len()), Vec::new(), false, None, 0usize);
    for ch in source.chars() {
        if !pending && ch == '_' { pending = true; continue; }
        if pending && ch != '_' { positions.push(index); mnemonic.get_or_insert(ch); }
        text.push(ch);
        index += 1;
        pending = false;
    }
    (text, positions, mnemonic)
}

struct LabelMnemonicRegistration { bindings: Vec<(WeakWidgetState, WidgetMnemonicAdmission)>, window: Option<WeakWindow> }

impl Drop for LabelMnemonicRegistration {
    fn drop(&mut self) {
        for (root, admission) in &self.bindings {
            if let Some(root) = root.upgrade() { root.retire_mnemonic_admission(*admission); }
        }
    }
}

fn invalidate_mnemonic_window(window: Option<WeakWindow>) {
    if let Some(w) = window.and_then(|w| w.upgrade()) && !w.widget().is_destroyed() {
        let _ = w.invalidate_mnemonic_registry();
    }
}

impl Label {
    pub(super) fn clear_mnemonic_registration(&self) {
        let retired = self.inner.mnemonic_registration.take();
        let window = retired.as_ref().and_then(|r| r.window.clone());
        drop(retired);
        invalidate_mnemonic_window(window);
    }

    pub(super) fn synchronize_mnemonic_registration(&self) -> Result<(), WidgetError> {
        let retired = self.inner.mnemonic_registration.take();
        let old_window = retired.as_ref().and_then(|r| r.window.clone());
        drop(retired);
        let result = self.register_mnemonic();
        let new_window = self.inner.mnemonic_registration.borrow().as_ref().and_then(|r| r.window.clone());
        invalidate_mnemonic_window(old_window);
        invalidate_mnemonic_window(new_window);
        result
    }

    fn register_mnemonic(&self) -> Result<(), WidgetError> {
        let window = self.widget().containing_window()?;
        self.synchronize_mnemonic_visibility(window.as_ref())?;
        let key = self.snapshot().mnemonic_keyval;
        if key == KEYVAL_VOID_SYMBOL { return Ok(()); }
        let mut menu = None;
        let mut current = self.widget().checked_container_parent()?;
        while let Some(parent) = current {
            if parent.has_style_type("GtkMenuShell") { menu = Some(parent); break; }
            current = parent.checked_container_parent()?;
        }
        let mut reg = LabelMnemonicRegistration { bindings: Vec::new(), window: None };
        if let Some(menu) = &menu {
            reg.bindings.push((menu.downgrade(), menu.admit_mnemonic_target(key, self.widget())?));
        }
        let popup = menu.as_ref().is_some_and(|m| m.has_style_type("GtkMenu"));
        if let Some(window) = window.filter(|_| !popup) {
            let root = window.widget();
            reg.bindings.push((root.downgrade(), root.admit_mnemonic_target(key, self.widget())?));
            reg.window = Some(window.downgrade());
        }
        if !reg.bindings.is_empty() { self.inner.mnemonic_registration.replace(Some(reg)); }
        Ok(())
    }

    pub(crate) fn mnemonics_visible(&self) -> bool { self.inner.mnemonics_visible.get() }

    pub(super) fn set_mnemonics_visible(&self, visible: bool) -> Result<(), WidgetError> {
        if self.inner.mnemonics_visible.replace(visible) != visible && self.mnemonic().is_some() {
            self.widget().queue_resize()?;
            self.widget().queue_draw()?;
        }
        Ok(())
    }

    fn synchronize_mnemonic_visibility(&self, window: Option<&Window>) -> Result<(), WidgetError> {
        let previous = self.inner.mnemonic_window.borrow().clone().and_then(|w| w.upgrade());
        if previous.as_ref().map(Window::owner_id) == window.map(Window::owner_id) { return Ok(()); }
        if let Some(w) = window { w.ensure_mnemonic_visibility_observer(); }
        self.inner.mnemonic_window.replace(window.map(Window::downgrade));
        if let Some(w) = window { self.set_mnemonics_visible(w.get_mnemonics_visible())?; }
        Ok(())
    }

    pub fn get_mnemonic_widget(&self) -> Option<WidgetState> {
        self.inner.mnemonic_widget.borrow().clone().and_then(|t| t.upgrade())
    }

    pub(super) fn notify_mnemonic_widget(&self) { self.notify("mnemonic-widget"); }

    pub fn set_mnemonic_widget(&self, target: Option<&WidgetState>) -> Result<(), WidgetError> {
        self.widget().ensure_live()?;
        self.link_mnemonic_widget(target)
    }

    fn link_mnemonic_widget(&self, target: Option<&WidgetState>) -> Result<(), WidgetError> {
        if let Some(target) = target { target.prepare_mnemonic_label_link()?; }
        let previous = self.inner.mnemonic_widget.replace(target.map(WidgetState::downgrade));
        let identity = Rc::as_ptr(&self.inner);
        if let Some(prev) = previous.and_then(|p| p.upgrade()) { prev.unlink_mnemonic_label(identity); }
        if let Some(target) = target {
            target.unlink_mnemonic_label(identity);
            target.inner.mnemonic_labels.borrow_mut().push(self.downgrade());
            target.inner.mnemonic_target_watchers.borrow_mut().push(self.downgrade());
        }
        self.notify_mnemonic_widget();
        Ok(())
    }
}
