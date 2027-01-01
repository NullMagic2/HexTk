//! Module: hex_toolkit::widget::native
//! Purpose: WidgetState native realization, windows, screens, input masks and parenting.
//! Provenance: GTK3.24.52 gtkwidget (LGPL-2.0-or-later) / GLib 2.84 gsignal (LGPL-2.1-or-later).

use super::*;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_desktop::{GdkDisplay, GdkNativeDisplay, GdkNativeScreen};
use crate::gdk_window::{GdkWindow, GdkWindowError, GdkWindowRegion};
use crate::x11::X11Request;

fn native_err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Native, kind, msg)
}
fn wrong_window() -> ToolkitError { native_err(ErrorKind::Native, "widget native: wrong window") }
fn missing_window() -> ToolkitError { native_err(ErrorKind::NotFound, "widget native: missing window") }
fn stale_op() -> ToolkitError { native_err(ErrorKind::Stale, "widget native: stale operation") }
fn not_realized() -> ToolkitError { native_err(ErrorKind::InvalidArgument, "widget native: not realized") }
fn already_realized() -> ToolkitError { native_err(ErrorKind::AlreadyAttached, "widget native: already realized") }
fn sync_timeout() -> ToolkitError { native_err(ErrorKind::InvalidArgument, "widget native: synchronous timeout") }
fn unavail_err() -> WidgetError {
    ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget: hierarchy unavailable")
}
fn coordinate_range() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Window, ErrorKind::InvalidGeometry, "gdk window: coordinate range")
}
fn is_missing_window(err: &ToolkitError) -> bool {
    let s = format!("{err:?}");
    s.contains("MissingWindow") || s.contains("missing window")
}

#[derive(Default)]
pub(super) struct WidgetNativeState {
    pub(super) invisible_root: Option<crate::invisible::WeakInvisible>,
    screen_observer: Option<WidgetScreenObserver>,
    scale_observer: Option<WidgetWindowScaleObserver>,
    screen: Option<GdkNativeScreen>,
    window: Option<GdkWindow>,
    parent_window: Option<GdkWindow>,
    has_window: bool,
    support_multidevice: bool,
    pub(super) realized: bool,
    pub(super) mapped: bool,
    in_reparent: bool,
    pub(super) registered: Vec<WidgetNativeRegistration>,
    pub(super) draw_error: Option<ToolkitError>,
    shapes: WidgetShapes,
}

pub(super) struct WidgetNativeRegistration {
    window: GdkWindow,
    owner: Rc<WeakWidgetState>,
    draw: HandlerId,
}

pub(super) fn retire_widget_windows(windows: Vec<WidgetNativeRegistration>) {
    for reg in windows {
        reg.window.disconnect_draw(reg.draw);
        if reg.window.get_user_data()
            .and_then(|d| d.downcast::<WeakWidgetState>().ok())
            .is_some_and(|cur| Rc::ptr_eq(&cur, &reg.owner))
        {
            reg.window.set_user_data(None);
        }
    }
}

impl Drop for WidgetNativeState {
    fn drop(&mut self) { retire_widget_windows(std::mem::take(&mut self.registered)); }
}

