//! Module: hex_toolkit::editable
//! Purpose: Own bounded UTF-8 editing, scalar-index cursor/selection and committed callbacks.

use crate::entry::Entry;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::identity::OwnerId;
use crate::signal::{HandledSignal, HandlerId, Signal};
use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::{Rc, Weak};

pub const MAX_EDITABLE_BYTES: usize = u16::MAX as usize - 1;
pub const MAX_EDITABLE_CHARACTERS: usize = u16::MAX as usize;
const MAX_EDITABLE_ATTACHMENTS: usize = 256;

#[inline]
fn inv_range() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "editable: inverted range") }
#[inline]
fn read_only() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::PermissionDenied, "editable: read only") }
#[inline]
fn destroyed_err() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "editable: destroyed") }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EditableOwnerId(OwnerId);

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct EditableRevision(u64);
impl EditableRevision {
    const INITIAL: Self = Self(0);
    pub const fn value(self) -> u64 { self.0 }
    fn checked_next(self) -> Option<Self> { self.0.checked_add(1).map(Self) }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EditableIdentity { pub owner: EditableOwnerId, pub revision: EditableRevision }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextSelection { pub start: usize, pub end: usize }
impl TextSelection { pub const fn is_empty(self) -> bool { self.start == self.end } }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EditableSelectionBounds { pub selected: bool, pub bounds: TextSelection, pub cursor: usize, pub anchor: usize }

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct EditableSnapshot {
    pub text: String,
    pub character_count: usize,
    pub cursor: usize,
    pub selection_anchor: usize,
    pub editable: bool,
    pub max_length: usize,
}

impl EditableSnapshot {
    pub fn selection_bounds(&self) -> TextSelection {
        TextSelection { start: self.cursor.min(self.selection_anchor), end: self.cursor.max(self.selection_anchor) }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EditableChangeKind {
    Inserted { position: usize, characters: usize },
    Deleted(TextSelection),
    SelectionChanged,
    EditableChanged,
    MaximumLengthChanged,
    BufferReplaced,
    BufferTextNotified,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EditableChange { pub kind: EditableChangeKind, pub before: EditableSnapshot, pub after: EditableSnapshot }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum EditableEndpointRequest {
    Position(Option<usize>),
    Selection { start: usize, end: Option<usize> },
    SelectionSigned { start: i32, end: i32 },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EditableBufferProperty { Text, Length, MaxLength }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EditableBufferInsertedText { pub position: usize, pub characters: usize, pub text: String }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EditableBufferDeletedText { pub position: usize, pub characters: usize }

#[derive(Clone)]
pub(crate) struct EditableBufferReplacementChange {
    #[allow(dead_code)] pub previous: Option<EditableBuffer>,
    #[allow(dead_code)] pub current: Option<EditableBuffer>,
}

#[derive(Debug)]
pub struct EditableInsertRequest { pub text: String, pub position: Cell<usize> }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EditableDeleteRequest { pub start: usize, pub end: Option<usize> }

fn validate_text(text: &str) -> Result<(), ToolkitError> {
    if text.contains('\0') { Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "editable: embedded nul")) } else { Ok(()) }
}
fn byte_index(text: &str, pos: usize) -> usize { text.char_indices().nth(pos).map_or(text.len(), |(b, _)| b) }
fn accepted_prefix(text: &str, char_limit: usize, byte_limit: usize) -> (&str, usize) {
    let (mut bytes, mut chars) = (0, 0);
    for ch in text.chars() {
        if chars == char_limit || ch.len_utf8() > byte_limit - bytes { break; }
        bytes += ch.len_utf8(); chars += 1;
    }
    (&text[..bytes], chars)
}
fn shifted_after_delete(pos: usize, start: usize, end: usize) -> usize {
    if pos > start { pos - (pos.min(end) - start) } else { pos }
}

#[doc(hidden)]
pub struct BufferInner {
    text: RefCell<String>,
    length: Cell<usize>,
    max_length: Cell<usize>,
    notify_freezes: Cell<usize>,
    queued: RefCell<Vec<EditableBufferProperty>>,
    property_notify: Signal<EditableBufferProperty>,
    inserted: Signal<EditableBufferInsertedText>,
    deleted: Signal<EditableBufferDeletedText>,
    attachments: RefCell<Vec<Weak<Inner>>>,
}

#[derive(Clone)]
pub struct EditableBuffer { inner: Rc<BufferInner> }

impl PartialEq for EditableBuffer { fn eq(&self, o: &Self) -> bool { Rc::ptr_eq(&self.inner, &o.inner) } }
impl fmt::Debug for EditableBuffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EditableBuffer").field("length", &self.length()).field("max_length", &self.get_max_length()).finish()
    }
}

crate::impl_rc_handle!(EditableBuffer => BufferInner, inner);
pub type WeakEditableBuffer = crate::handle::WeakHandle<EditableBuffer>;

impl EditableBuffer {
    pub fn new(text: &str) -> Result<Self, ToolkitError> {
        validate_text(text)?;
        let (acc, len) = accepted_prefix(text, MAX_EDITABLE_CHARACTERS, MAX_EDITABLE_BYTES);
        Ok(Self {
            inner: Rc::new(BufferInner {
                text: RefCell::new(acc.to_owned()), length: Cell::new(len), max_length: Cell::new(0),
                notify_freezes: Cell::new(0), queued: RefCell::new(Vec::new()),
                property_notify: Signal::new(), inserted: Signal::new(), deleted: Signal::new(),
                attachments: RefCell::new(Vec::new()),
            }),
        })
    }

