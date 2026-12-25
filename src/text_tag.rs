//! Module: hex_toolkit::text_tag
//! Purpose: Own text-tag properties, table admissions and priorities.
//! Architecture: Immutable snapshots and owner-scoped admissions separate tag values
//! from table membership. Buffer synchronization precedes public table notifications.

use crate::color::ProfiledColor;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::identity::OwnerId;
use crate::signal::Signal;
use crate::text_attributes::{TextTagStyle, TextTagValue};
use std::cell::RefCell;
use std::rc::{Rc, Weak};

/// Maximum explicit logical font size, in points.
pub const MAX_TEXT_TAG_FONT_SIZE: f64 = 4096.0;
/// Minimum explicit font weight.
pub const MIN_TEXT_TAG_FONT_WEIGHT: u16 = 1;
/// Maximum explicit font weight.
pub const MAX_TEXT_TAG_FONT_WEIGHT: u16 = 1000;

const TEXT_TAG_PROPERTY_NAMES: &[&str] = &[
    "name", "background", "background-gdk", "background-rgba", "background-full-height",
    "foreground", "foreground-gdk", "foreground-rgba", "direction", "editable", "font",
    "font-desc", "family", "style", "variant", "weight", "stretch", "size", "scale",
    "size-points", "justification", "language", "left-margin", "right-margin", "indent", "rise",
    "pixels-above-lines", "pixels-below-lines", "pixels-inside-wrap", "strikethrough", "underline",
    "underline-rgba", "strikethrough-rgba", "wrap-mode", "tabs", "invisible",
    "paragraph-background", "paragraph-background-gdk", "paragraph-background-rgba", "fallback",
    "letter-spacing", "font-features", "accumulative-margin", "background-set",
    "background-full-height-set", "foreground-set", "editable-set", "family-set", "style-set",
    "variant-set", "weight-set", "stretch-set", "size-set", "scale-set", "justification-set",
    "language-set", "left-margin-set", "indent-set", "rise-set", "pixels-above-lines-set",
    "pixels-below-lines-set", "pixels-inside-wrap-set", "strikethrough-set", "right-margin-set",
    "underline-set", "underline-rgba-set", "strikethrough-rgba-set", "wrap-mode-set", "tabs-set",
    "invisible-set", "paragraph-background-set", "fallback-set", "letter-spacing-set",
    "font-features-set",
];

fn tag_err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Text, kind, msg)
}

fn canonical_tag_property(name: &str) -> Result<&'static str, ToolkitError> {
    let canonical = name.replace('_', "-");
    TEXT_TAG_PROPERTY_NAMES
        .iter()
        .copied()
        .find(|p| *p == canonical)
        .ok_or_else(|| ToolkitError::message(ErrorDomain::Text, ErrorKind::NotFound, format!("text attribute: unknown property: {canonical:?}")))
}

/// None means unset, distinct from explicit false/zero; higher-priority tags replace only
/// properties they set.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextTagProperties {
    pub editable: Option<bool>,
    pub invisible: Option<bool>,
    pub foreground: Option<ProfiledColor>,
    pub background: Option<ProfiledColor>,
    /// Positive finite logical font size in points.
    pub font_size_points: Option<f64>,
    /// Explicit font weight, from 1 through 1000.
    pub font_weight: Option<u16>,
    pub underline: Option<bool>,
    pub strikethrough: Option<bool>,
}

impl TextTagProperties {
    fn validate(self) -> Result<(), ToolkitError> {
        if self.font_size_points.is_some_and(|s| !s.is_finite() || s <= 0.0 || s > MAX_TEXT_TAG_FONT_SIZE)
            || self.font_weight.is_some_and(|w| !(MIN_TEXT_TAG_FONT_WEIGHT..=MAX_TEXT_TAG_FONT_WEIGHT).contains(&w))
        {
            return Err(tag_err(ErrorKind::InvalidProperty, "text tag: invalid property"));
        }
        Ok(())
    }

