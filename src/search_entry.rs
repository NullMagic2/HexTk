//! Debounced search entry (SearchEntry) wrapping Entry with Classic symbolic icons and styling.

#![deny(unsafe_code)]

use crate::entry::{Entry, EntryIconPosition};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_event::{GdkEvent, GdkEventType};
use crate::image::{ImageError, ImageIcon, ImageIconProvider, ImageIconRequest, ImagePixels};
use crate::scaling::ScaleFactor;
use crate::signal::{HandlerId, Signal};
use crate::svg::SvgDocument;
use crate::theme::{ThemeVariant, current_theme};
use crate::widget::{WeakWidgetState, WidgetState};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

pub const SEARCH_ENTRY_DELAY_NS: u64 = 150_000_000;
const SEARCH_ENTRY_DELAY_MS: u64 = 150;
const SEARCH_FIND_ICON: &str = "edit-find-symbolic";
const SEARCH_CLEAR_ICON: &str = "edit-clear-symbolic";
const SEARCH_STYLE_CLASS: &str = "search";
const SEARCH_CLEAR_TOOLTIP: &str = "Clear search";
const SEARCH_ICON_CACHE_MAX: usize = 32;
const SEARCH_MATCH_KEYVAL: u32 = b'g' as u32;
pub(crate) const SEARCH_STOP_KEYVAL: u32 = 0xff1b;
const SEARCH_NAVIGATION_KEYS: [&str; 20] = [
    "Tab", "KP_Tab", "Up", "KP_Up", "Down", "KP_Down", "Left", "KP_Left", "Right", "KP_Right",
    "Home", "KP_Home", "End", "KP_End", "Page_Up", "KP_Page_Up", "Page_Down", "KP_Page_Down", "space", "Menu",
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SearchEntryDeadline { pub scheduled_ns: u64, pub due_ns: u64 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SearchEntryChangeReason { EmptyText, Deadline(SearchEntryDeadline) }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SearchEntryActionKind { NextMatch, PreviousMatch, StopSearch }

type SearchEventCallback = dyn Fn(&Entry, &GdkEvent) -> Result<bool, ToolkitError>;

#[derive(Clone)]
pub struct SearchEventForwarder(Rc<SearchEventCallback>);

impl SearchEventForwarder {
    pub fn new(cb: impl Fn(&Entry, &GdkEvent) -> Result<bool, ToolkitError> + 'static) -> Self { Self(Rc::new(cb)) }
    pub fn widget_events() -> Self { Self::new(|entry, event| Ok(entry.widget().emit_event(event, true))) }
}

pub(crate) struct SearchEventOutcome {
    pub(crate) dispatched: bool,
    pub(crate) text_notified: bool,
    pub(crate) final_text_changed: bool,
    pub(crate) preedit_changed: bool,
}

pub(crate) fn search_event_excluded(event: &GdkEvent) -> bool {
    if !matches!(event.get_event_type(), GdkEventType::KeyPress | GdkEventType::KeyRelease) { return true; }
    let Some(key) = event.get_keyval() else { return true; };
    event.get_state().unwrap_or(0) & (crate::accelerator::ACCEL_CONTROL | crate::accelerator::ACCEL_ALT) != 0
        || SEARCH_NAVIGATION_KEYS.iter().any(|name| key == crate::keysym::keyval_from_name(name))
}

pub(crate) fn forward_search_event(entry: &Entry, event: &GdkEvent, forwarder: &SearchEventForwarder) -> Result<SearchEventOutcome, ToolkitError> {
    let before_text = entry.editable().text();
    let text_notified = Rc::new(Cell::new(false));
    let preedit_changed = Rc::new(Cell::new(false));
    let flag = text_notified.clone();
    let text_h = entry.connect_property_notify(move |ev| {
        if ev.property == crate::entry::EntryProperty::Text { flag.set(true); }
    });
    let flag = preedit_changed.clone();
    let preedit_h = entry.connect_preedit_changed(move |_| flag.set(true));
    let dispatched = (forwarder.0)(entry, event);
    entry.disconnect_property_notify(text_h);
    entry.disconnect_preedit_changed(preedit_h);
    Ok(SearchEventOutcome {
        dispatched: dispatched?,
        text_notified: text_notified.get(),
        final_text_changed: before_text != entry.editable().text(),
        preedit_changed: preedit_changed.get(),
    })
}

pub(crate) fn realize_search_entry(entry: &Entry) -> Result<(), ToolkitError> {
    let widget = entry.widget();
    if !widget.get_realized() {
        let fail = || ToolkitError::new(ErrorDomain::Entry, ErrorKind::Io, "search entry: event realization failed");
        if !widget.get_toplevel().is_ok_and(|root| root.is_toplevel()) { return Err(fail()); }
        widget.realize().map_err(|_| fail())?;
    }
    if !widget.get_realized() {
        return Err(ToolkitError::new(ErrorDomain::Entry, ErrorKind::InvalidArgument, "search entry: event not realized"));
    }
    Ok(())
}

struct SearchIconProvider {
    owner: WeakWidgetState,
    cache: RefCell<HashMap<(bool, u32, [u8; 4], [u8; 4]), Arc<ImagePixels>>>,
}

impl SearchIconProvider {
    fn new(owner: WeakWidgetState) -> Self {
        Self { owner, cache: RefCell::new(HashMap::new()) }
    }

    fn resolve_colors(&self, is_clear: bool) -> ([u8; 4], [u8; 4]) {
        let dark = current_theme().variant == ThemeVariant::Dark;
        let sensitive = self.owner.upgrade().is_none_or(|w| w.is_effectively_sensitive());
        match (dark, sensitive, is_clear) {
            (false, true, false) => ([0x64, 0x71, 0x89, 0xff], [0, 0, 0, 0]),
            (false, false, false) => ([0x82, 0x8b, 0x98, 0xff], [0, 0, 0, 0]),
            (true, true, false) => ([0x9a, 0xa6, 0xba, 0xff], [0, 0, 0, 0]),
            (true, false, false) => ([0x66, 0x6e, 0x88, 0xff], [0, 0, 0, 0]),
            (false, true, true) => ([0x68, 0x75, 0x8b, 0xff], [0xff, 0xff, 0xff, 0xff]),
            (false, false, true) => ([0x9a, 0xa2, 0xb0, 0xff], [0xf4, 0xf6, 0xf9, 0xff]),
            (true, true, true) => ([0x84, 0x90, 0xa6, 0xff], [0x13, 0x17, 0x25, 0xff]),
            (true, false, true) => ([0x52, 0x5b, 0x70, 0xff], [0x17, 0x1b, 0x2b, 0xff]),
        }
    }

    fn render_fallback(&self, request: &ImageIconRequest, scale: ScaleFactor) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        let ImageIcon::Name(name) = &request.icon else { return Ok(None); };
        let is_clear = match name.as_ref() {
            SEARCH_FIND_ICON => false,
            SEARCH_CLEAR_ICON => true,
            _ => return Ok(None),
        };
        let logical = i64::from(request.width.min(request.height).max(16));
        let px = (scale.snap_edge(logical).unwrap_or(logical).max(16) as u32).clamp(16, 64);
        let (primary, glyph) = self.resolve_colors(is_clear);
        let key = (is_clear, px, primary, glyph);
        if let Some(hit) = self.cache.borrow().get(&key) {
            return Ok(Some(hit.clone()));
        }
        let hex = |c: [u8; 4]| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
        let svg = if is_clear {
            format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"><circle cx=\"12\" cy=\"12\" r=\"11\" fill=\"{}\"/><path d=\"M8.5 8.5L15.5 15.5M15.5 8.5L8.5 15.5\" stroke=\"{}\" stroke-width=\"1.8\" stroke-linecap=\"round\"/></svg>",
                hex(primary),
                hex(glyph),
            )
        } else {
            format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"><circle cx=\"9.5\" cy=\"9.5\" r=\"7.6\" fill=\"none\" stroke=\"{}\" stroke-width=\"2\"/><path d=\"M15 15L22 22\" stroke=\"{}\" stroke-width=\"2.2\" stroke-linecap=\"round\"/></svg>",
                hex(primary),
                hex(primary),
            )
        };
        let doc = SvgDocument::parse(svg.as_bytes()).map_err(|e| {
            ToolkitError::message(ErrorDomain::Render, ErrorKind::Render, format!("search icon svg: {e}"))
        })?;
        let pixels = Arc::new(doc.render(px, px, None).map_err(|e| {
            ToolkitError::message(ErrorDomain::Render, ErrorKind::Render, format!("search icon render: {e}"))
        })?);
        let mut cache = self.cache.borrow_mut();
        if cache.len() >= SEARCH_ICON_CACHE_MAX { cache.clear(); }
        cache.insert(key, pixels.clone());
        Ok(Some(pixels))
    }
}