    pub fn attachment_count(&self) -> usize { self.prune_attachments(); self.inner.attachments.borrow().len() }

    fn prune_attachments(&self) {
        let this = Rc::as_ptr(&self.inner);
        self.inner.attachments.borrow_mut().retain(|m| {
            m.upgrade().is_some_and(|m| {
                m.buffer.try_borrow().map_or(true, |b| b.as_ref().is_some_and(|b| Rc::as_ptr(&b.inner) == this)) && !m.retired.get()
            })
        });
    }

    fn admit_attachment(&self, model: &Rc<Inner>) -> Result<(), ToolkitError> {
        self.prune_attachments();
        let mut att = self.inner.attachments.borrow_mut();
        if att.iter().any(|w| w.as_ptr() == Rc::as_ptr(model)) { return Ok(()); }
        if att.len() >= MAX_EDITABLE_ATTACHMENTS {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Overflow, "editable: attachment limit"));
        }
        att.push(Rc::downgrade(model));
        Ok(())
    }

    fn release_attachment(&self, model: &Rc<Inner>) {
        let ptr = Rc::as_ptr(model);
        self.inner.attachments.borrow_mut().retain(|w| w.as_ptr() != ptr);
    }

    pub fn text(&self) -> String { self.inner.text.borrow().clone() }
    pub fn length(&self) -> usize { self.inner.length.get() }
    pub fn byte_length(&self) -> usize { self.inner.text.borrow().len() }
    pub fn get_max_length(&self) -> usize { self.inner.max_length.get() }
    pub fn downgrade(&self) -> WeakEditableBuffer { crate::handle::RcHandle::downgrade(self) }

    pub fn insert_text(&self, position: usize, text: &str) -> Result<usize, ToolkitError> {
        validate_text(text)?;
        Ok(self.insert_validated(position, text))
    }

    fn insert_validated(&self, pos: usize, text: &str) -> usize {
        let len = self.length();
        let pos = pos.min(len);
        let max = self.get_max_length();
        let allowed = if max == 0 { MAX_EDITABLE_CHARACTERS } else { max.saturating_sub(len) };
        let (acc, chars) = accepted_prefix(text, allowed, MAX_EDITABLE_BYTES.saturating_sub(self.byte_length()));
        if chars == 0 { return 0; }
        {
            let mut stored = self.inner.text.borrow_mut();
            let b = byte_index(&stored, pos);
            stored.insert_str(b, acc);
        }
        self.inner.length.set(len + chars);
        self.notify(EditableBufferProperty::Text);
        self.notify(EditableBufferProperty::Length);
        self.inner.inserted.emit(&EditableBufferInsertedText { position: pos, characters: chars, text: acc.to_owned() });
        chars
    }

    pub fn delete_text(&self, start: usize, end: Option<usize>) -> Result<usize, ToolkitError> {
        let len = self.length();
        let (start, end) = (start.min(len), end.unwrap_or(len).min(len));
        if start > end { return Err(inv_range()); }
        if start == end { return Ok(0); }
        {
            let mut stored = self.inner.text.borrow_mut();
            let range = byte_index(&stored, start)..byte_index(&stored, end);
            stored.replace_range(range, "");
        }
        let n = end - start;
        self.inner.length.set(len - n);
        self.notify(EditableBufferProperty::Text);
        self.notify(EditableBufferProperty::Length);
        self.inner.deleted.emit(&EditableBufferDeletedText { position: start, characters: n });
        Ok(n)
    }

    pub fn set_text(&self, text: &str) -> Result<(), ToolkitError> {
        validate_text(text)?;
        self.inner.notify_freezes.set(self.inner.notify_freezes.get() + 1);
        self.delete_text(0, None)?;
        self.insert_validated(0, text);
        self.thaw_notify();
        Ok(())
    }

    pub fn set_max_length_clamped(&self, requested: i32) {
        let max = requested.clamp(0, MAX_EDITABLE_CHARACTERS as i32) as usize;
        if max == self.get_max_length() { return; }
        if max != 0 && self.length() > max { let _ = self.delete_text(max, None); }
        self.assign_max_length(max);
    }

    fn assign_max_length(&self, max: usize) {
        self.inner.max_length.set(max);
        self.notify(EditableBufferProperty::MaxLength);
    }

    fn notify(&self, prop: EditableBufferProperty) {
        if self.inner.notify_freezes.get() == 0 { self.inner.property_notify.emit(&prop); return; }
        let mut q = self.inner.queued.borrow_mut();
        if !q.contains(&prop) { q.push(prop); }
    }

    fn thaw_notify(&self) {
        let d = self.inner.notify_freezes.get() - 1;
        self.inner.notify_freezes.set(d);
        if d != 0 { return; }
        for p in std::mem::take(&mut *self.inner.queued.borrow_mut()).into_iter().rev() {
            self.inner.property_notify.emit(&p);
        }
    }

    crate::signal_methods! {
        pub connect connect_property_notify(&EditableBufferProperty) => [inner.property_notify];
        pub disconnect disconnect_property_notify => [inner.property_notify];
        pub connect connect_inserted_text(&EditableBufferInsertedText) => [inner.inserted];
        pub disconnect disconnect_inserted_text => [inner.inserted];
        pub connect connect_deleted_text(&EditableBufferDeletedText) => [inner.deleted];
        pub disconnect disconnect_deleted_text => [inner.deleted];
    }
}

