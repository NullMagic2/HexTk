//! Module: hex_toolkit::text_buffer
//! Purpose: Own multiline UTF-8 text, gravity marks, tag ranges and checked coordinates.
//! Architecture: Immutable documents share Rc storage; OwnerId scopes marks and iterators;
//! operation signals precede default handlers while change signals follow commits.

use crate::editable::TextSelection;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::identity::OwnerId;
use crate::image::ImagePixels;
use crate::signal::{HandlerId, Signal};
use crate::text_attributes::{TextAttributes, TextAttributesValues, resolve_text_attributes};
use crate::text_tag::{
    TextTag, TextTagEntry, TextTagHandle, TextTagProperties, TextTagTable, TextTagTableSnapshot,
};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;

pub(crate) const TEXT_INSERT_MARK: &str = "insert";
pub(crate) const TEXT_SELECTION_BOUND_MARK: &str = "selection_bound";

const INITIAL_INSERT_MARK_ID: u64 = 1;
const INITIAL_SELECTION_MARK_ID: u64 = 2;
const INITIAL_NEXT_MARK_ID: u64 = 3;
const PARAGRAPH_SEPARATOR: char = '\u{2029}';
const TEXT_OBJECT_REPLACEMENT: &str = "\u{fffc}";
pub(crate) const MAX_AUTOMATIC_USER_ACTIONS: usize = 64;

fn buf_err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Text, kind, msg)
}

fn tag_err(err: impl std::fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("text buffer: tag: {err:?}"))
}

fn boundary_err(err: impl std::fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidArgument, format!("text buffer: cursor boundary: {err:?}"))
}

/// Nonempty half-open scalar range belonging to an exact table admission.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextTagRange {
    pub tag: TextTagHandle,
    pub range: TextSelection,
}

/// Placement relative to insertion at a mark's exact scalar position.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextMarkGravity { Left, Right }

/// Nonreused buffer-scoped mark identity.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct TextMarkHandle {
    owner: OwnerId,
    id: u64,
}

/// Mark state recorded in one immutable buffer image.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TextMarkSnapshot {
    pub handle: TextMarkHandle,
    pub name: Option<Rc<str>>,
    pub gravity: TextMarkGravity,
    pub offset: usize,
    pub visible: bool,
}

#[doc(hidden)]
pub struct MarkState {
    name: Option<Rc<str>>,
    gravity: TextMarkGravity,
    visible: bool,
    admission: Option<(WeakTextBuffer, TextMarkHandle)>,
}

/// Reference-counted mark body, distinct from each buffer admission.
#[derive(Clone)]
pub struct TextMark {
    inner: Rc<RefCell<MarkState>>,
}

impl PartialEq for TextMark {
    fn eq(&self, other: &Self) -> bool { Rc::ptr_eq(&self.inner, &other.inner) }
}
impl Eq for TextMark {}

crate::impl_rc_handle!(TextMark => RefCell<MarkState>, inner);
pub type WeakTextMark = crate::handle::WeakHandle<TextMark>;

impl std::fmt::Debug for TextMark {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextMark")
            .field("name", &self.get_name())
            .field("gravity", &self.gravity())
            .field("visible", &self.get_visible())
            .field("placement", &self.placement())
            .finish()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextMarkNotificationKind { Set, Deleted }

impl TextMark {
    pub fn new(name: Option<&str>, left_gravity: bool) -> Self {
        let gravity = if left_gravity { TextMarkGravity::Left } else { TextMarkGravity::Right };
        Self::from_parts(name.map(Rc::from), gravity, false)
    }

    fn from_parts(name: Option<Rc<str>>, gravity: TextMarkGravity, visible: bool) -> Self {
        Self { inner: Rc::new(RefCell::new(MarkState { name, gravity, visible, admission: None })) }
    }

    pub fn downgrade(&self) -> WeakTextMark { crate::handle::RcHandle::downgrade(self) }
    pub fn get_name(&self) -> Option<Rc<str>> { self.inner.borrow().name.clone() }
    pub fn gravity(&self) -> TextMarkGravity { self.inner.borrow().gravity }
    pub fn get_left_gravity(&self) -> bool { self.gravity() == TextMarkGravity::Left }
    pub fn get_visible(&self) -> bool { self.inner.borrow().visible }

    fn attached(&self) -> Option<(TextBuffer, TextMarkHandle)> {
        let (owner, handle) = self.inner.borrow().admission.clone()?;
        Some((owner.upgrade()?, handle))
    }

    pub fn get_buffer(&self) -> Option<TextBuffer> { self.attached().map(|(b, _)| b) }
    pub fn get_deleted(&self) -> bool { self.attached().is_none() }
    pub fn admission(&self) -> Option<TextMarkHandle> { self.attached().map(|(_, h)| h) }
    pub fn placement(&self) -> Option<TextMarkSnapshot> {
        let (buffer, handle) = self.attached()?;
        buffer.snapshot().mark(handle).ok()
    }

    pub fn set_visible(&self, visible: bool) -> Result<(), ToolkitError> {
        match self.attached() {
            Some((buffer, handle)) => buffer.set_mark_visible(handle, visible),
            None => { self.inner.borrow_mut().visible = visible; Ok(()) }
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextChildAnchorId(OwnerId);

struct ChildAnchorState {
    inserted: bool,
    buffer: Option<WeakTextBuffer>,
    widgets: Vec<(OwnerId, crate::widget_object::WeakOwnedWidget)>,
}

struct ChildAnchorInner {
    id: TextChildAnchorId,
    state: RefCell<ChildAnchorState>,
}

/// Inline one-slot buffer object; views own widget bodies, the anchor holds weak admissions.
#[derive(Clone)]
pub struct TextChildAnchor {
    inner: Rc<ChildAnchorInner>,
}

impl Default for TextChildAnchor {
    fn default() -> Self { Self::new() }
}

impl std::fmt::Debug for TextChildAnchor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextChildAnchor").field("id", &self.id()).field("deleted", &self.get_deleted()).finish()
    }
}

impl TextChildAnchor {
    pub fn new() -> Self {
        Self {
            inner: Rc::new(ChildAnchorInner {
                id: TextChildAnchorId(OwnerId::new()),
                state: RefCell::new(ChildAnchorState { inserted: false, buffer: None, widgets: Vec::new() }),
            }),
        }
    }

    pub fn id(&self) -> TextChildAnchorId { self.inner.id }
    pub fn get_deleted(&self) -> bool { self.get_buffer().is_none() }
    pub fn get_buffer(&self) -> Option<TextBuffer> { self.inner.state.borrow().buffer.as_ref()?.upgrade() }

    pub fn get_widgets(&self) -> Vec<crate::widget_object::OwnedWidget> {
        self.inner.state.borrow().widgets.iter().filter_map(|(_, w)| w.upgrade()).collect()
    }

    pub(crate) fn register_widget(&self, token: OwnerId, widget: &crate::widget_object::OwnedWidget) {
        let mut state = self.inner.state.borrow_mut();
        state.widgets.retain(|(_, w)| w.is_alive());
        state.widgets.push((token, widget.downgrade()));
    }

    pub(crate) fn unregister_widget(&self, token: OwnerId) {
        self.inner.state.borrow_mut().widgets.retain(|(current, _)| *current != token);
    }
}

#[derive(Clone, Debug)]
pub enum TextEmbeddedObject {
    ChildAnchor(TextChildAnchor),
    Image(Arc<ImagePixels>),
}

#[derive(Clone, Debug)]
pub struct TextEmbeddedSlot {
    pub offset: usize,
    pub object: TextEmbeddedObject,
}

/// Captured scalar position scoped to one text generation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextIter {
    owner: OwnerId,
    generation: u64,
    offset: usize,
}

impl TextIter {
    pub fn offset(self) -> usize { self.offset }
    pub fn copy(self) -> Self { self }
    pub fn free(_iter: Option<Self>) {}
    pub fn generation(self) -> u64 { self.generation }
    pub fn assign(&mut self, other: Self) { *self = other; }
    pub fn get_offset(self, image: &TextBufferSnapshot) -> Result<usize, ToolkitError> { image.validate(self) }
    pub fn get_line(self, image: &TextBufferSnapshot) -> Result<usize, ToolkitError> {
        Ok(image.document.line_at(image.validate(self)?))
    }
    pub fn starts_line(self, image: &TextBufferSnapshot) -> Result<bool, ToolkitError> {
        let offset = image.validate(self)?;
        Ok(offset == image.document.lines[image.document.line_at(offset)])
    }
    pub fn ends_line(self, image: &TextBufferSnapshot) -> Result<bool, ToolkitError> {
        Ok(image.document.ends_line(image.validate(self)?))
    }
    pub fn compare(self, other: Self, image: &TextBufferSnapshot) -> Result<std::cmp::Ordering, ToolkitError> {
        image.compare_iters(self, other)
    }
    pub fn equal(self, other: Self, image: &TextBufferSnapshot) -> Result<bool, ToolkitError> {
        image.equal_iters(self, other)
    }
    pub fn order(&mut self, other: &mut Self, image: &TextBufferSnapshot) -> Result<(), ToolkitError> {
        let r = image.order_iters(*self, *other)?;
        (*self, *other) = (r.start, r.end);
        Ok(())
    }
    pub fn in_range(self, first: Self, second: Self, image: &TextBufferSnapshot) -> Result<bool, ToolkitError> {
        image.iter_in_range(self, TextIterRange { start: first, end: second })
    }
    pub fn get_text(self, other: Self, image: &TextBufferSnapshot) -> Result<String, ToolkitError> {
        image.text_between(self, other)
    }
    pub fn get_pixbuf(self, image: &TextBufferSnapshot) -> Result<Option<Arc<ImagePixels>>, ToolkitError> {
        image.image_pixels(self)
    }
    pub fn get_marks(self, buffer: &TextBuffer) -> Result<Vec<TextMark>, ToolkitError> {
        buffer.mark_objects_at(self)
    }
    pub fn has_tag(self, tag: TextTagHandle, image: &TextBufferSnapshot) -> Result<bool, ToolkitError> {
        image.has_tag(self, tag)
    }
    pub fn editable(self, default_editable: bool, image: &TextBufferSnapshot) -> Result<bool, ToolkitError> {
        image.editable(self, default_editable)
    }
    pub fn can_insert(self, default_editable: bool, image: &TextBufferSnapshot) -> Result<bool, ToolkitError> {
        image.can_insert(self, default_editable)
    }
    pub fn starts_word(&self, image: &TextBufferSnapshot) -> Result<bool, ToolkitError> { image.starts_word(*self) }
    pub fn ends_word(&self, image: &TextBufferSnapshot) -> Result<bool, ToolkitError> { image.ends_word(*self) }
    pub fn inside_word(&self, image: &TextBufferSnapshot) -> Result<bool, ToolkitError> { image.inside_word(*self) }
    pub fn inside_sentence(&self, image: &TextBufferSnapshot) -> Result<bool, ToolkitError> { image.inside_sentence(*self) }
    pub fn is_cursor_position(&self, image: &TextBufferSnapshot) -> Result<bool, ToolkitError> { image.is_cursor_position(*self) }

    pub fn move_by(&mut self, image: &TextBufferSnapshot, kind: TextIterMoveKind, count: i32) -> Result<bool, ToolkitError> {
        let (pos, ret) = image.move_iter(*self, kind, count)?;
        *self = pos;
        Ok(ret)
    }

    pub fn set_offset(&mut self, image: &TextBufferSnapshot, offset: i32) -> Result<(), ToolkitError> {
        image.validate(*self)?;
        let pos = if offset < 0 { image.character_count() } else { (offset as usize).min(image.character_count()) };
        *self = image.iter(pos);
        Ok(())
    }

    pub fn set_line_offset(&mut self, image: &TextBufferSnapshot, offset: i32) -> Result<(), ToolkitError> {
        let origin = image.validate(*self)?;
        let line = image.document.line_at(origin);
        let start = image.document.lines[line];
        let len = image.document.line_end(line) - start;
        let off = usize::try_from(offset)
            .ok()
            .filter(|&n| n <= len)
            .ok_or_else(|| buf_err(ErrorKind::InvalidGeometry, "text buffer: invalid line offset"))?;
        *self = image.iter(start + off);
        Ok(())
    }

    pub fn forward_to_end(&mut self, image: &TextBufferSnapshot) -> Result<(), ToolkitError> {
        image.validate(*self)?;
        *self = image.iter(image.character_count());
        Ok(())
    }

    pub fn forward_to_line_end(&mut self, image: &TextBufferSnapshot) -> Result<bool, ToolkitError> {
        let origin = image.validate(*self)?;
        let position = image.forward_to_line_end(*self)?;
        *self = position;
        Ok(position.offset != origin && position.offset != image.character_count())
    }

    pub fn get_buffer(self, image: &TextBufferSnapshot) -> Result<Option<TextBuffer>, ToolkitError> {
        image.validate(self)?;
        Ok(image.owner_buffer.upgrade().map(|inner| TextBuffer { inner }))
    }

    pub fn get_attributes(self, image: &TextBufferSnapshot, values: &TextAttributes) -> Result<bool, ToolkitError> {
        let (resolved, has_tags) = image.attributes_at(self, &values.values())?;
        values.replace_values(resolved);
        Ok(has_tags)
    }

