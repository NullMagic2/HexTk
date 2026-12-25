//! Module: hex_toolkit::widget::tooltip
//! Purpose: WidgetState tooltips, display tooltip service, help and accessibility.
//! Provenance: GTK3.24.52 gtkwidget/gtktooltip (LGPL-2.0-or-later).

use super::*;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};

#[derive(Default)]
pub(super) struct WidgetTooltipState {
    pub(super) enabled: bool,
    pub(super) markup: Option<String>,
    literal_text: Option<String>,
    pub(super) window: Option<crate::window::Window>,
    service: Option<WidgetTooltipService>,
}

#[derive(Clone)]
pub struct WidgetTooltipQuery {
    pub widget: WidgetState,
    pub x: i32,
    pub y: i32,
    pub keyboard: bool,
    pub tooltip: crate::tooltip::Tooltip,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WidgetHelpType {
    Tooltip,
    WhatsThis,
}

#[derive(Clone)]
pub struct WidgetHelpRequest {
    pub widget: WidgetState,
    pub kind: WidgetHelpType,
}

fn stale_err() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget tooltip: stale")
}

fn missing_service_err() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget tooltip: missing service")
}

fn source_error(error: impl std::fmt::Display) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("widget tooltip: source: {:?}", error.to_string()))
}

fn content_error(error: impl std::fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("widget tooltip: content: {error:?}"))
}

impl WidgetState {
    pub fn get_has_tooltip(&self) -> bool { self.inner.tooltip.borrow().enabled }

    pub fn set_has_tooltip(&self, enabled: bool) -> Result<(), WidgetError> {
        if std::mem::replace(&mut self.inner.tooltip.borrow_mut().enabled, enabled) != enabled {
            self.select_tooltip_events(enabled);
            self.notify_property("has-tooltip");
        }
        Ok(())
    }

    fn select_tooltip_events(&self, enabled: bool) {
        use crate::gdk_event::GdkEventMask;
        if !enabled || self.is_destroyed() { return; }
        let mask = GdkEventMask::LEAVE_NOTIFY.union(GdkEventMask::POINTER_MOTION);
        let has_window = self.get_has_window();
        if has_window {
            let events = &self.inner.input_policy.events;
            events.set(events.get().union(mask));
            self.notify_property("events");
        }
        if !self.get_realized() { return; }
        let Ok(Some(context)) = self.native_work_context() else { return };
        let weak = self.downgrade();
        context.spawn_local(async move {
            let Some(w) = weak.upgrade() else { return };
            if has_window { let _ = w.synchronize_native_input().await; }
            else if let Some(win) = w.get_window() { let _ = win.merge_event_mask(mask).await; }
        });
    }

    pub fn get_tooltip_text(&self) -> Option<String> {
        let state = self.inner.tooltip.borrow();
        if let Some(literal) = &state.literal_text { return Some(literal.clone()); }
        state.markup.as_deref().and_then(|m| {
            crate::text_markup::TextMarkup::parse_for_text(m).ok().map(crate::text_markup::TextMarkup::into_text)
        })
    }

    pub fn get_tooltip_markup(&self) -> Option<String> { self.inner.tooltip.borrow().markup.clone() }

    pub fn set_tooltip_text(&self, text: Option<&str>) -> Result<(), WidgetError> {
        self.ensure_live()?;
        let literal = text.filter(|t| !t.is_empty()).map(str::to_owned);
        let markup = literal.as_deref().map(crate::text_markup::escape_text);
        let literal = literal.map(|t| t.replace("\r\n", "\n").replace('\r', "\n"));
        self.set_tooltip_content(markup, literal, "tooltip-text");
        Ok(())
    }

    pub fn set_tooltip_markup(&self, markup: Option<&str>) -> Result<(), WidgetError> {
        self.ensure_live()?;
        let markup = markup.filter(|m| !m.is_empty()).map(str::to_owned);
        self.set_tooltip_content(markup, None, "tooltip-markup");
        Ok(())
    }

    fn set_tooltip_content(&self, markup: Option<String>, literal: Option<String>, property: &'static str) {
        {
            let _freeze = self.freeze_property_notify();
            let (enabled, changed) = {
                let mut state = self.inner.tooltip.borrow_mut();
                let enabled = markup.is_some() || state.window.is_some();
                let changed = state.enabled != enabled;
                state.markup = markup;
                state.literal_text = literal;
                state.enabled = enabled;
                (enabled, changed)
            };
            if changed {
                self.select_tooltip_events(enabled);
                self.notify_property("has-tooltip");
            }
            self.notify_property(property);
        }
        if self.is_visible() { self.queue_tooltip_query(); }
    }

    pub fn get_tooltip_window(&self) -> Option<crate::window::Window> {
        self.inner.tooltip.borrow().window.clone().filter(|w| !w.widget().is_destroyed())
    }

