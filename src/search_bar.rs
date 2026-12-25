//! Module: hex_toolkit.search_bar
//! Purpose: Own a concrete search toolbar and source-derived reveal/entry policy.

#![deny(unsafe_code)]

use crate::box_layout::BoxOrientation;
use crate::entry::{Entry, WeakEntry};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::GdkRectangle;
use crate::identity::OwnerId;
use crate::revealer::{Revealer, RevealerProperty, RevealerPropertyNotification};
use crate::search_entry::{
    SEARCH_STOP_KEYVAL, SearchEntry, SearchEventForwarder, WeakSearchEntry, forward_search_event,
    realize_search_entry, search_event_excluded,
};
use crate::signal::{HandlerId, Signal};
use crate::size_group::{SizeGroup, SizeGroupMode, SizeGroupRegistry};
use crate::widget::{
    Button, ButtonRelief, WeakWidgetState, WidgetChange, WidgetClass, WidgetDraw, WidgetError,
    WidgetEventKind, WidgetNativeClassFuture, WidgetState,
};
use crate::widget_box::{WidgetBox, WidgetBoxChildId};
use crate::widget_layout::{
    NO_WIDGET_BASELINE, WidgetAlignment, WidgetAxisAllocation, WidgetAxisSize, WidgetBaselines,
    WidgetLayoutAxis, WidgetLayoutDirection, WidgetRequestMode,
};
use crate::widget_object::{OwnedWidget, WidgetObject};
use std::cell::{Cell, OnceCell, RefCell};
use std::rc::{Rc, Weak};

pub const SEARCH_BAR_TEMPLATE_INSET: u32 = 6;
const BORDER_SIDES: i32 = 2;
const NO_BASELINES: WidgetBaselines = WidgetBaselines { minimum: NO_WIDGET_BASELINE, natural: NO_WIDGET_BASELINE };