fn body_children(body: Option<crate::widget_object::OwnedWidget>) -> Result<Vec<WidgetState>, WidgetError> {
    let Some(body) = body else { return Ok(Vec::new()) };
    Ok(body.all_children().map_err(|_| unavail_err())?.iter().map(|c| c.widget_state()).collect())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WidgetShapeKind {
    Bounding,
    Input,
}

#[derive(Default)]
struct WidgetShapes {
    bounding: Option<GdkWindowRegion>,
    input: Option<GdkWindowRegion>,
}

struct WidgetWindowScaleObserver {
    window: GdkWindow,
    handler: HandlerId,
}
impl Drop for WidgetWindowScaleObserver {
    fn drop(&mut self) { self.window.disconnect_scale_changed(self.handler); }
}

#[derive(Clone)]
pub struct WidgetScaleChange {
    pub widget: WidgetState,
    pub previous: crate::scaling::ScaleFactor,
    pub current: crate::scaling::ScaleFactor,
}

pub(super) struct WidgetScaleObservation {
    scale: Cell<crate::scaling::ScaleFactor>,
    notified: Cell<i32>,
    fractional_notified: Cell<crate::scaling::ScaleFactor>,
    changed: Signal<WidgetScaleChange>,
    dirty: Cell<bool>,
    failure: RefCell<Option<ToolkitError>>,
}

impl Default for WidgetScaleObservation {
    fn default() -> Self {
        Self {
            scale: Cell::new(crate::scaling::ScaleFactor::default()),
            notified: Cell::new(1),
            fractional_notified: Cell::new(crate::scaling::ScaleFactor::default()),
            changed: Signal::new(),
            dirty: Cell::new(false),
            failure: RefCell::new(None),
        }
    }
}

impl WidgetState {
    pub fn input_shape_combine_region(&self, region: Option<&GdkWindowRegion>) -> Result<(), ToolkitError> {
        if self.is_destroyed() { return Err(native_err(ErrorKind::Destroyed, "widget shape: destroyed")); }
        self.replace_widget_shape(WidgetShapeKind::Input, region)
    }

    pub fn shape_region(&self, kind: WidgetShapeKind) -> Option<GdkWindowRegion> {
        let native = self.inner.native.borrow();
        match kind {
            WidgetShapeKind::Bounding => native.shapes.bounding.clone(),
            WidgetShapeKind::Input => native.shapes.input.clone(),
        }
    }

    fn replace_widget_shape(&self, kind: WidgetShapeKind, region: Option<&GdkWindowRegion>) -> Result<(), ToolkitError> {
        let prev = {
            let mut native = self.inner.native.borrow_mut();
            if !native.has_window { return Err(native_err(ErrorKind::Native, "widget shape: own window required")); }
            let slot = match kind {
                WidgetShapeKind::Bounding => &mut native.shapes.bounding,
                WidgetShapeKind::Input => &mut native.shapes.input,
            };
            std::mem::replace(slot, region.cloned())
        };
        drop(prev);
        self.apply_widget_shape(kind)
    }

    fn apply_widget_shape(&self, kind: WidgetShapeKind) -> Result<(), ToolkitError> {
        let (window, region) = {
            let native = self.inner.native.borrow();
            let region = match kind {
                WidgetShapeKind::Bounding => native.shapes.bounding.clone(),
                WidgetShapeKind::Input => native.shapes.input.clone(),
            };
            (native.has_window.then(|| native.window.clone()).flatten(), region)
        };
        let Some(window) = window.filter(|w| !w.is_destroyed()) else { return Ok(()) };
        if self.is_destroyed() { return Ok(()); }
        let native_kind = match kind {
            WidgetShapeKind::Bounding => crate::x11::X11ShapeKind::Bounding,
            WidgetShapeKind::Input => crate::x11::X11ShapeKind::Input,
        };
        drop(window.queue_shape(native_kind, region.as_ref().map(|r| r.rectangles()), 0.0, 0.0)
            .map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::Native, format!("widget shape: native: {:?}", Box::new(e))))?);
        Ok(())
    }

    fn unrealize_widget_shapes(&self) -> Result<(), ToolkitError> {
        let (b, i) = { let n = self.inner.native.borrow(); (n.shapes.bounding.is_some(), n.shapes.input.is_some()) };
        if b { self.replace_widget_shape(WidgetShapeKind::Bounding, None)?; }
        if i { self.replace_widget_shape(WidgetShapeKind::Input, None)?; }
        Ok(())
    }

    fn native_button_owner(&self) -> Option<Button> {
        self.inner.styling.button.borrow().clone()?.upgrade()
    }

    fn native_event_button(&self) -> Option<Button> {
        self.native_button_owner().filter(|b| b.inner.native_event_window.borrow().is_some())
    }

    pub fn get_window(&self) -> Option<GdkWindow> { self.inner.native.borrow().window.clone() }
    pub fn get_support_multidevice(&self) -> bool { self.inner.native.borrow().support_multidevice }
    pub fn get_has_window(&self) -> bool { self.inner.native.borrow().has_window }
    pub fn get_realized(&self) -> bool { self.inner.native.borrow().realized }
    pub fn get_mapped(&self) -> bool { self.inner.native.borrow().mapped }
    pub fn is_drawable(&self) -> bool { self.is_visible() && self.get_mapped() && !self.is_destroyed() }

    pub(super) fn realized_window(&self) -> Result<GdkWindow, ToolkitError> {
        self.ensure_live()?;
        let native = self.inner.native.borrow();
        if !native.realized { return Err(not_realized()); }
        native.window.clone().ok_or_else(missing_window)
    }

    fn raster_window(&self) -> Result<Option<GdkWindow>, ToolkitError> {
        match self.realized_window() {
            Err(ref e) if is_missing_window(e) => {
                if self.in_raster_toplevel() { Ok(None) } else { Err(missing_window()) }
            }
            res => res.map(Some),
        }
    }

    fn own_raster_window(&self) -> Result<Option<GdkWindow>, ToolkitError> {
        if !self.get_has_window() { Ok(None) } else { self.raster_window() }
    }

    pub(crate) fn in_raster_toplevel(&self) -> bool {
        self.containing_window().ok().flatten()
            .is_some_and(|w| w.is_offscreen() && w.widget().get_window().is_none())
    }

    fn raster_fallback(&self, error: &ToolkitError) -> bool {
        let s = format!("{error:?}");
        (is_missing_window(error) || s.contains("WrongWindow") || s.contains("wrong window"))
            && self.in_raster_toplevel()
    }

    pub fn set_support_multidevice(&self, enabled: bool) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        let window = {
            let mut n = self.inner.native.borrow_mut();
            n.support_multidevice = enabled;
            n.realized.then(|| n.window.clone()).flatten()
        };
        if let Some(w) = window { w.set_support_multidevice(enabled); }
        Ok(())
    }

    pub fn set_window(&self, window: Option<GdkWindow>) -> Result<(), ToolkitError> {
        self.replace_native_window(window, true)
    }

    fn replace_native_window(&self, window: Option<GdkWindow>, notify: bool) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        let same = match (self.get_window(), &window) {
            (None, None) => true,
            (Some(a), Some(b)) => a.shares_object_with(b),
            _ => false,
        };
        if same { return Ok(()); }
        if let Some(w) = &window {
            if w.is_destroyed() { return Err(wrong_window()); }
            if let Some(s) = self.bound_native_screen()? && w.get_display() != s.get_display() {
                return Err(wrong_window());
            }
        }
        let observer = window.as_ref().map(|w| {
            let weak = self.downgrade();
            let handler = w.connect_scale_changed(move |_| {
                if let Some(widget) = weak.upgrade().filter(|w| !w.is_destroyed())
                    && let Err(e) = widget.refresh_scale_subtree()
                {
                    widget.inner.scale_observation.failure.replace(Some(e));
                }
            });
            WidgetWindowScaleObserver { window: w.clone(), handler }
        });
        let (old, old_obs) = {
            let mut n = self.inner.native.borrow_mut();
            (std::mem::replace(&mut n.window, window), std::mem::replace(&mut n.scale_observer, observer))
        };
        drop((old, old_obs));
        if notify { self.notify_property("window"); }
        self.refresh_scale_subtree()
    }

    pub fn get_parent_window(&self) -> Result<Option<GdkWindow>, WidgetError> {
        if let Some(w) = self.inner.native.borrow().parent_window.clone() { return Ok(Some(w)); }
        let mut current = self.container_parent();
        while let Some(p) = current {
            if let Some(w) = p.get_window() { return Ok(Some(w)); }
            current = p.container_parent();
        }
        Ok(None)
    }

    pub fn set_parent_window(&self, window: Option<GdkWindow>) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if let (Some(w), Some(s)) = (window.as_ref(), self.bound_native_screen()?)
            && w.get_display() != s.get_display()
        {
            return Err(wrong_window());
        }
        if window.as_ref().is_some_and(|w| w.is_destroyed()) { return Err(wrong_window()); }
        drop(std::mem::replace(&mut self.inner.native.borrow_mut().parent_window, window));
        Ok(())
    }

    pub fn set_has_window(&self, has_window: bool) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        self.inner.native.borrow_mut().has_window = has_window;
        Ok(())
    }

    pub fn set_realized(&self, realized: bool) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        let retired = {
            let mut n = self.inner.native.borrow_mut();
            n.realized = realized;
            if realized { Vec::new() } else { std::mem::take(&mut n.registered) }
        };
        if !realized {
            self.inner.frame.opacity_native.reset();
            retire_widget_windows(retired);
        }
        self.refresh_scale_subtree()
    }

    pub fn set_mapped(&self, mapped: bool) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        {
            let mut n = self.inner.native.borrow_mut();
            if n.mapped == mapped { return Ok(()); }
            n.mapped = mapped;
        }
        self.inner.mapping_changed.emit(&PropertyChange { previous: !mapped, current: mapped });
        Ok(())
    }

    pub fn connect_mapping_changed(&self, cb: impl Fn(&PropertyChange<bool>) + 'static) -> Result<HandlerId, WidgetError> {
        self.connect_live(&self.inner.mapping_changed, cb)
    }
    pub fn disconnect_mapping_changed(&self, id: HandlerId) -> bool { self.inner.mapping_changed.disconnect(id) }

    pub fn realize_default(&self) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if self.get_realized() { return Ok(()); }
        if let Some(button) = self.native_button_owner() { return button.realize_event_window(); }
        if self.get_has_window() { return Err(wrong_window()); }
        self.set_realized(true)?;
        if self.checked_container_parent()?.is_some() {
            self.replace_native_window(self.get_parent_window()?, false)?;
        }
        Ok(())
    }

    pub(crate) fn realize_adopted_window(&self) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if !self.get_has_window() { return Err(wrong_window()); }
        if self.get_window().is_none_or(|w| w.is_destroyed()) { return Err(missing_window()); }
        self.set_realized(true)
    }

    pub(crate) async fn map_container_default(&self) -> Result<Option<X11Request>, ToolkitError> {
        self.change_container_mapping(true).await
    }
    pub(crate) async fn unmap_container_default(&self) -> Result<Option<X11Request>, ToolkitError> {
        self.change_container_mapping(false).await
    }

    async fn change_container_mapping(&self, mapped: bool) -> Result<Option<X11Request>, ToolkitError> {
        self.ensure_live()?;
        if self.get_mapped() == mapped { return Ok(None); }
        let window = self.raster_window()?.filter(|_| self.get_has_window());
        let children = body_children(Some(self.capture_owning_body()?))?;
        self.set_mapped(mapped)?;
        let mut first = if let (false, Some(w)) = (mapped, &window) { Some(w.hide().await?) } else { None };
        for child in &children {
            let req = if !mapped { child.unmap().await? }
                else if child.is_visible() && child.is_child_visible() && !child.get_mapped() { child.map().await? }
                else { None };
            first = first.or(req);
        }
        if let (true, Some(w)) = (mapped, window) {
            if w.is_child_kind() { w.show_unraised().await?; } else { w.show().await?; }
        }
        Ok(first)
    }

    pub(crate) async fn map_default(&self) -> Result<Option<X11Request>, ToolkitError> {
        self.ensure_live()?;
        if self.get_mapped() { return Ok(None); }
        if let Some(b) = self.native_event_button() { return b.map_event_window().await; }
        if !self.get_realized() { return Err(not_realized()); }
        let window = self.own_raster_window()?;
        self.set_mapped(true)?;
        if let Some(button) = self.native_button_owner() {
            for child in button.owned_image_children() {
                let c = child.widget_state();
                if c.is_visible() && c.is_child_visible() && !c.get_mapped() { Box::pin(c.map()).await?; }
            }
        }
        if let Some(w) = window {
            if w.is_child_kind() { w.show_unraised().await?; } else { w.show().await?; }
        }
        Ok(None)
    }

    pub(crate) async fn unmap_default(&self) -> Result<Option<X11Request>, ToolkitError> {
        self.ensure_live()?;
        if !self.get_mapped() { return Ok(None); }
        if let Some(b) = self.native_event_button() { return b.unmap_event_window().await; }
        let window = self.own_raster_window()?;
        self.set_mapped(false)?;
        if let Some(button) = self.native_button_owner() {
            for child in button.owned_image_children() { Box::pin(child.widget_state().unmap()).await?; }
        }
        match window { Some(w) => Ok(Some(w.hide().await?)), None => Ok(None) }
    }

    pub(crate) async fn unrealize_default(&self) -> Result<Option<X11Request>, ToolkitError> {
        self.ensure_live()?;
        if !self.get_realized() { return Ok(None); }
        if let Some(b) = self.native_event_button() { return b.unrealize_event_window().await; }
        self.unrealize_window_default().await
    }

    pub(super) async fn unrealize_window_default(&self) -> Result<Option<X11Request>, ToolkitError> {
        self.ensure_live()?;
        if !self.get_realized() { return Ok(None); }
        if self.get_mapped() { return Err(native_err(ErrorKind::AlreadyAttached, "widget native: already mapped")); }
        for child in body_children(self.capture_owned_body()?)? { child.unrealize().await?; }
        let mut request = None;
        if let Some(w) = self.own_raster_window()? {
            self.unregister_window(&w)?;
            request = w.destroy().await?;
        }
        self.replace_native_window(None, false)?;
        self.clear_selection_registrations();
        self.set_realized(false)?;
        Ok(request)
    }

    pub(super) fn native_or_parent_window(&self) -> Result<Option<GdkWindow>, ToolkitError> {
        self.ensure_live()?;
        match self.get_window() { Some(w) => Ok(Some(w)), None => Ok(self.get_parent_window()?) }
    }

    fn install_native_screen(&self, screen: Option<&GdkNativeScreen>) -> Result<(), ToolkitError> {
        drop(std::mem::replace(&mut self.inner.native.borrow_mut().screen, screen.cloned()));
        self.observe_native_compositing(screen);
        self.refresh_scale_subtree()
    }

    pub fn bind_native_screen(&self, screen: Option<&GdkNativeScreen>) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if self.checked_container_parent()?.is_some() || !self.is_toplevel() { return Err(wrong_window()); }
        if screen.is_some_and(|s| s.get_display().is_closed()) { return Err(stale_op()); }
        if self.inner.native.borrow().invisible_root.clone().is_some_and(|o| !o.matches_screen(screen)) {
            return Err(wrong_window());
        }
        {
            let n = self.inner.native.borrow();
            if n.realized || n.window.is_some() { return Err(already_realized()); }
        }
        self.install_native_screen(screen)
    }

    pub(crate) fn retarget_native_screen(&self, screen: &GdkNativeScreen) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if self.checked_container_parent()?.is_some() || !self.is_toplevel() { return Err(wrong_window()); }
        if screen.get_display().is_closed() { return Err(stale_op()); }
        self.install_native_screen(Some(screen))
    }

    pub(crate) fn adopt_native_screen(&self, screen: &GdkNativeScreen) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if screen.get_display().is_closed() { return Err(stale_op()); }
        if let Some(b) = self.bound_native_screen()? {
            if b.get_display() != screen.get_display() || b.get_root_window() != screen.get_root_window() {
                return Err(wrong_window());
            }
            return Ok(());
        }
        if self.native_or_parent_window()?.is_some_and(|w| w.get_display() != screen.get_display()) {
            return Err(wrong_window());
        }
        self.install_native_screen(Some(screen))
    }

    pub(crate) fn bound_native_screen(&self) -> Result<Option<GdkNativeScreen>, ToolkitError> {
        self.ensure_ancestry_live()?;
        let mut current = Some(self.clone());
        while let Some(w) = current {
            if let Some(s) = w.inner.native.borrow().screen.clone() {
                if s.get_display().is_closed() { return Err(stale_op()); }
                return Ok(Some(s));
            }
            current = w.checked_container_parent()?;
        }
        Ok(None)
    }

    pub(crate) fn retained_native_display(&self) -> Option<GdkDisplay> {
        let n = self.inner.native.borrow();
        n.window.as_ref().map(GdkWindow::get_display).or_else(|| n.screen.as_ref().map(|s| s.get_display()))
    }

    pub fn get_display(&self) -> Result<GdkDisplay, ToolkitError> {
        if let Some(w) = self.native_or_parent_window()? { return Ok(w.get_display()); }
        self.bound_native_screen()?.map(|s| s.get_display()).ok_or_else(missing_window)
    }

    pub fn get_modifier_mask(
        &self,
        keymap: &crate::gdk_keymap::GdkKeymap,
        intent: crate::gdk_keymap::GdkModifierIntent,
    ) -> Result<u32, ToolkitError> {
        let display = match self.get_display() {
            Ok(d) => d,
            Err(ref e) if is_missing_window(e) => keymap.get_display(),
            Err(e) => return Err(e),
        };
        if display != keymap.get_display() { return Err(wrong_window()); }
        if display.is_closed() { return Err(stale_op()); }
        Ok(keymap.get_modifier_mask(intent))
    }

    pub fn get_clipboard(&self, selection: crate::selection_data::SelectionTarget) -> Result<crate::clipboard::Clipboard, ToolkitError> {
        let display = self.get_display().map_err(|e| {
            ToolkitError::message(ErrorDomain::Native, ErrorKind::Native, format!("clipboard: native: {:?}", format!("{e:?}")))
        })?;
        let clipboards = self.services_event_runtime().and_then(|r| r.clipboard_runtime())
            .ok_or_else(|| native_err(ErrorKind::Unavailable, "clipboard: unavailable"))?;
        clipboards.get_for_display(&display, selection)
    }

    pub(crate) fn services_event_runtime(&self) -> Option<crate::context::EventRuntime> {
        if let Some(rt) = self.current_event_runtime().ok().flatten() { return Some(rt); }
        let w = self.containing_window().ok().flatten()?;
        w.environment().native_services().map(|s| s.events).or_else(|| w.decoration_runtime())
    }

    pub fn get_scale_factor(&self) -> Result<crate::scaling::ScaleFactor, ToolkitError> {
        if self.is_destroyed() { return Ok(crate::scaling::ScaleFactor::default()); }
        self.ensure_ancestry_live()?;
        if self.get_realized() { return self.realized_scale_factor(); }
        let root = self.get_toplevel()?;
        if root.get_realized() { return root.realized_scale_factor(); }
        let display = match root.get_display() {
            Ok(d) => d,
            Err(ref e) if is_missing_window(e) => return Ok(crate::scaling::ScaleFactor::default()),
            Err(e) => return Err(e),
        };
        if display.is_closed() { return Err(stale_op()); }
        let window = root.get_window();
        if window.as_ref().is_some_and(|w| w.is_destroyed()) { return Err(stale_op()); }
        let monitor = window.as_ref()
            .and_then(|w| w.native_display().native_desktop())
            .and_then(|d| d.get_monitor(0))
            .or_else(|| root.bound_native_screen().ok().flatten().and_then(|s| s.display_monitor(0)));
        Ok(monitor.map_or_else(crate::scaling::ScaleFactor::default, |m| m.get_scale_factor()))
    }

    fn realized_scale_factor(&self) -> Result<crate::scaling::ScaleFactor, ToolkitError> {
        let Some(w) = self.get_window() else {
            if self.in_raster_toplevel() {
                return self.containing_window()?.map(|w| w.raster_scale_factor()).ok_or_else(missing_window);
            }
            return Err(missing_window());
        };
        if w.is_destroyed() || w.get_display().is_closed() { return Err(stale_op()); }
        Ok(w.get_scale_factor())
    }

    pub fn get_integer_scale_factor(&self) -> Result<i32, ToolkitError> {
        let s = self.get_scale_factor()?;
        i32::try_from(s.numerator().div_ceil(s.denominator())).map_err(|_| coordinate_range())
    }

    pub fn refresh_scale_subtree(&self) -> Result<(), ToolkitError> {
        self.ensure_ancestry_live()?;
        if self.get_realized() && self.get_window().is_none() { return Ok(()); }
        for node in self.subtree()? {
            let w = node.widget;
            let scale = w.get_scale_factor()?;
            let obs = &w.inner.scale_observation;
            if obs.scale.replace(scale) != scale { obs.dirty.set(true); }
            if !obs.dirty.get() { continue; }
            let integer = w.get_integer_scale_factor()?;
            if let Some(ctx) = w.retained_style_context() { ctx.set_scale(integer)?; }
            w.queue_resize()?;
            w.queue_draw()?;
            if obs.notified.replace(integer) != integer { w.notify_property("scale-factor"); }
            if w.is_destroyed() || w.get_scale_factor()? != scale { continue; }
            obs.dirty.set(false);
            let prev = obs.fractional_notified.replace(scale);
            if prev != scale {
                let change = WidgetScaleChange { widget: w.clone(), previous: prev, current: scale };
                obs.changed.emit_in(&change, &obs.changed.snapshot_ids(), |_, ()| false,
                    || w.is_destroyed() || w.get_scale_factor().ok() != Some(scale));
            }
        }
        Ok(())
    }

    crate::signal_methods! {
        pub connect connect_scale_changed(&WidgetScaleChange) => [inner.scale_observation.changed];
        pub disconnect disconnect_scale_changed => [inner.scale_observation.changed];
    }

    pub fn get_screen(&self, displays: &crate::gdk_desktop::GdkNativeDisplayManager) -> Result<Option<GdkNativeScreen>, WidgetError> {
        let root = self.get_toplevel()?;
        let assoc = root.is_toplevel().then(|| root.inner.native.borrow().screen.clone()).flatten();
        Ok(assoc.or_else(|| displays.get_default_screen()))
    }

    pub fn get_settings(&self, displays: &crate::gdk_desktop::GdkNativeDisplayManager) -> Result<Option<crate::settings::Settings>, ToolkitError> {
        let Some(screen) = self.get_screen(displays).map_err(|e| {
            ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("widget screen settings: widget: {e:?}"))
        })? else { return Ok(None) };
        if screen.get_display().is_closed() { return Ok(None); }
        screen.get_settings().map(Some).map_err(|e| {
            ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("widget screen settings: settings: {e:?}"))
        })
    }

    pub(crate) async fn native_screen_for_widget(&self, display: &GdkNativeDisplay) -> Result<GdkNativeScreen, ToolkitError> {
        if display.is_closed() { return Err(stale_op()); }
        let Some(w) = self.native_or_parent_window()? else {
            if let Some(s) = self.bound_native_screen()? {
                if s.get_display() != display.identity() { return Err(wrong_window()); }
                return Ok(s);
            }
            return Ok(display.get_default_screen());
        };
        if display.identity() != w.get_display() { return Err(wrong_window()); }
        let native = w.get_screen().await?;
        (0..display.get_n_screens()).filter_map(|i| display.get_screen(i))
            .find(|s| s.get_root_window().id() == native.root).ok_or_else(stale_op)
    }

    pub async fn get_root_window(&self, display: &GdkNativeDisplay) -> Result<crate::x11::X11PeerWindow, ToolkitError> {
        Ok(self.native_screen_for_widget(display).await?.get_root_window())
    }

    pub async fn is_composited(&self, display: &GdkNativeDisplay) -> Result<bool, ToolkitError> {
        Ok(self.native_screen_for_widget(display).await?.is_composited())
    }

    pub async fn get_visual(&self) -> Result<crate::x11::X11Visual, ToolkitError> {
        if let Some(w) = self.get_window().filter(|_| !self.get_has_window()) {
            return Ok(w.get_visual().await?);
        }
        let (display, system) = if let Some(s) = self.bound_native_screen()? {
            (s.get_display(), s.get_system_visual().native_description())
        } else {
            let w = self.native_or_parent_window()?.ok_or_else(missing_window)?;
            let s = w.get_screen().await?;
            (w.get_display(), s.visual)
        };
        if display.is_closed() { return Err(stale_op()); }
        if let Some(w) = self.native_or_parent_window()? && w.get_display() == display {
            return Ok(w.get_visual().await?);
        }
        Ok(system)
    }

    fn connect_realized_frame_clock(&self) -> Result<(), ToolkitError> {
        let root = self.get_toplevel()?;
        if root.get_window().is_none() && root.in_raster_toplevel() { return Ok(()); }
        let Some(clock) = root.realized_window()?.frame_clock_snapshot()? else { return Ok(()) };
        drop(self.inner.frame.realized_clock.replace(Some(clock.clone())));
        let is_root = root.shares_state_with(self);
        if !is_root && root.inner.frame.realized_clock.borrow().is_none() {
            root.connect_realized_frame_clock()?;
        }
        let mut owners = vec![root];
        if !is_root && self.inner.frame.binding.borrow().is_some() { owners.push(self.clone()); }
        for owner in owners {
            let prev = owner.inner.frame.binding.borrow().as_ref().map(|b| (b.clock.clone(), b.target.clone()));
            if !prev.as_ref().is_some_and(|(c, _)| c.same_object(&clock)) {
                owner.attach_frame_clock(&clock, prev.and_then(|(_, t)| t))?;
            }
        }
        self.synchronize_realized_style_clock(Some(&clock));
        self.synchronize_tick_clock()?;
        Ok(())
    }

    fn synchronize_realized_style_clock(&self, clock: Option<&crate::frame_pacing::GdkFrameClock>) {
        let Some(ctx) = self.retained_style_context() else { return };
        let same = match (ctx.get_frame_clock(), clock) {
            (None, None) => true,
            (Some(a), Some(b)) => a.same_object(b),
            _ => false,
        };
        if !same { ctx.set_frame_clock(clock); }
    }

    fn disconnect_realized_frame_clock(&self) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        let Some(clock) = self.inner.frame.realized_clock.borrow_mut().take() else { return Ok(()) };
        if let Some(owner) = self.frame_owner()? {
            if owner.shares_state_with(self) {
                if owner.attached_frame_clock().is_some_and(|b| b.same_object(&clock)) {
                    owner.detach_frame_clock();
                }
            } else {
                if let Some(b) = owner.inner.frame.binding.borrow_mut().as_mut() {
                    b.participants.remove(&self.inner.frame.owner);
                }
                owner.synchronize_bound_tick_clock()?;
            }
        }
        self.synchronize_realized_style_clock(None);
        Ok(())
    }

    pub(super) fn tick_admitted_by(&self, owner: &WidgetState, clock: &crate::frame_pacing::GdkFrameClock) -> bool {
        if owner.inner.frame.realized_clock.borrow().is_some() {
            self.get_realized()
                && self.inner.frame.realized_clock.borrow().as_ref().is_some_and(|c| c.same_object(clock))
        } else {
            self.is_effectively_visible()
        }
    }

    pub async fn get_frame_clock(&self) -> Result<Option<crate::frame_pacing::GdkFrameClock>, ToolkitError> {
        self.ensure_live()?;
        if !self.get_realized() { return Ok(None); }
        Ok(self.get_toplevel()?.realized_window()?.get_frame_clock().await?)
    }

    pub async fn get_pointer(&self) -> Result<(i32, i32), ToolkitError> {
        if !self.get_realized() { return Ok((-1, -1)); }
        let (alloc, has_window) = (self.allocation(), self.get_has_window());
        let ptr = self.realized_window()?.get_pointer().await?;
        let to_i32 = |v: f64| {
            let v = v.round();
            (v.is_finite() && v >= f64::from(i32::MIN) && v <= f64::from(i32::MAX))
                .then_some(v as i32).ok_or_else(coordinate_range)
        };
        let (x, y) = (to_i32(ptr.x)?, to_i32(ptr.y)?);
        if has_window { return Ok((x, y)); }
        Ok((x.checked_sub(alloc.x).ok_or_else(coordinate_range)?, y.checked_sub(alloc.y).ok_or_else(coordinate_range)?))
    }

    fn error_bell_window(&self) -> Result<Option<GdkWindow>, ToolkitError> {
        if self.is_destroyed() || self.get_window().is_none()
            || !self.setting_boolean(crate::settings::ERROR_BELL_SETTING, crate::settings::DEFAULT_ERROR_BELL)
        {
            return Ok(None);
        }
        self.realized_window().map(Some)
    }

    pub async fn error_bell(&self) -> Result<Option<X11Request>, ToolkitError> {
        match self.error_bell_window()? { Some(w) => Ok(Some(w.beep().await?)), None => Ok(None) }
    }
    pub async fn get_native_events(&self) -> Result<crate::x11::X11EventMask, ToolkitError> {
        Ok(self.realized_window()?.get_native_events().await?)
    }
    pub async fn set_native_events(&self, events: crate::x11::X11EventMask) -> Result<X11Request, ToolkitError> {
        Ok(self.realized_window()?.set_native_events(events).await?)
    }

    pub fn register_window(&self, window: GdkWindow) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if window.is_destroyed() || window.get_user_data().is_some() { return Err(wrong_window()); }
        let owner = Rc::new(self.downgrade());
        let weak = owner.clone();
        let draw = window.connect_native_draw(move |draw| {
            let widget = weak.upgrade();
            async move {
                let Some(widget) = widget else { draw.context.abort(); return; };
                let res = if widget.owns_registered_window(&draw.window) {
                    widget.draw_native_frame(&draw.context).await
                } else { Err(wrong_window()) };
                if let Err(err) = res {
                    drop(widget.inner.native.borrow_mut().draw_error.replace(err));
                    draw.context.abort();
                }
            }
        });
        window.set_user_data(Some(owner.clone()));
        if window.get_background_pattern().is_none() { self.sync_window_background_from_css(&window); }
        self.inner.native.borrow_mut().registered.push(WidgetNativeRegistration { window, owner, draw });
        Ok(())
    }

    pub(crate) fn sync_window_background_from_css(&self, window: &GdkWindow) {
        if window.is_destroyed() { return; }
        let mut current = Some(self.clone());
        while let Some(w) = current {
            if let Ok(style) = w.get_style_context() && let Ok(cap) = style.capture() {
                let bg = cap.computed().background.convert(crate::color::RgbProfile::Srgb).color.to_pixel();
                if bg.alpha == u8::MAX { let _ = window.set_background_pixel(Some(bg)); return; }
            }
            current = w.container_parent();
        }
    }

    pub fn unregister_window(&self, window: &GdkWindow) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        let retired = {
            let mut n = self.inner.native.borrow_mut();
            let i = n.registered.iter().position(|r| r.window.shares_object_with(window)).ok_or_else(wrong_window)?;
            n.registered.remove(i)
        };
        retire_widget_windows(vec![retired]);
        Ok(())
    }

    pub(crate) fn owns_registered_window(&self, window: &GdkWindow) -> bool {
        self.inner.native.borrow().registered.iter().any(|r| r.window.shares_object_with(window))
    }

    pub fn request_error_bell(&self) -> Result<Option<crate::context::TaskId>, ToolkitError> {
        let Some(window) = self.error_bell_window().map_err(|e| {
            ToolkitError::message(ErrorDomain::Native, ErrorKind::Native, format!("widget bell: native: {e:?}"))
        })? else { return Ok(None) };
        let binding = self.inner.navigation.bell.borrow().clone()
            .ok_or_else(|| native_err(ErrorKind::Unavailable, "widget bell: missing context"))?;
        let owner = self.downgrade();
        Ok(Some(binding.context.spawn_local(async move {
            if owner.upgrade().is_none_or(|w| w.is_destroyed()) { return; }
            if let Err(err) = window.beep().await && let Some(w) = owner.upgrade() {
                drop(w.inner.navigation.bell_error.replace(Some(ToolkitError::from(err))));
            }
        })))
    }
}