    /// Overlay only explicitly set properties, for ascending-priority resolution.
    pub fn overlay(&mut self, higher: Self) {
        macro_rules! copy_set { ($($f:ident),*) => { $(if higher.$f.is_some() { self.$f = higher.$f; })* }; }
        copy_set!(editable, invisible, foreground, background, font_size_points, font_weight, underline, strikethrough);
    }

    fn size_changed(self, next: Self) -> bool {
        self.invisible != next.invisible || self.font_size_points != next.font_size_points || self.font_weight != next.font_weight
    }
}

/// Permanent identity of a reusable tag value.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct TextTagId(OwnerId);

/// Nonreused table admission. Removing and re-adding the same tag issues a new handle.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct TextTagHandle {
    owner: OwnerId,
    generation: u64,
}

/// Immutable tag value, independent of later table membership or property changes.
#[derive(Clone, Debug, PartialEq)]
pub struct TextTagSnapshot {
    pub id: TextTagId,
    pub name: Option<Rc<str>>,
    pub revision: u64,
    pub properties: TextTagProperties,
    pub style: Rc<TextTagStyle>,
    retained_properties: TextTagProperties,
}

/// One table entry. Priorities are consecutive, with highest precedence last.
#[derive(Clone, Debug, PartialEq)]
pub struct TextTagEntry {
    pub handle: TextTagHandle,
    pub tag: Rc<TextTagSnapshot>,
    pub priority: usize,
}

/// Immutable membership and property image shared with buffer snapshots.
#[derive(Debug)]
pub struct TextTagTableSnapshot {
    owner: OwnerId,
    revision: u64,
    entries: Vec<TextTagEntry>,
    admissions: Vec<(TextTagHandle, usize)>,
}

impl TextTagTableSnapshot {
    pub fn revision(&self) -> u64 { self.revision }
    pub fn entries(&self) -> &[TextTagEntry] { &self.entries }
    pub fn len(&self) -> usize { self.entries.len() }
    pub fn is_empty(&self) -> bool { self.entries.is_empty() }

    /// Exact admission in this image; foreign or absent handles are rejected.
    pub fn entry(&self, handle: TextTagHandle) -> Result<&TextTagEntry, ToolkitError> {
        if handle.owner != self.owner {
            return Err(tag_err(ErrorKind::ForeignChild, "text tag: foreign handle"));
        }
        let idx = self.admissions
            .binary_search_by_key(&handle, |(a, _)| *a)
            .map_err(|_| tag_err(ErrorKind::Stale, "text tag: stale handle"))?;
        Ok(&self.entries[self.admissions[idx].1])
    }

    /// Named admission, absent for anonymous tags.
    pub fn lookup(&self, name: &str) -> Option<TextTagHandle> {
        self.entries.iter().find(|e| e.tag.name.as_deref() == Some(name)).map(|e| e.handle)
    }

    pub fn same_table(&self, other: &Self) -> bool { self.owner == other.owner }
}

/// Committed table operation. Buffer purges precede removal; buffer sync precedes public notification.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TextTagTableChangeKind {
    Added(TextTagHandle),
    Removed(TextTagHandle),
    PriorityChanged(TextTagHandle),
    PropertiesChanged { handle: TextTagHandle, size_changed: bool },
}

/// Committed table event. Callbacks may install newer live state.
#[derive(Clone, Debug)]
pub struct TextTagTableChange {
    pub kind: TextTagTableChangeKind,
    pub before: Rc<TextTagTableSnapshot>,
    pub after: Rc<TextTagTableSnapshot>,
}

#[derive(Clone, Debug)]
pub struct TextTagPropertyAssignment {
    pub name: String,
    pub value: TextTagValue,
}

struct TagState {
    image: Rc<TextTagSnapshot>,
    admission: Option<(Weak<TableInner>, TextTagHandle)>,
    detached_priority: usize,
}

#[doc(hidden)]
pub struct TagInner {
    state: RefCell<TagState>,
}

/// Strong reusable tag value. One live table may retain it; capture weakly in callbacks.
#[derive(Clone)]
pub struct TextTag {
    inner: Rc<TagInner>,
}

impl std::fmt::Debug for TextTag {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_tuple("TextTag").field(&self.id()).finish()
    }
}

