//! Shortcuts window owning shortcut sections, filtered search results, and Window action hooks.

use crate::accelerator::{
    AcceleratorLabelStyle, AcceleratorPolicy, ShortcutsSection, ShortcutsSectionValue, ShortcutsShortcut,
    ShortcutsShortcutValue,
};
use crate::box_layout::BoxOrientation;
use crate::context::{EventRuntime, TaskId, WeakEventRuntime};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::event_controller::{
    ControllerError, EventController, EventControllerClass, PropagationPhase,
};
use crate::gdk_event::{GdkEvent, GdkEventType};
use crate::identity::OwnerId;
use crate::search_bar::SearchBar;
use crate::search_entry::SearchEntry;
use crate::signal::{HandlerId, Signal};
use crate::stack::{Stack, StackChildId, StackChildProperty, StackChildPropertyValue};
use crate::{AccentColor, Entry, ScrolledWindow, ScrolledWindowPolicies, ScrolledWindowPolicy, WidgetMargins};
use crate::widget::{Label, WidgetChange, WidgetError, WidgetState};
use crate::widget_box::{WidgetBox, WidgetBoxChildId};
use crate::widget_object::{OwnedWidget, WidgetObject};
use crate::window::Window;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

const RESULT_GAP: i32 = 9;
const INTERNAL_SEARCH: &str = "internal-search";
const EMPTY_SEARCH: &str = "no-search-results";
const DEFAULT_SECTION: &str = "shortcuts";

fn err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Window, kind, msg)
}

fn svc(e: impl std::fmt::Display) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("shortcuts window: service: {:?}", e.to_string()))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ShortcutsWindowProperty {
    SectionName,
    ViewName,
}

#[derive(Clone)]
pub struct ShortcutsWindowNotification {
    pub property: ShortcutsWindowProperty,
    pub value: Option<String>,
}

struct SectionBinding {
    token: OwnerId,
    section: ShortcutsSection,
    page: Cell<Option<StackChildId>>,
    changed: HandlerId,
    terminal: HandlerId,
}

impl Drop for SectionBinding {
    fn drop(&mut self) {
        self.section.disconnect(self.changed);
        self.section.widget().disconnect_changed(self.terminal);
    }
}

struct SearchRow {
    source: ShortcutsShortcut,
    keywords: String,
    bounds: Cell<Option<(i32, i32)>>,
    result: OnceCell<(ShortcutsShortcut, WidgetBoxChildId)>,
}

struct ShortcutOwnerWindow {
    window: crate::window::WeakWindow,
    keys_changed: HandlerId,
    terminal: HandlerId,
}

impl Drop for ShortcutOwnerWindow {
    fn drop(&mut self) {
        if let Some(w) = self.window.upgrade() {
            w.disconnect_keys_changed(self.keys_changed);
            w.widget().disconnect_changed(self.terminal);
        }
    }
}

#[doc(hidden)]
pub struct Inner {
    window: Window,
    bar: SearchBar,
    entry: SearchEntry,
    scroll: ScrolledWindow,
    style: Cell<Option<AcceleratorLabelStyle>>,
    accent: Cell<Option<AccentColor>>,
    stack: Stack,
    results: WidgetBox,
    spacer: WidgetState,
    policy: AcceleratorPolicy,
    runtime: Option<WeakEventRuntime>,
    rebuilding: Cell<bool>,
    rebuild_dirty: Cell<bool>,
    sections: RefCell<Vec<Rc<SectionBinding>>>,
    // Scroll and search callbacks can share the index without cloning every row.
    rows: RefCell<Rc<[SearchRow]>>,
    initial_section: RefCell<Option<String>>,
    last_section: RefCell<Option<String>>,
    view: RefCell<Option<String>>,
    close: Signal<ShortcutsWindow>,
    search: Signal<ShortcutsWindow>,
    notify: Signal<ShortcutsWindowNotification>,
    error: RefCell<Option<ToolkitError>>,
    entry_handler: Cell<Option<HandlerId>>,
    stop_handler: Cell<Option<HandlerId>>,
    direction_handler: Cell<Option<HandlerId>>,
    owner_window: RefCell<Option<ShortcutOwnerWindow>>,
    root_terminal: Cell<Option<HandlerId>>,
    synchronizing_actions: Cell<bool>,
    actions_dirty: Cell<bool>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(h) = self.entry_handler.take() { self.entry.disconnect_search_changed(h); }
        if let Some(h) = self.stop_handler.take() { self.entry.disconnect_stop_search(h); }
        if let Some(h) = self.direction_handler.take() { self.window.widget().disconnect_direction_changed(h); }
        if let Some(h) = self.root_terminal.take() { self.window.widget().disconnect_changed(h); }
    }
}