pub(super) struct WidgetBellBinding {
    context: crate::context::MainContext,
}

pub(super) struct WidgetSettingsBinding {
    settings: crate::settings::Settings,
    handler: HandlerId,
}
impl Drop for WidgetSettingsBinding {
    fn drop(&mut self) { self.settings.disconnect(self.handler); }
}

impl WidgetState {
    pub fn set_settings(&self, settings: Option<crate::settings::Settings>) -> Result<(), WidgetError> {
        self.ensure_live()?;
        let binding = settings.map(|settings| {
            let weak = self.downgrade();
            let handler = settings.connect_changed(move |_| {
                if let Some(w) = weak.upgrade() { let _ = w.dispatch_settings_changed(); }
            });
            WidgetSettingsBinding { settings, handler }
        });
        drop(self.inner.navigation.settings.replace(binding));
        self.dispatch_settings_changed()?;
        self.queue_resize()
    }

    pub fn bound_settings(&self) -> Result<Option<crate::settings::Settings>, WidgetError> {
        self.ensure_ancestry_live()?;
        let mut current = Some(self.clone());
        while let Some(w) = current {
            if let Some(s) = w.inner.navigation.settings.borrow().as_ref().map(|b| b.settings.clone()) {
                return Ok(Some(s));
            }
            current = w.checked_container_parent()?;
        }
        Ok(None)
    }