crate::impl_rc_handle!(TextTag => TagInner, inner);
pub type WeakTextTag = crate::handle::WeakHandle<TextTag>;

impl TextTag {
    pub fn new(name: Option<&str>) -> Result<Self, ToolkitError> {
        let mut style = TextTagStyle::default();
        style.values = crate::text_attributes::TextAttributes::new().values();
        Ok(Self::with_initial_style(name, Rc::new(style)))
    }

    pub fn new_with_defaults(
        name: Option<&str>,
        defaults: &crate::text_boundaries::TextWordDefaults,
    ) -> Result<Self, ToolkitError> {
        let attributes = crate::text_attributes::TextAttributes::new_with_defaults(defaults)
            .map_err(|err| ToolkitError::message(ErrorDomain::Text, ErrorKind::Io, format!("text tag: language initialization: {err:?}")))?;
        let mut style = TextTagStyle::default();
        style.values = attributes.values();
        Ok(Self::with_initial_style(name, Rc::new(style)))
    }

    pub(crate) fn new_from_style(style: Rc<TextTagStyle>) -> Result<Self, ToolkitError> {
        Ok(Self::with_initial_style(None, style))
    }

    pub fn new_with_language(name: Option<&str>, language: &str) -> Result<Self, ToolkitError> {
        let language = crate::text_attributes::canonical_language(language)
            .map_err(|_| tag_err(ErrorKind::InvalidProperty, "text tag: invalid property"))?;
        let mut style = TextTagStyle::default();
        style.values.language = Some(language);
        Ok(Self::with_initial_style(name, Rc::new(style)))
    }

    fn with_initial_style(name: Option<&str>, style: Rc<TextTagStyle>) -> Self {
        let properties = style.legacy();
        let image = Rc::new(TextTagSnapshot {
            id: TextTagId(OwnerId::new()),
            name: name.map(Rc::from),
            revision: 0,
            properties,
            retained_properties: properties,
            style,
        });
        Self {
            inner: Rc::new(TagInner {
                state: RefCell::new(TagState { image, admission: None, detached_priority: 0 }),
            }),
        }
    }

    pub fn downgrade(&self) -> WeakTextTag { crate::handle::RcHandle::downgrade(self) }
    pub fn snapshot(&self) -> Rc<TextTagSnapshot> { self.inner.state.borrow().image.clone() }
    pub fn id(&self) -> TextTagId { self.snapshot().id }
    pub fn name(&self) -> Option<Rc<str>> { self.snapshot().name.clone() }

    fn membership(&self) -> Option<(TextTagTable, TextTagHandle)> {
        let (table, handle) = self.inner.state.borrow().admission.clone()?;
        Some((TextTagTable { inner: table.upgrade()? }, handle))
    }

    /// Current admission, absent when its table was removed/dropped.
    pub fn admission(&self) -> Option<TextTagHandle> { self.membership().map(|(_, h)| h) }

    /// Live table priority, or the last priority held before leaving a table.
    pub fn get_priority(&self) -> usize {
        self.membership()
            .and_then(|(t, h)| Some(t.snapshot().entry(h).ok()?.priority))
            .unwrap_or_else(|| self.inner.state.borrow().detached_priority)
    }

    /// Reorder this tag's live table priority, shifting intervening tags.
    pub fn set_priority(&self, priority: usize) -> Result<(), ToolkitError> {
        let (table, handle) = self.membership()
            .ok_or_else(|| tag_err(ErrorKind::InvalidArgument, "text tag: not attached"))?;
        table.set_priority(handle, priority)
    }

    /// Replace explicit properties atomically.
    pub fn set_properties(&self, properties: TextTagProperties) -> Result<(), ToolkitError> {
        self.set_properties_forced(properties, None)
    }

    fn set_properties_forced(
        &self,
        properties: TextTagProperties,
        force: Option<TextTagBooleanProperty>,
    ) -> Result<(), ToolkitError> {
        let before = self.snapshot();
        let mut style = (*before.style).clone();
        style.apply_legacy_changed(before.properties, properties);
        if !self.set_state(properties, Rc::new(style), None)? {
            if let Some(prop) = force {
                self.changed(prop == TextTagBooleanProperty::Invisible);
            }
        }
        Ok(())
    }