impl ImageIconProvider for SearchIconProvider {
    fn load(&self, request: &ImageIconRequest) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        self.load_for_scale(request, ScaleFactor::default())
    }

    fn load_for_scale(
        &self,
        request: &ImageIconRequest,
        scale: ScaleFactor,
    ) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        if let Some(window) = self.owner.upgrade().and_then(|w| w.containing_window().ok().flatten()) {
            let theme = window.environment().icon_theme();
            if theme.current_theme().is_some() {
                if let Ok(Some(pixels)) = theme.load_for_scale(request, scale) {
                    return Ok(Some(pixels));
                }
            }
        }
        self.render_fallback(request, scale)
    }
}

struct State {
    pending: Option<SearchEntryDeadline>,
    last_time_ns: Option<u64>,
}

#[doc(hidden)]
pub struct Inner {
    entry: Entry,
    clock: Box<dyn Fn() -> u64>,
    state: RefCell<State>,
    changed: Signal<SearchEntryChangeReason>,
    next_match: Signal<SearchEntryActionKind>,
    previous_match: Signal<SearchEntryActionKind>,
    stop_search: Signal<SearchEntryActionKind>,
    text_handler: Cell<Option<HandlerId>>,
    activate_handler: Cell<Option<HandlerId>>,
    icon_handler: Cell<Option<HandlerId>>,
    timer: RefCell<Option<crate::context::RuntimeTimer>>,
    event_forwarder: RefCell<Option<SearchEventForwarder>>,
    event_stopped: Cell<bool>,
    clear_visible: Cell<bool>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(h) = self.text_handler.take() { self.entry.editable().disconnect_text_changed(h); }
        if let Some(h) = self.activate_handler.take() { self.entry.disconnect_activate(h); }
        if let Some(h) = self.icon_handler.take() { self.entry.disconnect_icon_handler(h); }
    }
}