#[derive(Clone)]
pub struct ShortcutsWindow(Rc<Inner>);

crate::impl_rc_handle!(ShortcutsWindow => Inner);
pub type WeakShortcutsWindow = crate::handle::WeakHandle<ShortcutsWindow>;

impl WidgetObject for ShortcutsWindow {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        self.0.window.show_all_children()
    }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.window.forall_children() }
}

fn with_owner(weak: &WeakShortcutsWindow, op: impl FnOnce(&ShortcutsWindow) -> Result<(), ToolkitError>) {
    if let Some(owner) = weak.upgrade() {
        if let Err(e) = op(&owner) { owner.0.error.replace(Some(e)); }
    }
}

impl ShortcutsWindow {
    pub fn new(runtime: &EventRuntime, policy: AcceleratorPolicy, clock: impl Fn() -> u64 + 'static) -> Result<Self, ToolkitError> {
        Self::build(Some(runtime.downgrade()), policy, clock)
    }

    pub fn new_attached(policy: AcceleratorPolicy, clock: impl Fn() -> u64 + 'static) -> Result<Self, ToolkitError> {
        Self::build(None, policy, clock)
    }

    fn build(runtime: Option<WeakEventRuntime>, policy: AcceleratorPolicy, clock: impl Fn() -> u64 + 'static) -> Result<Self, ToolkitError> {
        // Typing does not change the dimensions of the full-width search field.
        let entry = SearchEntry::with_entry(Entry::with_fixed_metrics("", |c| c)?, clock)?;
        entry.entry().set_placeholder_text(Some("Search shortcuts"))?;
        let window = Window::new();
        window.widget().set_constructed_type("GtkShortcutsWindow", "window");
        window.set_resizable(false);
        window.set_title(Some("Keyboard shortcuts"))?;
        window.set_default_size(540, 410);
        window.request_initial_hints(Some(crate::gdk_window::GdkWindowTypeHint::Dialog), Some(true));
        window.install_default_csd_titlebar()?;
        let body = WidgetBox::new(BoxOrientation::Vertical, 12);
        body.widget().set_margins(WidgetMargins { left: 12, right: 12, top: 12, bottom: 16 });
        let bar = SearchBar::pinned()?;
        bar.revealer().set_transition_duration(0);
        bar.add(&OwnedWidget::new(entry.clone()))?;
        bar.set_search_mode(true)?;
        let stack = Stack::embedded();
        stack.set_homogeneous(false)?;
        stack.widget().get_style_context()?.add_class("shortcuts")?;
        let scroll = ScrolledWindow::new()?;
        scroll.set_overlay_scrolling(false)?;
        scroll.set_policies(ScrolledWindowPolicies {
            horizontal: ScrolledWindowPolicy::Never, vertical: ScrolledWindowPolicy::Automatic,
        })?;
        scroll.set_child(Some(OwnedWidget::new(stack.clone())))?;
        if let Some(vp) = scroll.viewport() { vp.widget().get_style_context()?.add_class("shortcuts")?; }
        scroll.widget().set_margin_start(6);
        scroll.widget().set_margin_end(6);
        let results = WidgetBox::new(BoxOrientation::Vertical, RESULT_GAP as i16);
        let space = WidgetBox::new(BoxOrientation::Vertical, 0);
        let spacer = space.widget();
        spacer.set_no_show_all(true)?;
        results.pack_start(OwnedWidget::new(space), false, true, 0)?;
        results.widget().set_alignment(crate::WidgetLayoutAxis::Vertical, crate::WidgetAlignment::Start);
        let empty = Label::new("No matching shortcuts");
        for w in [body.widget(), bar.widget(), scroll.widget(), stack.widget(), results.widget(), empty.widget().clone(), entry.widget()] {
            w.show()?;
        }
        stack.add_named(OwnedWidget::new(results.clone()), INTERNAL_SEARCH.to_owned())?;
        stack.add_named(OwnedWidget::new(empty), EMPTY_SEARCH.to_owned())?;
        body.pack_start(OwnedWidget::new(bar.clone()), false, true, 0)?;
        body.pack_start(OwnedWidget::new(scroll.clone()), true, true, 0)?;
        window.set_child(Some(&OwnedWidget::new(body)))?;
        let owner = Self(Rc::new(Inner {
            window, bar, entry, scroll, stack, results, spacer, policy, runtime,
            style: Cell::default(), accent: Cell::default(),
            rebuilding: Cell::new(false), rebuild_dirty: Cell::new(false),
            sections: RefCell::new(Vec::new()), rows: RefCell::default(),
            initial_section: RefCell::new(None), last_section: RefCell::new(None),
            view: RefCell::new(None), close: Signal::new(), search: Signal::new(),
            notify: Signal::new(), error: RefCell::new(None),
            entry_handler: Cell::new(None), stop_handler: Cell::new(None),
            direction_handler: Cell::new(None),
            owner_window: RefCell::new(None), root_terminal: Cell::new(None),
            synchronizing_actions: Cell::new(false), actions_dirty: Cell::new(false),
        }));
        let w = owner.downgrade();
        owner.0.scroll.vadjustment().connect_value_changed(move |_| with_owner(&w, Self::refresh_results));
        let w = owner.downgrade();
        owner.0.scroll.vadjustment().connect_changed(move |_| with_owner(&w, Self::refresh_results));
        let w = owner.downgrade();
        owner.widget().set_owned_body_capture(move || w.upgrade().map(OwnedWidget::new))?;
        let w = owner.downgrade();
        owner.0.entry_handler.set(Some(owner.0.entry.connect_search_changed(move |_| with_owner(&w, Self::filter_search))));
        let w = owner.downgrade();
        owner.0.stop_handler.set(Some(owner.0.entry.connect_stop_search(move |_| with_owner(&w, Self::escape))));
        let w = owner.downgrade();
        owner.0.direction_handler.set(Some(owner.widget().connect_direction_changed(move |_| {
            with_owner(&w, Self::filter_search)
        })?));
        let w = owner.downgrade();
        owner.0.root_terminal.set(Some(owner.widget().connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(o)) = (c, w.upgrade()) {
                drop(o.0.owner_window.replace(None));
                o.0.close.disconnect_all();
                o.0.search.disconnect_all();
                o.0.notify.disconnect_all();
            }
        })?));
        for phase in [PropagationPhase::Target, PropagationPhase::Bubble] {
            let ctrl = EventController::with_class(&owner.widget(), Rc::new(ShortcutsKeyController(owner.downgrade()))).map_err(svc)?;
            ctrl.set_propagation_phase(phase).map_err(svc)?;
        }
        Ok(owner)
    }

    pub fn widget(&self) -> WidgetState { self.0.window.widget() }
    pub fn window(&self) -> Window { self.0.window.clone() }
    pub fn search_entry(&self) -> SearchEntry { self.0.entry.clone() }
    pub fn search_bar(&self) -> SearchBar { self.0.bar.clone() }
    pub fn stack(&self) -> Stack { self.0.stack.clone() }
    pub fn downgrade(&self) -> WeakShortcutsWindow { crate::handle::RcHandle::downgrade(self) }
    pub fn sections(&self) -> Vec<ShortcutsSection> {
        self.0.sections.borrow().iter().map(|b| b.section.clone()).collect()
    }
    pub fn section_name(&self) -> Option<String> { self.0.stack.visible_child_name() }
    pub fn view_name(&self) -> Option<String> { self.0.view.borrow().clone() }
    pub fn advance_search(&self, now_ns: u64) -> Result<bool, ToolkitError> { self.0.entry.advance(now_ns) }
    pub fn take_error(&self) -> Option<ToolkitError> { self.0.error.borrow_mut().take() }

    pub fn style(&self) -> AcceleratorLabelStyle { self.0.style.get().unwrap_or_default() }
    pub fn key_accent(&self) -> Option<AccentColor> { self.0.accent.get() }

    /// Set the presentation of all current and future shortcuts, including search results.
    /// Hidden leaves command names and bindings intact.
    pub fn set_style(&self, style: AcceleratorLabelStyle) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.0.style.get() == Some(style) { return Ok(()); }
        self.0.style.set(Some(style));
        self.update_keys(|label| {
            label.set_style(style)?;
            reserve_key_column(&label);
            Ok(())
        })?;
        self.align_results()
    }

    /// Tint segmented chords or the last key in AccentKey. None restores the theme.
    pub fn set_key_accent(&self, color: Option<AccentColor>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.0.accent.replace(color) == color { return Ok(()); }
        self.update_keys(|label| label.set_key_accent(color))
    }

    // A search can span hundreds of rows. Measure once per new batch, rather
    // than asking every key to measure every other member of a size group.
    fn align_results(&self) -> Result<(), ToolkitError> {
        let rows = self.0.rows.borrow().clone();
        let keys = rows.iter().filter_map(|item| item.result.get().map(|(r, _)| r.shortcut_label().widget()));
        let mut width = 0;
        for key in keys.clone() { width = width.max(key.get_preferred_width()?.natural); }
        for key in keys { key.set_size_request(width, -1); }
        Ok(())
    }

    fn update_keys(&self, apply: impl Fn(crate::ShortcutLabel) -> Result<(), ToolkitError>) -> Result<(), ToolkitError> {
        // Search results are deduplicated, but each section owns its own labels.
        for section in self.sections() {
            for group in section.groups() {
                for row in group.rows() { apply(row.shortcut_label())?; }
            }
        }
        for item in self.0.rows.borrow().clone().iter() {
            if let Some((row, _)) = item.result.get() { apply(row.shortcut_label())?; }
        }
        Ok(())
    }

    pub fn set_window(&self, window: Option<&Window>) -> Result<(), ToolkitError> {
        drop(self.0.owner_window.replace(None));
        if let Some(window) = window {
            let w = self.downgrade();
            let keys_changed = window.connect_keys_changed(move |_| with_owner(&w, Self::synchronize_action_accelerators));
            let w = self.downgrade();
            let terminal = match window.widget().connect_changed(move |c| {
                if let (WidgetChange::Destroyed, Some(o)) = (c, w.upgrade()) { drop(o.0.owner_window.replace(None)); }
            }) {
                Ok(h) => h,
                Err(e) => { window.disconnect_keys_changed(keys_changed); return Err(e.into()); }
            };
            self.0.owner_window.replace(Some(ShortcutOwnerWindow { window: window.downgrade(), keys_changed, terminal }));
        }
        self.synchronize_action_accelerators()
    }

    pub fn synchronize_action_accelerators(&self) -> Result<(), ToolkitError> {
        self.0.actions_dirty.set(true);
        if self.0.synchronizing_actions.replace(true) { return Ok(()); }
        let res = (|| {
            while self.0.actions_dirty.replace(false) {
                let win = self.0.owner_window.borrow().as_ref().and_then(|b| b.window.upgrade());
                let Some(app) = win.as_ref().and_then(Window::get_application) else { return Ok(()); };
                let mut changed = false;
                for s in self.sections() {
                    for g in s.groups() {
                        for r in g.rows() {
                            let before = r.shortcut_label().get_accelerator();
                            r.synchronize_action(&app).map_err(svc)?;
                            changed |= r.shortcut_label().get_accelerator() != before;
                        }
                    }
                }
                if changed { self.rebuild_search()?; }
            }
            Ok(())
        })();
        self.0.synchronizing_actions.set(false);
        res
    }

    pub fn property(&self, p: ShortcutsWindowProperty) -> Option<String> {
        match p { ShortcutsWindowProperty::SectionName => self.section_name(), ShortcutsWindowProperty::ViewName => self.view_name() }
    }

    pub fn set_property(&self, p: ShortcutsWindowProperty, value: Option<&str>) -> Result<(), ToolkitError> {
        match p { ShortcutsWindowProperty::SectionName => self.set_section_name(value), ShortcutsWindowProperty::ViewName => self.set_view_name(value) }
    }

    pub fn set_section_name(&self, name: Option<&str>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        self.0.initial_section.replace(name.map(str::to_owned));
        if let Some(child) = name.and_then(|n| self.0.stack.child_by_name(n)) {
            self.0.stack.set_visible_child(child.id).map_err(svc)?;
        }
        self.notify(ShortcutsWindowProperty::SectionName);
        Ok(())
    }

    pub fn set_view_name(&self, view: Option<&str>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        self.0.view.replace(view.map(str::to_owned));
        for s in self.sections() {
            s.set_property("view-name", ShortcutsSectionValue::ViewName(view.map(str::to_owned))).map_err(svc)?;
        }
        self.notify(ShortcutsWindowProperty::ViewName);
        Ok(())
    }

    pub fn add_section(&self, section: &ShortcutsSection) -> Result<StackChildId, ToolkitError> {
        section.prepare_layout()?;
        let (name, title) = (section_prop(section, true)?, section_prop(section, false)?);
        let token = OwnerId::new();
        let w = self.downgrade();
        let changed = section.connect_changed(move |_| with_owner(&w, |o| o.section_changed(token)));
        let w = self.downgrade();
        let terminal = match section.widget().connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(o)) = (c, w.upgrade()) { o.retire_section(token); }
        }) {
            Ok(h) => h,
            Err(e) => { section.disconnect(changed); return Err(e.into()); }
        };
        let binding = Rc::new(SectionBinding { token, section: section.clone(), page: Cell::new(None), changed, terminal });
        self.0.sections.borrow_mut().push(binding.clone());
        let requested = self.0.initial_section.borrow().as_ref() == Some(&name);
        let page = match self.0.stack.add_titled(OwnedWidget::new(section.clone()), name, title) {
            Ok(p) => p,
            Err(e) => { self.retire_section(token); return Err(svc(e)); }
        };
        binding.page.set(Some(page));
        section.set_property("view-name", ShortcutsSectionValue::ViewName(self.view_name())).map_err(svc)?;
        section.widget().show()?;
        let visible = self.section_name();
        if requested || (visible.as_deref() == Some(INTERNAL_SEARCH) && self.0.last_section.borrow().is_none()) {
            self.0.stack.set_visible_child(page).map_err(svc)?;
        }
        self.rebuild_search()?;
        self.synchronize_action_accelerators()?;
        Ok(page)
    }

    pub fn close(&self) -> Result<Option<TaskId>, ToolkitError> {
        self.widget().ensure_live()?;
        let close = &self.0.close;
        close.emit_in(self, &close.phase_ids(false), |_, ()| false, || false);
        let task = self.close_default()?;
        close.emit_in(self, &close.phase_ids(true), |_, ()| false, || false);
        Ok(task)
    }

    pub fn search(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        self.0.search.emit(self);
        self.search_default()
    }

    pub(crate) fn close_default(&self) -> Result<Option<TaskId>, ToolkitError> {
        let Some(rt) = &self.0.runtime else { return self.0.window.close_attached().map_err(svc); };
        let rt = rt.upgrade().ok_or_else(|| err(ErrorKind::InvalidArgument, "shortcuts window: runtime expired"))?;
        self.0.window.close(&rt).map_err(svc)
    }

    pub(crate) fn search_default(&self) -> Result<(), ToolkitError> {
        if self.0.bar.search_mode() { self.0.entry.entry().grab_focus_without_selecting()?; }
        else { self.0.bar.set_search_mode(true)?; }
        Ok(())
    }

    crate::signal_methods! {
        pub connect connect_close(&ShortcutsWindow) => [0.close];
        pub connect_after connect_close_after(&ShortcutsWindow) => [0.close];
        pub connect connect_search(&ShortcutsWindow) => [0.search];
        pub connect connect_notify(&ShortcutsWindowNotification) => [0.notify];
    }

    pub fn disconnect(&self, h: HandlerId) -> bool {
        self.0.close.disconnect(h) || self.0.search.disconnect(h) || self.0.notify.disconnect(h)
    }

    fn escape(&self) -> Result<(), ToolkitError> {
        if self.0.entry.entry().editable().text().is_empty() { self.close().map(drop) }
        else { self.0.entry.clear() }
    }

    fn show_last_section(&self) -> Result<bool, ToolkitError> {
        let name = self.0.last_section.take();
        let Some(name) = name.filter(|n| self.0.stack.child_by_name(n).is_some()) else { return Ok(false); };
        self.0.stack.set_visible_child_name(&name).map_err(svc)?;
        Ok(true)
    }

    fn section_changed(&self, token: OwnerId) -> Result<(), ToolkitError> {
        let binding = self.0.sections.borrow().iter().find(|b| b.token == token).cloned()
            .ok_or_else(|| err(ErrorKind::ForeignChild, "shortcuts window: foreign section"))?;
        let Some(page) = binding.page.get() else { return Ok(()); };
        binding.section.prepare_layout()?;
        for (prop, val) in [
            (StackChildProperty::Name, section_prop(&binding.section, true)?),
            (StackChildProperty::Title, section_prop(&binding.section, false)?),
        ] {
            self.0.stack.set_child_property(page, prop, StackChildPropertyValue::Text(Some(val))).map_err(svc)?;
        }
        self.rebuild_search()?;
        self.synchronize_action_accelerators()
    }

    fn retire_section(&self, token: OwnerId) {
        let retired = {
            let mut s = self.0.sections.borrow_mut();
            s.iter().position(|b| b.token == token).map(|i| s.remove(i))
        };
        drop(retired);
        if let Err(e) = self.rebuild_search() { self.0.error.replace(Some(e)); }
    }

    fn rebuild_search(&self) -> Result<(), ToolkitError> {
        self.0.rebuild_dirty.set(true);
        if self.0.rebuilding.replace(true) { return Ok(()); }
        let mut res = Ok(());
        while res.is_ok() && self.0.rebuild_dirty.replace(false) { res = self.rebuild_search_once(); }
        self.0.rebuilding.set(false);
        res
    }

    fn rebuild_search_once(&self) -> Result<(), ToolkitError> {
        let (mut staged, mut seen) = (Vec::new(), HashSet::new());
        let sections = self.0.sections.borrow().clone();
        for b in sections.iter().filter(|b| b.page.get().is_some()) {
            for g in b.section.groups() {
                for row in g.rows() {
                    let title = match row.property("title").map_err(svc)? {
                        ShortcutsShortcutValue::Title(v) => v,
                        _ => return Err(err(ErrorKind::InvalidProperty, "shortcuts window: wrong property")),
                    };
                    let accel = row.shortcut_label().get_accelerator();
                    let kind = match row.property("shortcut-type").map_err(svc)? {
                        ShortcutsShortcutValue::Kind(v) => v,
                        _ => return Err(err(ErrorKind::InvalidProperty, "shortcuts window: wrong property")),
                    };
                    let label = row.shortcut_label();
                    if let Some(style) = self.0.style.get() { label.set_style(style)?; }
                    reserve_key_column(&label);
                    if self.key_accent().is_some() { label.set_key_accent(self.key_accent())?; }
                    if !seen.insert((title.clone(), kind, accel.clone())) { continue; }
                    let raw = accel.as_deref().unwrap_or_default();
                    let keys = raw.split_whitespace().filter_map(|c| self.0.policy.parse(c).ok())
                        .map(crate::accelerator::accelerator_get_label).collect::<Vec<_>>().join(" ");
                    let keywords = format!("{title} {raw} {keys}").to_lowercase();
                    staged.push(SearchRow { source: row, keywords, bounds: Cell::new(None), result: OnceCell::new() });
                }
            }
        }
        for row in self.0.rows.replace(staged.into()).iter() {
            if let Some((_, id)) = row.result.get() { self.0.results.remove(*id)?; }
        }
        self.filter_search()
    }

    fn filter_search(&self) -> Result<(), ToolkitError> {
        let query = self.0.entry.entry().get_text()?.trim().to_lowercase();
        if query.is_empty() {
            if self.show_last_section()? { self.0.scroll.vadjustment().set_value(0.0)?; }
            return Ok(());
        }
        let prev = self.section_name();
        if prev.as_deref().is_some_and(|n| n != INTERNAL_SEARCH && n != EMPTY_SEARCH) {
            self.0.last_section.replace(prev.clone());
        }
        let direction = self.widget().direction();
        let mut height = 0;
        let mut changed = false;
        for item in self.0.rows.borrow().iter() {
            let bounds = if item.keywords.contains(&query) && item.source.matches_direction(direction) {
                let start = height;
                let end = start + item.source.widget().get_preferred_height()?.natural;
                height = end + RESULT_GAP;
                Some((start, end))
            } else { None };
            changed |= item.bounds.replace(bounds) != bounds;
        }
        let page = if height > 0 { INTERNAL_SEARCH } else { EMPTY_SEARCH };
        if !changed && prev.as_deref() == Some(page) { return Ok(()); }
        self.0.scroll.vadjustment().set_value(0.0)?;
        if height > 0 {
            self.0.results.widget().set_size_request(-1, height - RESULT_GAP);
            self.show_results()?;
        }
        if prev.as_deref() != Some(page) { self.0.stack.set_visible_child_name(page)?; }
        Ok(())
    }

    fn refresh_results(&self) -> Result<(), ToolkitError> {
        if self.section_name().as_deref() == Some(INTERNAL_SEARCH) { self.show_results()?; }
        Ok(())
    }

    // Keep the native scroll range for all matches, but only build the rows
    // near the viewport. The spacer preserves their positions on jumps.
    fn show_results(&self) -> Result<(), ToolkitError> {
        let view = self.0.scroll.vadjustment().snapshot();
        let top = view.value as i32 - RESULT_GAP;
        let bottom = (view.value + view.page_size).ceil() as i32 + RESULT_GAP;
        let mut offset = None;
        let mut count = 1; // spacer
        let mut added = false;
        for item in self.0.rows.borrow().clone().iter() {
            let bounds = item.bounds.get().filter(|&(start, end)| start < bottom && end > top);
            if let Some((start, _)) = bounds { offset.get_or_insert(start); }
            let visible = bounds.is_some();
            if let Some((row, _)) = item.result.get() {
                let widget = row.widget();
                if widget.is_visible() != visible {
                    widget.set_visible(visible)?;
                    // Reusing the same allocation for a different hit skips layout damage.
                    if visible { widget.queue_draw()?; }
                }
            } else if visible {
                let row = item.source.search_result()?;
                reserve_key_column(&row.shortcut_label());
                row.widget().show()?;
                let id = self.0.results.pack_start(OwnedWidget::new(row.clone()), false, true, 0)?;
                self.0.results.reorder_child(id, count)?;
                let _ = item.result.set((row, id));
                added = true;
            }
            if item.result.get().is_some() { count += 1; }
        }
        let offset = offset.unwrap_or_default();
        if offset > 0 { self.0.spacer.set_size_request(-1, offset - RESULT_GAP); }
        self.0.spacer.set_visible(offset > 0)?;
        if added { self.align_results()?; }
        Ok(())
    }

    fn notify(&self, property: ShortcutsWindowProperty) {
        self.0.notify.emit(&ShortcutsWindowNotification { property, value: self.property(property) });
    }
}