    fn set_state(
        &self,
        properties: TextTagProperties,
        style: Rc<TextTagStyle>,
        size_override: Option<bool>,
    ) -> Result<bool, ToolkitError> {
        properties.validate()?;
        let before = self.snapshot();
        if before.properties == properties && before.style == style {
            return Ok(false);
        }
        let mut retained_properties = before.retained_properties;
        retained_properties.overlay(properties);
        let after = Rc::new(TextTagSnapshot {
            properties,
            style,
            retained_properties,
            revision: before.revision + 1,
            ..(*before).clone()
        });
        let size_changed = size_override.unwrap_or_else(|| before.properties.size_changed(properties));
        if let Some((table, handle)) = self.membership() {
            let change = table.replace_properties(handle, after, size_changed);
            table.notify(change);
        } else {
            drop(std::mem::replace(&mut self.inner.state.borrow_mut().image, after));
        }
        Ok(true)
    }

    /// Notify the live table of changed appearance/layout without a property edit.
    pub fn changed(&self, size_changed: bool) {
        let Some((table, handle)) = self.membership() else { return };
        let (before, entries, tags) = table.staged();
        let after = TextTagTable::image(&before, entries);
        table.publish(before, after, tags, TextTagTableChangeKind::PropertiesChanged { handle, size_changed });
    }

    pub fn boolean_property(&self, property: TextTagBooleanProperty) -> TextTagBooleanValue {
        self.snapshot().boolean_property(property)
    }

    pub fn set_boolean_property(&self, property: TextTagBooleanProperty, value: bool) -> Result<(), ToolkitError> {
        let mut properties = self.snapshot().properties;
        property.assign(&mut properties, Some(value));
        self.set_properties_forced(properties, Some(property))
    }

    pub fn set_boolean_property_set(&self, property: TextTagBooleanProperty, enabled: bool) -> Result<(), ToolkitError> {
        let image = self.snapshot();
        let mut properties = image.properties;
        property.assign(&mut properties, enabled.then_some(image.boolean_property(property).value));
        self.set_properties_forced(properties, Some(property))
    }

    pub fn get_property(&self, name: &str) -> Result<TextTagValue, ToolkitError> {
        let name = canonical_tag_property(name)?;
        if name == "name" {
            return Ok(TextTagValue::Text(self.name().as_deref().map(str::to_owned)));
        }
        self.snapshot().style.get_property(name)
    }

    pub fn set_property(&self, name: &str, value: TextTagValue) -> Result<(), ToolkitError> {
        self.set_property_inner(canonical_tag_property(name)?, value)
    }

    pub fn set_property_values(&self, values: &[TextTagPropertyAssignment]) -> Result<(), ToolkitError> {
        values.iter().try_for_each(|a| self.set_property_inner(canonical_tag_property(&a.name)?, a.value.clone()))
    }

    fn set_property_inner(&self, name: &str, value: TextTagValue) -> Result<(), ToolkitError> {
        if name == "name" {
            return Err(tag_err(ErrorKind::PermissionDenied, "text attribute: read only property"));
        }
        for property in TEXT_TAG_BOOLEAN_PROPERTIES {
            let value_aspect = name == property.name(TextTagPropertyAspect::Value);
            if value_aspect || name == property.name(TextTagPropertyAspect::Set) {
                let TextTagValue::Bool(v) = value else {
                    return Err(tag_err(ErrorKind::InvalidArgument, "text attribute: invalid value"));
                };
                return if value_aspect { self.set_boolean_property(property, v) } else { self.set_boolean_property_set(property, v) };
            }
        }
        let mut style = (*self.snapshot().style).clone();
        style.set_property(name, value)?;
        let size_changed = tag_property_affects_size(name);
        if !self.set_state(style.legacy(), Rc::new(style), Some(size_changed))? {
            self.changed(size_changed);
        }
        Ok(())
    }
}

struct TableState {
    image: Rc<TextTagTableSnapshot>,
    tags: Vec<TextTag>,
    next: u64,
}