#[derive(Clone)]
pub struct SearchEntry { inner: Rc<Inner> }

crate::impl_rc_handle!(SearchEntry => Inner, inner);
pub type WeakSearchEntry = crate::handle::WeakHandle<SearchEntry>;

impl SearchEntry {
    pub fn new(clock: impl Fn() -> u64 + 'static) -> Result<Self, ToolkitError> {
        Self::with_entry(Entry::new_lazy()?, clock)
    }

    pub(crate) fn with_entry(entry: Entry, clock: impl Fn() -> u64 + 'static) -> Result<Self, ToolkitError> {
        let search = Self {
            inner: Rc::new(Inner {
                entry,
                clock: Box::new(clock),
                state: RefCell::new(State { pending: None, last_time_ns: None }),
                changed: Signal::new(), next_match: Signal::new(), previous_match: Signal::new(), stop_search: Signal::new(),
                text_handler: Cell::new(None), activate_handler: Cell::new(None), icon_handler: Cell::new(None),
                timer: RefCell::new(None),
                event_forwarder: RefCell::new(Some(SearchEventForwarder::widget_events())),
                event_stopped: Cell::new(false),
                clear_visible: Cell::new(false),
            }),
        };
        search.widget().set_constructed_type("GtkSearchEntry", "entry");
        search.entry().bind_search_owner(&search)?;
        let weak = search.downgrade();
        search.inner.text_handler.set(Some(search.entry().editable().connect_text_changed(move |_| {
            if let Some(s) = weak.upgrade() { s.observe_text(); }
        })));
        let weak = search.downgrade();
        search.inner.activate_handler.set(Some(search.entry().connect_activate(move |_| {
            if let Some(s) = weak.upgrade() { s.flush_pending(); }
        })));
        let weak = search.downgrade();
        search.inner.icon_handler.set(Some(search.entry().connect_icon_button(move |ev| {
            if !ev.pressed && ev.position == EntryIconPosition::Secondary {
                if let Some(s) = weak.upgrade().filter(|s| s.widget().is_effectively_sensitive()) {
                    let _ = s.entry().set_text("");
                    if !s.widget().has_focus() {
                        let _ = s.entry().grab_focus_without_selecting();
                    }
                }
            }
        })));
        let weak = search.downgrade();
        search.widget().connect_changed(move |change| {
            if let (crate::widget::WidgetChange::Destroyed, Some(s)) = (change, weak.upgrade()) {
                s.inner.state.borrow_mut().pending = None;
                drop(s.inner.timer.take());
                s.inner.changed.disconnect_all();
                s.inner.next_match.disconnect_all();
                s.inner.previous_match.disconnect_all();
                s.inner.stop_search.disconnect_all();
            }
        })?;
        let weak = search.downgrade();
        search.widget().set_owned_body_capture(move || weak.upgrade().map(crate::widget_object::OwnedWidget::new))?;
        search.install_icons()?;
        Ok(search)
    }