pub trait EditableClass {
    fn insert_text(&self, model: &EditableModel, pos: usize, text: &str) -> Result<usize, ToolkitError> {
        model.insert_text_default(pos, text)
    }
    fn delete_text(&self, model: &EditableModel, start: usize, end: Option<usize>) -> Result<(), ToolkitError> {
        model.delete_text_default(start, end)
    }
    fn set_position(&self, model: &EditableModel, pos: Option<usize>) { model.set_position_default(pos); }
    fn set_selection_bounds(&self, model: &EditableModel, start: usize, end: Option<usize>) {
        model.select_region_default(start, end);
    }
    fn set_selection_bounds_signed(&self, model: &EditableModel, start: i32, end: i32) {
        let s = usize::try_from(start).unwrap_or_else(|_| model.length());
        self.set_selection_bounds(model, s, usize::try_from(end).ok());
    }
    fn set_editable(&self, model: &EditableModel, editable: bool) { model.set_editable_default(editable); }
    fn changed(&self, _model: &EditableModel) {}
}
struct DefaultEditableClass;
impl EditableClass for DefaultEditableClass {}

#[doc(hidden)]
pub struct Inner {
    state: RefCell<EditableSnapshot>,
    buffer: RefCell<Option<EditableBuffer>>,
    observers: Cell<Option<[HandlerId; 3]>>,
    class: RefCell<Option<Rc<dyn EditableClass>>>,
    insert_request: HandledSignal<EditableInsertRequest>,
    delete_request: HandledSignal<EditableDeleteRequest>,
    buffer_replaced: Signal<EditableBufferReplacementChange>,
    change: Signal<EditableChange>,
    text_changed: Signal<EditableSnapshot>,
    max_length_changed: Signal<EditableChange>,
    canonical_notify: Signal<EditableBufferProperty>,
    buffer_edited: Signal<()>,
    text_change_freezes: Cell<usize>,
    text_change_pending: Cell<bool>,
    canonical_delivery: Cell<bool>,
    editable_property_delivery: Cell<bool>,
    changed_retired: Cell<bool>,
    retired: Cell<bool>,
    owner: EditableOwnerId,
    revision: Cell<EditableRevision>,
    attachment_generation: Cell<u64>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let (Some(b), Some(ids)) = (self.buffer.get_mut().as_ref(), self.observers.get()) {
            disconnect_observers(b, ids);
        }
    }
}

fn disconnect_observers(b: &EditableBuffer, [i, d, p]: [HandlerId; 3]) {
    b.inner.inserted.disconnect(i);
    b.inner.deleted.disconnect(d);
    b.inner.property_notify.disconnect(p);
}