type TextTagBufferPurge = Rc<dyn Fn(TextTagHandle)>;

#[doc(hidden)]
pub struct TableInner {
    buffers: RefCell<Vec<(OwnerId, TextTagBufferPurge)>>,
    state: RefCell<TableState>,
    synchronize: Signal<TextTagTableChange>,
    notifications: Signal<TextTagTableChange>,
}

/// Strong table ownership; tags are retained until removal/table drop.
#[derive(Clone)]
pub struct TextTagTable {
    inner: Rc<TableInner>,
}

crate::impl_rc_handle!(TextTagTable => TableInner, inner);
pub type WeakTextTagTable = crate::handle::WeakHandle<TextTagTable>;

impl Drop for TableInner {
    fn drop(&mut self) {
        let state = self.state.get_mut();
        for (entry, tag) in state.image.entries.iter().zip(&state.tags) {
            let mut ts = tag.inner.state.borrow_mut();
            ts.detached_priority = entry.priority;
            ts.admission = None;
        }
    }
}

impl Default for TextTagTable {
    fn default() -> Self { Self::new() }
}

impl TextTagTable {
    pub fn new() -> Self {
        Self {
            inner: Rc::new(TableInner {
                state: RefCell::new(TableState {
                    image: Rc::new(TextTagTableSnapshot {
                        owner: OwnerId::new(),
                        revision: 0,
                        entries: Vec::new(),
                        admissions: Vec::new(),
                    }),
                    tags: Vec::new(),
                    next: 1,
                }),
                buffers: RefCell::new(Vec::new()),
                synchronize: Signal::new(),
                notifications: Signal::new(),
            }),
        }
    }

    pub fn downgrade(&self) -> WeakTextTagTable { crate::handle::RcHandle::downgrade(self) }
    pub fn same_table(&self, other: &Self) -> bool { Rc::ptr_eq(&self.inner, &other.inner) }
    pub fn snapshot(&self) -> Rc<TextTagTableSnapshot> { self.inner.state.borrow().image.clone() }
    pub fn lookup(&self, name: &str) -> Option<TextTagHandle> { self.snapshot().lookup(name) }
    pub fn lookup_tag(&self, name: &str) -> Option<TextTag> { self.lookup(name).and_then(|h| self.tag(h).ok()) }
    pub fn len(&self) -> usize { self.inner.state.borrow().tags.len() }
    pub fn is_empty(&self) -> bool { self.len() == 0 }

    /// Recover the strong tag value for a current exact admission.
    pub fn tag(&self, handle: TextTagHandle) -> Result<TextTag, ToolkitError> {
        let state = self.inner.state.borrow();
        let entry = state.image.entry(handle)?;
        Ok(state.tags[entry.priority].clone())
    }

    /// Visits the current members once in priority order; reentrant mutation is permitted.
    pub fn foreach(&self, mut visitor: impl FnMut(&TextTag)) {
        for tag in &self.inner.state.borrow().tags.clone() {
            visitor(tag);
        }
    }

    pub fn create_admitted(&self, name: Option<&str>, properties: TextTagProperties) -> Result<TextTag, ToolkitError> {
        properties.validate()?;
        let tag = TextTag::new(name)?;
        self.add(&tag)?;
        let mut overlay = tag.snapshot().properties;
        overlay.overlay(properties);
        tag.set_properties(overlay)?;
        Ok(tag)
    }

    pub fn create_with_values(
        &self,
        name: Option<&str>,
        values: &[TextTagPropertyAssignment],
    ) -> Result<TextTag, ToolkitError> {
        let tag = TextTag::new(name)?;
        self.add(&tag)?;
        tag.set_property_values(values)?;
        Ok(tag)
    }

    fn staged(&self) -> (Rc<TextTagTableSnapshot>, Vec<TextTagEntry>, Vec<TextTag>) {
        let state = self.inner.state.borrow();
        (state.image.clone(), state.image.entries.clone(), state.tags.clone())
    }