    pub fn setting_boolean(&self, name: &str, default: bool) -> bool {
        match self.bound_settings().ok().flatten().and_then(|s| s.get(name).ok()) {
            Some(crate::settings::SettingValue::Boolean(v)) => v,
            _ => default,
        }
    }

    pub fn setting_integer(&self, name: &str, default: i64) -> i64 {
        match self.bound_settings().ok().flatten().and_then(|s| s.get(name).ok()) {
            Some(crate::settings::SettingValue::Integer(v)) => v,
            _ => default,
        }
    }

    pub fn connect_settings_changed(&self, cb: impl Fn(&Option<crate::settings::Settings>) + 'static) -> Result<HandlerId, WidgetError> {
        self.connect_live(&self.inner.navigation.settings_changed, cb)
    }
    pub fn disconnect_settings_changed(&self, id: HandlerId) -> bool { self.inner.navigation.settings_changed.disconnect(id) }

    fn dispatch_settings_changed(&self) -> Result<(), WidgetError> {
        for node in self.subtree()? {
            let w = node.widget;
            if let Some(ctx) = w.retained_style_context() && let Err(e) = w.synchronize_style_sources(&ctx) {
                drop(w.inner.styling.error.replace(Some(e)));
            }
            w.inner.navigation.settings_changed.emit(&w.bound_settings()?);
            if !w.is_destroyed() { w.queue_resize()?; }
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct WidgetInputPolicy {
    pub(super) events: Cell<crate::gdk_event::GdkEventMask>,
    devices: RefCell<Vec<(crate::gdk_device::WeakGdkDevice, crate::gdk_event::GdkEventMask)>>,
}

fn unsupported_device(error: &GdkWindowError) -> bool {
    error.is(ErrorKind::Unsupported)
        || error.has_tag("gdk window: unsupported device")
        || error.has_tag("gdk window: unbound core pointer")
        || error.detail().contains("unsupported")
        || error.detail().contains("Unsupported")
}

impl WidgetState {
    pub fn get_events(&self) -> crate::gdk_event::GdkEventMask {
        self.inner.controllers.borrow().iter()
            .fold(self.inner.input_policy.events.get(), |m, c| m.union(c.event_mask()))
    }

    pub fn set_events(&self, events: crate::gdk_event::GdkEventMask) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if self.get_realized() { return Err(already_realized()); }
        if self.inner.input_policy.events.replace(events) != events { self.notify_property("events"); }
        Ok(())
    }

    fn check_input_device(&self, device: &crate::gdk_device::GdkDevice) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if device.is_retired() || device.get_display().is_closed() { return Err(stale_op()); }
        match self.get_display() {
            Ok(d) if d != device.get_display() => Err(wrong_window()),
            Ok(_) => Ok(()),
            Err(ref e) if is_missing_window(e) => Ok(()),
            Err(e) => Err(e),
        }
    }

    pub fn get_device_events(&self, device: &crate::gdk_device::GdkDevice) -> Result<crate::gdk_event::GdkEventMask, ToolkitError> {
        self.check_input_device(device)?;
        Ok(self.inner.input_policy.devices.borrow().iter()
            .find(|(o, _)| o.matches(device))
            .map_or(crate::gdk_event::GdkEventMask::default(), |(_, m)| *m))
    }

    pub fn set_device_events(&self, device: &crate::gdk_device::GdkDevice, events: crate::gdk_event::GdkEventMask) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if self.get_realized() { return Err(already_realized()); }
        self.check_input_device(device)?;
        let mut devices = self.inner.input_policy.devices.borrow_mut();
        devices.retain(|(o, _)| o.is_alive());
        match devices.iter_mut().find(|(o, _)| o.matches(device)) {
            Some(e) => e.1 = events,
            None => devices.push((device.downgrade(), events)),
        }
        Ok(())
    }