struct FlagScope<'a>(&'a Cell<bool>, bool);
impl<'a> FlagScope<'a> { fn enter(f: &'a Cell<bool>, v: bool) -> Self { Self(f, f.replace(v)) } }
impl Drop for FlagScope<'_> { fn drop(&mut self) { self.0.set(self.1); } }

pub(crate) struct EditableTextChangeBatch(EditableModel);
impl Drop for EditableTextChangeBatch { fn drop(&mut self) { self.0.thaw_text_changed(); } }

#[derive(Clone)]
pub struct EditableModel { inner: Rc<Inner> }

crate::impl_rc_handle!(EditableModel => Inner, inner);
pub type WeakEditableModel = crate::handle::WeakHandle<EditableModel>;

impl EditableModel {
    pub fn new(text: &str) -> Result<Self, ToolkitError> { Self::new_with_buffer(&EditableBuffer::new(text)?) }
    pub fn new_with_buffer(buffer: &EditableBuffer) -> Result<Self, ToolkitError> {
        let m = Self::new_without_buffer();
        m.attach(Some(buffer))?;
        Ok(m)
    }
    pub fn new_without_buffer() -> Self {
        Self {
            inner: Rc::new(Inner {
                state: RefCell::new(EditableSnapshot { editable: true, ..Default::default() }),
                buffer: RefCell::new(None), observers: Cell::new(None), class: RefCell::new(None),
                insert_request: HandledSignal::new(), delete_request: HandledSignal::new(),
                buffer_replaced: Signal::new(), change: Signal::new(), text_changed: Signal::new(),
                max_length_changed: Signal::new(), canonical_notify: Signal::new(), buffer_edited: Signal::new(),
                text_change_freezes: Cell::new(0), text_change_pending: Cell::new(false),
                canonical_delivery: Cell::new(false), editable_property_delivery: Cell::new(false),
                changed_retired: Cell::new(false), retired: Cell::new(false),
                owner: EditableOwnerId(OwnerId::new()), revision: Cell::new(EditableRevision::INITIAL),
                attachment_generation: Cell::new(0),
            }),
        }
    }

    pub fn identity(&self) -> EditableIdentity { EditableIdentity { owner: self.inner.owner, revision: self.inner.revision.get() } }
    pub fn downgrade(&self) -> WeakEditableModel { crate::handle::RcHandle::downgrade(self) }
    fn ensure_owner_live(&self) -> Result<(), ToolkitError> { if self.inner.retired.get() { Err(destroyed_err()) } else { Ok(()) } }
    fn revision_headroom(&self) -> Result<(), ToolkitError> {
        self.inner.revision.get().checked_next().map(|_| ())
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Io, "editable: revision exhausted"))
    }
    fn advance_revision(&self, before: &EditableSnapshot) {
        if *self.inner.state.borrow() != *before {
            if let Some(n) = self.inner.revision.get().checked_next() { self.inner.revision.set(n); }
        }
    }

    fn attach(&self, buffer: Option<&EditableBuffer>) -> Result<(), ToolkitError> {
        if let Some(b) = buffer { b.admit_attachment(&self.inner)?; }
        let prev = self.peek_buffer();
        if let (Some(old), Some(ids)) = (prev.as_ref(), self.inner.observers.take()) { disconnect_observers(old, ids); }
        if let Some(old) = prev.filter(|o| Some(o) != buffer) { old.release_attachment(&self.inner); }
        self.inner.attachment_generation.set(self.inner.attachment_generation.get().wrapping_add(1));
        self.inner.observers.set(buffer.map(|b| self.observe(b)));
        *self.inner.buffer.borrow_mut() = buffer.cloned();
        let mir = self.mirrored(buffer);
        *self.inner.state.borrow_mut() = mir;
        Ok(())
    }

    fn mirrored(&self, buf: Option<&EditableBuffer>) -> EditableSnapshot {
        let mut s = self.snapshot();
        s.text = buf.map_or_else(String::new, EditableBuffer::text);
        s.character_count = buf.map_or(0, EditableBuffer::length);
        s.max_length = buf.map_or(0, EditableBuffer::get_max_length);
        s.cursor = s.cursor.min(s.character_count);
        s.selection_anchor = s.selection_anchor.min(s.character_count);
        s
    }