    pub fn set_tooltip_window(&self, window: Option<&crate::window::Window>) -> Result<(), WidgetError> {
        self.ensure_live()?;
        if let Some(win) = window {
            win.widget().ensure_live()?;
            if win.widget().shares_state_with(self) {
                return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Cycle, "widget: parent cycle"));
            }
        }
        let (retired, enabled, changed) = {
            let mut state = self.inner.tooltip.borrow_mut();
            let enabled = window.is_some() || state.markup.is_some();
            let changed = state.enabled != enabled;
            state.enabled = enabled;
            (std::mem::replace(&mut state.window, window.cloned()), enabled, changed)
        };
        drop(retired);
        if changed {
            self.select_tooltip_events(enabled);
            self.notify_property("has-tooltip");
        }
        if enabled && self.is_visible() { self.queue_tooltip_query(); }
        Ok(())
    }

    pub fn query_tooltip(
        &self,
        x: i32,
        y: i32,
        keyboard: bool,
        tooltip: &crate::tooltip::Tooltip,
    ) -> Result<bool, ToolkitError> {
        self.ensure_ancestry_live()?;
        if !self.is_effectively_visible() || !self.get_has_tooltip() { return Ok(false); }
        let accepted = self.emit_query_tooltip(x, y, keyboard, tooltip)?;
        Ok(accepted && (keyboard || tooltip.contains_pointer(x, y)))
    }

    pub(super) fn emit_query_tooltip(
        &self,
        x: i32,
        y: i32,
        keyboard: bool,
        tooltip: &crate::tooltip::Tooltip,
    ) -> Result<bool, ToolkitError> {
        self.ensure_ancestry_live()?;
        let query = WidgetTooltipQuery { widget: self.clone(), x, y, keyboard, tooltip: tooltip.clone() };
        Ok(self.inner.query_tooltip.emit_handled(&query).is_some() || self.inner.class.query_tooltip(&query)?)
    }

    pub fn query_tooltip_default(&self, query: &WidgetTooltipQuery) -> Result<bool, ToolkitError> {
        self.ensure_live()?;
        let Some(markup) = self.get_tooltip_markup() else { return Ok(false) };
        match self.inner.tooltip.borrow().literal_text.clone() {
            Some(lit) => query.tooltip.set_text(Some(&lit)),
            None => query.tooltip.set_markup(Some(&markup)),
        }.map_err(content_error)?;
        Ok(true)
    }

    pub fn connect_query_tooltip(&self, cb: impl Fn(&WidgetTooltipQuery) -> bool + 'static) -> Result<HandlerId, WidgetError> {
        self.ensure_live()?;
        Ok(self.inner.query_tooltip.connect(cb))
    }

    pub fn disconnect_query_tooltip(&self, id: HandlerId) -> bool { self.inner.query_tooltip.disconnect(id) }
}

type WidgetTooltipPosition = dyn Fn(&WidgetState) -> Result<Option<(i32, i32)>, ToolkitError>;

pub(crate) const TOOLTIP_HOVER_TIMEOUT_MS: u64 = 500;
pub(crate) const TOOLTIP_BROWSE_TIMEOUT_MS: u64 = 60;
pub(crate) const TOOLTIP_BROWSE_DISABLE_TIMEOUT_MS: u64 = 500;
const TOOLTIP_ANCHOR_PADDING: i32 = 4;
const TOOLTIP_CURSOR_ALLOWANCE: i32 = 32;
const TOOLTIP_MAX_POINTER_DISTANCE: i32 = 32;
const TOOLTIP_MAX_ICON_SIZE: i32 = 48;
const TOOLTIP_ICON_PADDING: i32 = 8;

struct TooltipAnchorWatch {
    widget: WeakWidgetState,
    scale: HandlerId,
    allocation: HandlerId,
    parent: crate::gdk_window::GdkWindow,
    configure: HandlerId,
    lifecycle: HandlerId,
    popup: crate::window::WeakWindow,
    popup_lifecycle: HandlerId,
    screen: Option<crate::gdk_desktop::GdkNativeScreen>,
    monitors: Option<HandlerId>,
}

impl Drop for TooltipAnchorWatch {
    fn drop(&mut self) {
        if let Some(w) = self.widget.upgrade() {
            w.disconnect_scale_changed(self.scale);
            w.disconnect_size_allocate(self.allocation);
            w.disconnect_changed(self.lifecycle);
        }
        self.parent.disconnect_event(self.configure);
        if let Some(win) = self.popup.upgrade() { win.widget().disconnect_changed(self.popup_lifecycle); }
        if let (Some(s), Some(h)) = (&self.screen, self.monitors) { s.disconnect(h); }
    }
}

struct DeferredPlacement {
    widget: WeakWidgetState,
    window: crate::window::WeakWindow,
    device: Option<crate::gdk_device::GdkDevice>,
    generation: crate::identity::OwnerId,
}

struct PopupCreation(std::rc::Weak<TooltipServiceInner>);
impl Drop for PopupCreation {
    fn drop(&mut self) {
        if let Some(inner) = self.0.upgrade() { inner.creating.set(false); }
    }
}

struct TooltipServiceInner {
    display: crate::gdk_desktop::GdkDisplay,
    runtime: crate::context::WeakEventRuntime,
    position: Box<WidgetTooltipPosition>,
    tooltip: crate::tooltip::Tooltip,
    window: crate::window::Window,
    native_popup: RefCell<Option<crate::window::WindowNativePopup>>,
    active: Cell<bool>,
    keyboard_mode: Cell<bool>,
    keyboard_widget: RefCell<Option<WeakWidgetState>>,
    tooltip_widget: RefCell<Option<WeakWidgetState>>,
    current_window: RefCell<Option<crate::window::WeakWindow>>,
    browse_mode: Cell<bool>,
    popup_timer: RefCell<Option<crate::context::RuntimeTimer>>,
    browse_timer: RefCell<Option<crate::context::RuntimeTimer>>,
    query_queued: Cell<bool>,
    placement: RefCell<Option<crate::context::TaskId>>,
    placement_generation: Cell<crate::identity::OwnerId>,
    creating: Cell<bool>,
    deferred: RefCell<Option<DeferredPlacement>>,
    anchor_watch: RefCell<Option<TooltipAnchorWatch>>,
    error: RefCell<Option<ToolkitError>>,
}