// Keep command names stationary between Segmented and AccentKey. Longer
// chords and sequences can still request their full natural width.
fn reserve_key_column(label: &crate::ShortcutLabel) {
    let width = if label.style() == AcceleratorLabelStyle::Hidden { -1 } else { 76 };
    label.widget().set_size_request(width, -1);
}

struct ShortcutsKeyController(WeakShortcutsWindow);

impl EventControllerClass for ShortcutsKeyController {
    fn handle_event(&self, _: &EventController, event: &GdkEvent) -> Result<bool, ControllerError> {
        if event.get_event_type() != GdkEventType::KeyPress { return Ok(false); }
        let Some(owner) = self.0.upgrade() else { return Ok(false); };
        let mods = event.get_state().unwrap_or(0)
            & crate::accelerator::ACCEL_MODIFIER_MASK
            & !(crate::accelerator::ACCEL_LOCK | crate::accelerator::ACCEL_MOD2);
        let kv = event.get_keyval();
        let res = if kv == Some(crate::keysym::keyval_from_name("Escape")) && mods == 0 {
            owner.escape()
        } else if kv == Some(crate::keysym::keyval_from_name("f")) && mods == crate::accelerator::ACCEL_CONTROL {
            owner.search()
        } else {
            return Ok(false);
        };
        if let Err(e) = res { owner.0.error.replace(Some(e)); }
        Ok(true)
    }
}

fn section_prop(section: &ShortcutsSection, is_name: bool) -> Result<String, ToolkitError> {
    let key = if is_name { "section-name" } else { "title" };
    match section.property(key).map_err(svc)? {
        ShortcutsSectionValue::SectionName(v) if is_name => Ok(v.unwrap_or_else(|| DEFAULT_SECTION.to_owned())),
        ShortcutsSectionValue::Title(t) if !is_name => Ok(t),
        _ => Err(err(ErrorKind::InvalidProperty, "shortcuts window: wrong property")),
    }
}