crate::define_property_enum! {
    pub enum SearchBarProperty {
        SearchModeEnabled => "search-mode-enabled",
        ShowCloseButton => "show-close-button",
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SearchBarChangeKind { SearchMode, ShowCloseButton, EntryConnection, Destroyed }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SearchBarChange { pub kind: SearchBarChangeKind }

struct EntryBinding {
    serial: u64,
    entry: WeakEntry,
    widget: WeakWidgetState,
    search: Option<WeakSearchEntry>,
    stop_handler: Option<HandlerId>,
    terminal_handler: HandlerId,
    escape_handler: Option<HandlerId>,
}

impl Drop for EntryBinding {
    fn drop(&mut self) {
        if let Some(w) = self.widget.upgrade() {
            w.disconnect_changed(self.terminal_handler);
            if let Some(h) = self.escape_handler.take() { w.disconnect_event(h); }
        }
        if let (Some(s), Some(h)) = (self.search.as_ref().and_then(WeakSearchEntry::upgrade), self.stop_handler) {
            s.disconnect_stop_search(h);
        }
    }
}

struct State { mode: bool, close_visible: bool, next_serial: u64, binding: Option<EntryBinding> }

struct Bodies {
    revealer: Revealer,
    center: WidgetBox,
    close: Button,
    revealer_object: OwnedWidget,
    _size_group: SizeGroup,
    _registry: SizeGroupRegistry,
}

#[doc(hidden)]
pub struct Inner {
    owner: OwnerId,
    widget: WidgetState,
    bodies: Bodies,
    state: RefCell<State>,
    changed: Signal<SearchBarChange>,
    base_handler: Cell<Option<HandlerId>>,
    revealer_handler: Cell<Option<HandlerId>>,
    close_handler: Cell<Option<HandlerId>>,
    click_handler: Cell<Option<HandlerId>>,
    event_forwarder: RefCell<Option<SearchEventForwarder>>,
    class_error: RefCell<Option<ToolkitError>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(h) = self.base_handler.take() { self.widget.disconnect_changed(h); }
        if let Some(h) = self.revealer_handler.take() { self.bodies.revealer.disconnect_property_notified(h); }
        if let Some(h) = self.close_handler.take() { self.bodies.close.widget().disconnect_changed(h); }
        if let Some(h) = self.click_handler.take() { self.bodies.close.disconnect_clicked(h); }
        let retired = self.state.get_mut().binding.take();
        self.bodies.revealer.widget().release_container_parent(self.owner);
        drop(retired);
    }
}

struct SearchBarWidgetClass(Rc<OnceCell<Weak<Inner>>>);
impl SearchBarWidgetClass {
    fn bar(&self) -> Option<SearchBar> { Some(SearchBar { inner: self.0.get()?.upgrade()? }) }
    fn measure(&self, axis: WidgetLayoutAxis, for_size: i32) -> (WidgetAxisSize, WidgetBaselines) {
        let empty = WidgetAxisSize { minimum: 0, natural: 0 };
        let Some(bar) = self.bar() else { return (empty, NO_BASELINES); };
        let child = bar.inner.bodies.revealer.widget();
        if !child.is_visible() { return (empty, NO_BASELINES); }
        let res = match axis {
            WidgetLayoutAxis::Vertical => child.preferred_height_and_baseline_for_width(for_size),
            WidgetLayoutAxis::Horizontal => child.preferred_axis(axis, for_size).map(|s| (s, NO_BASELINES)),
        };
        res.unwrap_or_else(|e| { bar.inner.class_error.replace(Some(e)); (empty, NO_BASELINES) })
    }
}

impl WidgetClass for SearchBarWidgetClass {
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(w.map_container_default()) }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(w.unmap_container_default()) }
    fn get_request_mode(&self, _: &WidgetState) -> WidgetRequestMode {
        let Some(bar) = self.bar() else { return WidgetRequestMode::ConstantSize; };
        bar.inner.bodies.revealer.widget().request_mode().unwrap_or_else(|e| { bar.inner.class_error.replace(Some(e)); WidgetRequestMode::ConstantSize })
    }
    fn get_preferred_width(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Horizontal, -1).0 }
    fn get_preferred_height(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Vertical, -1).0 }
    fn get_preferred_width_for_height(&self, _: &WidgetState, h: i32) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Horizontal, h).0 }
    fn get_preferred_height_for_width(&self, _: &WidgetState, w: i32) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Vertical, w).0 }
    fn has_baseline_support(&self, _: &WidgetState) -> bool { true }
    fn get_preferred_height_and_baseline_for_width(&self, _: &WidgetState, w: i32) -> (WidgetAxisSize, WidgetBaselines) { self.measure(WidgetLayoutAxis::Vertical, w) }
    fn size_allocate(&self, w: &WidgetState, a: GdkRectangle, b: i32) -> Result<(), ToolkitError> {
        w.set_allocation(a)?;
        let bar = self.bar().ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation"))?;
        let c = bar.inner.bodies.revealer.widget();
        if c.is_visible() { c.size_allocate_with_baseline(a, b)?; }
        Ok(())
    }
    fn draw_checked(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        let Some(bar) = self.bar() else { return Ok(false); };
        let w = bar.widget();
        let css = w.get_style_context().and_then(|c| c.capture())
            .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Style, format!("widget class: style: {e:?}")))?.computed();
        crate::spin_button::paint_css_gadget_box(&draw.context, w.allocation(), &css)
            .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", Box::new(e))))?;
        let c = bar.inner.bodies.revealer.widget();
        if c.is_drawable() { if let Err(e) = c.draw(&draw.context) { bar.inner.class_error.replace(Some(e)); } }
        Ok(false)
    }
}

struct SearchToolBoxClass { parent: Rc<dyn WidgetClass> }
impl SearchToolBoxClass {
    fn grown(s: WidgetAxisSize) -> WidgetAxisSize {
        let b = SEARCH_BAR_TEMPLATE_INSET as i32 * BORDER_SIDES;
        let g = |v: i32| if v < 0 { v } else { v.saturating_add(b) };
        WidgetAxisSize { minimum: g(s.minimum), natural: g(s.natural) }
    }
    fn inner(fs: i32) -> i32 { if fs < 0 { fs } else { (fs - SEARCH_BAR_TEMPLATE_INSET as i32 * BORDER_SIDES).max(0) } }
}