impl Drop for TooltipServiceInner {
    fn drop(&mut self) {
        if let Some(id) = self.placement.get_mut().take()
            && let Some(rt) = self.runtime.upgrade()
        {
            rt.context().cancel(id);
        }
    }
}

#[derive(Clone)]
pub struct WidgetTooltipService(Rc<TooltipServiceInner>);

impl WidgetTooltipService {
    pub fn new(
        display: &crate::gdk_desktop::GdkDisplay,
        runtime: &crate::context::EventRuntime,
        position: impl Fn(&WidgetState) -> Result<Option<(i32, i32)>, ToolkitError> + 'static,
    ) -> Result<Self, ToolkitError> {
        Self::with_environment(display, runtime, position, None)
    }

    pub(crate) fn with_environment(
        display: &crate::gdk_desktop::GdkDisplay,
        runtime: &crate::context::EventRuntime,
        position: impl Fn(&WidgetState) -> Result<Option<(i32, i32)>, ToolkitError> + 'static,
        environment: Option<&crate::window_group::WindowEnvironment>,
    ) -> Result<Self, ToolkitError> {
        if display.is_closed() { return Err(stale_err()); }
        let tooltip = crate::tooltip::Tooltip::new();
        let window = crate::window::Window::with_type_environment(
            crate::window::WindowType::Popup,
            &environment.map(|s| s.detached_popup_environment()).unwrap_or_default(),
        ).map_err(source_error)?;
        window.set_child(Some(&OwnedWidget::new(tooltip.clone()))).map_err(source_error)?;
        window.widget().set_constructed_type("GtkTooltipWindow", "tooltip");
        window.widget().get_style_context().map_err(source_error)?.add_class("background").map_err(source_error)?;
        tooltip.widget().show()?;
        Ok(Self(Rc::new(TooltipServiceInner {
            display: display.clone(),
            runtime: runtime.downgrade(),
            position: Box::new(position),
            tooltip,
            window,
            native_popup: RefCell::new(None),
            active: Cell::new(false),
            keyboard_mode: Cell::new(false),
            keyboard_widget: RefCell::new(None),
            tooltip_widget: RefCell::new(None),
            current_window: RefCell::new(None),
            browse_mode: Cell::new(false),
            popup_timer: RefCell::new(None),
            browse_timer: RefCell::new(None),
            query_queued: Cell::new(false),
            placement: RefCell::new(None),
            placement_generation: Cell::new(crate::identity::OwnerId::new()),
            creating: Cell::new(false),
            deferred: RefCell::new(None),
            anchor_watch: RefCell::new(None),
            error: RefCell::new(None),
        })))
    }

    pub fn focus_device_position(widget: &WidgetState) -> Result<Option<(i32, i32)>, ToolkitError> {
        let Some(runtime) = widget.current_event_runtime()? else { return Ok(None) };
        let device = runtime.get_current_event_device().and_then(|d| {
            if d.get_source() == crate::gdk_device::GdkInputSource::Keyboard { d.get_associated_device() }
            else { Some(d) }
        });
        let (Some(device), Some(window)) = (device, widget.get_window()) else { return Ok(None) };
        let pos = window.native_display().worker()
            .wait_native(window.get_device_position(&device))
            .map_err(ToolkitError::from_source)?
            .map_err(ToolkitError::from_source)?;
        Ok(Some((pos.x, pos.y)))
    }

    pub fn display(&self) -> &crate::gdk_desktop::GdkDisplay { &self.0.display }
    pub fn tooltip(&self) -> crate::tooltip::Tooltip { self.0.tooltip.clone() }
    pub fn tooltip_window(&self) -> crate::window::Window { self.0.window.clone() }
    pub fn tooltip_widget(&self) -> Option<WidgetState> { self.0.tooltip_widget.borrow().clone()?.upgrade() }
    pub fn current_window(&self) -> Option<crate::window::Window> {
        self.0.current_window.borrow().clone()?.upgrade().filter(|w| !w.widget().is_destroyed())
    }
    pub fn is_visible(&self) -> bool { self.current_window().is_some_and(|w| w.widget().is_visible()) }
    pub fn take_error(&self) -> Option<ToolkitError> { self.0.error.borrow_mut().take() }
    pub fn hide(&self) { self.hide_tooltip(); }

    fn record(&self, result: Result<(), ToolkitError>) {
        if let Err(err) = result { drop(self.0.error.replace(Some(err))); }
    }

    fn runtime(&self) -> Result<crate::context::EventRuntime, ToolkitError> {
        self.0.runtime.upgrade().ok_or_else(stale_err)
    }

    fn check_widget(&self, widget: &WidgetState) -> Result<(), ToolkitError> {
        widget.ensure_ancestry_live()?;
        let display = widget.get_display().map_err(source_error)?;
        let bound = widget.tooltip_service()?.is_some_and(|s| Rc::ptr_eq(&s.0, &self.0));
        if self.0.display.is_closed() || display != self.0.display || !bound { return Err(stale_err()); }
        Ok(())
    }