    fn observe(&self, b: &EditableBuffer) -> [HandlerId; 3] {
        let w1 = self.downgrade();
        let i = b.inner.inserted.connect(move |e| {
            if let Some(m) = w1.upgrade() { m.follow_interval(EditableChangeKind::Inserted { position: e.position, characters: e.characters }, e.position, 0, e.characters); }
        });
        let w2 = self.downgrade();
        let d = b.inner.deleted.connect(move |e| {
            if let Some(m) = w2.upgrade() {
                m.follow_interval(EditableChangeKind::Deleted(TextSelection { start: e.position, end: e.position.saturating_add(e.characters) }), e.position, e.characters, 0);
            }
        });
        let w3 = self.downgrade();
        let p = b.inner.property_notify.connect(move |p| { if let Some(m) = w3.upgrade() { m.follow_property(*p); } });
        [i, d, p]
    }

    fn mirror_buffer(&self) {
        if let Some(b) = self.peek_buffer() {
            let mut s = self.inner.state.borrow_mut();
            s.text = b.text(); s.character_count = b.length(); s.max_length = b.get_max_length();
        }
    }

    fn follow_interval(&self, kind: EditableChangeKind, start: usize, deleted: usize, inserted: usize) {
        if self.revision_headroom().is_err() { return; }
        let before = self.snapshot();
        self.mirror_buffer();
        {
            let s = &mut *self.inner.state.borrow_mut();
            for ep in [&mut s.cursor, &mut s.selection_anchor] {
                *ep = shifted_after_delete(*ep, start, start.saturating_add(deleted));
                if *ep > start { *ep = ep.saturating_add(inserted); }
            }
        }
        self.advance_revision(&before);
        let ev = EditableChange { kind, before, after: self.snapshot() };
        let _c = FlagScope::enter(&self.inner.canonical_delivery, true);
        if ev.before != ev.after { self.inner.change.emit(&ev); }
        self.inner.buffer_edited.emit(&());
    }

    fn follow_property(&self, prop: EditableBufferProperty) {
        if self.revision_headroom().is_err() { return; }
        let before = self.snapshot();
        self.mirror_buffer();
        self.advance_revision(&before);
        let kind = if prop == EditableBufferProperty::MaxLength { EditableChangeKind::MaximumLengthChanged } else { EditableChangeKind::BufferTextNotified };
        let ev = EditableChange { kind, before, after: self.snapshot() };
        let _c = FlagScope::enter(&self.inner.canonical_delivery, true);
        match prop {
            EditableBufferProperty::Text => self.emit_text_changed(&ev.after),
            EditableBufferProperty::MaxLength => self.inner.max_length_changed.emit(&ev),
            EditableBufferProperty::Length => {}
        }
        self.inner.canonical_notify.emit(&prop);
        if ev.before != ev.after { self.inner.change.emit(&ev); }
    }

    fn publish_local(&self, ev: &EditableChange) {
        let _c = FlagScope::enter(&self.inner.canonical_delivery, false);
        if ev.before != ev.after { self.inner.change.emit(ev); }
        if ev.before.text != ev.after.text { self.emit_text_changed(&ev.after); }
        if ev.before.max_length != ev.after.max_length { self.inner.max_length_changed.emit(ev); }
    }

    pub(crate) fn freeze_text_changed(&self) -> EditableTextChangeBatch {
        self.inner.text_change_freezes.set(self.inner.text_change_freezes.get() + 1);
        EditableTextChangeBatch(self.clone())
    }
    fn thaw_text_changed(&self) {
        let d = self.inner.text_change_freezes.get() - 1;
        self.inner.text_change_freezes.set(d);
        if d == 0 && self.inner.text_change_pending.get() {
            self.dispatch_text_changed(&self.snapshot());
            self.inner.text_change_pending.set(false);
        }
    }
    fn emit_text_changed(&self, snap: &EditableSnapshot) {
        if self.inner.text_change_freezes.get() != 0 { self.inner.text_change_pending.set(true); }
        else { self.dispatch_text_changed(snap); }
    }
    fn dispatch_text_changed(&self, snap: &EditableSnapshot) {
        let sig = &self.inner.text_changed;
        let (ord, aft) = (sig.phase_ids(false), sig.phase_ids(true));
        sig.emit_in(snap, &ord, |_, ()| false, || false);
        if !self.inner.changed_retired.get() { self.class().changed(self); }
        sig.emit_in(snap, &aft, |_, ()| false, || false);
    }