    fn image(before: &TextTagTableSnapshot, mut entries: Vec<TextTagEntry>) -> Rc<TextTagTableSnapshot> {
        for (priority, entry) in entries.iter_mut().enumerate() { entry.priority = priority; }
        let mut admissions: Vec<_> = entries.iter().map(|e| (e.handle, e.priority)).collect();
        admissions.sort_unstable_by_key(|(h, _)| *h);
        Rc::new(TextTagTableSnapshot { owner: before.owner, revision: before.revision + 1, entries, admissions })
    }

    fn commit(&self, after: Rc<TextTagTableSnapshot>, tags: Vec<TextTag>) {
        let retired = {
            let mut state = self.inner.state.borrow_mut();
            (std::mem::replace(&mut state.image, after), std::mem::replace(&mut state.tags, tags))
        };
        drop(retired);
    }

    fn publish(
        &self,
        before: Rc<TextTagTableSnapshot>,
        after: Rc<TextTagTableSnapshot>,
        tags: Vec<TextTag>,
        kind: TextTagTableChangeKind,
    ) {
        self.commit(after.clone(), tags);
        self.notify(TextTagTableChange { kind, before, after });
    }

    /// Admit a tag at highest priority; names must be unique and a tag may belong to only one table.
    pub fn add(&self, tag: &TextTag) -> Result<TextTagHandle, ToolkitError> {
        if tag.admission().is_some() {
            return Err(tag_err(ErrorKind::AlreadyAttached, "text tag: already attached"));
        }
        let (before, mut entries, mut tags) = self.staged();
        let image = tag.snapshot();
        if image.name.as_deref().is_some_and(|n| before.lookup(n).is_some()) {
            return Err(tag_err(ErrorKind::AlreadyAttached, "text tag: duplicate name"));
        }
        let handle = {
            let mut state = self.inner.state.borrow_mut();
            let generation = state.next;
            state.next += 1;
            TextTagHandle { owner: before.owner, generation }
        };
        entries.push(TextTagEntry { handle, tag: image, priority: entries.len() });
        tags.push(tag.clone());
        let after = Self::image(&before, entries);
        tag.inner.state.borrow_mut().admission = Some((Rc::downgrade(&self.inner), handle));
        self.publish(before, after, tags, TextTagTableChangeKind::Added(handle));
        Ok(handle)
    }

    /// Buffers purge the tag's ranges while its admission is live, then public removal commits.
    pub fn remove(&self, handle: TextTagHandle) -> Result<(), ToolkitError> {
        let (before, mut entries, mut tags) = self.staged();
        let index = before.entry(handle)?.priority;
        entries.remove(index);
        let removed = tags.remove(index);
        let after = Self::image(&before, entries);
        let purges: Vec<_> = self.inner.buffers.borrow().iter().rev().map(|(_, p)| p.clone()).collect();
        for purge in purges { purge(handle); }
        {
            let mut state = removed.inner.state.borrow_mut();
            state.detached_priority = before.len() - 1;
            state.admission = None;
        }
        self.publish(before, after, tags, TextTagTableChangeKind::Removed(handle));
        Ok(())
    }

    /// Set a unique priority, shifting the intervening entries.
    pub fn set_priority(&self, handle: TextTagHandle, priority: usize) -> Result<(), ToolkitError> {
        let (before, mut entries, mut tags) = self.staged();
        let old = before.entry(handle)?.priority;
        if priority >= entries.len() {
            return Err(tag_err(ErrorKind::Io, "text tag: invalid priority"));
        }
        if old == priority { return Ok(()); }
        let entry = entries.remove(old);
        let tag = tags.remove(old);
        entries.insert(priority, entry);
        tags.insert(priority, tag);
        let after = Self::image(&before, entries);
        self.publish(before, after, tags, TextTagTableChangeKind::PriorityChanged(handle));
        Ok(())
    }

    fn replace_properties(&self, handle: TextTagHandle, image: Rc<TextTagSnapshot>, size_changed: bool) -> TextTagTableChange {
        let (before, mut entries, tags) = self.staged();
        let index = before.entry(handle).expect("live tag membership has a table entry").priority;
        entries[index].tag = image.clone();
        let after = Self::image(&before, entries);
        drop(std::mem::replace(&mut tags[index].inner.state.borrow_mut().image, image));
        self.commit(after.clone(), tags);
        TextTagTableChange { before, after, kind: TextTagTableChangeKind::PropertiesChanged { handle, size_changed } }
    }