    fn input_windows(&self) -> Result<Vec<GdkWindow>, ToolkitError> {
        let display = self.get_display()?;
        let native = self.inner.native.borrow();
        let mut windows = Vec::new();
        if native.has_window { windows.push(native.window.clone().ok_or_else(missing_window)?); }
        for reg in &native.registered {
            let w = &reg.window;
            if w.get_display() != display { return Err(wrong_window()); }
            let owned = w.get_user_data().and_then(|d| d.downcast::<WeakWidgetState>().ok())
                .is_some_and(|a| Rc::ptr_eq(&a, &reg.owner));
            if owned && !windows.iter().any(|o| o.native_window() == w.native_window() && o.get_display() == w.get_display()) {
                windows.push(w.clone());
            }
        }
        Ok(windows)
    }

    pub async fn synchronize_native_input(&self) -> Result<(), ToolkitError> {
        if !self.get_realized() { return Err(not_realized()); }
        let windows = self.input_windows()?;
        let devices = self.inner.input_policy.devices.borrow().clone();
        let logical = self.get_events();
        for w in &windows {
            w.merge_event_mask(logical).await?;
            for (dev, mask) in &devices {
                let Some(dev) = dev.upgrade() else { continue };
                if let Err(err) = w.set_device_events(&dev, logical.union(*mask)).await && !unsupported_device(&err) {
                    return Err(err.into());
                }
            }
        }
        Ok(())
    }
}

pub(super) struct WidgetLifecycleSignal<T> {
    normal: Signal<T>,
    after: Signal<T>,
    active: RefCell<Vec<Rc<Cell<bool>>>>,
}

impl<T> Default for WidgetLifecycleSignal<T> {
    fn default() -> Self {
        Self { normal: Signal::default(), after: Signal::default(), active: RefCell::default() }
    }
}

impl<T> WidgetLifecycleSignal<T> {
    pub(super) fn connect(&self, after: bool, cb: impl Fn(&T) + 'static) -> HandlerId {
        (if after { &self.after } else { &self.normal }).connect(cb)
    }
    pub(super) fn disconnect(&self, id: HandlerId) -> bool {
        self.normal.disconnect(id) || self.after.disconnect(id)
    }
    pub(super) fn disconnect_all(&self) {
        self.normal.disconnect_all();
        self.after.disconnect_all();
    }
    pub(super) fn begin(&self) -> WidgetLifecycleEmission<'_, T> {
        let stopped = Rc::new(Cell::new(false));
        self.active.borrow_mut().push(stopped.clone());
        WidgetLifecycleEmission { signal: self, ids: [self.normal.snapshot_ids(), self.after.snapshot_ids()], stopped }
    }
}

pub(super) struct WidgetLifecycleEmission<'a, T> {
    signal: &'a WidgetLifecycleSignal<T>,
    ids: [Vec<HandlerId>; 2],
    stopped: Rc<Cell<bool>>,
}

impl<T> WidgetLifecycleEmission<'_, T> {
    pub(super) fn emit(&self, after: bool, value: &T, interrupted: impl Fn() -> bool) {
        let done = || self.stopped.get() || interrupted();
        if done() { return; }
        let sig = if after { &self.signal.after } else { &self.signal.normal };
        sig.emit_in(value, &self.ids[usize::from(after)], |_, ()| false, done);
    }
}