    pub fn handle_event(&self, event: &crate::gdk_event::GdkEvent) {
        use crate::gdk_event::GdkEventType as T;
        let kind = event.get_event_type();
        let relevant = matches!(kind,
            T::EnterNotify | T::LeaveNotify | T::ButtonPress | T::DoubleButtonPress
            | T::TripleButtonPress | T::KeyPress | T::DragEnter | T::GrabBroken
            | T::MotionNotify | T::TouchUpdate | T::Scroll
        );
        if !relevant || !self.tooltips_enabled(event) { return; }
        let found = self.find_topmost_widget(event);
        if self.0.keyboard_mode.get() {
            let Some(widget) = self.0.keyboard_widget.borrow().clone().and_then(|w| w.upgrade()) else { return };
            let (x, y) = found.as_ref().map_or((0, 0), |(_, x, y)| (*x, *y));
            match self.run_requery_at(&widget, x, y).map(|r| r.0) {
                Ok(Some(_)) => self.start_delay(),
                Ok(None) => self.hide_tooltip(),
                Err(e) => self.record(Err(e)),
            }
            return;
        }
        let Some((widget, x, y)) = found else {
            if self.0.active.get() { self.hide_tooltip(); }
            return;
        };
        match kind {
            T::ButtonPress | T::DoubleButtonPress | T::TripleButtonPress
            | T::KeyPress | T::DragEnter | T::GrabBroken | T::Scroll => self.hide_tooltip(),
            T::MotionNotify | T::EnterNotify | T::LeaveNotify if self.0.active.get() => {
                let tip_area = self.0.tooltip.tip_area();
                let (supplier, x, y) = match self.run_requery_at(&widget, x, y) {
                    Ok(r) => r,
                    Err(e) => { self.record(Err(e)); return; }
                };
                let mut hide = kind == T::LeaveNotify;
                if self.is_visible() {
                    let cur = self.tooltip_widget();
                    hide |= match (supplier.as_ref(), cur.as_ref()) {
                        (Some(s), Some(c)) => !s.shares_state_with(c),
                        (None, None) => false,
                        _ => true,
                    };
                }
                if let Some(area) = tip_area {
                    hide |= !(x >= area.x && y >= area.y
                        && i64::from(x) < i64::from(area.x) + i64::from(area.width)
                        && i64::from(y) < i64::from(area.y) + i64::from(area.height));
                }
                if hide { self.hide_tooltip(); } else { self.start_delay(); }
            }
            T::MotionNotify | T::EnterNotify | T::LeaveNotify => {
                self.0.active.set(true);
                self.start_delay();
            }
            _ => {}
        }
    }

    fn tooltips_enabled(&self, event: &crate::gdk_event::GdkEvent) -> bool {
        let Some(dev) = event.get_source_device() else { return false };
        if dev.get_source() == crate::gdk_device::GdkInputSource::Touchscreen || dev.get_display() != self.0.display {
            return false;
        }
        self.runtime().ok().and_then(|rt| rt.get_event_widget(event))
            .is_none_or(|w| w.setting_boolean("gtk-enable-tooltips", true))
    }

    fn find_topmost_widget(&self, event: &crate::gdk_event::GdkEvent) -> Option<(WidgetState, i32, i32)> {
        let runtime = self.runtime().ok()?;
        let w = runtime.get_event_widget(event)?;
        let pt = runtime.event_coordinates().point(event, &w).ok()?;
        let (mut widget, mut x, mut y) = (w, pt.x as i32, pt.y as i32);
        while let Some((child, cx, cy)) = child_at(&widget, x, y) {
            (widget, x, y) = (child, cx, cy);
        }
        let alloc = widget.allocation();
        (x >= 0 && x < alloc.width && y >= 0 && y < alloc.height).then_some((widget, x, y))
    }

    fn run_requery_at(&self, origin: &WidgetState, mut x: i32, mut y: i32) -> Result<(Option<WidgetState>, i32, i32), ToolkitError> {
        let tooltip = &self.0.tooltip;
        tooltip.reset().map_err(content_error)?;
        let keyboard = self.0.keyboard_mode.get();
        let (mut current, mut supplier) = (Some(origin.clone()), None);
        while let Some(w) = current {
            if w.get_has_tooltip() && w.emit_query_tooltip(x, y, keyboard, tooltip)? {
                supplier = Some(w);
                break;
            }
            let parent = w.checked_container_parent()?;
            if let Some(p) = &parent && let Some(pos) = w.translate_coordinates(p, x, y)? {
                (x, y) = pos;
            }
            current = parent;
        }
        if !tooltip.custom_was_reset() {
            tooltip.set_custom(None).map_err(content_error)?;
        }
        Ok((supplier, x, y))
    }

    fn start_delay(&self) {
        if self.is_visible() { return; }
        drop(self.0.popup_timer.take());
        let delay = if self.0.browse_mode.get() { TOOLTIP_BROWSE_TIMEOUT_MS } else { TOOLTIP_HOVER_TIMEOUT_MS };
        let weak = Rc::downgrade(&self.0);
        match self.timeout(delay, move || {
            if let Some(inner) = weak.upgrade() {
                let svc = WidgetTooltipService(inner);
                drop(svc.0.popup_timer.take());
                let res = svc.show_tooltip();
                svc.record(res);
            }
        }) {
            Ok(t) => drop(self.0.popup_timer.replace(Some(t))),
            Err(e) => self.record(Err(e)),
        }
    }

    fn timeout(&self, ms: u64, cb: impl FnMut() + 'static) -> Result<crate::context::RuntimeTimer, ToolkitError> {
        self.runtime()?.timing_service().and_then(|s| s.upgrade())
            .ok_or_else(missing_service_err)?
            .timeout(ms, cb).map_err(ToolkitError::from_source)
    }