impl WidgetClass for SearchToolBoxClass {
    fn draw_checked(&self, d: &WidgetDraw) -> Result<bool, ToolkitError> { self.parent.draw_checked(d) }
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { self.parent.map(w) }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { self.parent.unmap(w) }
    fn adjust_size_request(&self, w: &WidgetState, a: WidgetLayoutAxis, r: WidgetAxisSize) -> Result<WidgetAxisSize, ToolkitError> { self.parent.adjust_size_request(w, a, r) }
    fn adjust_size_allocation(&self, w: &WidgetState, a: WidgetLayoutAxis, al: WidgetAxisAllocation) -> Result<WidgetAxisAllocation, ToolkitError> { self.parent.adjust_size_allocation(w, a, al) }
    fn adjust_baseline_request(&self, w: &WidgetState, b: WidgetBaselines) -> Result<WidgetBaselines, ToolkitError> { self.parent.adjust_baseline_request(w, b) }
    fn adjust_baseline_allocation(&self, w: &WidgetState, b: i32) -> Result<i32, ToolkitError> { self.parent.adjust_baseline_allocation(w, b) }
    fn direction_changed(&self, w: &WidgetState, p: WidgetLayoutDirection) { self.parent.direction_changed(w, p) }
    fn get_request_mode(&self, w: &WidgetState) -> WidgetRequestMode { self.parent.get_request_mode(w) }
    fn get_preferred_width(&self, w: &WidgetState) -> WidgetAxisSize { Self::grown(self.parent.get_preferred_width(w)) }
    fn get_preferred_height(&self, w: &WidgetState) -> WidgetAxisSize { Self::grown(self.parent.get_preferred_height(w)) }
    fn get_preferred_width_for_height(&self, w: &WidgetState, h: i32) -> WidgetAxisSize { Self::grown(self.parent.get_preferred_width_for_height(w, Self::inner(h))) }
    fn get_preferred_height_for_width(&self, w: &WidgetState, wd: i32) -> WidgetAxisSize { Self::grown(self.parent.get_preferred_height_for_width(w, Self::inner(wd))) }
    fn has_baseline_support(&self, w: &WidgetState) -> bool { self.parent.has_baseline_support(w) }
    fn get_preferred_height_and_baseline_for_width(&self, w: &WidgetState, wd: i32) -> (WidgetAxisSize, WidgetBaselines) {
        let (s, b) = self.parent.get_preferred_height_and_baseline_for_width(w, Self::inner(wd));
        let sh = |v: i32| if v < 0 { v } else { v.saturating_add(SEARCH_BAR_TEMPLATE_INSET as i32) };
        (Self::grown(s), WidgetBaselines { minimum: sh(b.minimum), natural: sh(b.natural) })
    }
    fn size_allocate(&self, w: &WidgetState, a: GdkRectangle, b: i32) -> Result<(), ToolkitError> {
        let bd = SEARCH_BAR_TEMPLATE_INSET as i32;
        let inner = GdkRectangle { x: a.x.saturating_add(bd), y: a.y.saturating_add(bd), width: (a.width - bd * BORDER_SIDES).max(0), height: (a.height - bd * BORDER_SIDES).max(0) };
        self.parent.size_allocate(w, inner, if b < 0 { b } else { b - bd })?;
        w.set_allocation(a)
    }
}

#[derive(Clone)]
pub struct SearchBar { inner: Rc<Inner> }

crate::impl_rc_handle!(SearchBar => Inner, inner);
pub type WeakSearchBar = crate::handle::WeakHandle<SearchBar>;

impl WidgetObject for SearchBar {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        crate::widget_object::collect_show_all_children(std::iter::once(&self.inner.bodies.revealer_object))
    }
}