impl<T> Drop for WidgetLifecycleEmission<'_, T> {
    fn drop(&mut self) {
        let mut active = self.signal.active.borrow_mut();
        if let Some(i) = active.iter().rposition(|s| Rc::ptr_eq(s, &self.stopped)) {
            active.remove(i);
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WidgetNativeLifecycleKind {
    Realize,
    Map,
    Unmap,
    Unrealize,
}

pub struct WidgetNativeLifecycle {
    pub widget: WidgetState,
    pub kind: WidgetNativeLifecycleKind,
    stopped: Rc<Cell<bool>>,
}
impl WidgetNativeLifecycle {
    pub fn stop_emission(&self) { self.stopped.set(true); }
}

#[derive(Default)]
pub(super) struct WidgetNativeLifecycleState {
    signals: [WidgetLifecycleSignal<WidgetNativeLifecycle>; WIDGET_NATIVE_LIFECYCLE_COUNT],
}

impl WidgetState {
    pub fn connect_native_lifecycle(
        &self,
        kind: WidgetNativeLifecycleKind,
        after: bool,
        cb: impl Fn(&WidgetNativeLifecycle) + 'static,
    ) -> Result<HandlerId, WidgetError> {
        self.ensure_live()?;
        Ok(self.inner.native_lifecycle.signals[kind as usize].connect(after, cb))
    }

    pub fn disconnect_native_lifecycle(&self, kind: WidgetNativeLifecycleKind, id: HandlerId) -> bool {
        self.inner.native_lifecycle.signals[kind as usize].disconnect(id)
    }

    fn native_emission(&self, kind: WidgetNativeLifecycleKind) -> (WidgetLifecycleEmission<'_, WidgetNativeLifecycle>, WidgetNativeLifecycle) {
        let emission = self.inner.native_lifecycle.signals[kind as usize].begin();
        let event = WidgetNativeLifecycle { widget: self.clone(), kind, stopped: emission.stopped.clone() };
        (emission, event)
    }

    pub fn realize(&self) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if self.get_realized() { return Ok(()); }
        if let Some(parent) = self.checked_container_parent()? { parent.realize()?; }
        self.ensure_style()?;
        if self.get_realized() { return Ok(()); }
        let _body = self.capture_owned_body()?;
        let (emission, event) = self.native_emission(WidgetNativeLifecycleKind::Realize);
        let children = self.style_traversal();
        let realized = self.inner.class.realize(self);
        drop(children);
        match realized {
            Err(e) if self.raster_fallback(&e) => self.set_realized(true)?,
            r => r?,
        }
        emission.emit(false, &event, || self.is_destroyed());
        emission.emit(true, &event, || self.is_destroyed());
        if !self.is_destroyed() && self.get_realized() {
            self.apply_widget_shape(WidgetShapeKind::Input)?;
            if self.get_support_multidevice() && let Some(w) = self.get_window() {
                w.set_support_multidevice(true);
            }
        }
        self.refresh_scale_subtree()?;
        self.connect_realized_frame_clock()?;
        self.queue_native_opacity();
        Ok(())
    }

    async fn invalidate_shared_mapping_clip(&self) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        if self.get_has_window() { return Ok(()); }
        let clip = self.clip();
        if clip.width <= 0 || clip.height <= 0 { return Ok(()); }
        if self.in_raster_toplevel() { return Ok(self.queue_draw()?); }
        let window = self.realized_window()?;
        let logical = crate::geometry::PixelRect::new(
            i64::from(clip.x), i64::from(clip.y), clip.width as u32, clip.height as u32,
        ).map_err(|_| coordinate_range())?;
        let physical = window.get_scale_factor().damage_rect(logical).map_err(|_| coordinate_range())?;
        window.invalidate_rect(Some(physical), false).await?;
        if let Some(clock) = window.get_frame_clock().await? {
            clock.request_phase(crate::frame_pacing::GdkFramePhases::phase(crate::frame_pacing::GdkFramePhase::Paint))
                .map_err(|e| ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("gdk window: frame clock: {e:?}")))?;
        }
        Ok(())
    }

    pub async fn map(&self) -> Result<Option<X11Request>, ToolkitError> {
        self.ensure_live()?;
        if self.get_mapped() { return Ok(None); }
        self.ensure_ancestry_live()?;
        if !self.is_effectively_visible() {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget: hidden"));
        }
        self.realize()?;
        if !self.in_raster_toplevel() {
            if self.is_toplevel() { self.synchronize_native_opacity().await?; }
            self.synchronize_native_input().await?;
        }
        let req = self.emit_native_async(WidgetNativeLifecycleKind::Map).await?;
        if !self.is_destroyed() { self.invalidate_shared_mapping_clip().await?; }
        Ok(req)
    }

    pub async fn unmap(&self) -> Result<Option<X11Request>, ToolkitError> {
        self.ensure_live()?;
        if !self.get_mapped() { return Ok(None); }
        self.invalidate_shared_mapping_clip().await?;
        if let Some(svc) = self.tooltip_service()? { svc.hide_for_widget(self); }
        self.emit_native_async(WidgetNativeLifecycleKind::Unmap).await
    }

    pub async fn unrealize(&self) -> Result<Option<X11Request>, ToolkitError> {
        self.ensure_live()?;
        self.unrealize_widget_shapes()?;
        if !self.get_realized() { return Ok(None); }
        self.unmap().await?;
        self.disconnect_realized_frame_clock()?;
        self.emit_native_async(WidgetNativeLifecycleKind::Unrealize).await
    }

    async fn emit_native_async(&self, kind: WidgetNativeLifecycleKind) -> Result<Option<X11Request>, ToolkitError> {
        let _body = self.capture_owned_body()?;
        let (emission, event) = self.native_emission(kind);
        let interrupted = || self.is_destroyed();
        let run_last = kind == WidgetNativeLifecycleKind::Unrealize;
        if run_last { emission.emit(false, &event, interrupted); }
        let request = if emission.stopped.get() || self.is_destroyed() {
            self.ensure_live()?;
            None
        } else {
            let result = match kind {
                WidgetNativeLifecycleKind::Map => self.inner.class.map(self).await,
                WidgetNativeLifecycleKind::Unmap => self.inner.class.unmap(self).await,
                WidgetNativeLifecycleKind::Unrealize => self.inner.class.unrealize(self).await,
                WidgetNativeLifecycleKind::Realize => unreachable!("realize is synchronous"),
            };
            match result {
                Err(e) if self.raster_fallback(&e) => self.raster_lifecycle(kind).await?,
                r => r?,
            }
        };
        if !run_last { emission.emit(false, &event, interrupted); }
        emission.emit(true, &event, interrupted);
        if run_last && !self.is_destroyed() && self.get_realized() { self.set_realized(false)?; }
        Ok(request)
    }

    async fn raster_lifecycle(&self, kind: WidgetNativeLifecycleKind) -> Result<Option<X11Request>, ToolkitError> {
        let children = body_children(self.capture_owned_body()?)?;
        match kind {
            WidgetNativeLifecycleKind::Map => self.set_mapped(true)?,
            WidgetNativeLifecycleKind::Unmap => self.set_mapped(false)?,
            _ => {}
        }
        for c in &children {
            match kind {
                WidgetNativeLifecycleKind::Map if c.is_visible() && c.is_child_visible() && !c.get_mapped() => {
                    Box::pin(c.map()).await?;
                }
                WidgetNativeLifecycleKind::Unmap => { Box::pin(c.unmap()).await?; }
                WidgetNativeLifecycleKind::Unrealize => { Box::pin(c.unrealize()).await?; }
                _ => {}
            }
        }
        if kind == WidgetNativeLifecycleKind::Unrealize { self.replace_native_window(None, false)?; }
        Ok(None)
    }
}

#[derive(Default)]
pub(super) struct WidgetCompositingState {
    signal: WidgetLifecycleSignal<WidgetState>,
    failure: RefCell<Option<ToolkitError>>,
}

struct WidgetScreenObserver {
    screen: GdkNativeScreen,
    handlers: [HandlerId; 3],
}
impl Drop for WidgetScreenObserver {
    fn drop(&mut self) { for h in self.handlers { self.screen.disconnect(h); } }
}

impl WidgetState {
    fn observe_native_compositing(&self, screen: Option<&GdkNativeScreen>) {
        let next = screen.map(|screen| {
            let (w1, w2, w3) = (self.downgrade(), self.downgrade(), self.downgrade());
            let composited = screen.connect_composited_changed(move |_| {
                if let Some(w) = w1.upgrade().filter(|w| !w.is_destroyed()) && let Err(e) = w.propagate_composited_changed() {
                    drop(w.inner.compositing.failure.replace(Some(e)));
                }
            });
            let monitors = screen.connect_monitors_changed(move |_| {
                if let Some(w) = w2.upgrade().filter(|w| !w.is_destroyed()) && let Err(e) = w.refresh_scale_subtree() {
                    drop(w.inner.scale_observation.failure.replace(Some(e)));
                }
            });
            let text = screen.connect_text_notify(move |_| {
                if let Some(w) = w3.upgrade().filter(|w| !w.is_destroyed()) {
                    drop(w.inner.styling.error.replace(w.reset_style().err()));
                }
            });
            WidgetScreenObserver { screen: screen.clone(), handlers: [composited, monitors, text] }
        });
        drop(std::mem::replace(&mut self.inner.native.borrow_mut().screen_observer, next));
    }

    pub fn connect_composited_changed(&self, after: bool, cb: impl Fn(&WidgetState) + 'static) -> Result<HandlerId, WidgetError> {
        self.ensure_live()?;
        Ok(self.inner.compositing.signal.connect(after, cb))
    }

