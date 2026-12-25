//! Shortcuts window owning shortcut sections, filtered search results, and Window action hooks.

use crate::accelerator::{
    AcceleratorPolicy, ShortcutsSection, ShortcutsSectionValue, ShortcutsShortcut,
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
use crate::widget::{Label, ToggleButton, WidgetChange, WidgetError, WidgetState};
use crate::widget_box::{WidgetBox, WidgetBoxChildId};
use crate::widget_object::{OwnedWidget, WidgetObject};
use crate::window::Window;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const INTERNAL_SEARCH: &str = "internal-search";
const EMPTY_SEARCH: &str = "no-search-results";
const DEFAULT_SECTION: &str = "shortcuts";
const SPACING: i16 = 6;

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
    row: ShortcutsShortcut,
    keywords: String,
    child: WidgetBoxChildId,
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
    search_button: ToggleButton,
    stack: Stack,
    results: WidgetBox,
    policy: AcceleratorPolicy,
    runtime: Option<WeakEventRuntime>,
    rebuilding: Cell<bool>,
    rebuild_dirty: Cell<bool>,
    sections: RefCell<Vec<Rc<SectionBinding>>>,
    rows: RefCell<Vec<SearchRow>>,
    initial_section: RefCell<Option<String>>,
    last_section: RefCell<Option<String>>,
    view: RefCell<Option<String>>,
    close: Signal<ShortcutsWindow>,
    search: Signal<ShortcutsWindow>,
    notify: Signal<ShortcutsWindowNotification>,
    error: RefCell<Option<ToolkitError>>,
    entry_handler: Cell<Option<HandlerId>>,
    bar_handler: Cell<Option<HandlerId>>,
    button_handler: Cell<Option<HandlerId>>,
    direction_handler: Cell<Option<HandlerId>>,
    owner_window: RefCell<Option<ShortcutOwnerWindow>>,
    root_terminal: Cell<Option<HandlerId>>,
    synchronizing_actions: Cell<bool>,
    actions_dirty: Cell<bool>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(h) = self.entry_handler.take() { self.entry.disconnect_search_changed(h); }
        if let Some(h) = self.bar_handler.take() { self.bar.disconnect_changed(h); }
        if let Some(h) = self.button_handler.take() { self.search_button.disconnect_toggled(h); }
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
        Ok(self.0.window.child().into_iter().collect())
    }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.show_all_children() }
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
        let entry = SearchEntry::new(clock).map_err(svc)?;
        let window = Window::new();
        window.widget().set_constructed_type("GtkShortcutsWindow", "window");
        window.set_resizable(false);
        window.set_title(Some("Keyboard Shortcuts")).map_err(svc)?;
        let body = WidgetBox::new(BoxOrientation::Vertical, SPACING);
        let bar = SearchBar::new().map_err(svc)?;
        let search_button = ToggleButton::new("Search");
        let stack = Stack::new();
        let results = WidgetBox::new(BoxOrientation::Vertical, SPACING);
        let empty = Label::new("No search results");
        for w in [body.widget(), bar.widget(), search_button.widget().clone(), stack.widget(), results.widget(), empty.widget().clone(), entry.widget()] {
            w.show()?;
        }
        bar.content_box().pack_start(OwnedWidget::new(entry.clone()), true, true, 0).map_err(svc)?;
        bar.connect_search_entry(Some(&entry)).map_err(svc)?;
        stack.add_named(OwnedWidget::new(results.clone()), INTERNAL_SEARCH.to_owned()).map_err(svc)?;
        stack.add_named(OwnedWidget::new(empty), EMPTY_SEARCH.to_owned()).map_err(svc)?;
        for (child, expand) in [
            (OwnedWidget::new(search_button.clone()), false),
            (OwnedWidget::new(bar.clone()), false),
            (OwnedWidget::new(stack.clone()), true),
        ] {
            body.pack_start(child, expand, true, 0).map_err(svc)?;
        }
        window.set_child(Some(&OwnedWidget::new(body))).map_err(svc)?;
        let owner = Self(Rc::new(Inner {
            window, bar, entry, search_button, stack, results, policy, runtime,
            rebuilding: Cell::new(false), rebuild_dirty: Cell::new(false),
            sections: RefCell::new(Vec::new()), rows: RefCell::new(Vec::new()),
            initial_section: RefCell::new(None), last_section: RefCell::new(None),
            view: RefCell::new(None), close: Signal::new(), search: Signal::new(),
            notify: Signal::new(), error: RefCell::new(None),
            entry_handler: Cell::new(None), bar_handler: Cell::new(None),
            button_handler: Cell::new(None), direction_handler: Cell::new(None),
            owner_window: RefCell::new(None), root_terminal: Cell::new(None),
            synchronizing_actions: Cell::new(false), actions_dirty: Cell::new(false),
        }));
        let w = owner.downgrade();
        owner.widget().set_owned_body_capture(move || w.upgrade().map(OwnedWidget::new))?;
        let w = owner.downgrade();
        owner.0.entry_handler.set(Some(owner.0.entry.connect_search_changed(move |_| with_owner(&w, Self::filter_search))));
        let w = owner.downgrade();
        owner.0.bar_handler.set(Some(owner.0.bar.connect_changed(move |_| with_owner(&w, Self::search_mode_changed))));
        let w = owner.downgrade();
        owner.0.button_handler.set(Some(owner.0.search_button.connect_toggled(move |c| {
            with_owner(&w, |o| if o.0.bar.search_mode() != c.current { o.0.bar.set_search_mode(c.current).map_err(svc) } else { Ok(()) })
        })?));
        let w = owner.downgrade();
        owner.0.direction_handler.set(Some(owner.widget().connect_direction_changed(move |_| {
            with_owner(&w, |o| if o.0.bar.search_mode() { o.filter_search() } else { Ok(()) })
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
        let page = match self.0.stack.add_titled(OwnedWidget::new(section.clone()), name, title) {
            Ok(p) => p,
            Err(e) => { self.retire_section(token); return Err(svc(e)); }
        };
        binding.page.set(Some(page));
        section.set_property("view-name", ShortcutsSectionValue::ViewName(self.view_name())).map_err(svc)?;
        section.widget().show()?;
        let visible = self.section_name();
        if visible.as_deref() == Some(INTERNAL_SEARCH) || (visible.is_some() && *self.0.initial_section.borrow() == visible) {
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
        self.0.bar.set_search_mode(true).map_err(svc)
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

    fn search_mode_changed(&self) -> Result<(), ToolkitError> {
        let mode = self.0.bar.search_mode();
        if self.0.search_button.is_active() != mode { self.0.search_button.set_active(mode)?; }
        if !mode { self.show_last_section()?; }
        Ok(())
    }

    fn show_last_section(&self) -> Result<bool, ToolkitError> {
        let name = self.0.last_section.borrow().clone();
        let Some(name) = name.filter(|n| self.0.stack.child_by_name(n).is_some()) else { return Ok(false); };
        self.0.stack.set_visible_child_name(&name).map_err(svc)?;
        Ok(true)
    }

    fn section_changed(&self, token: OwnerId) -> Result<(), ToolkitError> {
        let binding = self.0.sections.borrow().iter().find(|b| b.token == token).cloned()
            .ok_or_else(|| err(ErrorKind::ForeignChild, "shortcuts window: foreign section"))?;
        let Some(page) = binding.page.get() else { return Ok(()); };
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
        let (mut staged, mut seen) = (Vec::new(), Vec::new());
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
                    let key = (title.clone(), kind, accel.clone());
                    if seen.contains(&key) { continue; }
                    seen.push(key);
                    let kw = format!("{} {}", accel.as_deref().unwrap_or_default(), title).to_lowercase();
                    staged.push((self.duplicate_row(&row, accel.as_deref(), &title)?, kw));
                }
            }
        }
        for row in std::mem::take(&mut *self.0.rows.borrow_mut()) {
            self.0.results.remove(row.child).map_err(svc)?;
        }
        for (row, keywords) in staged {
            row.widget().show()?;
            let child = self.0.results.pack_start(OwnedWidget::new(row.clone()), false, true, 0).map_err(svc)?;
            self.0.rows.borrow_mut().push(SearchRow { row, keywords, child });
        }
        if self.0.bar.search_mode() { self.filter_search()?; }
        Ok(())
    }

    fn duplicate_row(&self, row: &ShortcutsShortcut, accel: Option<&str>, title: &str) -> Result<ShortcutsShortcut, ToolkitError> {
        let dup = ShortcutsShortcut::new(accel, title, self.0.policy.clone()).map_err(svc)?;
        dup.set_translation_context(&row.translation_context()).map_err(svc)?;
        for name in ["direction", "shortcut-type", "action-name"] {
            dup.set_property(name, row.property(name).map_err(svc)?).map_err(svc)?;
        }
        for (flag, prop) in [("icon-set", "icon"), ("subtitle-set", "subtitle")] {
            if !matches!(row.property(flag).map_err(svc)?, ShortcutsShortcutValue::Boolean(true)) { continue; }
            if prop == "icon" { dup.icon_image().set_icon_provider(row.icon_image().icon_provider()).map_err(svc)?; }
            dup.set_property(prop, row.property(prop).map_err(svc)?).map_err(svc)?;
        }
        dup.set_filter_direction(Some(self.widget().direction())).map_err(svc)?;
        dup.widget().set_no_show_all(true)?;
        Ok(dup)
    }

    fn filter_search(&self) -> Result<(), ToolkitError> {
        let query = self.0.entry.entry().get_text().map_err(svc)?.to_lowercase();
        if query.is_empty() && self.show_last_section()? { return Ok(()); }
        let prev = self.section_name();
        if prev.as_deref().is_some_and(|n| n != INTERNAL_SEARCH && n != EMPTY_SEARCH) {
            self.0.last_section.replace(prev);
        }
        let rows: Vec<_> = self.0.rows.borrow().iter().map(|r| (r.row.clone(), r.keywords.clone())).collect();
        let mut any = false;
        for (row, kw) in rows {
            row.set_filter_direction(Some(self.widget().direction())).map_err(svc)?;
            let vis = kw.contains(&query) && row.widget().is_child_visible();
            row.widget().set_visible(vis)?;
            any |= vis;
        }
        self.0.stack.set_visible_child_name(if any { INTERNAL_SEARCH } else { EMPTY_SEARCH }).map_err(svc)?;
        Ok(())
    }

    fn notify(&self, property: ShortcutsWindowProperty) {
        self.0.notify.emit(&ShortcutsWindowNotification { property, value: self.property(property) });
    }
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
            if owner.0.bar.search_mode() { owner.0.bar.set_search_mode(false).map_err(svc) } else { owner.close().map(drop) }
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