    pub fn get_language(self, image: &TextBufferSnapshot, default_language: Option<&str>) -> Result<Option<String>, ToolkitError> {
        let mut base = TextAttributesValues::default();
        let lang = match default_language {
            Some(l) => l,
            None => image.word_defaults.language().map_err(boundary_err)?,
        };
        base.language = Some(lang.to_owned());
        Ok(image.attributes_at(self, &base)?.0.language)
    }
}

macro_rules! iter_motions {
    ($($single:ident, $counted:ident => $kind:ident;)*) => {
        impl TextIter {
            $(
                pub fn $single(&mut self, image: &TextBufferSnapshot) -> Result<bool, ToolkitError> {
                    self.move_by(image, TextIterMoveKind::$kind, 1)
                }
                pub fn $counted(&mut self, image: &TextBufferSnapshot, count: i32) -> Result<bool, ToolkitError> {
                    self.move_by(image, TextIterMoveKind::$kind, count)
                }
            )*
        }
    };
}

iter_motions! {
    forward_char, forward_chars => ForwardChars;
    backward_char, backward_chars => BackwardChars;
    forward_word_end, forward_word_ends => ForwardWordEnds;
    backward_word_start, backward_word_starts => BackwardWordStarts;
    forward_visible_word_end, forward_visible_word_ends => ForwardVisibleWordEnds;
    backward_visible_word_start, backward_visible_word_starts => BackwardVisibleWordStarts;
    forward_sentence_end, forward_sentence_ends => ForwardSentenceEnds;
    backward_sentence_start, backward_sentence_starts => BackwardSentenceStarts;
    forward_cursor_position, forward_cursor_positions => ForwardCursorPositions;
    backward_cursor_position, backward_cursor_positions => BackwardCursorPositions;
    forward_visible_cursor_position, forward_visible_cursor_positions => ForwardVisibleCursorPositions;
    backward_visible_cursor_position, backward_visible_cursor_positions => BackwardVisibleCursorPositions;
    forward_line, forward_lines => ForwardLines;
    backward_line, backward_lines => BackwardLines;
    forward_visible_line, forward_visible_lines => ForwardVisibleLines;
    backward_visible_line, backward_visible_lines => BackwardVisibleLines;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextTagBoundary { Starts, Ends }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextVisibleCoordinates {
    pub line: usize,
    pub line_offset: usize,
    pub line_index: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextSearchVisibility { All, Visible }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct TextSearchFlags(u32);

impl TextSearchFlags {
    pub const ALL: Self = Self(0);
    pub(crate) const VISIBLE_ONLY: Self = Self(1);
    pub const fn from_bits(bits: u32) -> Self { Self(bits) }
    pub const fn bits(self) -> u32 { self.0 }
    pub const fn contains(self, flag: Self) -> bool { self.0 & flag.0 == flag.0 }
}

impl std::ops::BitOr for TextSearchFlags {
    type Output = Self;
    fn bitor(self, other: Self) -> Self { Self(self.0 | other.0) }
}

impl From<TextSearchVisibility> for TextSearchFlags {
    fn from(v: TextSearchVisibility) -> Self {
        match v { TextSearchVisibility::All => Self::ALL, TextSearchVisibility::Visible => Self::VISIBLE_ONLY }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextSearchMatch { pub start: TextIter, pub end: TextIter }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextIterRange { pub start: TextIter, pub end: TextIter }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextIterMoveKind {
    ForwardChars, BackwardChars, ForwardLines, BackwardLines,
    ForwardVisibleLines, BackwardVisibleLines, ForwardWordEnds, BackwardWordStarts,
    ForwardVisibleWordEnds, BackwardVisibleWordStarts, ForwardSentenceEnds, BackwardSentenceStarts,
    ForwardCursorPositions, BackwardCursorPositions,
    ForwardVisibleCursorPositions, BackwardVisibleCursorPositions,
}

impl TextIterMoveKind {
    fn reverse(self) -> Self {
        use TextIterMoveKind::*;
        match self {
            ForwardChars => BackwardChars, BackwardChars => ForwardChars,
            ForwardLines => BackwardLines, BackwardLines => ForwardLines,
            ForwardVisibleLines => BackwardVisibleLines, BackwardVisibleLines => ForwardVisibleLines,
            ForwardWordEnds => BackwardWordStarts, BackwardWordStarts => ForwardWordEnds,
            ForwardVisibleWordEnds => BackwardVisibleWordStarts, BackwardVisibleWordStarts => ForwardVisibleWordEnds,
            ForwardSentenceEnds => BackwardSentenceStarts, BackwardSentenceStarts => ForwardSentenceEnds,
            ForwardCursorPositions => BackwardCursorPositions, BackwardCursorPositions => ForwardCursorPositions,
            ForwardVisibleCursorPositions => BackwardVisibleCursorPositions, BackwardVisibleCursorPositions => ForwardVisibleCursorPositions,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextIterCoordinates {
    pub offset: usize,
    pub byte_offset: usize,
    pub line: usize,
    pub line_offset: usize,
    pub line_index: usize,
    pub characters_in_line: usize,
    pub bytes_in_line: usize,
    pub starts_line: bool,
    pub ends_line: bool,
    pub is_end: bool,
}

#[derive(Debug)]
struct Document {
    text: String,
    bytes: Vec<usize>,
    lines: Vec<usize>,
    cursors: RefCell<Option<Rc<crate::text_boundaries::TextCursorMap>>>,
    sentences: RefCell<Option<Rc<crate::text_boundaries::TextSentenceMap>>>,
}

impl Document {
    fn count(&self) -> usize { self.bytes.len() - 1 }
    fn line_at(&self, offset: usize) -> usize { self.lines.partition_point(|&s| s <= offset) - 1 }
    fn line_end(&self, line: usize) -> usize { self.lines.get(line + 1).copied().unwrap_or_else(|| self.count()) }
    fn slice(&self, start: usize, end: usize) -> &str { &self.text[self.bytes[start]..self.bytes[end]] }

    fn character(&self, offset: usize) -> Option<char> {
        (offset < self.count()).then(|| self.text[self.bytes[offset]..self.bytes[offset + 1]].chars().next()).flatten()
    }

    fn ends_line(&self, offset: usize) -> bool {
        match self.character(offset) {
            None | Some('\r' | PARAGRAPH_SEPARATOR) => true,
            Some('\n') => offset == self.lines[self.line_at(offset)] || self.character(offset - 1) != Some('\r'),
            _ => false,
        }
    }

    fn delimiter(&self, line: usize) -> usize {
        if line + 1 == self.lines.len() { return self.count(); }
        let mut pos = self.line_end(line) - 1;
        while pos > self.lines[line] && !self.ends_line(pos) { pos -= 1; }
        pos
    }
}

/// Complete immutable historical buffer image.
#[derive(Debug)]
pub struct TextBufferSnapshot {
    owner: OwnerId,
    owner_buffer: Weak<Inner>,
    document: Rc<Document>,
    marks: Vec<TextMarkSnapshot>,
    revision: u64,
    text_generation: u64,
    modified: bool,
    insert: TextMarkHandle,
    selection_bound: TextMarkHandle,
    tags: Rc<TextTagTableSnapshot>,
    intervals: Vec<TextTagRange>,
    objects: Vec<TextEmbeddedSlot>,
    words: RefCell<Option<Rc<crate::text_boundaries::TextWordMap>>>,
    word_defaults: Rc<crate::text_boundaries::TextWordDefaults>,
}

impl TextBufferSnapshot {
    pub fn text_generation(&self) -> u64 { self.text_generation }
    pub fn insert_mark(&self) -> TextMarkHandle { self.insert }
    pub fn selection_bound_mark(&self) -> TextMarkHandle { self.selection_bound }
    pub fn text(&self) -> &str { &self.document.text }
    pub(crate) fn byte_offsets(&self) -> &[usize] { &self.document.bytes }
    pub fn character_count(&self) -> usize { self.document.count() }
    pub fn line_count(&self) -> usize { self.document.lines.len() }
    pub fn marks(&self) -> &[TextMarkSnapshot] { &self.marks }
    pub(crate) fn first_tag_diff(&self, other: &Self) -> Option<usize> {
        let (a, b) = (&self.intervals, &other.intervals);
        let (mut i, mut j, mut first) = (0, 0, None::<usize>);
        let mut mark = |off: usize| first = Some(first.map_or(off, |cur| cur.min(off)));
        while i < a.len() && j < b.len() {
            let (x, y) = (a[i], b[j]);
            if x == y { i += 1; j += 1; }
            else if x.tag == y.tag && x.range.start == y.range.start {
                mark(x.range.end.min(y.range.end));
                i += 1; j += 1;
            } else if (x.tag, x.range.start, x.range.end) < (y.tag, y.range.start, y.range.end) {
                mark(x.range.start); i += 1;
            } else {
                mark(y.range.start); j += 1;
            }
        }
        for x in &a[i..] { mark(x.range.start); }
        for y in &b[j..] { mark(y.range.start); }
        first
    }
    pub fn embedded_objects(&self) -> &[TextEmbeddedSlot] { &self.objects }
    pub fn tag_table(&self) -> &Rc<TextTagTableSnapshot> { &self.tags }
    pub fn tag_intervals(&self) -> &[TextTagRange] { &self.intervals }
    pub fn cursor_position(&self) -> usize { self.protected_mark(self.insert).offset }

    pub fn embedded_object(&self, iter: TextIter) -> Result<Option<&TextEmbeddedObject>, ToolkitError> {
        let offset = self.validate(iter)?;
        Ok(self.objects.binary_search_by_key(&offset, |s| s.offset).ok().map(|i| &self.objects[i].object))
    }

    pub fn image_pixels(&self, iter: TextIter) -> Result<Option<Arc<ImagePixels>>, ToolkitError> {
        Ok(match self.embedded_object(iter)? {
            Some(TextEmbeddedObject::Image(p)) => Some(p.clone()),
            _ => None,
        })
    }

    fn intervals_for(&self, tag: TextTagHandle) -> &[TextTagRange] {
        let first = self.intervals.partition_point(|i| i.tag < tag);
        let last = self.intervals.partition_point(|i| i.tag <= tag);
        &self.intervals[first..last]
    }

    fn interval_covers(&self, tag: TextTagHandle, offset: usize) -> bool {
        let intervals = self.intervals_for(tag);
        let idx = intervals.partition_point(|i| i.range.end <= offset);
        intervals.get(idx).is_some_and(|i| i.range.start <= offset)
    }

    pub fn has_tag(&self, iter: TextIter, tag: TextTagHandle) -> Result<bool, ToolkitError> {
        let offset = self.validate(iter)?;
        self.tags.entry(tag).map_err(tag_err)?;
        Ok(self.interval_covers(tag, offset))
    }

    pub fn tags_at(&self, iter: TextIter) -> Result<Vec<TextTagEntry>, ToolkitError> {
        let offset = self.validate(iter)?;
        Ok(self.tags.entries().iter().filter(|e| self.interval_covers(e.handle, offset)).cloned().collect())
    }

    pub(crate) fn paragraph_bounds(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        let doc = &self.document;
        let bytes = doc.text.as_bytes();
        (0..doc.lines.len()).map(move |line| {
            let start = doc.lines[line];
            let Some(&next) = doc.lines.get(line + 1) else { return (start, doc.count()) };
            let after = doc.bytes[next];
            let crlf = next - start >= 2 && bytes[after - 1] == b'\n' && bytes[after - 2] == b'\r';
            (start, next - if crlf { 2 } else { 1 })
        })
    }

    pub fn effective_properties(&self, iter: TextIter) -> Result<TextTagProperties, ToolkitError> {
        self.validate(iter)?;
        let mut props = TextTagProperties::default();
        for entry in self.tags_at(iter)? { props.overlay(entry.tag.properties); }
        Ok(props)
    }

    fn boolean_offset(&self, offset: usize, property: TextBooleanProperty, default: bool) -> bool {
        for entry in self.tags.entries().iter().rev() {
            if let Some(value) = property.value(entry.tag.properties) {
                if self.interval_covers(entry.handle, offset) { return value; }
            }
        }
        default
    }

    fn editable_offset(&self, offset: usize, default_editable: bool) -> bool {
        self.boolean_offset(offset, TextBooleanProperty::Editable, default_editable)
    }

    pub fn editable(&self, iter: TextIter, default_editable: bool) -> Result<bool, ToolkitError> {
        Ok(self.editable_offset(self.validate(iter)?, default_editable))
    }

    pub fn can_insert(&self, iter: TextIter, default_editable: bool) -> Result<bool, ToolkitError> {
        let offset = self.validate(iter)?;
        Ok(self.editable_offset(offset, default_editable)
            || (default_editable && (offset == 0 || offset == self.character_count()))
            || self.editable_offset(offset.saturating_sub(1), default_editable))
    }

    pub fn forward_to_tag_toggle(&self, iter: TextIter, tag: Option<TextTagHandle>) -> Result<(TextIter, bool), ToolkitError> {
        let offset = self.validate(iter)?;
        let intervals = if let Some(tag) = tag {
            self.tags.entry(tag).map_err(tag_err)?;
            self.intervals_for(tag)
        } else {
            &self.intervals
        };
        let next = intervals.iter().flat_map(|i| [i.range.start, i.range.end]).filter(|&b| b > offset).min();
        Ok((self.iter(next.unwrap_or_else(|| self.character_count())), next.is_some()))
    }

    pub fn is_invisible(&self, iter: TextIter) -> Result<bool, ToolkitError> {
        Ok(self.boolean_offset(self.validate(iter)?, TextBooleanProperty::Invisible, false))
    }

    pub fn visible_ranges(&self, first: TextIter, second: TextIter) -> Result<Vec<TextSelection>, ToolkitError> {
        let range = ordered(self.validate(first)?, self.validate(second)?);
        boolean_ranges(self, range, TextBooleanProperty::Invisible, false, false)
    }

    pub fn visible_text_between(&self, first: TextIter, second: TextIter) -> Result<String, ToolkitError> {
        Ok(self.extract_ranges(&self.visible_ranges(first, second)?, false))
    }

    pub fn visible_slice_between(&self, first: TextIter, second: TextIter) -> Result<String, ToolkitError> {
        Ok(self.extract_ranges(&self.visible_ranges(first, second)?, true))
    }

    fn extract_ranges(&self, ranges: &[TextSelection], include_objects: bool) -> String {
        let cap = ranges.iter().map(|r| self.document.bytes[r.end] - self.document.bytes[r.start]).sum();
        let mut text = String::with_capacity(cap);
        for range in ranges {
            let mut start = range.start;
            if !include_objects {
                let first = self.objects.partition_point(|s| s.offset < range.start);
                for slot in self.objects[first..].iter().take_while(|s| s.offset < range.end) {
                    text.push_str(self.document.slice(start, slot.offset));
                    start = slot.offset + 1;
                }
            }
            text.push_str(self.document.slice(start, range.end));
        }
        text
    }

    fn mark_index(&self, handle: TextMarkHandle) -> Result<usize, ToolkitError> {
        if handle.owner != self.owner {
            return Err(buf_err(ErrorKind::ForeignChild, "text buffer: foreign handle"));
        }
        self.marks.binary_search_by_key(&handle.id, |m| m.handle.id)
            .map_err(|_| buf_err(ErrorKind::Stale, "text buffer: stale mark"))
    }

    pub fn mark(&self, handle: TextMarkHandle) -> Result<TextMarkSnapshot, ToolkitError> {
        Ok(self.marks[self.mark_index(handle)?].clone())
    }

    pub fn named_mark(&self, name: &str) -> Option<TextMarkHandle> {
        self.marks.iter().find(|m| m.name.as_deref() == Some(name)).map(|m| m.handle)
    }

    fn validate(&self, iter: TextIter) -> Result<usize, ToolkitError> {
        if iter.owner != self.owner { return Err(buf_err(ErrorKind::ForeignChild, "text buffer: foreign handle")); }
        if iter.generation != self.text_generation { return Err(buf_err(ErrorKind::Stale, "text buffer: stale iter")); }
        if iter.offset > self.character_count() { return Err(buf_err(ErrorKind::InvalidGeometry, "text buffer: invalid offset")); }
        Ok(iter.offset)
    }

    fn iter(&self, offset: usize) -> TextIter {
        TextIter { owner: self.owner, generation: self.text_generation, offset }
    }

    pub fn iter_at_offset(&self, offset: i64) -> Result<TextIter, ToolkitError> {
        if offset < -1 { return Err(buf_err(ErrorKind::InvalidGeometry, "text buffer: invalid offset")); }
        let pos = if offset == -1 { self.character_count() } else { usize::try_from(offset).unwrap_or(usize::MAX).min(self.character_count()) };
        Ok(self.iter(pos))
    }

    pub fn iter_at_byte(&self, byte: usize) -> Result<TextIter, ToolkitError> {
        let offset = self.document.bytes.binary_search(&byte)
            .map_err(|_| buf_err(ErrorKind::InvalidArgument, "text buffer: invalid byte index"))?;
        Ok(self.iter(offset))
    }

    pub fn iter_at_line(&self, line: usize) -> TextIter {
        self.iter(self.document.lines.get(line).copied().unwrap_or_else(|| self.character_count()))
    }

    fn requested_line_end(&self, line: usize) -> usize {
        let start = self.document.lines[line];
        if self.document.ends_line(start) { start } else { self.document.delimiter(line) }
    }

    pub fn iter_at_line_offset(&self, line: usize, offset: usize) -> TextIter {
        let Some(&start) = self.document.lines.get(line) else { return self.iter(self.character_count()) };
        self.iter(start + offset.min(self.requested_line_end(line) - start))
    }

    pub fn iter_at_line_index(&self, line: usize, index: usize) -> Result<TextIter, ToolkitError> {
        let Some(&start) = self.document.lines.get(line) else { return Ok(self.iter(self.character_count())) };
        let end = self.requested_line_end(line);
        let byte = self.document.bytes[start] + index.min(self.document.bytes[end] - self.document.bytes[start]);
        self.iter_at_byte(byte)
    }

    pub fn iter_at_mark(&self, handle: TextMarkHandle) -> Result<TextIter, ToolkitError> {
        Ok(self.iter(self.marks[self.mark_index(handle)?].offset))
    }

    pub fn compare_iters(&self, first: TextIter, second: TextIter) -> Result<std::cmp::Ordering, ToolkitError> {
        Ok(self.validate(first)?.cmp(&self.validate(second)?))
    }

    pub fn equal_iters(&self, first: TextIter, second: TextIter) -> Result<bool, ToolkitError> {
        Ok(first.owner == second.owner && first.offset == second.offset)
    }

    pub fn order_iters(&self, first: TextIter, second: TextIter) -> Result<TextIterRange, ToolkitError> {
        Ok(if self.compare_iters(first, second)? == std::cmp::Ordering::Greater {
            TextIterRange { start: second, end: first }
        } else {
            TextIterRange { start: first, end: second }
        })
    }

    pub fn iter_in_range(&self, iter: TextIter, range: TextIterRange) -> Result<bool, ToolkitError> {
        let (offset, start, end) = (self.validate(iter)?, self.validate(range.start)?, self.validate(range.end)?);
        if start > end { return Err(buf_err(ErrorKind::InvalidArgument, "text buffer: reversed iter range")); }
        Ok(start <= offset && offset < end)
    }

    pub fn text_between(&self, first: TextIter, second: TextIter) -> Result<String, ToolkitError> {
        Ok(self.extract_ranges(&[ordered(self.validate(first)?, self.validate(second)?)], false))
    }

    pub fn slice_between(&self, first: TextIter, second: TextIter) -> Result<String, ToolkitError> {
        Ok(self.extract_ranges(&[ordered(self.validate(first)?, self.validate(second)?)], true))
    }

    pub fn selection_bounds(&self) -> TextSelection {
        ordered(self.protected_mark(self.insert).offset, self.protected_mark(self.selection_bound).offset)
    }

    pub fn move_iter(&self, iter: TextIter, kind: TextIterMoveKind, count: i32) -> Result<(TextIter, bool), ToolkitError> {
        use TextIterMoveKind::*;
        let origin = self.validate(iter)?;
        let n = if count == i32::MIN { i32::MIN + 1 } else { count };
        let resolved = if n < 0 { kind.reverse() } else { kind };
        let steps = n.unsigned_abs() as usize;
        let (offset, returned) = if steps == 0 {
            (origin, false)
        } else {
            match resolved {
                ForwardWordEnds | BackwardWordStarts | ForwardVisibleWordEnds | BackwardVisibleWordStarts => {
                    self.word_motion(
                        origin,
                        steps,
                        matches!(resolved, ForwardWordEnds | ForwardVisibleWordEnds),
                        matches!(resolved, ForwardVisibleWordEnds | BackwardVisibleWordStarts),
                    )?
                }
                ForwardSentenceEnds | BackwardSentenceStarts => self
                    .sentence_map()?
                    .move_sentence(origin, steps, matches!(resolved, ForwardSentenceEnds))
                    .map_err(boundary_err)?,
                ForwardCursorPositions | BackwardCursorPositions
                | ForwardVisibleCursorPositions | BackwardVisibleCursorPositions => self.cursor_motion(
                    origin,
                    steps,
                    matches!(resolved, ForwardCursorPositions | ForwardVisibleCursorPositions),
                    matches!(resolved, ForwardVisibleCursorPositions | BackwardVisibleCursorPositions),
                )?,
                ForwardChars => {
                    let next = origin.saturating_add(steps).min(self.character_count());
                    (next, next != origin && next < self.character_count())
                }
                BackwardChars => {
                    let next = origin.saturating_sub(steps);
                    (next, next != origin)
                }
                ForwardLines => {
                    if origin == self.character_count() {
                        (origin, false)
                    } else {
                        let next_line = self.document.line_at(origin).saturating_add(steps);
                        let next = self.document.lines.get(next_line).copied().unwrap_or_else(|| self.character_count());
                        (next, next < self.character_count())
                    }
                }
                BackwardLines => {
                    let line = self.document.line_at(origin);
                    let next_line = line.saturating_sub(steps);
                    let next = self.document.lines[next_line];
                    (next, if steps == 1 { next != origin } else { next_line != line })
                }
                ForwardVisibleLines => self.visible_line_motion(origin, steps, true)?,
                BackwardVisibleLines => self.visible_line_motion(origin, steps, false)?,
            }
        };
        Ok((self.iter(offset), returned))
    }

    pub fn word_map(&self) -> Result<Rc<crate::text_boundaries::TextWordMap>, ToolkitError> {
        if let Some(cached) = self.words.borrow().as_ref() { return Ok(cached.clone()); }
        let map = self.word_map_with_language(None)?;
        *self.words.borrow_mut() = Some(map.clone());
        Ok(map)
    }

    pub(crate) fn word_map_with_language(
        &self,
        default_language: Option<&str>,
    ) -> Result<Rc<crate::text_boundaries::TextWordMap>, ToolkitError> {
        let languages = self.document.lines.iter().map(|&start| {
            self.iter(start).get_language(self, default_language).map_err(|error| {
                if error.has_tag("text buffer attribute: attributes") {
                    buf_err(ErrorKind::Io, "text buffer: word language resolution")
                } else {
                    error
                }
            })
        }).collect::<Result<Vec<_>, _>>()?;
        let borrowed: Vec<_> = languages.iter().map(Option::as_deref).collect();
        let map = crate::text_boundaries::TextWordMap::for_gtk_paragraph_starts_with_defaults(
            self.text(), usize::MAX, &self.document.lines, &borrowed, None, &self.word_defaults,
        ).map_err(boundary_err)?;
        Ok(Rc::new(map))
    }

    pub fn starts_word(&self, iter: TextIter) -> Result<bool, ToolkitError> {
        Ok(self.word_map()?.flags_at(self.validate(iter)?).map_err(boundary_err)?.start)
    }

    pub fn ends_word(&self, iter: TextIter) -> Result<bool, ToolkitError> {
        Ok(self.word_map()?.flags_at(self.validate(iter)?).map_err(boundary_err)?.end)
    }

    pub fn inside_word(&self, iter: TextIter) -> Result<bool, ToolkitError> {
        self.word_map()?.inside_word(self.validate(iter)?).map_err(boundary_err)
    }

    fn word_motion(&self, origin: usize, steps: usize, forward: bool, visible_only: bool) -> Result<(usize, bool), ToolkitError> {
        let map = self.word_map()?;
        let positions = map.positions(forward);
        let (mut next, mut rem) = (origin, steps);
        let mut admit = |offset| {
            if !visible_only || !self.boolean_offset(offset, TextBooleanProperty::Invisible, false) {
                next = offset;
                rem -= 1;
            }
            rem == 0
        };
        if forward {
            for &off in &positions[positions.partition_point(|&o| o <= origin)..] { if admit(off) { break; } }
        } else {
            for &off in positions[..positions.partition_point(|&o| o < origin)].iter().rev() { if admit(off) { break; } }
        }
        Ok((next, next != origin && next < self.character_count()))
    }

    pub(crate) fn sentence_map(&self) -> Result<Rc<crate::text_boundaries::TextSentenceMap>, ToolkitError> {
        if let Some(cached) = self.document.sentences.borrow().as_ref() { return Ok(cached.clone()); }
        let map = Rc::new(
            crate::text_boundaries::TextSentenceMap::for_gtk_paragraph_starts(self.text(), usize::MAX, &self.document.lines)
                .map_err(boundary_err)?,
        );
        *self.document.sentences.borrow_mut() = Some(map.clone());
        Ok(map)
    }

    pub fn inside_sentence(&self, iter: TextIter) -> Result<bool, ToolkitError> {
        self.sentence_map()?.inside_sentence(self.validate(iter)?).map_err(boundary_err)
    }

    pub fn cursor_map(&self) -> Result<Rc<crate::text_boundaries::TextCursorMap>, ToolkitError> {
        if let Some(cached) = self.document.cursors.borrow().as_ref() { return Ok(cached.clone()); }
        let map = Rc::new(
            crate::text_boundaries::TextCursorMap::for_gtk_paragraph_starts(self.text(), usize::MAX, &self.document.lines)
                .map_err(boundary_err)?,
        );
        *self.document.cursors.borrow_mut() = Some(map.clone());
        Ok(map)
    }

    fn nearby_cursors(&self, offset: usize) -> Result<(crate::text_boundaries::TextCursorMap, usize), ToolkitError> {
        const REACH: usize = 2;
        let doc = &self.document;
        let line = doc.line_at(offset);
        let (first, last) = (line.saturating_sub(REACH), (line + REACH).min(doc.lines.len() - 1));
        let start = doc.lines[first];
        let starts: Vec<usize> = doc.lines[first..=last].iter().map(|p| p - start).collect();
        let map = crate::text_boundaries::TextCursorMap::for_gtk_paragraph_starts(
            doc.slice(start, doc.line_end(last)), usize::MAX, &starts,
        ).map_err(boundary_err)?;
        Ok((map, start))
    }

    fn settled_nearby(&self, start: usize, size: usize, local: usize) -> bool {
        (local > 0 || start == 0) && (local < size || start + size == self.character_count())
    }

    fn nearby_cursor_step(&self, offset: usize, count: i64) -> Result<Option<(usize, bool)>, ToolkitError> {
        if self.document.cursors.borrow().is_some() { return Ok(None); }
        let (map, start) = self.nearby_cursors(offset)?;
        let (local, size) = (offset - start, map.scalar_count());
        if !self.settled_nearby(start, size, local) { return Ok(None); }
        let next = map.move_cursor(local, count).map_err(boundary_err)?.scalar_offset;
        if !self.settled_nearby(start, size, next) { return Ok(None); }
        Ok(Some((start + next, map.backspace_deletes_character(local).map_err(boundary_err)?)))
    }

    pub fn is_cursor_position(&self, iter: TextIter) -> Result<bool, ToolkitError> {
        let offset = self.validate(iter)?;
        if self.document.cursors.borrow().is_none() {
            let (map, start) = self.nearby_cursors(offset)?;
            if self.settled_nearby(start, map.scalar_count(), offset - start) {
                return map.is_cursor_position(offset - start).map_err(boundary_err);
            }
        }
        self.cursor_map()?.is_cursor_position(offset).map_err(boundary_err)
    }

    fn is_visible_in(&self, visible: &[TextSelection], offset: usize) -> bool {
        offset == self.character_count()
            || visible.get(visible.partition_point(|r| r.end <= offset)).is_some_and(|r| r.start <= offset)
    }

    fn cursor_motion(&self, origin: usize, steps: usize, forward: bool, visible_only: bool) -> Result<(usize, bool), ToolkitError> {
        if !visible_only {
            let count = if forward { steps as i64 } else { -(steps as i64) };
            let next = match self.nearby_cursor_step(origin, count)? {
                Some((next, _)) => next,
                None => self.cursor_map()?.move_cursor(origin, count).map_err(boundary_err)?.scalar_offset,
            };
            return Ok((next, next != origin && next < self.character_count()));
        }
        let map = self.cursor_map()?;
        let visible = self.visible_ranges(self.iter(0), self.iter(self.character_count()))?;
        let (mut next, mut rem) = (origin, steps);
        let mut admit = |offset| {
            if self.is_visible_in(&visible, offset) { next = offset; rem -= 1; }
            rem == 0
        };
        if forward {
            for b in map.boundaries().iter().filter(|b| b.scalar_offset > origin) { if admit(b.scalar_offset) { break; } }
        } else {
            for b in map.boundaries().iter().rev().filter(|b| b.scalar_offset < origin) { if admit(b.scalar_offset) { break; } }
        }
        Ok((next, next != origin && next < self.character_count()))
    }

    fn visible_line_motion(&self, origin: usize, steps: usize, forward: bool) -> Result<(usize, bool), ToolkitError> {
        let visible = self.visible_ranges(self.iter(0), self.iter(self.character_count()))?;
        if steps == 1 { return Ok(self.visible_line_step(origin, forward, &visible)); }
        let (mut offset, mut rem) = (origin, steps);
        loop {
            let (next, returned) = self.visible_line_step(offset, forward, &visible);
            offset = next;
            if !returned || rem == 0 { break; }
            rem -= 1;
        }
        Ok((offset, rem == 0))
    }

    fn visible_line_step(&self, mut offset: usize, forward: bool, visible: &[TextSelection]) -> (usize, bool) {
        loop {
            let line = self.document.line_at(offset);
            if forward {
                if offset == self.character_count() { return (offset, false); }
                offset = self.document.lines.get(line + 1).copied().unwrap_or_else(|| self.character_count());
                if offset == self.character_count() { return (offset, false); }
            } else {
                let prev = self.document.lines[line.saturating_sub(1)];
                if prev == offset { return (offset, false); }
                offset = prev;
            }
            if self.is_visible_in(visible, offset) { return (offset, true); }
            loop {
                if forward {
                    offset += 1;
                    if offset == self.character_count() { return (offset, false); }
                } else {
                    if offset == 0 { return (offset, false); }
                    offset -= 1;
                }
                if self.is_visible_in(visible, offset) { return (offset, true); }
                if (forward && self.document.ends_line(offset))
                    || (!forward && offset == self.document.lines[self.document.line_at(offset)])
                {
                    break;
                }
            }
        }
    }

    pub fn forward_to_line_end(&self, iter: TextIter) -> Result<TextIter, ToolkitError> {
        let offset = self.validate(iter)?;
        let line = self.document.line_at(offset);
        let end = self.document.delimiter(line);
        if offset < end { return Ok(self.iter(end)); }
        if line + 1 == self.line_count() { return Ok(self.iter(self.character_count())); }
        let next = line + 1;
        let start = self.document.lines[next];
        Ok(self.iter(if self.document.ends_line(start) { start } else { self.document.delimiter(next) }))
    }

    fn copy_state(&self) -> Self {
        Self {
            owner: self.owner,
            owner_buffer: self.owner_buffer.clone(),
            document: self.document.clone(),
            marks: self.marks.clone(),
            revision: self.revision,
            text_generation: self.text_generation,
            modified: self.modified,
            insert: self.insert,
            selection_bound: self.selection_bound,
            tags: self.tags.clone(),
            intervals: self.intervals.clone(),
            objects: self.objects.clone(),
            words: RefCell::new(None),
            word_defaults: self.word_defaults.clone(),
        }
    }

    fn protected_mark(&self, handle: TextMarkHandle) -> &TextMarkSnapshot {
        &self.marks[self.mark_index(handle).expect("protected selection mark")]
    }

    pub fn attributes_at(&self, iter: TextIter, base: &TextAttributesValues) -> Result<(TextAttributesValues, bool), ToolkitError> {
        let tags = self.tags_at(iter)?;
        let styles: Vec<_> = tags.iter().map(|e| e.tag.style.clone()).collect();
        Ok((resolve_text_attributes(base, &styles)?, !tags.is_empty()))
    }

    pub fn attribute_runs(&self, first: TextIter, second: TextIter, base: &TextAttributesValues) -> Result<Vec<TextAttributeRun>, ToolkitError> {
        let ordered = self.order_iters(first, second)?;
        let (start, end) = (ordered.start.offset, ordered.end.offset);
        if start == end { return Ok(Vec::new()); }
        let mut cuts = vec![start, end];
        for interval in &self.intervals {
            for b in [interval.range.start, interval.range.end] {
                if start < b && b < end { cuts.push(b); }
            }
        }
        cuts.sort_unstable();
        cuts.dedup();
        let mut runs: Vec<TextAttributeRun> = Vec::new();
        for pair in cuts.windows(2) {
            let (values, _) = self.attributes_at(self.iter(pair[0]), base)?;
            if let Some(prev) = runs.last_mut().filter(|r| r.values == values) {
                prev.range.end = pair[1];
            } else {
                runs.push(TextAttributeRun { range: TextSelection { start: pair[0], end: pair[1] }, values });
            }
        }
        Ok(runs)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextAttributeRun {
    pub range: TextSelection,
    pub values: TextAttributesValues,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TextBufferChangeKind {
    TextEdited { range: TextSelection, inserted: usize },
    MarkCreated(TextMarkSnapshot),
    MarkMoved { before: TextMarkSnapshot, after: TextMarkSnapshot },
    MarkDeleted(TextMarkSnapshot),
    MarkVisibilityChanged(TextMarkSnapshot),
    SelectionChanged,
    ModifiedChanged,
    TagsChanged,
    TagTableChanged,
}

#[derive(Clone, Debug)]
pub struct TextBufferChange {
    pub kind: TextBufferChangeKind,
    pub before: Rc<TextBufferSnapshot>,
    pub after: Rc<TextBufferSnapshot>,
    pub user_action: Option<TextUserActionId>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextUserActionId(OwnerId);

struct ActionLease { level: u32, valid: bool }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextUserActionKind { Began, Ended }

#[derive(Clone, Debug)]
pub struct TextUserActionEvent {
    pub kind: TextUserActionKind,
    pub action: TextUserActionId,
    pub before: Rc<TextBufferSnapshot>,
    pub after: Rc<TextBufferSnapshot>,
}

struct State {
    image: Rc<TextBufferSnapshot>,
    shared_snapshot: Option<std::sync::Arc<crate::data_models::TextSnapshot>>,
    mark_objects: Vec<(TextMarkHandle, TextMark)>,
    next_mark: u64,
    action_depth: u32,
    action_before: Option<Rc<TextBufferSnapshot>>,
    action_id: Option<TextUserActionId>,
    lease_slots: Vec<Option<ActionLease>>,
}

#[doc(hidden)]
pub struct Inner {
    state: RefCell<State>,
    changed: Signal<TextBufferChange>,
    user_action: Signal<TextUserActionEvent>,
    table: TextTagTable,
    table_handler: Cell<Option<HandlerId>>,
    table_peer: Cell<Option<OwnerId>>,
    before_operation: Signal<TextBufferOperation>,
    formats: RefCell<TextBufferFormats>,
    paste_done: Signal<TextBufferPasteDone>,
    paste_done_after: Signal<TextBufferPasteDone>,
    selection_clipboards: RefCell<Vec<(crate::clipboard::Clipboard, usize)>>,
    claimed_selections: RefCell<Vec<crate::clipboard::Clipboard>>,
    selection_owner: RefCell<Option<crate::clipboard::ClipboardOwner>>,
}

#[derive(Clone)]
pub struct TextBuffer {
    inner: Rc<Inner>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(h) = self.table_handler.take() { self.table.disconnect_synchronize(h); }
        if let Some(p) = self.table_peer.take() { self.table.unregister_buffer(p); }
    }
}

impl Default for TextBuffer {
    fn default() -> Self { Self::new() }
}

crate::impl_rc_handle!(TextBuffer => Inner, inner);
pub type WeakTextBuffer = crate::handle::WeakHandle<TextBuffer>;

fn ordered(a: usize, b: usize) -> TextSelection {
    TextSelection { start: a.min(b), end: a.max(b) }
}

fn check_text(text: &str) -> Result<(), ToolkitError> {
    if text.contains('\0') { return Err(buf_err(ErrorKind::InvalidArgument, "text buffer: embedded nul")); }
    Ok(())
}

fn edited_document(old: &Document, range: TextSelection, text: &str) -> (Document, usize) {
    let (first, last) = (old.bytes[range.start], old.bytes[range.end]);
    let inserted = text.chars().count();
    let result = [&old.text[..first], text, &old.text[last..]].concat();
    let mut bytes = Vec::with_capacity(old.bytes.len() + inserted);
    bytes.extend_from_slice(&old.bytes[..range.start]);
    bytes.extend(text.char_indices().map(|(b, _)| first + b));
    let moved = first + text.len();
    bytes.extend(old.bytes[range.end..].iter().map(|b| b - last + moved));
    let lines = edited_lines(&old.lines, range, inserted, &result, &bytes);
    (Document { text: result, bytes, lines, cursors: RefCell::new(None), sentences: RefCell::new(None) }, inserted)
}

fn edited_lines(old: &[usize], range: TextSelection, inserted: usize, text: &str, bytes: &[usize]) -> Vec<usize> {
    let kept = old.partition_point(|&s| s < range.start);
    let later = old.partition_point(|&s| s <= range.end);
    let mut lines = Vec::with_capacity(old.len() + 8);
    lines.extend_from_slice(&old[..kept]);
    if range.start == 0 { lines.push(0); }
    let scan = range.start.saturating_sub(1);
    let end = range.start + inserted;
    let mut chars = text[bytes[scan]..].chars().peekable();
    let mut offset = scan;
    while offset < end {
        let Some(ch) = chars.next() else { break };
        offset += 1;
        if ch == '\r' && chars.peek() == Some(&'\n') {
            chars.next();
            offset += 1;
        }
        if matches!(ch, '\r' | '\n' | PARAGRAPH_SEPARATOR) && offset >= range.start.max(1) && offset <= end {
            lines.push(offset);
        }
    }
    lines.extend(old[later..].iter().map(|s| s - range.end + end));
    lines
}

fn shift_mark(mark: &mut TextMarkSnapshot, range: TextSelection, inserted: usize) {
    let pos = if mark.offset >= range.end { mark.offset - (range.end - range.start) } else { mark.offset.min(range.start) };
    mark.offset = if pos > range.start || (pos == range.start && mark.gravity == TextMarkGravity::Right) {
        pos + inserted
    } else {
        pos
    };
}

fn normalize_intervals(intervals: &mut Vec<TextTagRange>) {
    intervals.sort_unstable_by_key(|i| (i.tag, i.range.start, i.range.end));
    let mut retained = 0;
    for read in 0..intervals.len() {
        let iv = intervals[read];
        if iv.range.is_empty() { continue; }
        if retained > 0 && intervals[retained - 1].tag == iv.tag && intervals[retained - 1].range.end >= iv.range.start {
            intervals[retained - 1].range.end = intervals[retained - 1].range.end.max(iv.range.end);
        } else {
            intervals[retained] = iv;
            retained += 1;
        }
    }
    intervals.truncate(retained);
}

fn shift_intervals(intervals: &mut Vec<TextTagRange>, range: TextSelection, inserted: usize) {
    let deleted = range.end - range.start;
    let del_pos = |o: usize| if o >= range.end { o - deleted } else { o.min(range.start) };
    for iv in intervals.iter_mut() {
        iv.range.start = del_pos(iv.range.start);
        iv.range.end = del_pos(iv.range.end);
    }
    normalize_intervals(intervals);
    for iv in intervals.iter_mut() {
        if iv.range.start >= range.start { iv.range.start += inserted; }
        if iv.range.end > range.start { iv.range.end += inserted; }
    }
}

#[derive(Clone, Copy)]
enum TextBooleanProperty { Editable, Invisible }

impl TextBooleanProperty {
    fn value(self, p: TextTagProperties) -> Option<bool> {
        match self { Self::Editable => p.editable, Self::Invisible => p.invisible }
    }
}

fn boolean_ranges(
    image: &TextBufferSnapshot,
    range: TextSelection,
    property: TextBooleanProperty,
    default: bool,
    desired: bool,
) -> Result<Vec<TextSelection>, ToolkitError> {
    if range.is_empty() { return Ok(Vec::new()); }
    let mut events = Vec::with_capacity(image.intervals.len() * 2);
    for iv in &image.intervals {
        let entry = image.tags.entry(iv.tag).map_err(tag_err)?;
        if let Some(value) = property.value(entry.tag.properties) {
            events.push((iv.range.start, entry.priority, Some(value)));
            events.push((iv.range.end, entry.priority, None));
        }
    }
    events.sort_unstable_by_key(|&(offset, priority, _)| (offset, priority));
    let leaves = image.tags.len().max(1).next_power_of_two();
    let mut priorities = vec![None; leaves * 2];
    let mut ranges: Vec<TextSelection> = Vec::with_capacity(events.len() + 1);
    let (mut idx, mut cursor) = (0, range.start);
    loop {
        while let Some(&(_, priority, value)) = events.get(idx).filter(|e| e.0 <= cursor) {
            let mut node = leaves + priority;
            priorities[node] = value;
            while node > 1 {
                node /= 2;
                priorities[node] = priorities[node * 2 + 1].or(priorities[node * 2]);
            }
            idx += 1;
        }
        if cursor == range.end { break; }
        let next = events.get(idx).map_or(range.end, |e| e.0.min(range.end));
        if priorities[1].unwrap_or(default) == desired {
            if let Some(prev) = ranges.last_mut().filter(|p| p.end == cursor) {
                prev.end = next;
            } else {
                ranges.push(TextSelection { start: cursor, end: next });
            }
        }
        cursor = next;
    }
    Ok(ranges)
}

crate::define_property_enum! {
    pub enum TextBufferProperty {
        CursorPosition => "cursor-position",
        HasSelection => "has-selection",
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextBufferSelectionBounds {
    pub selected: bool,
    pub start: TextIter,
    pub end: TextIter,
}

#[derive(Clone)]
pub enum TextBufferOperationKind {
    InsertText { position: TextIter, text: Rc<str> },
    DeleteRange { start: TextIter, end: TextIter },
    ApplyTag { tag: TextTagHandle, start: TextIter, end: TextIter },
    RemoveTag { tag: TextTagHandle, start: TextIter, end: TextIter },
    InsertChildAnchor { position: TextIter, anchor: TextChildAnchor },
    InsertPixbuf { position: TextIter, pixels: Arc<ImagePixels> },
}

pub struct TextBufferOperation {
    pub kind: TextBufferOperationKind,
    stopped: Cell<bool>,
}

impl TextBufferOperation {
    pub fn stop_emission(&self) { self.stopped.set(true); }
}

pub type TextBufferSerializer =
    dyn Fn(&TextBuffer, &TextBuffer, TextIter, TextIter) -> Result<Vec<u8>, ToolkitError>;
pub type TextBufferDeserializer =
    dyn Fn(&TextBuffer, &TextBuffer, TextIter, &[u8], bool) -> Result<TextIter, ToolkitError>;

struct TextBufferFormats {
    text_locale: crate::selection_data::SelectionTextLocale,
    copy_targets: Option<crate::selection_data::SharedTargetList>,
    paste_targets: Option<crate::selection_data::SharedTargetList>,
    serialize: Vec<(crate::gdk_values::GdkAtom, Rc<TextBufferSerializer>)>,
}

impl TextBufferFormats {
    fn new(text_locale: crate::selection_data::SelectionTextLocale) -> Self {
        let mut atoms = crate::gdk_values::GdkAtomTable::new();
        let atom = atoms
            .intern(crate::text_buffer_format::GTK_TEXT_TAGSET_MIME, false)
            .expect("builtin text tagset atom");
        Self {
            text_locale,
            copy_targets: None,
            paste_targets: None,
            serialize: vec![(atom, Rc::new(serialize_buffer_tagset))],
        }
    }
}

fn serialize_buffer_tagset(
    _register: &TextBuffer,
    content: &TextBuffer,
    first: TextIter,
    second: TextIter,
) -> Result<Vec<u8>, ToolkitError> {
    let snapshot = content.current_tag_snapshot()?;
    let range = ordered(snapshot.validate(first)?, snapshot.validate(second)?);
    crate::text_buffer_format::serialize_gtk_text_tagset(&snapshot, range.start..range.end)
}

pub(crate) type TextBufferClipboardFuture<T> =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<T, ToolkitError>>>>;

#[derive(Clone, Default)]
pub struct TextBufferClipboardRequest(Rc<Cell<bool>>);

impl TextBufferClipboardRequest {
    pub fn new() -> Self { Self::default() }
    pub fn cancel(&self) { self.0.set(true); }
    pub fn is_cancelled(&self) -> bool { self.0.get() }
    fn check(&self) -> Result<(), ToolkitError> {
        if self.is_cancelled() { Err(buf_err(ErrorKind::Unavailable, "text buffer clipboard: cancelled")) } else { Ok(()) }
    }
}

pub struct TextBufferPasteDone {
    pub buffer: TextBuffer,
    pub clipboard: crate::clipboard::Clipboard,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(i32)]
pub enum TextBufferTargetInfo { BufferContents = -1, RichText = -2, Text = -3 }

crate::define_property_enum! {
    pub enum TextBufferTargetListProperty {
        CopyTargetList => "copy-target-list",
        PasteTargetList => "paste-target-list",
    }
}

struct TextClipboardSelectionOffer { buffer: WeakTextBuffer }
struct TextClipboardOffer { buffer: TextBuffer, source: TextBuffer }
struct TextClipboardTargets {
    offered: Vec<crate::selection_data::SelectionTarget>,
    text: Vec<crate::selection_data::SelectionTarget>,
    formats: Vec<crate::gdk_values::GdkAtom>,
}

fn clipboard_data(
    content: &TextBuffer,
    source: &TextBuffer,
    clipboard: &crate::clipboard::Clipboard,
    target: &crate::selection_data::SelectionTarget,
    plan: &TextClipboardTargets,
    start: TextIter,
    end: TextIter,
) -> Result<crate::selection_data::SelectionData, ToolkitError> {
    let codec = |e: &dyn std::fmt::Debug| {
        ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("clipboard: codec: {:?}", format!("{e:?}")))
    };
    let mut data = crate::selection_data::SelectionData::new(clipboard.get_selection(), target.clone());
    if plan.text.contains(target) {
        let text = content.get_text(start, end, false).map_err(|e| codec(&e))?;
        data.set_text(&text).map_err(|e| codec(&e))?;
    } else {
        let atom = plan.formats.iter().find(|a| a.as_str() == target.name())
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "clipboard: unavailable"))?;
        let bytes = source.serialize(content, atom, start, end).map_err(|e| codec(&e))?;
        data.set(target.clone(), crate::selection_data::SelectionFormat::Bits8, &bytes);
    }
    Ok(data)
}

fn spawn_clipboard_task<T: 'static>(clipboard: &crate::clipboard::Clipboard, future: crate::clipboard::ClipboardFuture<T>) {
    let _ = clipboard.main_context().spawn_local(async move { let _ = future.await; });
}

struct TemporaryMark { buffer: TextBuffer, handle: TextMarkHandle }

impl TemporaryMark {
    fn new(buffer: &TextBuffer, position: TextIter, gravity: TextMarkGravity) -> Result<Self, ToolkitError> {
        Ok(Self { buffer: buffer.clone(), handle: buffer.create_mark(None, position, gravity)? })
    }
    fn iter(&self) -> Result<TextIter, ToolkitError> { self.buffer.iter_at_mark(self.handle) }
}

impl Drop for TemporaryMark {
    fn drop(&mut self) { self.buffer.delete_mark(self.handle).ok(); }
}

impl TextBuffer {
    pub fn new() -> Self { Self::with_tag_table(TextTagTable::new()) }

    pub fn with_tag_table(table: TextTagTable) -> Self {
        Self::with_tag_table_and_selection_locale(table, crate::selection_data::SelectionTextLocale::default())
    }

    pub(crate) fn with_tag_table_and_selection_locale(
        table: TextTagTable,
        locale: crate::selection_data::SelectionTextLocale,
    ) -> Self {
        let owner = OwnerId::new();
        let protected = |id, name, visible| TextMarkSnapshot {
            handle: TextMarkHandle { owner, id },
            name: Some(Rc::from(name)),
            gravity: TextMarkGravity::Right,
            offset: 0,
            visible,
        };
        let marks = vec![
            protected(INITIAL_INSERT_MARK_ID, TEXT_INSERT_MARK, true),
            protected(INITIAL_SELECTION_MARK_ID, TEXT_SELECTION_BOUND_MARK, false),
        ];
        let buffer = Self {
            inner: Rc::new_cyclic(|weak| Inner {
                state: RefCell::new(State {
                    image: Rc::new(TextBufferSnapshot {
                        owner,
                        owner_buffer: weak.clone(),
                        document: Rc::new(Document {
                            text: String::new(),
                            bytes: vec![0],
                            lines: vec![0],
                            cursors: RefCell::new(None),
                            sentences: RefCell::new(None),
                        }),
                        insert: marks[0].handle,
                        selection_bound: marks[1].handle,
                        marks,
                        revision: 0,
                        text_generation: 0,
                        modified: false,
                        tags: table.snapshot(),
                        intervals: Vec::new(),
                        objects: Vec::new(),
                        words: RefCell::new(None),
                        word_defaults: Rc::new(crate::text_boundaries::TextWordDefaults::default()),
                    }),
                    shared_snapshot: None,
                    mark_objects: Vec::new(),
                    next_mark: INITIAL_NEXT_MARK_ID,
                    action_depth: 0,
                    action_before: None,
                    action_id: None,
                    lease_slots: Vec::new(),
                }),
                changed: Signal::new(),
                user_action: Signal::new(),
                table: table.clone(),
                table_handler: Cell::new(None),
                table_peer: Cell::new(None),
                before_operation: Signal::new(),
                formats: RefCell::new(TextBufferFormats::new(locale)),
                paste_done: Signal::new(),
                paste_done_after: Signal::new(),
                selection_clipboards: RefCell::new(Vec::new()),
                claimed_selections: RefCell::new(Vec::new()),
                selection_owner: RefCell::new(None),
            }),
        };
        {
            let mut state = buffer.inner.state.borrow_mut();
            state.mark_objects = state.image.marks.iter().map(|img| {
                let mark = TextMark::from_parts(img.name.clone(), img.gravity, img.visible);
                mark.inner.borrow_mut().admission = Some((buffer.downgrade(), img.handle));
                (img.handle, mark)
            }).collect();
        }
        let weak = buffer.downgrade();
        buffer.inner.table_peer.set(Some(table.register_buffer(move |handle| {
            if let Some(b) = weak.upgrade() { b.purge_tag(handle); }
        })));
        let weak = buffer.downgrade();
        buffer.inner.table_handler.set(Some(table.connect_synchronize(move |_| {
            if let Some(b) = weak.upgrade() { b.synchronize_tags(); }
        })));
        buffer
    }

    pub fn from_text(text: &str) -> Result<Self, ToolkitError> {
        let buffer = Self::new();
        buffer.set_text(text)?;
        Ok(buffer)
    }

    pub fn downgrade(&self) -> WeakTextBuffer { crate::handle::RcHandle::downgrade(self) }
    pub fn same_buffer(&self, other: &Self) -> bool { Rc::ptr_eq(&self.inner, &other.inner) }
    pub fn snapshot(&self) -> Rc<TextBufferSnapshot> { self.inner.state.borrow().image.clone() }
    pub fn revision(&self) -> u64 { self.inner.state.borrow().image.revision }

    /// Returns a Send+Sync immutable snapshot cached for the current revision for off-thread work.
    pub fn text_snapshot(&self) -> std::sync::Arc<crate::data_models::TextSnapshot> {
        let mut state = self.inner.state.borrow_mut();
        if let Some(existing) = state.shared_snapshot.as_ref()
            && existing.revision() == state.image.revision
        {
            return existing.clone();
        }
        let built = std::sync::Arc::new(crate::data_models::TextSnapshot::from_text(
            state.image.revision,
            state.image.text(),
        ));
        state.shared_snapshot = Some(built.clone());
        built
    }

    /// Applies off-thread style ranges atomically only when the buffer is still at expected_revision.
    pub fn apply_style_ranges_for_revision(
        &self,
        expected_revision: u64,
        ranges: &[crate::data_models::TextStyleRange],
    ) -> Result<bool, ToolkitError> {
        let before = self.current_tag_snapshot()?;
        if before.revision != expected_revision {
            return Ok(false);
        }
        if ranges.is_empty() {
            return Ok(true);
        }
        let mut resolved = Vec::with_capacity(ranges.len());
        for style_range in ranges {
            if style_range.start_byte > style_range.end_byte {
                return Err(buf_err(ErrorKind::InvalidGeometry, "text buffer: invalid style range"));
            }
            let tag = self.tag_by_name(&style_range.tag)?;
            before.tags.entry(tag).map_err(tag_err)?;
            let first = before.iter_at_byte(style_range.start_byte)?;
            let second = before.iter_at_byte(style_range.end_byte)?;
            let range = ordered(before.validate(first)?, before.validate(second)?);
            if !range.is_empty() {
                resolved.push(TextTagRange { tag, range });
            }
        }
        if !resolved.is_empty() {
            let mut next = before.copy_state();
            next.intervals.extend(resolved);
            normalize_intervals(&mut next.intervals);
            if next.intervals != before.intervals {
                self.commit(before, next, TextBufferChangeKind::TagsChanged, None);
            }
        }
        Ok(true)
    }
    pub fn character_count(&self) -> usize { self.inner.state.borrow().image.character_count() }
    pub fn line_count(&self) -> usize { self.inner.state.borrow().image.line_count() }
    pub fn modified(&self) -> bool { self.inner.state.borrow().image.modified }
    pub fn insert_mark(&self) -> TextMarkHandle { self.inner.state.borrow().image.insert }
    pub fn selection_bound_mark(&self) -> TextMarkHandle { self.inner.state.borrow().image.selection_bound }
    pub fn named_mark(&self, name: &str) -> Option<TextMarkHandle> { self.snapshot().named_mark(name) }
    pub fn mark(&self, handle: TextMarkHandle) -> Result<TextMarkSnapshot, ToolkitError> { self.snapshot().mark(handle) }
    pub fn tag_table(&self) -> TextTagTable { self.inner.table.clone() }
    pub fn word_defaults(&self) -> Rc<crate::text_boundaries::TextWordDefaults> { self.snapshot().word_defaults.clone() }
    pub fn cursor_position(&self) -> usize { self.snapshot().cursor_position() }
    pub fn selection_bounds(&self) -> TextSelection { self.snapshot().selection_bounds() }
    pub fn has_selection(&self) -> bool { !self.selection_bounds().is_empty() }
    pub fn start_iter(&self) -> TextIter { self.snapshot().iter(0) }
    pub fn end_iter(&self) -> TextIter { let img = self.snapshot(); img.iter(img.character_count()) }
    pub fn bounds(&self) -> (TextIter, TextIter) { let img = self.snapshot(); (img.iter(0), img.iter(img.character_count())) }
    pub fn iter_at_offset(&self, offset: i64) -> Result<TextIter, ToolkitError> { self.snapshot().iter_at_offset(offset) }
    pub fn iter_at_byte(&self, byte: usize) -> Result<TextIter, ToolkitError> { self.snapshot().iter_at_byte(byte) }
    pub fn iter_at_line(&self, line: usize) -> TextIter { self.snapshot().iter_at_line(line) }
    pub fn iter_at_line_offset(&self, line: usize, offset: usize) -> TextIter { self.snapshot().iter_at_line_offset(line, offset) }
    pub fn iter_at_line_index(&self, line: usize, index: usize) -> Result<TextIter, ToolkitError> { self.snapshot().iter_at_line_index(line, index) }
    pub fn iter_at_mark(&self, handle: TextMarkHandle) -> Result<TextIter, ToolkitError> { self.snapshot().iter_at_mark(handle) }
    pub fn text_between(&self, first: TextIter, second: TextIter) -> Result<String, ToolkitError> { self.snapshot().text_between(first, second) }
    pub fn user_action_depth(&self) -> u32 { self.inner.state.borrow().action_depth }

    pub fn text(&self) -> String { let img = self.snapshot(); img.extract_ranges(&[ordered(0, img.character_count())], false) }
    pub fn mark_object(&self, handle: TextMarkHandle) -> Result<TextMark, ToolkitError> {
        let state = self.inner.state.borrow();
        Ok(state.mark_objects[state.image.mark_index(handle)?].1.clone())
    }
    pub fn get_mark(&self, name: &str) -> Option<TextMark> { self.mark_object(self.named_mark(name)?).ok() }
    pub fn get_insert(&self) -> TextMark { self.get_mark(TEXT_INSERT_MARK).expect("protected insertion mark") }
    pub fn get_selection_bound(&self) -> TextMark { self.get_mark(TEXT_SELECTION_BOUND_MARK).expect("protected selection mark") }
    pub fn mark_objects_at(&self, iter: TextIter) -> Result<Vec<TextMark>, ToolkitError> {
        let state = self.inner.state.borrow();
        let offset = state.image.validate(iter)?;
        Ok(state.image.marks.iter().zip(&state.mark_objects).filter(|(img, _)| img.offset == offset).map(|(_, (_, obj))| obj.clone()).collect())
    }
    pub fn iter_at_mark_object(&self, mark: &TextMark) -> Result<TextIter, ToolkitError> {
        self.iter_at_mark(mark.admission().ok_or_else(|| buf_err(ErrorKind::Stale, "text buffer: stale mark"))?)
    }
    fn signed_line(&self, line: i32) -> usize { usize::try_from(line).unwrap_or_else(|_| self.line_count().saturating_sub(1)) }
    pub fn get_iter_at_line_offset(&self, line: i32, offset: i32) -> Result<TextIter, ToolkitError> {
        let off = usize::try_from(offset).map_err(|_| buf_err(ErrorKind::InvalidGeometry, "text buffer: invalid offset"))?;
        Ok(self.iter_at_line_offset(self.signed_line(line), off))
    }
    pub fn get_iter_at_line_index(&self, line: i32, index: i32) -> Result<TextIter, ToolkitError> {
        let idx = usize::try_from(index).map_err(|_| buf_err(ErrorKind::InvalidArgument, "text buffer: invalid byte index"))?;
        self.iter_at_line_index(self.signed_line(line), idx)
    }
    pub fn get_selection_bounds(&self) -> TextBufferSelectionBounds {
        let img = self.snapshot();
        let sel = img.selection_bounds();
        TextBufferSelectionBounds { selected: !sel.is_empty(), start: img.iter(sel.start), end: img.iter(sel.end) }
    }
    pub fn get_text(&self, first: TextIter, second: TextIter, include_hidden: bool) -> Result<String, ToolkitError> {
        if include_hidden { self.snapshot().text_between(first, second) } else { self.visible_text_between(first, second) }
    }
    pub fn get_slice(&self, first: TextIter, second: TextIter, include_hidden: bool) -> Result<String, ToolkitError> {
        if include_hidden { self.snapshot().slice_between(first, second) } else { self.current_tag_snapshot()?.visible_slice_between(first, second) }
    }
    pub fn visible_text_between(&self, first: TextIter, second: TextIter) -> Result<String, ToolkitError> {
        self.current_tag_snapshot()?.visible_text_between(first, second)
    }
    pub fn iter_at_child_anchor(&self, anchor: &TextChildAnchor) -> Result<TextIter, ToolkitError> {
        let img = self.snapshot();
        let slot = img.objects.iter()
            .find(|s| matches!(&s.object, TextEmbeddedObject::ChildAnchor(b) if b.id() == anchor.id()))
            .ok_or_else(|| buf_err(ErrorKind::NotFound, "text buffer: unknown child anchor"))?;
        Ok(img.iter(slot.offset))
    }
    pub fn move_iter(&self, iter: TextIter, kind: TextIterMoveKind, count: i32) -> Result<(TextIter, bool), ToolkitError> { self.current_tag_snapshot()?.move_iter(iter, kind, count) }
    pub fn can_insert(&self, iter: TextIter, default_editable: bool) -> Result<bool, ToolkitError> { self.current_tag_snapshot()?.can_insert(iter, default_editable) }
    pub fn effective_properties(&self, iter: TextIter) -> Result<TextTagProperties, ToolkitError> { self.current_tag_snapshot()?.effective_properties(iter) }
    pub fn attributes_at(&self, iter: TextIter, base: &TextAttributesValues) -> Result<(TextAttributesValues, bool), ToolkitError> { self.current_tag_snapshot()?.attributes_at(iter, base) }
    pub fn attribute_runs(&self, first: TextIter, second: TextIter, base: &TextAttributesValues) -> Result<Vec<TextAttributeRun>, ToolkitError> { self.current_tag_snapshot()?.attribute_runs(first, second, base) }
    fn current_tag_snapshot(&self) -> Result<Rc<TextBufferSnapshot>, ToolkitError> {
        let image = self.snapshot();
        if !Rc::ptr_eq(&image.tags, &self.inner.table.snapshot()) { return Err(buf_err(ErrorKind::InvalidArgument, "text buffer: obsolete snapshot")); }
        Ok(image)
    }

    fn commit(&self, before: Rc<TextBufferSnapshot>, mut next: TextBufferSnapshot, kind: TextBufferChangeKind, mut admitted: Option<TextMark>) {
        if matches!(kind, TextBufferChangeKind::SelectionChanged | TextBufferChangeKind::MarkMoved { .. }) {
            next.words = before.words.clone();
        }
        next.revision = before.revision + 1;
        let after = Rc::new(next);
        let (selection_mark_moved, user_action) = {
            let mut state = self.inner.state.borrow_mut();
            debug_assert!(Rc::ptr_eq(&state.image, &before));
            let mark_objects: Vec<_> = after.marks.iter().map(|img| {
                let mark = match before.mark_index(img.handle) {
                    Ok(i) => state.mark_objects[i].1.clone(),
                    Err(_) => admitted.take().expect("admitted mark body"),
                };
                (img.handle, mark)
            }).collect();
            let has_anchor = |img: &TextBufferSnapshot, a: &TextChildAnchor| {
                img.objects.iter().any(|s| matches!(&s.object, TextEmbeddedObject::ChildAnchor(o) if o.id() == a.id()))
            };
            for slot in &before.objects {
                if let TextEmbeddedObject::ChildAnchor(a) = &slot.object {
                    if !has_anchor(&after, a) { a.inner.state.borrow_mut().buffer = None; }
                }
            }
            for slot in &after.objects {
                if let TextEmbeddedObject::ChildAnchor(a) = &slot.object {
                    let mut body = a.inner.state.borrow_mut();
                    body.inserted = true;
                    body.buffer = Some(self.downgrade());
                }
            }
            for (handle, mark) in &state.mark_objects {
                if after.mark_index(*handle).is_err() { mark.inner.borrow_mut().admission = None; }
            }
            for (img, (_, mark)) in after.marks.iter().zip(&mark_objects) {
                let mut body = mark.inner.borrow_mut();
                body.visible = img.visible;
                body.admission = Some((self.downgrade(), img.handle));
            }
            let selection_mark_moved = match &kind {
                TextBufferChangeKind::SelectionChanged => true,
                TextBufferChangeKind::MarkCreated(img) | TextBufferChangeKind::MarkMoved { after: img, .. } => {
                    img.handle == after.insert || img.handle == after.selection_bound
                }
                _ => false,
            };
            state.image = after.clone();
            state.shared_snapshot = None;
            state.mark_objects = mark_objects;
            (selection_mark_moved, state.action_id)
        };
        let deletion = matches!(&kind, TextBufferChangeKind::TextEdited { range, .. } if !range.is_empty());
        if selection_mark_moved || deletion {
            self.update_selection_clipboards();
        }
        let change = TextBufferChange { kind, before, after, user_action };
        let changed = &self.inner.changed;
        changed.emit_in(&change, &changed.phase_ids(false), |_, ()| false, || false);
        if matches!(change.kind, TextBufferChangeKind::TextEdited { .. }) {
            self.set_modified(true);
        }
        changed.emit_in(&change, &changed.phase_ids(true), |_, ()| false, || false);
    }

    fn edit(
        &self,
        before: Rc<TextBufferSnapshot>,
        range: TextSelection,
        text: &str,
        tags: &[TextTagRange],
        objects: &[TextEmbeddedSlot],
    ) -> Result<TextIter, ToolkitError> {
        if !Rc::ptr_eq(&before.tags, &self.inner.table.snapshot()) {
            return Err(buf_err(ErrorKind::InvalidArgument, "text buffer: obsolete snapshot"));
        }
        check_text(text)?;
        if range.is_empty() && text.is_empty() { return Ok(before.iter(range.start)); }
        let (document, inserted) = edited_document(&before.document, range, text);
        let deleted = range.end - range.start;
        let mut next = before.copy_state();
        next.document = Rc::new(document);
        next.text_generation += 1;
        for mark in &mut next.marks { shift_mark(mark, range, inserted); }
        next.objects.retain_mut(|slot| {
            if range.start <= slot.offset && slot.offset < range.end { return false; }
            if slot.offset >= range.end { slot.offset = slot.offset - deleted + inserted; }
            true
        });
        next.objects.extend_from_slice(objects);
        next.objects.sort_unstable_by_key(|s| s.offset);
        shift_intervals(&mut next.intervals, range, inserted);
        if !tags.is_empty() {
            next.intervals.extend_from_slice(tags);
            normalize_intervals(&mut next.intervals);
        }
        let pos = next.iter(range.start + inserted);
        self.commit(before, next, TextBufferChangeKind::TextEdited { range, inserted }, None);
        Ok(pos)
    }

    pub(crate) fn insert_default(&self, position: TextIter, text: &str) -> Result<TextIter, ToolkitError> {
        let before = self.snapshot();
        let offset = before.validate(position)?;
        self.edit(before, ordered(offset, offset), text, &[], &[])
    }

    pub(crate) fn delete_default(&self, first: TextIter, second: TextIter) -> Result<TextIter, ToolkitError> {
        self.replace(first, second, "")
    }

    pub fn replace(&self, first: TextIter, second: TextIter, text: &str) -> Result<TextIter, ToolkitError> {
        let before = self.snapshot();
        let range = ordered(before.validate(first)?, before.validate(second)?);
        self.edit(before, range, text, &[], &[])
    }

    fn insert_object(&self, position: TextIter, object: TextEmbeddedObject) -> Result<TextIter, ToolkitError> {
        let before = self.current_tag_snapshot()?;
        let offset = before.validate(position)?;
        self.edit(before, ordered(offset, offset), TEXT_OBJECT_REPLACEMENT, &[], &[TextEmbeddedSlot { offset, object }])
    }

    pub fn create_child_anchor(&self, position: TextIter) -> Result<TextChildAnchor, ToolkitError> {
        let anchor = TextChildAnchor::new();
        self.insert_child_anchor(position, &anchor)?;
        Ok(anchor)
    }

    pub(crate) fn insert_range(&self, position: TextIter, source: &TextBufferSnapshot, first: TextIter, second: TextIter) -> Result<TextIter, ToolkitError> {
        self.snapshot().validate(position)?;
        let range = ordered(source.validate(first)?, source.validate(second)?);
        if !source.tags.same_table(&self.inner.table.snapshot()) {
            return Err(tag_err(buf_err(ErrorKind::ForeignChild, "text tag: foreign handle")));
        }
        if range.is_empty() { return Ok(position); }
        let owner = source.owner_buffer.upgrade().map(|inner| TextBuffer { inner })
            .filter(|o| o.snapshot().revision == source.revision || o.same_buffer(self));
        let origin = position.offset;
        let inserted = Cell::new(0usize);
        let save = |a: usize, b: usize, whole: usize| -> Result<Vec<TemporaryMark>, ToolkitError> {
            let Some(owner) = &owner else { return Ok(Vec::new()) };
            let shift = |o: usize| if owner.same_buffer(self) && o >= origin { o + inserted.get() } else { o };
            let img = owner.snapshot();
            [(a, TextMarkGravity::Right), (b, TextMarkGravity::Left), (whole, TextMarkGravity::Left)]
                .into_iter().map(|(o, g)| TemporaryMark::new(owner, img.iter(shift(o)), g)).collect()
        };
        let (mut iter, mut start) = (position, range.start);
        while start < range.end {
            let end = source.forward_to_tag_toggle(source.iter(start), None)?.0.offset.min(range.end);
            let start_offset = iter.offset;
            let outer = save(start, end, range.end)?;
            let mut text_start = start;
            let first_obj = source.objects.partition_point(|s| s.offset < start);
            for slot in source.objects[first_obj..].iter().take_while(|s| s.offset < end) {
                if text_start < slot.offset {
                    let _run = save(text_start, slot.offset, end)?;
                    let before = iter.offset;
                    iter = self.insert(iter, source.document.slice(text_start, slot.offset))?;
                    inserted.set(inserted.get() + iter.offset.saturating_sub(before));
                }
                if let TextEmbeddedObject::Image(pixels) = &slot.object {
                    let _run = save(slot.offset, slot.offset, end)?;
                    let before = iter.offset;
                    iter = self.insert_pixbuf(iter, pixels.clone())?;
                    inserted.set(inserted.get() + iter.offset.saturating_sub(before));
                }
                text_start = slot.offset + 1;
            }
            if text_start < end {
                let _run = save(text_start, end, end)?;
                let before = iter.offset;
                iter = self.insert(iter, source.document.slice(text_start, end))?;
                inserted.set(inserted.get() + iter.offset.saturating_sub(before));
            }
            drop(outer);
            let img = self.snapshot();
            let (run_start, iter_now) = (img.iter(start_offset.min(img.character_count())), img.iter(iter.offset.min(img.character_count())));
            for tag in source.tags_at(source.iter(start))? { self.apply_tag(tag.handle, run_start, iter_now)?; }
            let img = self.snapshot();
            iter = img.iter(iter.offset.min(img.character_count()));
            start = end;
        }
        Ok(iter)
    }

    pub fn create_tag(&self, name: Option<&str>, properties: TextTagProperties) -> Result<TextTag, ToolkitError> {
        self.inner.table.create_admitted(name, properties)
    }

    pub fn create_tag_with_values(&self, name: Option<&str>, values: &[crate::text_tag::TextTagPropertyAssignment]) -> Result<TextTag, ToolkitError> {
        self.inner.table.create_with_values(name, values)
    }

    fn purge_tag(&self, handle: TextTagHandle) {
        let before = self.snapshot();
        if !before.intervals.iter().any(|i| i.tag == handle) { return; }
        let mut next = before.copy_state();
        next.revision += 1;
        next.intervals.retain(|i| i.tag != handle);
        self.inner.state.borrow_mut().image = Rc::new(next);
    }

    pub fn synchronize_tags(&self) {
        let before = self.snapshot();
        let table = self.inner.table.snapshot();
        if Rc::ptr_eq(&before.tags, &table) { return; }
        let mut next = before.copy_state();
        next.intervals.retain(|i| table.entry(i.tag).is_ok());
        next.tags = table;
        self.commit(before, next, TextBufferChangeKind::TagTableChanged, None);
    }

    pub fn insert_interactive(&self, position: TextIter, text: &str, default_editable: bool) -> Result<bool, ToolkitError> {
        check_text(text)?;
        if !self.can_insert(position, default_editable)? { return Ok(false); }
        self.grouped(|| self.insert(position, text))?;
        Ok(true)
    }

    pub fn insert_interactive_at_cursor(&self, text: &str, default_editable: bool) -> Result<bool, ToolkitError> {
        self.insert_interactive(self.iter_at_mark(self.insert_mark())?, text, default_editable)
    }

    fn grouped<T, E: From<ToolkitError>>(&self, op: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
        let slot = {
            let mut state = self.inner.state.borrow_mut();
            let lease = ActionLease { level: state.action_depth + 1, valid: true };
            if let Some(s) = state.lease_slots.iter().position(Option::is_none) {
                state.lease_slots[s] = Some(lease);
                s
            } else if state.lease_slots.len() >= MAX_AUTOMATIC_USER_ACTIONS {
                return Err(buf_err(ErrorKind::Overflow, "text buffer: automatic action limit").into());
            } else {
                state.lease_slots.push(Some(lease));
                state.lease_slots.len() - 1
            }
        };
        self.begin_user_action();
        let result = op();
        let close = {
            let mut state = self.inner.state.borrow_mut();
            state.lease_slots.get_mut(slot).and_then(Option::take)
                .is_some_and(|l| l.valid && state.action_depth == l.level)
        };
        if close { self.end_user_action().ok(); }
        result
    }

    fn delete_editable_runs(&self, first: TextIter, second: TextIter, default_editable: bool) -> Result<(bool, TextIter), ToolkitError> {
        let img = self.current_tag_snapshot()?;
        let range = ordered(img.validate(first)?, img.validate(second)?);
        let start_mark = TemporaryMark::new(self, img.iter(range.start), TextMarkGravity::Left)?;
        let end_mark = TemporaryMark::new(self, img.iter(range.end), TextMarkGravity::Right)?;
        let mut deleted = false;
        let mut scan = start_mark.iter()?;
        let mut editable = self.current_tag_snapshot()?.editable(scan, default_editable)?;
        loop {
            let current = self.current_tag_snapshot()?;
            let end = current.iter_at_mark(end_mark.handle)?;
            let next = current.forward_to_tag_toggle(scan, None)?.0;
            let done = next.offset >= end.offset;
            let boundary = if done { end } else { next };
            let following = current.editable(boundary, default_editable)?;
            if editable && (done || !following) {
                let start = current.iter_at_mark(start_mark.handle)?;
                self.delete(start, boundary)?;
                deleted |= start.offset < boundary.offset;
                if done { break; }
                scan = start_mark.iter()?;
                editable = false;
            } else {
                scan = boundary;
                if !editable && following {
                    self.move_mark(start_mark.handle, scan)?;
                    editable = true;
                }
                if done { break; }
            }
        }
        Ok((deleted, start_mark.iter()?))
    }

    pub fn delete_interactive(&self, first: TextIter, second: TextIter, default_editable: bool) -> Result<bool, ToolkitError> {
        self.grouped(|| self.delete_editable_runs(first, second, default_editable)).map(|(d, _)| d)
    }

    pub fn backspace(&self, position: TextIter, interactive: bool, default_editable: bool) -> Result<bool, ToolkitError> {
        let img = self.current_tag_snapshot()?;
        let offset = img.validate(position)?;
        let (start, deletes_char) = match img.nearby_cursor_step(offset, -1)? {
            Some(step) => step,
            None => {
                let cursors = img.cursor_map()?;
                (
                    cursors.move_cursor(offset, -1).map_err(boundary_err)?.scalar_offset,
                    cursors.backspace_deletes_character(offset).map_err(boundary_err)?,
                )
            }
        };
        if start == offset { return Ok(false); }
        let first = img.iter(start);
        let cluster = img.text_between(first, position)?;
        let decompose = deletes_char && cluster != "\r\n";
        let edit = || {
            let (deleted, at) = self.grouped(|| self.delete_editable_runs(first, position, default_editable))?;
            if deleted && decompose {
                let mut retained = crate::unicode_normalization::normalize(
                    &cluster,
                    crate::unicode_normalization::NormalizationForm::Nfd,
                );
                retained.pop();
                if !retained.is_empty() { self.insert_interactive(at, &retained, default_editable)?; }
            }
            Ok(deleted)
        };
        if interactive { self.grouped(edit) } else { edit() }
    }

    pub fn delete_selection(&self, interactive: bool, default_editable: bool) -> Result<bool, ToolkitError> {
        let img = self.current_tag_snapshot()?;
        let sel = img.selection_bounds();
        if sel.is_empty() { return Ok(false); }
        let (start, end) = (img.iter(sel.start), img.iter(sel.end));
        if interactive { self.delete_interactive(start, end, default_editable)?; } else { self.delete(start, end)?; }
        Ok(true)
    }

    fn tag_by_name(&self, name: &str) -> Result<TextTagHandle, ToolkitError> {
        self.current_tag_snapshot()?.tags.lookup(name).ok_or_else(|| buf_err(ErrorKind::NotFound, "text buffer: unknown tag name"))
    }

    pub fn apply_tag_by_name(&self, name: &str, first: TextIter, second: TextIter) -> Result<(), ToolkitError> {
        self.apply_tag(self.tag_by_name(name)?, first, second)
    }

    pub fn set_tag_ranges(&self, mut ranges: Vec<TextTagRange>) -> Result<(), ToolkitError> {
        let before = self.current_tag_snapshot()?;
        for iv in &ranges {
            before.tags.entry(iv.tag).map_err(tag_err)?;
            if iv.range.start > iv.range.end || iv.range.end > before.character_count() {
                return Err(buf_err(ErrorKind::InvalidGeometry, "text buffer: invalid offset"));
            }
        }
        normalize_intervals(&mut ranges);
        if ranges != before.intervals {
            let mut next = before.copy_state();
            next.intervals = ranges;
            self.commit(before, next, TextBufferChangeKind::TagsChanged, None);
        }
        Ok(())
    }

    fn apply_tag_default(&self, tag: TextTagHandle, first: TextIter, second: TextIter) -> Result<(), ToolkitError> {
        let before = self.current_tag_snapshot()?;
        before.tags.entry(tag).map_err(tag_err)?;
        let range = ordered(before.validate(first)?, before.validate(second)?);
        if range.is_empty() { return Ok(()); }
        let mut next = before.copy_state();
        next.intervals.push(TextTagRange { tag, range });
        normalize_intervals(&mut next.intervals);
        if next.intervals != before.intervals {
            self.commit(before, next, TextBufferChangeKind::TagsChanged, None);
        }
        Ok(())
    }

    fn remove_tag_default(&self, tag: TextTagHandle, first: TextIter, second: TextIter) -> Result<(), ToolkitError> {
        let before = self.current_tag_snapshot()?;
        before.tags.entry(tag).map_err(tag_err)?;
        let range = ordered(before.validate(first)?, before.validate(second)?);
        if range.is_empty() { return Ok(()); }
        let mut intervals = Vec::with_capacity(before.intervals.len() + 1);
        for iv in &before.intervals {
            if tag != iv.tag || iv.range.end <= range.start || iv.range.start >= range.end {
                intervals.push(*iv);
            } else {
                if iv.range.start < range.start { intervals.push(TextTagRange { tag: iv.tag, range: ordered(iv.range.start, range.start) }); }
                if iv.range.end > range.end { intervals.push(TextTagRange { tag: iv.tag, range: ordered(range.end, iv.range.end) }); }
            }
        }
        if intervals != before.intervals {
            let mut next = before.copy_state();
            next.intervals = intervals;
            self.commit(before, next, TextBufferChangeKind::TagsChanged, None);
        }
        Ok(())
    }

    pub fn remove_tag_by_name(&self, name: &str, first: TextIter, second: TextIter) -> Result<(), ToolkitError> { self.remove_tag(self.tag_by_name(name)?, first, second) }
    pub fn remove_all_tags(&self, first: TextIter, second: TextIter) -> Result<(), ToolkitError> {
        let src = self.current_tag_snapshot()?;
        let range = ordered(src.validate(first)?, src.validate(second)?);
        let tags: Vec<_> = src.tags.entries().iter()
            .filter(|e| src.intervals.iter().any(|i| i.tag == e.handle && i.range.start < range.end && i.range.end > range.start))
            .map(|e| e.handle).collect();
        for tag in tags { self.remove_tag(tag, first, second)?; }
        Ok(())
    }
    pub fn insert_with_tags(&self, position: TextIter, text: &str, tags: &[TextTagHandle]) -> Result<TextIter, ToolkitError> {
        let src = self.current_tag_snapshot()?;
        let start = src.validate(position)?;
        for &tag in tags { src.tags.entry(tag).map_err(tag_err)?; }
        let end = self.insert(position, text)?;
        let start = self.snapshot().iter(start);
        for &tag in tags { self.apply_tag(tag, start, end)?; }
        Ok(end)
    }
    pub fn insert_with_tags_by_name(&self, position: TextIter, text: &str, names: &[&str]) -> Result<TextIter, ToolkitError> {
        let tags = names.iter().map(|n| self.tag_by_name(n)).collect::<Result<Vec<_>, _>>()?;
        self.insert_with_tags(position, text, &tags)
    }
    pub fn insert_at_cursor(&self, text: &str) -> Result<TextIter, ToolkitError> { self.insert(self.iter_at_mark(self.insert_mark())?, text) }
    pub fn set_text(&self, text: &str) -> Result<(), ToolkitError> {
        check_text(text)?;
        let (start, end) = self.bounds();
        self.delete(start, end)?;
        self.insert(self.start_iter(), text)?;
        Ok(())
    }
    pub fn set_modified(&self, modified: bool) {
        let before = self.snapshot();
        if before.modified == modified { return; }
        let mut next = before.copy_state();
        next.modified = modified;
        self.commit(before, next, TextBufferChangeKind::ModifiedChanged, None);
    }
    fn create_mark_body(&self, name: Option<&str>, position: TextIter, gravity: TextMarkGravity) -> Result<(TextMarkHandle, TextMark), ToolkitError> {
        self.snapshot().validate(position)?;
        if let Some(handle) = name.and_then(|n| self.named_mark(n)) {
            let mark = self.mark_object(handle)?;
            self.move_mark(handle, position)?;
            return Ok((handle, mark));
        }
        let mark = TextMark::new(name, gravity == TextMarkGravity::Left);
        Ok((self.add_mark(&mark, position)?, mark))
    }
    pub fn create_mark(&self, name: Option<&str>, position: TextIter, gravity: TextMarkGravity) -> Result<TextMarkHandle, ToolkitError> { Ok(self.create_mark_body(name, position, gravity)?.0) }
    pub fn create_mark_object(&self, name: Option<&str>, position: TextIter, gravity: TextMarkGravity) -> Result<TextMark, ToolkitError> { Ok(self.create_mark_body(name, position, gravity)?.1) }

    pub fn add_mark(&self, mark: &TextMark, position: TextIter) -> Result<TextMarkHandle, ToolkitError> {
        let before = self.snapshot();
        let offset = before.validate(position)?;
        if !mark.get_deleted() { return Err(buf_err(ErrorKind::AlreadyAttached, "text buffer: mark already attached")); }
        let name = mark.get_name();
        if name.as_deref().and_then(|n| before.named_mark(n)).is_some() {
            return Err(buf_err(ErrorKind::AlreadyAttached, "text buffer: duplicate mark name"));
        }
        let id = { let mut s = self.inner.state.borrow_mut(); let id = s.next_mark; s.next_mark += 1; id };
        let handle = TextMarkHandle { owner: before.owner, id };
        let image = TextMarkSnapshot { handle, name, gravity: mark.gravity(), offset, visible: mark.get_visible() };
        let mut next = before.copy_state();
        next.marks.push(image.clone());
        self.commit(before, next, TextBufferChangeKind::MarkCreated(image), Some(mark.clone()));
        Ok(handle)
    }

    fn mark_by_name(&self, name: &str) -> Result<TextMarkHandle, ToolkitError> {
        self.named_mark(name).ok_or_else(|| buf_err(ErrorKind::NotFound, "text buffer: unknown mark name"))
    }

    pub fn move_mark_by_name(&self, name: &str, position: TextIter) -> Result<(), ToolkitError> {
        self.move_mark(self.mark_by_name(name)?, position)
    }

    pub fn move_mark(&self, handle: TextMarkHandle, position: TextIter) -> Result<(), ToolkitError> {
        let before = self.snapshot();
        let offset = before.validate(position)?;
        let idx = before.mark_index(handle)?;
        let mut next = before.copy_state();
        next.marks[idx].offset = offset;
        let kind = TextBufferChangeKind::MarkMoved { before: before.marks[idx].clone(), after: next.marks[idx].clone() };
        self.commit(before, next, kind, None);
        Ok(())
    }

    pub fn delete_mark(&self, handle: TextMarkHandle) -> Result<(), ToolkitError> {
        let before = self.snapshot();
        let idx = before.mark_index(handle)?;
        if handle == before.insert || handle == before.selection_bound {
            return Err(buf_err(ErrorKind::InvalidArgument, "text buffer: protected mark"));
        }
        let mut next = before.copy_state();
        let mark = next.marks.remove(idx);
        self.commit(before, next, TextBufferChangeKind::MarkDeleted(mark), None);
        Ok(())
    }

    pub fn delete_mark_by_name(&self, name: &str) -> Result<(), ToolkitError> {
        self.delete_mark(self.mark_by_name(name)?)
    }

    pub fn set_mark_visible(&self, handle: TextMarkHandle, visible: bool) -> Result<(), ToolkitError> {
        let before = self.snapshot();
        let idx = before.mark_index(handle)?;
        if before.marks[idx].visible == visible { return Ok(()); }
        let mut next = before.copy_state();
        next.marks[idx].visible = visible;
        let kind = TextBufferChangeKind::MarkVisibilityChanged(next.marks[idx].clone());
        self.commit(before, next, kind, None);
        Ok(())
    }

    pub fn select_range(&self, insert: TextIter, bound: TextIter) -> Result<(), ToolkitError> {
        let before = self.snapshot();
        let (ins, bnd) = (before.validate(insert)?, before.validate(bound)?);
        let mut next = before.copy_state();
        let (ii, bi) = (next.mark_index(next.insert)?, next.mark_index(next.selection_bound)?);
        next.marks[ii].offset = ins;
        next.marks[bi].offset = bnd;
        self.commit(before, next, TextBufferChangeKind::SelectionChanged, None);
        Ok(())
    }

    pub fn place_cursor(&self, position: TextIter) -> Result<(), ToolkitError> {
        self.select_range(position, position)
    }

    pub fn begin_user_action(&self) {
        let event = {
            let mut s = self.inner.state.borrow_mut();
            s.action_depth += 1;
            (s.action_depth == 1).then(|| {
                s.action_before = Some(s.image.clone());
                let action = TextUserActionId(OwnerId::new());
                s.action_id = Some(action);
                TextUserActionEvent { kind: TextUserActionKind::Began, action, before: s.image.clone(), after: s.image.clone() }
            })
        };
        if let Some(ev) = event { self.inner.user_action.emit(&ev); }
    }

    pub fn end_user_action(&self) -> Result<(), ToolkitError> {
        let event = {
            let mut s = self.inner.state.borrow_mut();
            if s.action_depth == 0 { return Err(buf_err(ErrorKind::Io, "text buffer: unbalanced user action")); }
            let closed = s.action_depth;
            for lease in s.lease_slots.iter_mut().flatten() { lease.valid &= lease.level != closed; }
            s.action_depth -= 1;
            (s.action_depth == 0).then(|| s.action_id.take()).flatten().map(|action| TextUserActionEvent {
                kind: TextUserActionKind::Ended,
                action,
                before: s.action_before.take().unwrap_or_else(|| s.image.clone()),
                after: s.image.clone(),
            })
        };
        if let Some(ev) = event { self.inner.user_action.emit(&ev); }
        Ok(())
    }

    crate::signal_methods! {
        pub connect connect_user_action(&TextUserActionEvent) => [inner.user_action];
        pub disconnect disconnect_user_action => [inner.user_action];
        pub connect connect_committed(&TextBufferChange) => [inner.changed];
        pub disconnect disconnect_changed => [inner.changed];
        pub connect connect_before_operation(&TextBufferOperation) => [inner.before_operation];
        pub connect_after connect_after_operation(&TextBufferOperation) => [inner.before_operation];
        pub disconnect disconnect_before_operation => [inner.before_operation];
        pub connect connect_paste_done(&TextBufferPasteDone) => [inner.paste_done];
        pub connect connect_paste_done_after(&TextBufferPasteDone) => [inner.paste_done_after];
    }

    pub fn connect_changed(&self, callback: impl Fn(&TextBufferChange) + 'static) -> HandlerId {
        self.inner.changed.connect(move |c| if matches!(c.kind, TextBufferChangeKind::TextEdited { .. }) { callback(c); })
    }

    pub fn connect_changed_after(&self, callback: impl Fn(&TextBufferChange) + 'static) -> HandlerId {
        self.inner.changed.connect_after(move |c| if matches!(c.kind, TextBufferChangeKind::TextEdited { .. }) { callback(c); })
    }

    pub fn disconnect_paste_done(&self, handler: HandlerId) -> bool {
        self.inner.paste_done.disconnect(handler) || self.inner.paste_done_after.disconnect(handler)
    }

    fn emit_operation_phase(&self, kind: TextBufferOperationKind, after: bool) -> bool {
        let event = TextBufferOperation { kind, stopped: Cell::new(false) };
        let sig = &self.inner.before_operation;
        sig.emit_in(&event, &sig.phase_ids(after), |_, ()| event.stopped.get(), || false);
        event.stopped.get()
    }

    pub fn insert(&self, position: TextIter, text: &str) -> Result<TextIter, ToolkitError> {
        self.snapshot().validate(position)?;
        check_text(text)?;
        if text.is_empty() { return Ok(position); }
        let shared: Rc<str> = Rc::from(text);
        if self.emit_operation_phase(TextBufferOperationKind::InsertText { position, text: shared.clone() }, false) {
            return Ok(position);
        }
        let end = self.insert_default(position, text)?;
        self.emit_operation_phase(TextBufferOperationKind::InsertText { position: end, text: shared }, true);
        Ok(end)
    }

    pub fn delete(&self, start: TextIter, end: TextIter) -> Result<TextIter, ToolkitError> {
        let src = self.snapshot();
        let range = ordered(src.validate(start)?, src.validate(end)?);
        let (start, end) = (src.iter(range.start), src.iter(range.end));
        if range.is_empty() || self.emit_operation_phase(TextBufferOperationKind::DeleteRange { start, end }, false) {
            return Ok(start);
        }
        let point = self.delete_default(start, end)?;
        self.emit_operation_phase(TextBufferOperationKind::DeleteRange { start: point, end: point }, true);
        Ok(point)
    }

    fn tag_operation(&self, tag: TextTagHandle, first: TextIter, second: TextIter, apply: bool) -> Result<(), ToolkitError> {
        let src = self.current_tag_snapshot()?;
        src.tags.entry(tag).map_err(tag_err)?;
        let range = ordered(src.validate(first)?, src.validate(second)?);
        let (start, end) = (src.iter(range.start), src.iter(range.end));
        let kind = if apply {
            TextBufferOperationKind::ApplyTag { tag, start, end }
        } else {
            TextBufferOperationKind::RemoveTag { tag, start, end }
        };
        if self.emit_operation_phase(kind.clone(), false) { return Ok(()); }
        if apply { self.apply_tag_default(tag, start, end)?; } else { self.remove_tag_default(tag, start, end)?; }
        self.emit_operation_phase(kind, true);
        Ok(())
    }

    pub fn apply_tag(&self, tag: TextTagHandle, first: TextIter, second: TextIter) -> Result<(), ToolkitError> {
        self.tag_operation(tag, first, second, true)
    }

    pub fn remove_tag(&self, tag: TextTagHandle, first: TextIter, second: TextIter) -> Result<(), ToolkitError> {
        self.tag_operation(tag, first, second, false)
    }

    pub fn insert_child_anchor(&self, position: TextIter, anchor: &TextChildAnchor) -> Result<TextIter, ToolkitError> {
        self.snapshot().validate(position)?;
        if anchor.inner.state.borrow().inserted {
            return Err(buf_err(ErrorKind::AlreadyAttached, "text buffer: anchor already used"));
        }
        if self.emit_operation_phase(TextBufferOperationKind::InsertChildAnchor { position, anchor: anchor.clone() }, false) {
            return Ok(position);
        }
        let end = self.insert_object(position, TextEmbeddedObject::ChildAnchor(anchor.clone()))?;
        self.emit_operation_phase(TextBufferOperationKind::InsertChildAnchor { position: end, anchor: anchor.clone() }, true);
        Ok(end)
    }

    pub fn insert_pixbuf(&self, position: TextIter, pixels: Arc<ImagePixels>) -> Result<TextIter, ToolkitError> {
        self.snapshot().validate(position)?;
        if self.emit_operation_phase(TextBufferOperationKind::InsertPixbuf { position, pixels: pixels.clone() }, false) {
            return Ok(position);
        }
        let end = self.insert_object(position, TextEmbeddedObject::Image(pixels.clone()))?;
        self.emit_operation_phase(TextBufferOperationKind::InsertPixbuf { position: end, pixels }, true);
        Ok(end)
    }

    pub fn get_serialize_formats(&self) -> Vec<crate::gdk_values::GdkAtom> {
        self.inner.formats.borrow().serialize.iter().map(|(a, _)| a.clone()).collect()
    }

    pub fn get_deserialize_formats(&self) -> Vec<crate::gdk_values::GdkAtom> { Vec::new() }

    pub fn serialize(&self, content: &TextBuffer, atom: &crate::gdk_values::GdkAtom, start: TextIter, end: TextIter) -> Result<Vec<u8>, ToolkitError> {
        let src = content.snapshot();
        src.validate(start)?;
        src.validate(end)?;
        let cb = self.inner.formats.borrow().serialize.iter()
            .find(|(cur, _)| cur == atom)
            .map(|(_, cb)| cb.clone())
            .ok_or_else(|| buf_err(ErrorKind::NotFound, "text buffer format: unknown format"))?;
        cb(self, content, start, end)
    }

    pub fn add_selection_clipboard(&self, clipboard: &crate::clipboard::Clipboard) {
        let mut bindings = self.inner.selection_clipboards.borrow_mut();
        match bindings.iter_mut().find(|(c, _)| c.shares_identity(clipboard)) {
            Some((_, refs)) => *refs += 1,
            None => bindings.push((clipboard.clone(), 1)),
        }
    }

    pub fn remove_selection_clipboard(&self, clipboard: &crate::clipboard::Clipboard) -> Result<(), ToolkitError> {
        let released = {
            let mut bindings = self.inner.selection_clipboards.borrow_mut();
            let idx = bindings.iter().position(|(c, _)| c.shares_identity(clipboard))
                .ok_or_else(|| buf_err(ErrorKind::Io, "text buffer clipboard: unregistered selection"))?;
            bindings[idx].1 -= 1;
            bindings[idx].1 == 0
        };
        if released {
            self.inner.selection_clipboards.borrow_mut().retain(|(c, _)| !c.shares_identity(clipboard));
            if self.unclaim_selection(clipboard) { self.deselect_at_cursor(); }
            if self.owns_selection(clipboard) { spawn_clipboard_task(clipboard, clipboard.clear()); }
        }
        Ok(())
    }

    pub(crate) fn deselect_at_cursor(&self) {
        if !self.selection_bounds().is_empty() {
            if let Ok(insert) = self.iter_at_mark(self.insert_mark()) {
                self.move_mark(self.selection_bound_mark(), insert).ok();
            }
        }
    }

    fn selection_owner(&self) -> crate::clipboard::ClipboardOwner {
        self.inner.selection_owner.borrow_mut()
            .get_or_insert_with(|| crate::clipboard::ClipboardOwner::new(TextClipboardSelectionOffer { buffer: self.downgrade() }))
            .clone()
    }

    fn owns_selection(&self, clipboard: &crate::clipboard::Clipboard) -> bool {
        clipboard.get_owner().is_some_and(|owner| {
            owner.downcast_ref::<TextClipboardSelectionOffer>()
                .and_then(|o| o.buffer.upgrade())
                .is_some_and(|b| b.same_buffer(self))
        })
    }

    fn update_selection_clipboards(&self) {
        let clipboards: Vec<_> = self.inner.selection_clipboards.borrow().iter().map(|(c, _)| c.clone()).collect();
        let selected = !self.selection_bounds().is_empty();
        for clipboard in clipboards {
            if selected {
                if let Ok(plan) = self.clipboard_target_plan() { self.claim_selection(&clipboard, plan); }
            } else {
                self.unclaim_selection(&clipboard);
                if self.owns_selection(&clipboard) { spawn_clipboard_task(&clipboard, clipboard.clear()); }
            }
        }
    }

    fn unclaim_selection(&self, clipboard: &crate::clipboard::Clipboard) -> bool {
        let mut claimed = self.inner.claimed_selections.borrow_mut();
        let before = claimed.len();
        claimed.retain(|c| !c.shares_identity(clipboard));
        claimed.len() != before
    }

    fn claim_selection(&self, clipboard: &crate::clipboard::Clipboard, plan: TextClipboardTargets) {
        if !self.inner.claimed_selections.borrow().iter().any(|c| c.shares_identity(clipboard)) {
            self.inner.claimed_selections.borrow_mut().push(clipboard.clone());
        }
        let targets = plan.offered.clone();
        let weak = self.downgrade();
        let get: crate::clipboard::ClipboardGet = Rc::new(move |cb, target, _| {
            let buffer = weak.upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "clipboard: closed"))?;
            let img = buffer.snapshot();
            let sel = img.selection_bounds();
            if sel.is_empty() { return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "clipboard: unavailable")); }
            clipboard_data(&buffer, &buffer, cb, target, &plan, img.iter(sel.start), img.iter(sel.end))
        });
        let weak = self.downgrade();
        let clear: crate::clipboard::ClipboardClear = Rc::new(move |lost| {
            if let Some(buffer) = weak.upgrade() {
                buffer.unclaim_selection(lost);
                buffer.deselect_at_cursor();
            }
        });
        spawn_clipboard_task(clipboard, clipboard.set_with_owner(targets, get, Some(clear), &self.selection_owner()));
    }

    fn clipboard_target_plan(&self) -> Result<TextClipboardTargets, ToolkitError> {
        let mut plan = TextClipboardTargets { offered: Vec::new(), text: Vec::new(), formats: self.get_serialize_formats() };
        for entry in self.get_copy_target_list()?.to_table() {
            let text = entry.info == TextBufferTargetInfo::Text as u32
                && crate::selection_data::TEXT_ENCODING_TARGETS.contains(&entry.target.name());
            let rich = entry.info == TextBufferTargetInfo::RichText as u32
                && plan.formats.iter().any(|f| f.as_str() == entry.target.name());
            if (text || rich) && !plan.offered.contains(&entry.target) {
                if text { plan.text.push(entry.target.clone()); }
                plan.offered.push(entry.target);
            }
        }
        Ok(plan)
    }

    fn clipboard_range(&self) -> TextBufferSelectionBounds {
        let snap = self.snapshot();
        let sel = snap.selection_bounds();
        let ins = snap.cursor_position();
        let range = if !sel.is_empty() {
            sel
        } else {
            let anchor = snap.named_mark("anchor").and_then(|m| snap.iter_at_mark(m).ok()).map_or(ins, TextIter::offset);
            ordered(ins, anchor)
        };
        TextBufferSelectionBounds { selected: !range.is_empty(), start: snap.iter(range.start), end: snap.iter(range.end) }
    }

    pub fn copy_clipboard(&self, clipboard: &crate::clipboard::Clipboard) -> TextBufferClipboardFuture<()> {
        self.copy_clipboard_request(clipboard, &TextBufferClipboardRequest::new())
    }

    pub fn copy_clipboard_request(&self, clipboard: &crate::clipboard::Clipboard, request: &TextBufferClipboardRequest) -> TextBufferClipboardFuture<()> {
        let offer = (|| -> Result<Option<(TextClipboardOffer, TextClipboardTargets)>, ToolkitError> {
            let range = self.clipboard_range();
            if !range.selected { return Ok(None); }
            let private = TextBuffer::with_tag_table(self.tag_table());
            private.insert_range(private.start_iter(), &self.snapshot(), range.start, range.end)?;
            Ok(Some((TextClipboardOffer { buffer: private, source: self.clone() }, self.clipboard_target_plan()?)))
        })();
        let (clipboard, request) = (clipboard.clone(), request.clone());
        Box::pin(async move {
            let Some((offer, plan)) = offer? else { return Ok(()) };
            request.check()?;
            let targets = plan.offered.clone();
            let owner = crate::clipboard::ClipboardOwner::new(offer);
            let provider = owner.clone();
            let get: crate::clipboard::ClipboardGet = Rc::new(move |cb, target, _| {
                let offer = provider.downcast_ref::<TextClipboardOffer>()
                    .ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "clipboard: unavailable"))?;
                let (start, end) = offer.buffer.bounds();
                clipboard_data(&offer.buffer, &offer.source, cb, target, &plan, start, end)
            });
            if clipboard.set_with_owner(targets.clone(), get, None, &owner).await? {
                clipboard.set_can_store(Some(targets))?;
            }
            Ok(())
        })
    }

    pub fn cut_clipboard(&self, clipboard: &crate::clipboard::Clipboard, default_editable: bool) -> TextBufferClipboardFuture<()> {
        self.cut_clipboard_request(clipboard, default_editable, &TextBufferClipboardRequest::new())
    }

    pub fn cut_clipboard_request(&self, clipboard: &crate::clipboard::Clipboard, default_editable: bool, request: &TextBufferClipboardRequest) -> TextBufferClipboardFuture<()> {
        let copy = self.copy_clipboard_request(clipboard, request);
        let range = self.clipboard_range();
        let deleted = if range.selected { self.delete_interactive(range.start, range.end, default_editable).map(|_| ()) } else { Ok(()) };
        Box::pin(async move { copy.await?; deleted })
    }

    pub fn paste_clipboard(&self, clipboard: &crate::clipboard::Clipboard, override_location: Option<TextIter>, default_editable: bool) -> TextBufferClipboardFuture<()> {
        self.paste_clipboard_request(clipboard, override_location, default_editable, &TextBufferClipboardRequest::new())
    }

    pub fn paste_clipboard_request(
        &self,
        clipboard: &crate::clipboard::Clipboard,
        override_location: Option<TextIter>,
        default_editable: bool,
        request: &TextBufferClipboardRequest,
    ) -> TextBufferClipboardFuture<()> {
        let (buffer, clipboard, request) = (self.clone(), clipboard.clone(), request.clone());
        let admission = (|| -> Result<(TemporaryMark, bool), ToolkitError> {
            let img = self.snapshot();
            let point = match override_location { Some(p) => p, None => img.iter_at_mark(img.insert)? };
            let offset = img.validate(point)?;
            let sel = img.selection_bounds();
            let replace = !sel.is_empty() && sel.start <= offset && offset <= sel.end;
            Ok((TemporaryMark::new(self, point, TextMarkGravity::Right)?, replace))
        })();
        Box::pin(async move {
            let (paste_mark, replace_selection) = admission?;
            request.check()?;
            let Some(staged) = buffer.receive_clipboard(&clipboard, &request).await? else { return Ok(()) };
            request.check()?;
            buffer.grouped(|| -> Result<(), ToolkitError> {
                let img = buffer.current_tag_snapshot()?;
                let sel = img.selection_bounds();
                let replace = replace_selection && !sel.is_empty();
                let point = if replace { img.iter(sel.start) } else { paste_mark.iter()? };
                let insertion = TemporaryMark::new(&buffer, point, TextMarkGravity::Left)?;
                if replace { buffer.delete_interactive(img.iter(sel.start), img.iter(sel.end), default_editable)?; }
                let pos = insertion.iter()?;
                if buffer.can_insert(pos, default_editable)? {
                    let (start, end) = staged.bounds();
                    buffer.insert_range(pos, &staged.snapshot(), start, end)?;
                }
                Ok(())
            })?;
            let event = TextBufferPasteDone { buffer: buffer.clone(), clipboard };
            buffer.inner.paste_done.emit(&event);
            buffer.inner.paste_done_after.emit(&event);
            Ok(())
        })
    }

    async fn receive_clipboard(&self, clipboard: &crate::clipboard::Clipboard, request: &TextBufferClipboardRequest) -> Result<Option<TextBuffer>, ToolkitError> {
        if let Some(owner) = clipboard.request_owner().await? {
            request.check()?;
            let source = if let Some(o) = owner.downcast_ref::<TextClipboardOffer>() {
                Some((o.buffer.clone(), None))
            } else {
                owner.downcast_ref::<TextClipboardSelectionOffer>()
                    .and_then(|o| o.buffer.upgrade())
                    .map(|b| { let sel = b.selection_bounds(); (b, Some(sel)) })
            };
            if let Some((source, range)) = source {
                let img = source.snapshot();
                let range = range.unwrap_or_else(|| ordered(0, img.character_count()));
                if !range.is_empty() && source.tag_table().same_table(&self.tag_table()) {
                    let staged = TextBuffer::with_tag_table(self.tag_table());
                    staged.insert_range(staged.start_iter(), &img, img.iter(range.start), img.iter(range.end))?;
                    return Ok(Some(staged));
                }
            }
        }
        let atoms = self.get_deserialize_formats();
        if !atoms.is_empty() {
            let formats = atoms.iter().map(|a| crate::selection_data::SelectionTarget::new(a.as_str())).collect::<Result<Vec<_>, _>>()?;
            let _ = clipboard.request_rich_text(formats).await?;
            request.check()?;
        }
        if let Some(text) = clipboard.request_text().await? {
            request.check()?;
            let staged = TextBuffer::with_tag_table(self.tag_table());
            staged.insert(staged.start_iter(), &text)?;
            return Ok(Some(staged));
        }
        Ok(None)
    }

    pub fn target_list_property(&self, property: TextBufferTargetListProperty) -> Result<crate::selection_data::SharedTargetList, ToolkitError> {
        use crate::selection_data::{SelectionTargetEntry, SelectionTargetFlags, SharedTargetList};
        let paste = property == TextBufferTargetListProperty::PasteTargetList;
        let (cached, locale) = {
            let f = self.inner.formats.borrow();
            (if paste { f.paste_targets.clone() } else { f.copy_targets.clone() }, f.text_locale.clone())
        };
        if let Some(cached) = cached { return Ok(cached); }
        let local = SelectionTargetEntry::new(
            "GTK_TEXT_BUFFER_CONTENTS",
            SelectionTargetFlags::new(SelectionTargetFlags::SAME_APP).expect("constant flag"),
            TextBufferTargetInfo::BufferContents as u32,
        )?;
        let list = SharedTargetList::with_text_locale(&[local], locale.clone());
        list.add_rich_text_targets_for_buffer(TextBufferTargetInfo::RichText as u32, paste, self)?;
        list.add_text_targets_for_locale(TextBufferTargetInfo::Text as u32, &locale)?;
        let mut f = self.inner.formats.borrow_mut();
        if paste { f.paste_targets = Some(list.clone()); } else { f.copy_targets = Some(list.clone()); }
        Ok(list)
    }

    pub fn get_copy_target_list(&self) -> Result<crate::selection_data::SharedTargetList, ToolkitError> {
        self.target_list_property(TextBufferTargetListProperty::CopyTargetList)
    }

    pub fn get_paste_target_list(&self) -> Result<crate::selection_data::SharedTargetList, ToolkitError> {
        self.target_list_property(TextBufferTargetListProperty::PasteTargetList)
    }

    pub fn insert_markup(&self, position: TextIter, markup: &str) -> Result<TextIter, ToolkitError> {
        let markup = crate::text_markup::TextMarkup::parse_for_buffer(markup)
            .map_err(|err| ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidText, format!("text buffer markup: markup: {err:?}")))?;
        self.snapshot().validate(position)?;
        let plain = Rc::new(crate::text_attributes::TextTagStyle::default());
        let (mut ranges, mut end) = (Vec::new(), 0);
        for run in markup.runs() {
            if end < run.bytes.start { ranges.push((end..run.bytes.start, plain.clone())); }
            ranges.push((run.bytes.clone(), run.style.clone()));
            end = run.bytes.end;
        }
        if end < markup.text().len() || ranges.is_empty() { ranges.push((end..markup.text().len(), plain.clone())); }
        if markup.buffer_has_terminal_interval() {
            let len = markup.text().len();
            ranges.push((len..len, plain));
        }
        let finish = TemporaryMark::new(self, position, TextMarkGravity::Right)?;
        for (bytes, style) in ranges {
            let mut style = (*style).clone();
            style.adapt_markup_appearance().map_err(|e| {
                ToolkitError::message(ErrorDomain::Text, ErrorKind::InvalidText, format!("text buffer markup: markup: {:?}", ToolkitError::from(e)))
            })?;
            let tag = TextTag::new_from_style(Rc::new(style))?;
            let handle = self.tag_table().add(&tag)?;
            self.insert_with_tags(finish.iter()?, &markup.text()[bytes], &[handle])?;
        }
        finish.iter()
    }
}

#[test]
fn replacing_tag_ranges_is_atomic_and_skips_equivalent_styles() {
    let buffer = TextBuffer::new();
    buffer.set_text("éabc").unwrap();
    let tag = buffer.create_tag(Some("code"), Default::default()).unwrap().admission().unwrap();
    let span = |start, end| TextTagRange { tag, range: TextSelection { start, end } };
    let revision = buffer.revision();
    buffer.set_tag_ranges(vec![span(2, 4), span(0, 2)]).unwrap();
    buffer.set_tag_ranges(vec![span(0, 4)]).unwrap();
    assert!(buffer.set_tag_ranges(vec![span(0, 1), span(2, 5)]).is_err());
    assert_eq!(buffer.revision(), revision + 1);
    assert_eq!(buffer.snapshot().tag_intervals(), &[span(0, 4)]);
    buffer.set_tag_ranges(Vec::new()).unwrap();
    assert!(buffer.snapshot().tag_intervals().is_empty());
}