    pub fn entry(&self) -> &Entry { &self.inner.entry }
    pub fn widget(&self) -> WidgetState { self.entry().widget() }
    pub fn downgrade(&self) -> WeakSearchEntry { crate::handle::RcHandle::downgrade(self) }
    pub fn set_event_forwarder(&self, forwarder: Option<SearchEventForwarder>) { self.inner.event_forwarder.replace(forwarder); }

    pub fn handle_event(&self, event: &GdkEvent) -> Result<bool, ToolkitError> {
        self.live()?;
        realize_search_entry(self.entry())?;
        if search_event_excluded(event) { return Ok(false); }
        let forwarder = self.inner.event_forwarder.borrow().clone()
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Entry, ErrorKind::NotFound, "search entry: missing event forwarder"))?;
        let outer = self.inner.event_stopped.replace(false);
        let outcome = forward_search_event(self.entry(), event, &forwarder);
        let stopped = self.inner.event_stopped.get();
        self.inner.event_stopped.set(outer || stopped);
        let outcome = outcome?;
        Ok(outcome.dispatched && (outcome.text_notified || outcome.preedit_changed) && !stopped)
    }

    pub(crate) fn dispatch_binding_event(&self, event: &GdkEvent) -> bool {
        if event.get_event_type() != GdkEventType::KeyPress { return false; }
        let Some(key) = event.get_keyval() else { return false; };
        use crate::accelerator::{ACCEL_ALT, ACCEL_CONTROL, ACCEL_HYPER, ACCEL_META, ACCEL_MOD4, ACCEL_SHIFT, ACCEL_SUPER};
        let mods = event.get_state().unwrap_or(0) & (ACCEL_SHIFT | ACCEL_CONTROL | ACCEL_ALT | ACCEL_MOD4 | ACCEL_SUPER | ACCEL_HYPER | ACCEL_META);
        let kind = match (crate::keysym::lower_keyval(key), mods) {
            (SEARCH_STOP_KEYVAL, 0) => SearchEntryActionKind::StopSearch,
            (SEARCH_MATCH_KEYVAL, ACCEL_CONTROL) => SearchEntryActionKind::NextMatch,
            (SEARCH_MATCH_KEYVAL, m) if m == ACCEL_CONTROL | ACCEL_SHIFT => SearchEntryActionKind::PreviousMatch,
            _ => return false,
        };
        let _ = self.emit_action(kind);
        true
    }

    fn live(&self) -> Result<(), ToolkitError> { self.widget().ensure_live() }
    fn emit_changed(&self, reason: SearchEntryChangeReason) { self.inner.changed.emit(&reason); }

    fn install_icons(&self) -> Result<(), ToolkitError> {
        let entry = self.entry();
        let provider: Rc<dyn ImageIconProvider> = Rc::new(SearchIconProvider::new(self.widget().downgrade()));
        entry.set_icon_provider(Some(provider));
        entry.set_icon_from_icon_name(EntryIconPosition::Primary, Some(SEARCH_FIND_ICON), None)
            .map_err(|_| ToolkitError::new(ErrorDomain::Entry, ErrorKind::InvalidArgument, "entry: icon content"))?;
        entry.set_icon_activatable(EntryIconPosition::Primary, false);
        entry.set_icon_sensitive(EntryIconPosition::Primary, false);
        entry.editable_style_context()?.add_class(SEARCH_STYLE_CLASS)
            .map_err(|_| ToolkitError::new(ErrorDomain::Entry, ErrorKind::Style, "entry: style"))?;
        Ok(())
    }

    fn flush_pending(&self) {
        drop(self.inner.timer.take());
        if let Some(deadline) = self.inner.state.borrow_mut().pending.take() {
            self.emit_changed(SearchEntryChangeReason::Deadline(deadline));
        }
    }

    fn observe_text(&self) {
        self.inner.state.borrow_mut().pending = None;
        drop(self.inner.timer.take());
        let entry = self.entry();
        let empty = entry.editable().text().is_empty();
        let show_clear = !empty;
        if self.inner.clear_visible.replace(show_clear) != show_clear {
            let _ = entry.set_icon_from_icon_name(EntryIconPosition::Secondary, show_clear.then_some(SEARCH_CLEAR_ICON), None);
            entry.set_icon_activatable(EntryIconPosition::Secondary, show_clear);
            entry.set_icon_sensitive(EntryIconPosition::Secondary, show_clear);
            let _ = entry.set_icon_tooltip_text(EntryIconPosition::Secondary, show_clear.then_some(SEARCH_CLEAR_TOOLTIP));
        }
        if empty { self.emit_changed(SearchEntryChangeReason::EmptyText); return; }
        let now_ns = (self.inner.clock)();
        let mut state = self.inner.state.borrow_mut();
        if state.last_time_ns.is_some_and(|last| now_ns < last) { return; }
        if let Some(due_ns) = now_ns.checked_add(SEARCH_ENTRY_DELAY_NS) {
            state.last_time_ns = Some(now_ns);
            state.pending = Some(SearchEntryDeadline { scheduled_ns: now_ns, due_ns });
        }
        drop(state);
        let Some(service) = entry.timing_service() else { return; };
        let weak = self.downgrade();
        if let Ok(timer) = service.timeout(SEARCH_ENTRY_DELAY_MS, move || {
            if let Some(s) = weak.upgrade() {
                if let Some(d) = s.inner.state.borrow_mut().pending.take() {
                    s.emit_changed(SearchEntryChangeReason::Deadline(d));
                }
            }
        }) {
            drop(self.inner.timer.replace(Some(timer)));
        }
    }

    pub fn advance(&self, now_ns: u64) -> Result<bool, ToolkitError> {
        if self.widget().is_destroyed() {
            self.inner.state.borrow_mut().pending = None;
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed"));
        }
        let due = {
            let mut state = self.inner.state.borrow_mut();
            if state.last_time_ns.is_some_and(|last| now_ns < last) {
                return Err(ToolkitError::new(ErrorDomain::Entry, ErrorKind::InvalidArgument, "search entry: clock backwards"));
            }
            state.last_time_ns = Some(now_ns);
            match state.pending {
                Some(d) if now_ns >= d.due_ns => state.pending.take(),
                _ => None,
            }
        };
        let Some(deadline) = due else { return Ok(false); };
        self.emit_changed(SearchEntryChangeReason::Deadline(deadline));
        Ok(true)
    }

    pub fn clear(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_interactive()?;
        self.entry().set_text("")
    }

    pub fn emit_action(&self, kind: SearchEntryActionKind) -> Result<(), ToolkitError> {
        self.live()?;
        self.deliver_action(kind);
        Ok(())
    }

    pub fn emit_user_action(&self, kind: SearchEntryActionKind) -> Result<(), ToolkitError> {
        self.widget().ensure_interactive()?;
        self.deliver_action(kind);
        Ok(())
    }

    fn deliver_action(&self, kind: SearchEntryActionKind) {
        let signal = match kind {
            SearchEntryActionKind::NextMatch => &self.inner.next_match,
            SearchEntryActionKind::PreviousMatch => &self.inner.previous_match,
            SearchEntryActionKind::StopSearch => &self.inner.stop_search,
        };
        signal.emit(&kind);
        if kind == SearchEntryActionKind::StopSearch { self.stop_search_default(); }
    }

    pub(crate) fn stop_search_default(&self) {
        if !self.widget().is_destroyed() { self.inner.event_stopped.set(true); }
    }

    crate::signal_methods! {
        pub connect connect_search_changed(&SearchEntryChangeReason) => [inner.changed];
        pub connect_after connect_search_changed_after(&SearchEntryChangeReason) => [inner.changed];
        pub disconnect disconnect_search_changed => [inner.changed];
        pub connect connect_next_match(&SearchEntryActionKind) => [inner.next_match];
        pub disconnect disconnect_next_match => [inner.next_match];
        pub connect connect_previous_match(&SearchEntryActionKind) => [inner.previous_match];
        pub disconnect disconnect_previous_match => [inner.previous_match];
        pub connect connect_stop_search(&SearchEntryActionKind) => [inner.stop_search];
        pub disconnect disconnect_stop_search => [inner.stop_search];
    }
}

#[cfg(test)]
#[path = "../tests/unit/search_entry.rs"]
mod tests;