impl SearchBar {
    pub fn new() -> Result<Self, ToolkitError> {
        let link: Rc<OnceCell<Weak<Inner>>> = Rc::new(OnceCell::new());
        let widget = WidgetState::with_builtin_class(Rc::new(SearchBarWidgetClass(link.clone())), "GtkSearchBar", "searchbar");
        let owner = OwnerId::new();
        let revealer = Revealer::new();
        let tool = WidgetBox::with_class_wrapper(BoxOrientation::Horizontal, SEARCH_BAR_TEMPLATE_INSET as i16, |p| Rc::new(SearchToolBoxClass { parent: p }));
        let (left, center, right) = (WidgetBox::new(BoxOrientation::Vertical, 0), WidgetBox::new(BoxOrientation::Vertical, 0), WidgetBox::new(BoxOrientation::Vertical, 0));
        let close = Button::new_empty();
        close.set_relief(ButtonRelief::None)?;
        let img = crate::image::Image::new();
        let ce = || ToolkitError::new(ErrorDomain::Entry, ErrorKind::Render, "search bar: close image");
        img.set_from_icon_name(Some("window-close-symbolic"), crate::icon_set::IconSize::MENU).map_err(|_| ce())?;
        img.widget().set_visible(true)?;
        close.set_child(Some(&OwnedWidget::new(img)))?;
        close.widget().get_style_context().map_err(|_| ce())?.add_class("close").map_err(|_| ce())?;
        for b in [revealer.widget(), tool.widget(), left.widget(), center.widget(), right.widget()] { b.set_visible(true)?; }
        let h = WidgetLayoutAxis::Horizontal;
        revealer.widget().set_expand(h, true)?;
        left.widget().set_alignment(h, WidgetAlignment::Start);
        center.widget().set_alignment(h, WidgetAlignment::Center);
        right.widget().set_alignment(h, WidgetAlignment::End);
        left.widget().set_expand(h, true)?;
        right.widget().set_expand(h, true)?;
        close.widget().set_no_show_all(true)?;
        right.pack_start(OwnedWidget::new(close.clone()), true, true, 0)?;
        tool.pack_start(OwnedWidget::new(left.clone()), true, true, 0)?;
        tool.pack_start(OwnedWidget::new(center.clone()), false, true, 0)?;
        tool.pack_start(OwnedWidget::new(right.clone()), false, true, 0)?;
        revealer.set_child(Some(OwnedWidget::new(tool)))?;
        let registry = SizeGroupRegistry::new();
        let size_group = registry.create_group(SizeGroupMode::Both)?;
        size_group.add_widget(&left.widget())?;
        size_group.add_widget(&right.widget())?;
        let revealer_object = OwnedWidget::new(revealer.clone());
        let tr = revealer.widget().prepare_parent_transition(Some(&widget))?;
        revealer.widget().claim_container_parent(owner, &widget)?;
        tr.publish_now().map_err(ToolkitError::into_widget_error)?;
        revealer.widget().set_child_visible(false)?;
        let bar = Self {
            inner: Rc::new(Inner {
                owner, widget,
                bodies: Bodies { revealer, center, close, revealer_object, _size_group: size_group, _registry: registry },
                state: RefCell::new(State { mode: false, close_visible: false, next_serial: 0, binding: None }),
                changed: Signal::new(), base_handler: Cell::new(None), revealer_handler: Cell::new(None),
                close_handler: Cell::new(None), click_handler: Cell::new(None),
                event_forwarder: RefCell::new(Some(SearchEventForwarder::widget_events())),
                class_error: RefCell::new(None),
            }),
        };
        let _ = link.set(Rc::downgrade(&bar.inner));
        let w = bar.downgrade();
        bar.widget().set_owned_body_capture(move || w.upgrade().map(OwnedWidget::new))?;
        let w = bar.downgrade();
        bar.inner.base_handler.set(Some(bar.widget().connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) { if let Some(b) = w.upgrade() { b.destroy_owned(); } }
        })?));
        let w = bar.downgrade();
        bar.inner.revealer_handler.set(Some(bar.inner.bodies.revealer.connect_property_notified(move |n| {
            if let Some(b) = w.upgrade() { b.observe_revealer(n); }
        })));
        let w = bar.downgrade();
        bar.inner.close_handler.set(Some(bar.inner.bodies.close.widget().connect_changed(move |c| {
            if matches!(c, WidgetChange::Visible(_)) { if let Some(b) = w.upgrade() { b.observe_close(); } }
        })?));
        let w = bar.downgrade();
        bar.inner.click_handler.set(Some(bar.inner.bodies.close.connect_clicked(move |_| {
            if let Some(b) = w.upgrade() { let _ = b.set_search_mode(false); }
        })?));
        Ok(bar)
    }

    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn take_class_error(&self) -> Option<ToolkitError> { self.inner.class_error.borrow_mut().take() }
    pub fn downgrade(&self) -> WeakSearchBar { crate::handle::RcHandle::downgrade(self) }
    pub fn revealer(&self) -> Revealer { self.inner.bodies.revealer.clone() }
    pub fn content_box(&self) -> WidgetBox { self.inner.bodies.center.clone() }
    pub fn close_button(&self) -> Button { self.inner.bodies.close.clone() }
    pub fn search_mode(&self) -> bool { self.inner.state.borrow().mode }
    pub fn show_close_button(&self) -> bool { self.inner.bodies.close.widget().is_visible() }
    pub fn set_event_forwarder(&self, f: Option<SearchEventForwarder>) { self.inner.event_forwarder.replace(f); }
    pub fn connected_entry(&self) -> Option<Entry> { self.inner.state.borrow().binding.as_ref().and_then(|b| b.entry.upgrade()) }
    pub fn set_search_mode(&self, enabled: bool) -> Result<(), ToolkitError> { self.inner.bodies.revealer.set_reveal_child(enabled) }
    pub fn advance_frame(&self, now_ns: u64) -> Result<(), ToolkitError> { self.inner.bodies.revealer.advance_frame(now_ns) }
    pub fn property(&self, p: SearchBarProperty) -> bool {
        match p { SearchBarProperty::SearchModeEnabled => self.search_mode(), SearchBarProperty::ShowCloseButton => self.show_close_button() }
    }
    pub fn set_property(&self, p: SearchBarProperty, v: bool) -> Result<(), ToolkitError> {
        let _f = self.widget().freeze_property_notify();
        match p { SearchBarProperty::SearchModeEnabled => self.set_search_mode(v), SearchBarProperty::ShowCloseButton => self.set_show_close_button(v) }
    }

    pub fn handle_event(&self, event: &crate::gdk_event::GdkEvent) -> Result<bool, ToolkitError> {
        self.widget().ensure_live()?;
        if self.search_mode() { return Ok(false); }
        let (entry, search) = {
            let s = self.inner.state.borrow();
            let Some(b) = s.binding.as_ref() else { return Ok(false); };
            (b.entry.upgrade(), b.search.clone())
        };
        let Some(entry) = entry else { return Ok(false); };
        let handled = if let Some(s) = search.as_ref().and_then(WeakSearchEntry::upgrade) {
            s.handle_event(event)?
        } else {
            if search_event_excluded(event) { return Ok(false); }
            realize_search_entry(&entry)?;
            let fwd = self.inner.event_forwarder.borrow().clone()
                .ok_or_else(|| ToolkitError::new(ErrorDomain::Entry, ErrorKind::NotFound, "search entry: missing event forwarder"))?;
            let out = forward_search_event(&entry, event, &fwd)?;
            (out.dispatched && out.final_text_changed) || out.preedit_changed
        };
        if handled { self.set_search_mode(true)?; }
        Ok(handled)
    }

    fn observe_revealer(&self, n: &RevealerPropertyNotification) {
        let rev = &self.inner.bodies.revealer;
        match n.property {
            RevealerProperty::RevealChild => {
                let reveal = rev.reveal_child();
                if reveal { let _ = rev.widget().set_child_visible(true); }
                if reveal == self.search_mode() { return; }
                self.inner.state.borrow_mut().mode = reveal;
                if let Some(e) = self.connected_entry().filter(|e| !e.widget().is_destroyed()) {
                    if reveal { let _ = e.grab_focus_without_selecting(); } else { let _ = e.set_text(""); }
                }
                self.widget().notify_property(SearchBarProperty::SearchModeEnabled.name());
                self.inner.changed.emit(&SearchBarChange { kind: SearchBarChangeKind::SearchMode });
            }
            RevealerProperty::ChildRevealed if !rev.child_revealed() => { let _ = rev.widget().set_child_visible(false); }
            _ => {}
        }
    }

    fn observe_close(&self) {
        let vis = self.show_close_button();
        if std::mem::replace(&mut self.inner.state.borrow_mut().close_visible, vis) != vis {
            self.inner.changed.emit(&SearchBarChange { kind: SearchBarChangeKind::ShowCloseButton });
        }
    }

    pub fn set_show_close_button(&self, visible: bool) -> Result<(), ToolkitError> {
        let changed = self.show_close_button() != visible;
        self.inner.bodies.close.widget().set_visible(visible)?;
        if changed { self.widget().notify_property(SearchBarProperty::ShowCloseButton.name()); }
        Ok(())
    }

    pub fn escape(&self) -> Result<(), ToolkitError> {
        let e = self.connected_entry().ok_or_else(|| ToolkitError::new(ErrorDomain::Entry, ErrorKind::NotFound, "search bar: no entry"))?;
        e.widget().ensure_interactive()?;
        self.set_search_mode(false)
    }

    pub fn connect_entry(&self, entry: Option<&Entry>) -> Result<(), ToolkitError> {
        self.replace_connection(entry, entry.and_then(Entry::search_owner).as_ref())
    }
    pub fn connect_search_entry(&self, entry: Option<&SearchEntry>) -> Result<(), ToolkitError> {
        self.replace_connection(entry.map(SearchEntry::entry), entry)
    }

    fn replace_connection(&self, entry: Option<&Entry>, search: Option<&SearchEntry>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let binding = match entry { Some(e) => Some(self.bind(e, search)?), None => None };
        let retired = std::mem::replace(&mut self.inner.state.borrow_mut().binding, binding);
        drop(retired);
        self.inner.changed.emit(&SearchBarChange { kind: SearchBarChangeKind::EntryConnection });
        Ok(())
    }

    fn bind(&self, entry: &Entry, search: Option<&SearchEntry>) -> Result<EntryBinding, ToolkitError> {
        let serial = { let mut s = self.inner.state.borrow_mut(); s.next_serial += 1; s.next_serial };
        let w = self.downgrade();
        let terminal_handler = entry.widget().connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) { if let Some(b) = w.upgrade() { b.retire_entry(serial); } }
        })?;
        let mut b = EntryBinding {
            serial, entry: entry.downgrade(), widget: entry.widget().downgrade(),
            search: search.map(SearchEntry::downgrade), stop_handler: None, terminal_handler, escape_handler: None,
        };
        let w = self.downgrade();
        if let Some(s) = search {
            b.stop_handler = Some(s.connect_stop_search(move |_| { if let Some(bar) = w.upgrade() { let _ = bar.set_search_mode(false); } }));
        } else {
            b.escape_handler = Some(entry.widget().connect_specific_event(WidgetEventKind::KeyPress, move |ev| {
                if ev.event.get_keyval() != Some(SEARCH_STOP_KEYVAL) { return false; }
                w.upgrade().is_some_and(|bar| { let _ = bar.set_search_mode(false); true })
            })?);
        }
        Ok(b)
    }

    fn retire_entry(&self, serial: u64) {
        let retired = {
            let mut s = self.inner.state.borrow_mut();
            if !s.binding.as_ref().is_some_and(|b| b.serial == serial) { return; }
            s.binding.take()
        };
        drop(retired);
        self.inner.changed.emit(&SearchBarChange { kind: SearchBarChangeKind::EntryConnection });
    }

    pub fn add(&self, object: &OwnedWidget) -> Result<WidgetBoxChildId, ToolkitError> {
        let id = self.inner.bodies.center.add(object.clone())?;
        if let Some(s) = object.downcast_ref::<SearchEntry>() { self.connect_search_entry(Some(s))?; }
        else if let Some(e) = object.downcast_ref::<Entry>() { self.connect_entry(Some(e))?; }
        Ok(id)
    }
    pub fn remove(&self, id: WidgetBoxChildId) -> Result<(), ToolkitError> { self.inner.bodies.center.remove(id) }

    crate::signal_methods! {
        pub connect connect_changed(&SearchBarChange) => [inner.changed];
        pub disconnect disconnect_changed => [inner.changed];
    }

    fn destroy_owned(&self) {
        let retired = { let mut s = self.inner.state.borrow_mut(); s.mode = false; s.binding.take() };
        drop(retired);
        let r = self.inner.bodies.revealer.widget();
        r.release_container_parent(self.inner.owner);
        r.destroy();
        self.inner.changed.emit(&SearchBarChange { kind: SearchBarChangeKind::Destroyed });
        self.inner.changed.disconnect_all();
    }
}