    pub(crate) fn register_buffer(&self, purge: impl Fn(TextTagHandle) + 'static) -> OwnerId {
        let id = OwnerId::new();
        self.inner.buffers.borrow_mut().push((id, Rc::new(purge)));
        id
    }

    pub(crate) fn unregister_buffer(&self, id: OwnerId) {
        let retired = {
            let mut peers = self.inner.buffers.borrow_mut();
            peers.iter().position(|(p, _)| *p == id).map(|i| peers.remove(i))
        };
        drop(retired);
    }

    crate::signal_methods! {
        pub connect connect_changed(&TextTagTableChange) => [inner.notifications];
        pub disconnect disconnect => [inner.notifications];
        pub(crate) connect connect_synchronize(&TextTagTableChange) => [inner.synchronize];
        pub(crate) disconnect disconnect_synchronize => [inner.synchronize];
    }

    fn notify(&self, change: TextTagTableChange) {
        self.inner.synchronize.emit(&change);
        self.inner.notifications.emit(&change);
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextTagBooleanProperty { Editable, Invisible, Strikethrough }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextTagPropertyAspect { Value, Set }

impl TextTagBooleanProperty {
    pub const fn name(self, aspect: TextTagPropertyAspect) -> &'static str {
        match (self, aspect) {
            (Self::Editable, TextTagPropertyAspect::Value) => "editable",
            (Self::Editable, TextTagPropertyAspect::Set) => "editable-set",
            (Self::Invisible, TextTagPropertyAspect::Value) => "invisible",
            (Self::Invisible, TextTagPropertyAspect::Set) => "invisible-set",
            (Self::Strikethrough, TextTagPropertyAspect::Value) => "strikethrough",
            (Self::Strikethrough, TextTagPropertyAspect::Set) => "strikethrough-set",
        }
    }

    fn stored(self, p: TextTagProperties) -> Option<bool> {
        match self { Self::Editable => p.editable, Self::Invisible => p.invisible, Self::Strikethrough => p.strikethrough }
    }

    fn assign(self, p: &mut TextTagProperties, v: Option<bool>) {
        match self { Self::Editable => p.editable = v, Self::Invisible => p.invisible = v, Self::Strikethrough => p.strikethrough = v }
    }

    fn value(self, props: TextTagProperties, retained: TextTagProperties) -> TextTagBooleanValue {
        TextTagBooleanValue {
            value: self.stored(retained).unwrap_or(matches!(self, Self::Editable)),
            is_set: self.stored(props).is_some(),
        }
    }
}

const TEXT_TAG_BOOLEAN_PROPERTIES: [TextTagBooleanProperty; 3] = [
    TextTagBooleanProperty::Editable,
    TextTagBooleanProperty::Invisible,
    TextTagBooleanProperty::Strikethrough,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TextTagBooleanValue {
    pub value: bool,
    pub is_set: bool,
}

impl TextTagSnapshot {
    pub fn boolean_property(&self, property: TextTagBooleanProperty) -> TextTagBooleanValue {
        property.value(self.properties, self.retained_properties)
    }
}

fn tag_property_affects_size(name: &str) -> bool {
    crate::text_attributes::FONT_DESCRIPTION_PROPERTIES.iter().any(|(_, n, _)| *n == name)
        || matches!(
            name,
            "font" | "font-desc" | "size-points" | "scale" | "scale-set"
                | "pixels-above-lines" | "pixels-above-lines-set" | "pixels-below-lines" | "pixels-below-lines-set"
                | "pixels-inside-wrap" | "pixels-inside-wrap-set" | "wrap-mode" | "wrap-mode-set"
                | "justification" | "justification-set" | "left-margin" | "left-margin-set"
                | "right-margin" | "right-margin-set" | "indent" | "indent-set" | "rise" | "rise-set"
                | "tabs" | "tabs-set" | "invisible" | "invisible-set" | "language-set" | "accumulative-margin"
        )
}