    fn show_tooltip(&self) -> Result<(), ToolkitError> {
        let (origin, x, y, device) = if self.0.keyboard_mode.get() {
            let Some(w) = self.0.keyboard_widget.borrow().clone().and_then(|w| w.upgrade()) else { return Ok(()) };
            (w, -1, -1, None)
        } else {
            let Some(ev) = self.pointer_motion_event()? else { return Ok(()) };
            let dev = ev.get_source_device();
            let Some((w, x, y)) = self.find_topmost_widget(&ev) else { return Ok(()) };
            (w, x, y, dev)
        };
        let Some(supplier) = self.run_requery_at(&origin, x, y)?.0 else { return Ok(()) };
        let window = match self.current_window() {
            Some(w) => w,
            None => {
                let w = supplier.get_tooltip_window().unwrap_or_else(|| self.0.window.clone());
                self.0.current_window.replace(Some(w.downgrade()));
                w
            }
        };
        self.0.tooltip_widget.replace(Some(supplier.downgrade()));
        self.0.browse_mode.set(true);
        drop(self.0.browse_timer.take());
        self.watch_anchor(&supplier, &window, device.as_ref())?;
        self.schedule_placement(supplier, window, device)
    }

    fn watch_anchor(
        &self,
        widget: &WidgetState,
        window: &crate::window::Window,
        device: Option<&crate::gdk_device::GdkDevice>,
    ) -> Result<(), ToolkitError> {
        drop(self.0.anchor_watch.take());
        let parent = widget.get_toplevel()?.get_window().ok_or_else(stale_err)?;
        let (weak, anchor, popup, dev) = (Rc::downgrade(&self.0), widget.downgrade(), window.downgrade(), device.cloned());
        let reposition = Rc::new(move || {
            let (Some(inner), Some(w), Some(win)) = (weak.upgrade(), anchor.upgrade(), popup.upgrade()) else { return };
            let svc = WidgetTooltipService(inner);
            if win.widget().is_destroyed()
                || !w.is_effectively_visible()
                || !svc.tooltip_widget().is_some_and(|c| c.shares_state_with(&w))
                || !svc.current_window().is_some_and(|c| c.widget().shares_state_with(&win.widget()))
            {
                return;
            }
            svc.record(svc.schedule_placement(w, win, dev.clone()));
        });
        let (cb1, cb2, cb3) = (reposition.clone(), reposition.clone(), reposition.clone());
        let allocation = widget.connect_size_allocate(move |_| cb1())?;
        let scale = widget.connect_scale_changed(move |_| cb2());
        let (previous, source) = (Cell::new(None), parent.native_window().id());
        let configure = parent.connect_event(move |ev| {
            if let crate::x11::X11EventKind::Configure { window, geometry, .. } = ev.kind
                && window == source && previous.replace(Some(geometry)) != Some(geometry)
            {
                cb3();
            }
        });
        let screen = widget.bound_native_screen().map_err(ToolkitError::from_source)?;
        let monitors = screen.as_ref().map(|s| s.connect_monitors_changed(move |_| reposition()));
        let weak = Rc::downgrade(&self.0);
        let retire = Rc::new(move || {
            if let Some(inner) = weak.upgrade() { WidgetTooltipService(inner).hide_tooltip(); }
        });
        let r1 = retire.clone();
        let lifecycle = widget.connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed)
                || matches!(c, WidgetChange::Visible(p) | WidgetChange::ChildVisible(p) if !p.current)
            { r1(); }
        })?;
        let popup_lifecycle = window.widget().connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) || matches!(c, WidgetChange::Visible(p) if !p.current) {
                retire();
            }
        })?;
        self.0.anchor_watch.replace(Some(TooltipAnchorWatch {
            widget: widget.downgrade(), scale, allocation, parent, configure, lifecycle,
            popup: window.downgrade(), popup_lifecycle, screen, monitors,
        }));
        Ok(())
    }

    fn pointer_motion_event(&self) -> Result<Option<crate::gdk_event::GdkEvent>, ToolkitError> {
        use crate::gdk_event::{GdkEvent, GdkEventPayload, GdkEventPoint, GdkEventType, GdkEventWindow, GdkPointerEvent};
        let Some(dev) = self.0.display.native_display()
            .and_then(|d| d.get_default_seat()).and_then(|s| s.get_pointer())
        else { return Ok(None) };
        let Some(crate::gdk_device::GdkDeviceWindowAt { window, x, y, .. }) =
            dev.get_window_at_position().map_err(ToolkitError::from_source)?
        else { return Ok(None) };
        let (screen, _, _) = dev.get_position().map_err(ToolkitError::from_source)?;
        let mut ev = GdkEvent::new(GdkEventType::MotionNotify);
        let pointer = GdkPointerEvent {
            position: GdkEventPoint { x: f64::from(x), y: f64::from(y) },
            device: Some(dev.clone()),
            ..Default::default()
        };
        let win = GdkEventWindow::new(window, screen, None, None, 0).map_err(ToolkitError::from_source)?;
        ev.set_payload(GdkEventPayload::Motion { pointer, is_hint: false }).map_err(ToolkitError::from_source)?;
        ev.set_window(Some(win)).map_err(ToolkitError::from_source)?;
        ev.set_source_device(&dev).map_err(ToolkitError::from_source)?;
        Ok(Some(ev))
    }

    fn schedule_placement(
        &self,
        widget: WidgetState,
        window: crate::window::Window,
        device: Option<crate::gdk_device::GdkDevice>,
    ) -> Result<(), ToolkitError> {
        let context = self.runtime()?.context();
        let generation = crate::identity::OwnerId::new();
        self.0.placement_generation.set(generation);
        if self.0.creating.get() {
            drop(self.0.deferred.replace(Some(DeferredPlacement {
                widget: widget.downgrade(), window: window.downgrade(), device, generation,
            })));
            return Ok(());
        }
        self.spawn_placement(&context, widget, window, device, generation);
        Ok(())
    }

    fn spawn_placement(
        &self,
        context: &crate::context::MainContext,
        widget: WidgetState,
        window: crate::window::Window,
        device: Option<crate::gdk_device::GdkDevice>,
        generation: crate::identity::OwnerId,
    ) {
        if let Some(prev) = self.0.placement.take() { context.cancel(prev); }
        let weak = Rc::downgrade(&self.0);
        let id = context.spawn_local(async move {
            if let Some(inner) = weak.upgrade() {
                let svc = WidgetTooltipService(inner);
                let res = svc.place(&widget, &window, device.as_ref(), generation).await;
                svc.record(res);
            }
        });
        self.0.placement.replace(Some(id));
    }

    fn resume_deferred(&self) -> bool {
        let Some(next) = self.0.deferred.take() else { return false };
        if next.generation != self.0.placement_generation.get() { return true; }
        let (Some(w), Some(win)) = (next.widget.upgrade(), next.window.upgrade()) else { return true };
        match self.runtime() {
            Ok(rt) => self.spawn_placement(&rt.context(), w, win, next.device, next.generation),
            Err(e) => self.record(Err(e)),
        }
        true
    }

    async fn place(
        &self,
        widget: &WidgetState,
        window: &crate::window::Window,
        device: Option<&crate::gdk_device::GdkDevice>,
        generation: crate::identity::OwnerId,
    ) -> Result<(), ToolkitError> {
        use crate::gdk_window::{GdkAnchorHints, GdkGravity, GdkWindowTypeHint};
        let current = || {
            self.0.placement_generation.get() == generation
                && !widget.is_destroyed() && !window.widget().is_destroyed()
        };
        if !current() { return Ok(()); }
        let toplevel = widget.get_toplevel()?;
        if window.widget().shares_state_with(&self.0.window.widget()) {
            window.widget().set_label_render_services(toplevel.effective_label_render_services()?)?;
            window.widget().set_font_map(toplevel.get_font_map().as_ref())?;
            window.widget().set_font_options(toplevel.get_font_options().as_ref())?;
        }
        let parent = toplevel.get_window().ok_or_else(stale_err)?;
        let popup = match window.widget().get_window() {
            Some(p) => p,
            None => {
                self.0.creating.set(true);
                let creation = PopupCreation(Rc::downgrade(&self.0));
                let created = self.create_popup(window, &parent).await;
                drop(creation);
                if self.resume_deferred() { return Ok(()); }
                let popup = created?;
                if !current() { return Ok(()); }
                popup
            }
        };
        if window.widget().shares_state_with(&self.0.window.widget()) {
            popup.set_type_hint(GdkWindowTypeHint::Tooltip).await.map_err(ToolkitError::from_source)?;
        }
        let (x, y) = widget.translate_coordinates(&toplevel, 0, 0)?.ok_or_else(stale_err)?;
        let csize = cursor_size(widget, &parent);
        let pad = device.map_or(TOOLTIP_ANCHOR_PADDING, |_| TOOLTIP_ANCHOR_PADDING.max(csize - TOOLTIP_CURSOR_ALLOWANCE));
        let mut anchor = crate::geometry::GdkRectangle {
            x: x - pad, y: y - pad,
            width: widget.allocated_width() + pad * 2,
            height: widget.allocated_height() + pad * 2,
        };
        let mut dx = 0;
        if let Some(dev) = device {
            let ptr = parent.get_device_position(dev).await.map_err(ToolkitError::from_source)?;
            if anchor.height > TOOLTIP_MAX_ICON_SIZE + TOOLTIP_ICON_PADDING {
                anchor = crate::geometry::GdkRectangle {
                    x: ptr.x - TOOLTIP_ANCHOR_PADDING, y: ptr.y - TOOLTIP_ANCHOR_PADDING,
                    width: csize, height: csize,
                };
            } else {
                let dist = ptr.x - (anchor.x + anchor.width / 2);
                if dist > TOOLTIP_MAX_POINTER_DISTANCE { dx = dist - TOOLTIP_MAX_POINTER_DISTANCE; }
                else if dist < -TOOLTIP_MAX_POINTER_DISTANCE { dx = dist + TOOLTIP_MAX_POINTER_DISTANCE; }
            }
        }
        popup.set_transient_for(Some(&parent)).await.map_err(ToolkitError::from_source)?;
        let (_, nat) = window.widget().get_preferred_size().map_err(ToolkitError::from_source)?;
        popup.resize(f64::from(nat.width.max(1)), f64::from(nat.height.max(1))).await.map_err(ToolkitError::from_source)?;
        let hints = GdkAnchorHints::FLIP_Y.union(GdkAnchorHints::SLIDE_X);
        popup.move_to_rect(anchor, GdkGravity::South, GdkGravity::North, hints, dx, 0)
            .await.map_err(ToolkitError::from_source)?;
        let geom = popup.get_geometry().await.map_err(ToolkitError::from_source)?;
        let scale = popup.get_scale_factor();
        let extent = |phys: u16| {
            scale.unscale_edge(i64::from(phys)).ok()
                .and_then(|l| i32::try_from(l).ok()).ok_or_else(stale_err)
        };
        let alloc = crate::geometry::GdkRectangle {
            x: 0, y: 0, width: extent(geom.native.geometry.width)?, height: extent(geom.native.geometry.height)?,
        };
        if !current() { return Ok(()); }
        window.widget().size_allocate_with_baseline(alloc, crate::widget_layout::NO_WIDGET_BASELINE)
            .map_err(ToolkitError::from_source)?;
        window.widget().show()?;
        if !current() { return Ok(()); }
        window.widget().map().await.map_err(ToolkitError::from_source)?;
        Ok(())
    }

    async fn create_popup(
        &self,
        window: &crate::window::Window,
        parent: &crate::gdk_window::GdkWindow,
    ) -> Result<crate::gdk_window::GdkWindow, ToolkitError> {
        let (_, nat) = window.widget().get_preferred_size().map_err(ToolkitError::from_source)?;
        let scale = parent.get_scale_factor();
        let phys = |l: i32| {
            scale.snap_edge(i64::from(l.max(1))).ok()
                .and_then(|e| u16::try_from(e.max(1)).ok()).ok_or_else(stale_err)
        };
        let geom = crate::x11::X11WindowGeometry { x: 0, y: 0, width: phys(nat.width)?, height: phys(nat.height)? };
        let popup = crate::window::WindowNative::create_popup(window, parent, geom, crate::x11::X11EventMask::DEFAULT)
            .await.map_err(ToolkitError::from_source)?;
        let native = popup.adapter().native_window();
        self.runtime()?.register_owned_native_window(&native, &window.widget()).await.map_err(ToolkitError::from_source)?;
        drop(self.0.native_popup.replace(Some(popup)));
        Ok(native)
    }

    fn hide_tooltip(&self) {
        self.0.placement_generation.set(crate::identity::OwnerId::new());
        drop(self.0.anchor_watch.take());
        drop(self.0.deferred.take());
        if let Some(id) = self.0.placement.take().filter(|_| !self.0.creating.get())
            && let Some(rt) = self.0.runtime.upgrade()
        {
            rt.context().cancel(id);
        }
        drop(self.0.popup_timer.take());
        self.0.tooltip_widget.replace(None);
        let Some(window) = self.0.current_window.replace(None) else { return };
        if self.0.keyboard_mode.get() {
            drop(self.0.browse_timer.take());
        } else if self.0.browse_timer.borrow().is_none() {
            let weak = Rc::downgrade(&self.0);
            match self.timeout(TOOLTIP_BROWSE_DISABLE_TIMEOUT_MS, move || {
                if let Some(inner) = weak.upgrade() {
                    inner.browse_mode.set(false);
                    drop(inner.browse_timer.take());
                }
            }) {
                Ok(t) => drop(self.0.browse_timer.replace(Some(t))),
                Err(e) => self.record(Err(e)),
            }
        }
        if let Some(win) = window.upgrade().filter(|w| !w.widget().is_destroyed()) {
            self.record(win.widget().hide().map_err(ToolkitError::from));
            if let Ok(rt) = self.runtime() {
                rt.context().spawn_local(async move { let _ = win.widget().unmap().await; });
            }
        }
    }

    pub(super) fn hide_for_widget(&self, widget: &WidgetState) {
        if self.tooltip_widget().is_some_and(|c| c.shares_state_with(widget)) { self.hide_tooltip(); }
    }

    pub fn trigger_tooltip_query(&self) -> Result<(), ToolkitError> {
        if self.0.display.is_closed() { return Err(stale_err()); }
        if let Some(ev) = self.pointer_motion_event()? { self.handle_event(&ev); }
        Ok(())
    }

    pub(super) fn queue_tooltip_query(&self) {
        if self.0.query_queued.replace(true) { return; }
        let Ok(rt) = self.runtime() else { self.0.query_queued.set(false); return; };
        let weak = Rc::downgrade(&self.0);
        rt.context().post(move || {
            if let Some(inner) = weak.upgrade() {
                inner.query_queued.set(false);
                let svc = WidgetTooltipService(inner);
                let res = svc.trigger_tooltip_query();
                svc.record(res);
            }
        });
    }

    pub fn toggle(&self, widget: &WidgetState) -> Result<(), ToolkitError> {
        self.check_widget(widget)?;
        let on = !self.0.keyboard_mode.get();
        self.0.keyboard_mode.set(on);
        if on {
            self.0.keyboard_widget.replace(Some(widget.downgrade()));
            self.focus_in(widget)
        } else {
            self.0.keyboard_widget.replace(None);
            self.hide_tooltip();
            Ok(())
        }
    }

    pub fn focus_out(&self, _: &WidgetState) {
        if !self.0.keyboard_mode.get() { return; }
        self.0.keyboard_widget.replace(None);
        self.hide_tooltip();
    }

    pub fn focus_in(&self, widget: &WidgetState) -> Result<(), ToolkitError> {
        if !self.0.keyboard_mode.get() || self.0.display.is_closed() { return Ok(()); }
        self.check_widget(widget)?;
        let Some((x, y)) = (self.0.position)(widget)? else { return Ok(()) };
        self.0.keyboard_widget.replace(Some(widget.downgrade()));
        let Some(supplier) = self.run_requery_at(widget, x, y)?.0 else {
            self.hide_tooltip();
            return Ok(());
        };
        if self.current_window().is_none() {
            let win = supplier.get_tooltip_window().unwrap_or_else(|| self.0.window.clone());
            self.0.current_window.replace(Some(win.downgrade()));
        }
        self.show_tooltip()
    }
}