    pub(crate) fn canonical_buffer_delivery(&self) -> bool { self.inner.canonical_delivery.get() }
    pub(crate) fn connect_buffer_edited(&self, cb: impl Fn() + 'static) -> HandlerId { self.inner.buffer_edited.connect(move |()| cb()) }
    pub fn set_class(&self, cls: Option<Rc<dyn EditableClass>>) { drop(self.inner.class.replace(cls)); }
    pub fn class(&self) -> Rc<dyn EditableClass> { self.inner.class.borrow().clone().unwrap_or_else(|| Rc::new(DefaultEditableClass)) }
    pub fn snapshot(&self) -> EditableSnapshot { self.inner.state.borrow().clone() }
    pub fn text(&self) -> String { self.peek_buffer().map_or_else(|| self.inner.state.borrow().text.clone(), |b| b.text()) }
    pub fn length(&self) -> usize { self.peek_buffer().map_or_else(|| self.inner.state.borrow().character_count, |b| b.length()) }
    pub fn get_position(&self) -> usize { self.inner.state.borrow().cursor }
    pub fn selection_bounds(&self) -> TextSelection { self.inner.state.borrow().selection_bounds() }
    pub fn get_editable(&self) -> bool { self.inner.state.borrow().editable }
    pub fn get_max_length(&self) -> usize { self.peek_buffer().map_or(0, |b| b.get_max_length()) }
    pub fn peek_buffer(&self) -> Option<EditableBuffer> { self.inner.buffer.borrow().clone() }

    pub fn get_selection_bounds(&self) -> EditableSelectionBounds {
        let s = self.inner.state.borrow();
        let b = s.selection_bounds();
        EditableSelectionBounds { selected: !b.is_empty(), bounds: b, cursor: s.cursor, anchor: s.selection_anchor }
    }

    pub(crate) fn retire_signal_handlers(&self) {
        self.inner.changed_retired.set(true);
        self.inner.insert_request.disconnect_all();
        self.inner.delete_request.disconnect_all();
        self.inner.text_changed.disconnect_all();
    }
    pub(crate) fn retire_owner(&self) {
        self.inner.retired.set(true);
        self.inner.change.disconnect_all();
        self.inner.max_length_changed.disconnect_all();
        self.inner.buffer_replaced.disconnect_all();
        self.inner.canonical_notify.disconnect_all();
        self.inner.buffer_edited.disconnect_all();
    }

    pub fn get_chars(&self, start: usize, end: Option<usize>) -> Result<String, ToolkitError> {
        let text = self.buffer()?.text();
        let len = text.chars().count();
        let (s, e) = (start.min(len), end.unwrap_or(len).min(len));
        if s > e { return Err(inv_range()); }
        Ok(text[byte_index(&text, s)..byte_index(&text, e)].to_owned())
    }

    pub fn insert_text(&self, pos: usize, text: &str) -> Result<usize, ToolkitError> {
        self.ensure_owner_live()?;
        validate_text(text)?;
        self.revision_headroom()?;
        let req = EditableInsertRequest { text: text.to_owned(), position: Cell::new(pos) };
        let sig = &self.inner.insert_request;
        if sig.emit_phase_handled(&req, false) { return Ok(req.position.get()); }
        let end = self.class().insert_text(self, req.position.get(), text)?;
        req.position.set(end);
        sig.emit_phase_handled(&req, true);
        Ok(req.position.get())
    }

    pub fn delete_text(&self, start: usize, end: Option<usize>) -> Result<(), ToolkitError> {
        self.ensure_owner_live()?;
        self.revision_headroom()?;
        let req = EditableDeleteRequest { start, end };
        let sig = &self.inner.delete_request;
        if sig.emit_phase_handled(&req, false) { return Ok(()); }
        self.class().delete_text(self, start, end)?;
        sig.emit_phase_handled(&req, true);
        Ok(())
    }

    pub(crate) fn insert_text_default(&self, pos: usize, text: &str) -> Result<usize, ToolkitError> {
        self.ensure_owner_live()?;
        let b = self.buffer()?;
        Ok(pos.saturating_add(b.insert_text(pos.min(b.length()), text)?))
    }

    pub(crate) fn delete_text_default(&self, start: usize, end: Option<usize>) -> Result<(), ToolkitError> {
        self.ensure_owner_live()?;
        self.buffer()?.delete_text(start, end.filter(|e| *e >= start)).map(drop)
    }

    pub fn delete_selection(&self) -> Result<(), ToolkitError> {
        self.ensure_owner_live()?;
        let sel = self.get_selection_bounds();
        if !sel.selected { return Ok(()); }
        self.delete_text(sel.bounds.start, Some(sel.bounds.end))
    }

    pub fn set_position(&self, pos: Option<usize>) { if self.ensure_owner_live().is_ok() { self.class().set_position(self, pos); } }
    pub fn select_region(&self, s: usize, e: Option<usize>) { if self.ensure_owner_live().is_ok() { self.class().set_selection_bounds(self, s, e); } }
    pub fn select_region_signed(&self, s: i32, e: i32) { if self.ensure_owner_live().is_ok() { self.class().set_selection_bounds_signed(self, s, e); } }
    pub(crate) fn set_position_default(&self, pos: Option<usize>) {
        if self.ensure_owner_live().is_err() { return; }
        let len = self.buffer().map_or(0, |b| b.length());
        let p = pos.unwrap_or(len).min(len);
        let _ = self.assign_endpoint_positions(p, p);
    }
    pub(crate) fn select_region_default(&self, start: usize, end: Option<usize>) {
        if self.ensure_owner_live().is_err() { return; }
        let len = self.buffer().map_or(0, |b| b.length());
        let _ = self.assign_endpoint_positions(end.unwrap_or(len).min(len), start.min(len));
    }
    pub(crate) fn select_region_signed_default(&self, s: i32, e: i32) { DefaultEditableClass.set_selection_bounds_signed(self, s, e); }

    pub(crate) fn assign_endpoint_positions(&self, cursor: usize, anchor: usize) -> Result<(), ToolkitError> {
        self.ensure_owner_live()?;
        if cursor > MAX_EDITABLE_CHARACTERS || anchor > MAX_EDITABLE_CHARACTERS {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidGeometry, "editable: invalid position"));
        }
        let before = self.snapshot();
        if before.cursor != cursor || before.selection_anchor != anchor { self.revision_headroom()?; }
        { let mut s = self.inner.state.borrow_mut(); s.cursor = cursor; s.selection_anchor = anchor; }
        self.advance_revision(&before);
        self.publish_local(&EditableChange { kind: EditableChangeKind::SelectionChanged, before, after: self.snapshot() });
        Ok(())
    }

    pub fn set_editable(&self, editable: bool) { if self.ensure_owner_live().is_ok() { self.class().set_editable(self, editable); } }
    pub(crate) fn set_editable_default(&self, editable: bool) {
        if self.ensure_owner_live().is_ok() { if let Ok(ev) = self.commit_editable(editable) { self.publish_editable(&ev, false); } }
    }
    pub(crate) fn commit_editable(&self, editable: bool) -> Result<EditableChange, ToolkitError> {
        self.ensure_owner_live()?;
        let before = self.snapshot();
        if before.editable != editable { self.revision_headroom()?; }
        self.inner.state.borrow_mut().editable = editable;
        self.advance_revision(&before);
        Ok(EditableChange { kind: EditableChangeKind::EditableChanged, before, after: self.snapshot() })
    }
    pub(crate) fn editable_property_delivery(&self) -> bool { self.inner.editable_property_delivery.get() }
    pub(crate) fn publish_editable(&self, ev: &EditableChange, owner_prop: bool) {
        let _o = FlagScope::enter(&self.inner.editable_property_delivery, owner_prop);
        self.publish_local(ev);
    }

    pub fn set_max_length(&self, max_length: usize) -> Result<(), ToolkitError> {
        self.ensure_owner_live()?;
        if max_length > MAX_EDITABLE_CHARACTERS {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "editable: maximum length too large"));
        }
        self.revision_headroom()?;
        let buf = self.buffer()?;
        let generation = self.inner.attachment_generation.get();
        if max_length == buf.get_max_length() { return Ok(()); }
        if max_length != 0 && buf.length() > max_length { buf.delete_text(max_length, None)?; }
        self.ensure_owner_live()?;
        if self.peek_buffer().as_ref() != Some(&buf) || self.inner.attachment_generation.get() != generation {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "editable: attachment changed"));
        }
        self.revision_headroom()?;
        buf.assign_max_length(max_length);
        Ok(())
    }

    pub fn set_text(&self, text: &str) -> Result<(), ToolkitError> {
        self.ensure_owner_live()?;
        validate_text(text)?;
        self.revision_headroom()?;
        let buf = self.buffer()?;
        let _b = self.freeze_text_changed();
        buf.set_text(text)
    }

    pub fn insert_at_cursor(&self, text: &str) -> Result<(), ToolkitError> {
        self.ensure_owner_live()?;
        validate_text(text)?;
        if !self.get_editable() { return Err(read_only()); }
        self.revision_headroom()?;
        let buf = self.buffer()?;
        let pos = self.get_position().min(buf.length());
        let _b = self.freeze_text_changed();
        let end = pos + buf.insert_text(pos, text)?;
        self.assign_endpoint_positions(end, end)
    }

    pub fn replace_selection(&self, text: &str) -> Result<(), ToolkitError> {
        self.ensure_owner_live()?;
        validate_text(text)?;
        if !self.get_editable() { return Err(read_only()); }
        let buf = self.buffer()?;
        let sel = self.selection_bounds();
        let _b = self.freeze_text_changed();
        if sel.end > sel.start { self.delete_text(sel.start, Some(sel.end))?; }
        let end = self.insert_text(sel.start.min(buf.length()), text)?;
        self.assign_endpoint_positions(end, end)
    }

    pub fn delete_backward(&self) -> Result<(), ToolkitError> { self.delete_user_relative(true) }
    pub fn delete_forward(&self) -> Result<(), ToolkitError> { self.delete_user_relative(false) }

    fn delete_user_relative(&self, back: bool) -> Result<(), ToolkitError> {
        self.ensure_owner_live()?;
        if !self.get_editable() { return Err(read_only()); }
        let buf = self.buffer()?;
        let TextSelection { mut start, mut end } = self.selection_bounds();
        if start == end {
            if back { start = start.saturating_sub(1); } else { end = (end + 1).min(buf.length()); }
        }
        let _b = self.freeze_text_changed();
        if end > start { self.delete_text(start, Some(end))?; }
        self.assign_endpoint_positions(start, start)
    }

    pub fn buffer(&self) -> Result<EditableBuffer, ToolkitError> {
        if let Some(b) = self.peek_buffer() { return Ok(b); }
        let b = EditableBuffer::new("")?;
        self.set_buffer_optional(Some(&b))?;
        Ok(self.peek_buffer().unwrap_or(b))
    }

    pub fn set_buffer_optional(&self, buffer: Option<&EditableBuffer>) -> Result<(), ToolkitError> {
        self.ensure_owner_live()?;
        if self.replace_buffer_checked(buffer)?.is_some() {
            self.buffer()?;
            self.set_position(Some(0));
        }
        Ok(())
    }

    pub fn replace_buffer(&self, buffer: Option<&EditableBuffer>) -> Option<EditableBuffer> {
        self.replace_buffer_checked(buffer).unwrap_or(None)
    }

    pub fn replace_buffer_checked(&self, buffer: Option<&EditableBuffer>) -> Result<Option<EditableBuffer>, ToolkitError> {
        self.ensure_owner_live()?;
        let previous = self.peek_buffer();
        let before = self.snapshot();
        if self.mirrored(buffer) != before { self.revision_headroom()?; }
        self.attach(buffer)?;
        self.advance_revision(&before);
        self.publish_local(&EditableChange { kind: EditableChangeKind::BufferReplaced, before, after: self.snapshot() });
        self.inner.buffer_replaced.emit(&EditableBufferReplacementChange { previous: previous.clone(), current: buffer.cloned() });
        Ok(previous)
    }

    crate::signal_methods! {
        pub(crate) connect connect_buffer_notify(&EditableBufferProperty) => [inner.canonical_notify];
        pub connect_ret connect_insert_text(&EditableInsertRequest, bool) => [inner.insert_request];
        pub connect_after_ret connect_insert_text_after(&EditableInsertRequest, bool) => [inner.insert_request];
        pub disconnect disconnect_insert_text => [inner.insert_request];
        pub connect_ret connect_delete_text(&EditableDeleteRequest, bool) => [inner.delete_request];
        pub connect_after_ret connect_delete_text_after(&EditableDeleteRequest, bool) => [inner.delete_request];
        pub disconnect disconnect_delete_text => [inner.delete_request];
        pub(crate) connect connect_buffer_replaced(&EditableBufferReplacementChange) => [inner.buffer_replaced];
        pub disconnect disconnect_buffer_replaced => [inner.buffer_replaced];
        pub(crate) connect connect_change(&EditableChange) => [inner.change];
        pub disconnect disconnect_change => [inner.change];
        pub(crate) connect connect_max_length_changed(&EditableChange) => [inner.max_length_changed];
        pub disconnect disconnect_max_length_changed => [inner.max_length_changed];
        pub connect connect_text_changed(&EditableSnapshot) => [inner.text_changed];
        pub disconnect disconnect_text_changed => [inner.text_changed];
    }
}

pub trait EditableClipboard {
    fn clipboard_entry(&self) -> Entry;
    fn copy_clipboard(&self) -> Result<(), ToolkitError> { self.clipboard_entry().copy_clipboard() }
    fn cut_clipboard(&self) -> Result<(), ToolkitError> { self.clipboard_entry().cut_clipboard() }
    fn paste_clipboard(&self) -> Result<(), ToolkitError> { self.clipboard_entry().paste_clipboard() }
}
impl EditableClipboard for Entry { fn clipboard_entry(&self) -> Entry { self.clone() } }