    fn emit_composited_changed(&self) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        let emission = self.inner.compositing.signal.begin();
        let interrupted = || self.is_destroyed();
        emission.emit(false, self, interrupted);
        if emission.stopped.get() || interrupted() { return Ok(()); }
        emission.emit(true, self, interrupted);
        Ok(())
    }

    fn propagate_composited_changed(&self) -> Result<(), ToolkitError> {
        for node in self.subtree()?.into_iter().rev() {
            node.widget.queue_draw()?;
            node.widget.emit_composited_changed()?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WidgetParentLifecycleKind {
    ParentSet,
    HierarchyChanged,
    ScreenChanged,
}

const WIDGET_PARENT_LIFECYCLE_COUNT: usize = 3;

#[derive(Clone)]
pub struct WidgetParentEvent {
    pub widget: WidgetState,
    pub kind: WidgetParentLifecycleKind,
    pub previous_widget: Option<WidgetState>,
    pub previous_screen: Option<GdkNativeScreen>,
}

#[derive(Default)]
pub(super) struct WidgetParentLifecycleState {
    signals: [WidgetLifecycleSignal<WidgetParentEvent>; WIDGET_PARENT_LIFECYCLE_COUNT],
    pub(super) anchored: Cell<bool>,
}

struct WidgetHierarchyChange {
    previous_toplevel: Option<WidgetState>,
    previous_screen: Option<GdkNativeScreen>,
    new_screen: Option<GdkNativeScreen>,
}

fn same_native_screen(a: Option<&GdkNativeScreen>, b: Option<&GdkNativeScreen>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => x.get_display() == y.get_display() && x.get_root_window() == y.get_root_window(),
        _ => false,
    }
}

pub(crate) struct WidgetParentTransition {
    widget: WidgetState,
    previous_parent: Option<WidgetState>,
    previous_root: Option<WidgetState>,
    previous_screen: Option<GdkNativeScreen>,
    expected_parent: Option<WidgetState>,
    native_phase_required: bool,
}

impl WidgetParentTransition {
    pub(crate) fn publish(self) -> Result<bool, ToolkitError> {
        let w = &self.widget;
        if self.expected_parent.is_none() && w.is_visible() && w.expansion_affects_parent()
            && let Some(p) = &self.previous_parent
        {
            p.queue_compute_expand()?;
        }
        let (set, unset) = match &self.expected_parent {
            Some(p) => (p.get_state_flags().bits() & WIDGET_PROPAGATED_STATE_MASK, 0),
            None => (0, WidgetStateFlags::BACKDROP.0),
        };
        w.propagate_state_flags(set, unset)?;
        if let Some(ctx) = w.retained_style_context() { w.synchronize_owned_style(&ctx)?; }
        w.refresh_scale_subtree()?;
        w.emit_parent_lifecycle(WidgetParentLifecycleKind::ParentSet, self.previous_parent.clone(), None);
        let propagate = match (&self.expected_parent, &self.previous_parent) {
            (Some(p), prev) => p.is_anchored() || prev.is_some(),
            (None, Some(prev)) => prev.is_anchored(),
            (None, None) => false,
        };
        if propagate {
            w.propagate_hierarchy_changed(self.previous_root.clone(), self.previous_screen.clone())?;
        }
        if self.expected_parent.is_none() && !w.get_realized() { w.set_parent_window(None)?; }
        w.notify_property("parent");
        let Some(parent) = &self.expected_parent else { return Ok(self.native_phase_required) };
        if self.native_phase_required || parent.get_realized() { return Ok(true); }
        if parent.is_visible() && w.is_visible() { parent.queue_resize()?; }
        if w.is_visible() && w.expansion_affects_parent() { parent.queue_compute_expand()?; }
        Ok(false)
    }

    pub(crate) fn publish_now(self) -> Result<(), ToolkitError> {
        let (widget, parented) = (self.widget.clone(), self.expected_parent.is_some());
        if self.publish()? && parented { widget.finish_parent_native()?; }
        Ok(())
    }

    pub(crate) async fn prepare_native_unparent(&mut self) -> Result<(), ToolkitError> {
        let w = self.widget.clone();
        w.reset_unparent_allocation();
        if w.get_realized() {
            if w.inner.native.borrow().in_reparent && !w.in_raster_toplevel() { w.unmap().await?; }
            else { w.unrealize().await?; }
        }
        self.native_phase_required = w.get_realized();
        Ok(())
    }
}

const SYNCHRONOUS_NATIVE_LIMIT: std::time::Duration = std::time::Duration::from_secs(2);

struct NativePhaseWake(std::thread::Thread);
impl std::task::Wake for NativePhaseWake {
    fn wake(self: Arc<Self>) { self.0.unpark(); }
    fn wake_by_ref(self: &Arc<Self>) { self.0.unpark(); }
}

pub(crate) fn drive_native_phase<T>(future: impl std::future::Future<Output = T>) -> Option<T> {
    let deadline = std::time::Instant::now() + SYNCHRONOUS_NATIVE_LIMIT;
    let waker = std::task::Waker::from(Arc::new(NativePhaseWake(std::thread::current())));
    let mut cx = std::task::Context::from_waker(&waker);
    let mut fut = std::pin::pin!(future);
    loop {
        if let std::task::Poll::Ready(out) = fut.as_mut().poll(&mut cx) { return Some(out); }
        let now = std::time::Instant::now();
        if now >= deadline { return None; }
        std::thread::park_timeout(deadline - now);
    }
}

pub(crate) type ResumableNativePhase<T> = std::pin::Pin<Box<dyn std::future::Future<Output = T>>>;

pub(crate) fn drive_resumable_native_phase<T>(mut phase: ResumableNativePhase<T>) -> Result<T, ResumableNativePhase<T>> {
    match drive_native_phase(phase.as_mut()) { Some(out) => Ok(out), None => Err(phase) }
}

struct ReparentScope(WidgetState);
impl Drop for ReparentScope {
    fn drop(&mut self) { self.0.inner.native.borrow_mut().in_reparent = false; }
}

impl WidgetState {
    pub(super) fn finish_native_teardown<T, E>(&self, teardown: impl std::future::Future<Output = Result<T, E>>) {
        if !matches!(drive_native_phase(teardown), Some(Ok(_))) { self.force_native_retirement(); }
    }

    pub(crate) fn finish_parent_native(&self) -> Result<(), ToolkitError> {
        let err = match drive_native_phase(self.complete_parent_native()) {
            Some(Ok(())) => return Ok(()),
            Some(Err(e)) => e,
            None => sync_timeout(),
        };
        self.force_native_retirement();
        Err(err)
    }

    pub(crate) fn finish_child_visibility(&self) -> Result<(), ToolkitError> {
        let Some(p) = self.checked_container_parent()? else { return Ok(()) };
        self.finish_mapping(p.get_mapped() && self.is_visible() && self.is_child_visible())
    }

    pub(super) fn finish_mapping(&self, map: bool) -> Result<(), ToolkitError> {
        let res = match (self.get_mapped(), map) {
            (false, true) => drive_native_phase(self.map()),
            (true, false) => drive_native_phase(self.unmap()),
            _ => return Ok(()),
        };
        match res {
            Some(r) => r.map(drop),
            None => { self.force_native_retirement(); Err(sync_timeout()) }
        }
    }

    fn force_native_retirement(&self) {
        let nodes: Vec<_> = match self.subtree() {
            Ok(ns) => ns.into_iter().map(|n| n.widget).collect(),
            Err(_) => vec![self.clone()],
        };
        for w in nodes.into_iter().rev() {
            let wins: Vec<_> = w.inner.native.borrow().registered.iter().map(|r| r.window.clone()).collect();
            for win in wins { drop(win.destroy_queued()); }
            let _ = w.replace_native_window(None, false);
            let _ = w.set_mapped(false);
            let _ = w.set_realized(false);
        }
    }

    pub(crate) fn prepare_parent_transition(&self, parent: Option<&WidgetState>) -> Result<WidgetParentTransition, WidgetError> {
        if parent.is_none() { self.prepare_unparent_focus()?; }
        let root = self.get_toplevel()?;
        let previous_root = root.is_toplevel().then_some(root);
        let previous_screen = if previous_root.is_some() { self.toplevel_screen()? } else { None };
        let mut t = WidgetParentTransition {
            widget: self.clone(),
            previous_parent: self.checked_container_parent()?,
            previous_root,
            previous_screen,
            expected_parent: parent.cloned(),
            native_phase_required: self.get_realized(),
        };
        // The next frame cannot collect damage from a detached child. Record
        // the exposed area on its parent while both allocations are still valid.
        if parent.is_none() && self.get_mapped() && self.is_child_visible()
            && let Some(p) = t.previous_parent.as_ref().filter(|p| p.is_drawable())
        {
            if let Some(origin) = p.inner.class.raster_child_window_origin(p, self) {
                let clip = self.clip();
                let a = p.allocation();
                let (x, y) = if p.get_has_window() { (0, 0) } else { (a.x, a.y) };
                p.queue_draw_area(clip.x.saturating_sub(x).saturating_add(origin.x),
                    clip.y.saturating_sub(y).saturating_add(origin.y), clip.width, clip.height)?;
            } else {
                p.queue_draw()?;
            }
        }
        if parent.is_none() && t.native_phase_required {
            self.finish_native_teardown(t.prepare_native_unparent());
            t.native_phase_required = self.get_realized();
        } else if parent.is_none() && t.previous_parent.is_some() {
            self.reset_unparent_allocation();
        }
        Ok(t)
    }

    fn reset_unparent_allocation(&self) {
        self.bump_layout_revision();
        let mut a = self.allocation();
        a.width = 1;
        a.height = 1;
        self.inner.allocation.set(a);
    }

    async fn complete_parent_native(&self) -> Result<(), ToolkitError> {
        let parent = self.checked_container_parent()?.ok_or_else(unavail_err)?;
        if parent.get_realized() { self.realize()?; }
        if parent.is_visible() && self.is_visible() {
            if self.is_child_visible() && parent.get_mapped() { self.map().await?; }
            parent.queue_resize()?;
        }
        if self.is_visible() && self.expansion_affects_parent() { parent.queue_compute_expand()?; }
        Ok(())
    }

    pub fn set_parent(&self, parent: &WidgetState) -> Result<(), ToolkitError> {
        let transition = self.prepare_parent_transition(Some(parent))?;
        self.claim_container_parent(parent.inner.direct_child_owner, parent)?;
        transition.publish_now()
    }

    pub fn unparent(&self) -> Result<(), ToolkitError> {
        let Some(owner) = self.direct_parent_owner()? else { return Ok(()) };
        let transition = self.prepare_parent_transition(None)?;
        self.release_unparented(owner, transition)
    }

    pub async fn unparent_async(&self) -> Result<(), ToolkitError> {
        let Some(owner) = self.direct_parent_owner()? else { return Ok(()) };
        let mut transition = self.prepare_parent_transition(None)?;
        transition.prepare_native_unparent().await?;
        self.release_unparented(owner, transition)
    }

    fn direct_parent_owner(&self) -> Result<Option<OwnerId>, ToolkitError> {
        self.ensure_live()?;
        let Some(parent) = self.checked_container_parent()? else { return Ok(None) };
        let owner = parent.inner.direct_child_owner;
        if self.inner.container_parent.borrow().as_ref().is_some_and(|c| c.owner == owner) {
            Ok(Some(owner))
        } else {
            Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget: parent mismatch"))
        }
    }

    fn release_unparented(&self, owner: OwnerId, transition: WidgetParentTransition) -> Result<(), ToolkitError> {
        if let Some(p) = self.checked_container_parent()?.filter(|p| self.is_visible() && p.is_visible()) {
            p.queue_resize()?;
        }
        self.release_container_parent(owner);
        transition.publish()?;
        Ok(())
    }

    pub(super) fn release_direct_parent_on_destroy(&self) {
        if matches!(self.direct_parent_owner(), Ok(Some(_))) { let _ = self.unparent(); }
    }

    pub(crate) fn propagate_screen_changed(&self, previous: Option<GdkNativeScreen>) -> Result<(), WidgetError> {
        for node in self.subtree()? {
            node.widget.emit_parent_lifecycle(WidgetParentLifecycleKind::ScreenChanged, None, previous.clone());
        }
        Ok(())
    }

    pub(crate) fn toplevel_screen(&self) -> Result<Option<GdkNativeScreen>, WidgetError> {
        let root = self.get_toplevel()?;
        if !root.is_toplevel() { return Ok(None); }
        match root.inner.window.borrow().clone().and_then(|w| w.upgrade()) {
            Some(win) => Ok(win.get_screen()),
            None => root.bound_native_screen().map_err(|_| unavail_err()),
        }
    }

    fn is_anchored(&self) -> bool { self.inner.parent_lifecycle.anchored.get() }

    fn computed_anchored(&self) -> Result<bool, WidgetError> {
        Ok(self.is_toplevel() || self.checked_container_parent()?.is_some_and(|p| p.is_anchored()))
    }

    pub(crate) fn propagate_hierarchy_changed(
        &self,
        previous_toplevel: Option<WidgetState>,
        previous_screen: Option<GdkNativeScreen>,
    ) -> Result<(), WidgetError> {
        let new_screen = if self.computed_anchored()? { self.toplevel_screen()? } else { None };
        self.propagate_anchored(&WidgetHierarchyChange { previous_toplevel, previous_screen, new_screen })
    }

    fn propagate_anchored(&self, change: &WidgetHierarchyChange) -> Result<(), WidgetError> {
        if self.is_destroyed() { return Ok(()); }
        let anchored = self.computed_anchored()?;
        if self.inner.parent_lifecycle.anchored.replace(anchored) == anchored { return Ok(()); }
        self.emit_parent_lifecycle(WidgetParentLifecycleKind::HierarchyChanged, change.previous_toplevel.clone(), None);
        if !same_native_screen(change.previous_screen.as_ref(), change.new_screen.as_ref()) {
            self.emit_parent_lifecycle(WidgetParentLifecycleKind::ScreenChanged, None, change.previous_screen.clone());
        }
        if self.is_destroyed() { return Ok(()); }
        let Some(body) = self.capture_owned_body()? else { return Ok(()) };
        for child in body.all_children().map_err(|_| unavail_err())? {
            child.widget_state().propagate_anchored(change)?;
        }
        Ok(())
    }

    pub fn connect_parent_lifecycle(
        &self,
        kind: WidgetParentLifecycleKind,
        after: bool,
        cb: impl Fn(&WidgetParentEvent) + 'static,
    ) -> Result<HandlerId, WidgetError> {
        self.ensure_live()?;
        Ok(self.inner.parent_lifecycle.signals[kind as usize].connect(after, cb))
    }

    pub fn disconnect_parent_lifecycle(&self, kind: WidgetParentLifecycleKind, id: HandlerId) -> bool {
        self.inner.parent_lifecycle.signals[kind as usize].disconnect(id)
    }

    fn emit_parent_lifecycle(
        &self,
        kind: WidgetParentLifecycleKind,
        previous_widget: Option<WidgetState>,
        previous_screen: Option<GdkNativeScreen>,
    ) {
        if kind == WidgetParentLifecycleKind::ScreenChanged && previous_screen.is_some() {
            self.retire_cached_text_context();
        }
        let event = WidgetParentEvent { widget: self.clone(), kind, previous_widget, previous_screen };
        let emission = self.inner.parent_lifecycle.signals[kind as usize].begin();
        let interrupted = || self.is_destroyed();
        if kind == WidgetParentLifecycleKind::ParentSet {
            self.notify_action_groups_changed();
        }
        emission.emit(false, &event, interrupted);
        if kind == WidgetParentLifecycleKind::HierarchyChanged && !emission.stopped.get() {
            self.inner.class.hierarchy_changed(&event);
        }
        emission.emit(true, &event, interrupted);
    }

    pub async fn reparent(&self, new_parent: &WidgetState) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        new_parent.ensure_live()?;
        let parent = self.checked_container_parent()?
            .ok_or_else(|| native_err(ErrorKind::InvalidArgument, "widget reparent: not parented"))?;
        let container = new_parent.capture_container_body()?
            .ok_or_else(|| native_err(ErrorKind::InvalidArgument, "widget reparent: not container"))?;
        if parent.shares_state_with(new_parent) { return Ok(()); }
        let body = self.capture_owning_body()?;
        let in_reparent = self.get_realized() && new_parent.get_realized();
        let old_window = self.get_parent_window()?;
        if in_reparent { self.unmap().await?; }
        else if self.get_realized() { self.unrealize().await?; }
        let removed = {
            let _scope = in_reparent.then(|| {
                self.inner.native.borrow_mut().in_reparent = true;
                ReparentScope(self.clone())
            });
            body.remove_from_parent()
        };
        removed.map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("widget reparent: removal: {e:?}")))?;
        container.add_child(&body)
            .map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::Io, format!("widget reparent: addition: {e:?}")))?;
        self.complete_parent_native().await
            .map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("widget reparent: parent: {e:?}")))?;
        if in_reparent && let (Some(old_w), Some(new_w)) = (old_window, self.get_parent_window()?) {
            self.reparent_subwindows(&old_w, &new_w).await?;
            self.reparent_fixup_child(&new_w)?;
        }
        self.notify_property("parent");
        Ok(())
    }

    async fn reparent_subwindows(&self, old_w: &GdkWindow, new_w: &GdkWindow) -> Result<(), ToolkitError> {
        let has_window = self.get_has_window();
        for w in old_w.get_children().await? {
            let Some(owner) = w.get_user_data()
                .and_then(|d| d.downcast::<WeakWidgetState>().ok()).and_then(|o| o.upgrade())
            else { continue };
            if owner.shares_state_with(self) || (!has_window && owner.is_ancestor(self)?) {
                w.reparent(new_w, 0.0, 0.0).await?;
            }
        }
        Ok(())
    }

    fn reparent_fixup_child(&self, window: &GdkWindow) -> Result<(), ToolkitError> {
        if self.get_has_window() { return Ok(()); }
        self.replace_native_window(Some(window.clone()), false)?;
        let Some(body) = self.capture_owned_body()? else { return Ok(()) };
        for child in body.all_children()? { child.widget_state().reparent_fixup_child(window)?; }
        Ok(())
    }
}