fn cursor_size(widget: &WidgetState, window: &crate::gdk_window::GdkWindow) -> i32 {
    let configured = widget.setting_integer("gtk-cursor-theme-size", 0);
    if configured > 0 { return i32::try_from(configured).unwrap_or(i32::MAX); }
    window.native_display().native_desktop()
        .and_then(|d| d.get_default_cursor_size().ok())
        .and_then(|(w, _)| i32::try_from(w).ok())
        .unwrap_or(TOOLTIP_CURSOR_ALLOWANCE)
}

fn child_at(widget: &WidgetState, x: i32, y: i32) -> Option<(WidgetState, i32, i32)> {
    let children = widget.capture_owning_body().ok()?.all_children().ok()?;
    children.iter().find_map(|c| {
        let child = c.widget_state();
        if !child.is_drawable() { return None; }
        let (cx, cy) = widget.translate_coordinates(&child, x, y).ok()??;
        let a = child.allocation();
        (cx >= 0 && cx < a.width && cy >= 0 && cy < a.height).then_some((child, cx, cy))
    })
}

impl WidgetState {
    pub fn bind_tooltip_service(&self, service: Option<&WidgetTooltipService>) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if let Some(svc) = service
            && (svc.0.display.is_closed() || self.get_display().map_err(source_error)? != svc.0.display)
        {
            return Err(stale_err());
        }
        let retired = std::mem::replace(&mut self.inner.tooltip.borrow_mut().service, service.cloned());
        if let Some(ret) = retired.filter(|r| service.is_none_or(|s| !Rc::ptr_eq(&r.0, &s.0))) {
            ret.hide_for_widget(self);
        }
        Ok(())
    }

    pub(super) fn tooltip_service(&self) -> Result<Option<WidgetTooltipService>, ToolkitError> {
        let mut current = Some(self.clone());
        while let Some(w) = current {
            w.ensure_live()?;
            if let Some(svc) = w.inner.tooltip.borrow().service.clone() { return Ok(Some(svc)); }
            current = w.checked_container_parent()?;
        }
        let Some(rt) = self.tooltip_runtime() else { return Ok(None) };
        let Some(display) = self.get_display().ok() else { return Ok(None) };
        Ok(rt.tooltip_service().filter(|s| s.0.display == display)
            .or_else(|| rt.display_tooltip_service(&display)))
    }

    fn tooltip_runtime(&self) -> Option<crate::context::EventRuntime> {
        match self.current_event_runtime() {
            Ok(Some(rt)) => Some(rt),
            _ => self.containing_window().ok()??.decoration_runtime(),
        }
    }

    pub fn trigger_tooltip_query(&self) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        self.tooltip_service()?.ok_or_else(missing_service_err)?.trigger_tooltip_query()
    }

    fn queue_tooltip_query(&self) {
        if let Ok(Some(svc)) = self.tooltip_service() { svc.queue_tooltip_query(); }
    }

    pub fn show_help(&self, kind: WidgetHelpType) -> Result<bool, ToolkitError> {
        self.ensure_live()?;
        let req = WidgetHelpRequest { widget: self.clone(), kind };
        Ok(self.inner.navigation.show_help.emit_handled(&req).is_some()
            || self.inner.class.show_help(&req)?
            || self.inner.navigation.show_help_after.emit_handled(&req).is_some())
    }

    pub fn show_help_default(&self, kind: WidgetHelpType) -> Result<bool, ToolkitError> {
        self.ensure_live()?;
        if kind == WidgetHelpType::WhatsThis { return Ok(false); }
        let service = match self.tooltip_service()? {
            Some(s) => s,
            None => self.tooltip_runtime().zip(self.get_display().ok())
                .and_then(|(rt, disp)| {
                    let env = self.containing_window().ok().flatten().map(|w| w.environment());
                    rt.create_display_tooltip_service(&disp, env.as_ref())
                })
                .ok_or_else(missing_service_err)?,
        };
        service.toggle(self)?;
        Ok(true)
    }

    pub fn peek_accessible(&self) -> Option<crate::accessibility::Accessible> {
        self.inner.styling.accessible.borrow().clone()
    }

    pub fn get_accessible(&self) -> Result<crate::accessibility::Accessible, ToolkitError> {
        self.inner.class.get_accessible(self)
    }

    pub fn get_accessible_default(&self) -> Result<crate::accessibility::Accessible, ToolkitError> {
        if let Some(acc) = self.peek_accessible() { return Ok(acc); }
        if self.inner.styling.creating_accessible.replace(true) {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget accessible: creating"));
        }
        let _creating = WidgetStyleCreation(&self.inner.styling.creating_accessible);
        let meta = self.style_class();
        let acc = meta.0.accessible_type.borrow().clone().create()?;
        acc.set_widget(Some(self))?;
        acc.connect_widget_destroyed()?;
        let set_role = |acc: &crate::accessibility::Accessible| {
            let role = meta.0.accessible_role.get();
            if role != crate::accessibility::AccessibleRole::INVALID { acc.set_role(role); }
        };
        set_role(&acc);
        self.inner.styling.accessible.replace(Some(acc.clone()));
        acc.initialize(self)?;
        set_role(&acc);
        Ok(acc)
    }
}
