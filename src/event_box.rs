//! Event-catching bin with explicit window policy, local hit picking, and native window lifecycle.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_window::GdkWindow;
use crate::geometry::GdkRectangle;
use crate::identity::OwnerId;
use crate::signal::HandlerId;
use crate::widget::{WidgetChange, WidgetClass, WidgetError, WidgetNativeClassFuture, WidgetState};
use crate::widget_layout::{NO_WIDGET_BASELINE, WidgetAxisSize, WidgetBaselines, WidgetLayoutAxis, WidgetRequestMode};
use crate::widget_object::{OwnedWidget, WidgetObject};
use crate::x11::X11Request;
use std::cell::RefCell;
use std::rc::{Rc, Weak};

const EVENT_BOX_EVENTS: crate::gdk_event::GdkEventMask = crate::gdk_event::GdkEventMask::BUTTON_MOTION
    .union(crate::gdk_event::GdkEventMask::BUTTON_PRESS)
    .union(crate::gdk_event::GdkEventMask::BUTTON_RELEASE)
    .union(crate::gdk_event::GdkEventMask::EXPOSURE)
    .union(crate::gdk_event::GdkEventMask::ENTER_NOTIFY)
    .union(crate::gdk_event::GdkEventMask::LEAVE_NOTIFY);
const NO_BASELINES: WidgetBaselines = WidgetBaselines { minimum: NO_WIDGET_BASELINE, natural: NO_WIDGET_BASELINE };

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EventBoxRequest { pub axis: WidgetLayoutAxis, pub for_size: i32, pub size: WidgetAxisSize, pub baselines: WidgetBaselines }

#[derive(Clone)]
pub enum EventBoxHit {
    EventBox { object: EventBox, x: i32, y: i32 },
    Child { object: OwnedWidget, x: i32, y: i32 },
}

struct Child { object: OwnedWidget, handler: HandlerId }
struct State { child: Option<Child>, visible_window: bool, above_child: bool }
struct NativeWindows { output: Option<GdkWindow>, event: Option<GdkWindow>, above: bool }
impl Drop for NativeWindows {
    fn drop(&mut self) {
        for w in [self.event.take(), self.output.take()].into_iter().flatten() { let _ = w.destroy_queued(); }
    }
}

#[doc(hidden)]
pub struct Inner {
    widget: WidgetState,
    owner: OwnerId,
    state: RefCell<State>,
    base_handler: RefCell<Option<HandlerId>>,
    class_error: RefCell<Option<ToolkitError>>,
    native: RefCell<Option<NativeWindows>>,
}
impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(h) = self.base_handler.get_mut().take() { self.widget.disconnect_changed(h); }
        if let Some(c) = self.state.get_mut().child.take() {
            let w = c.object.widget_state();
            w.disconnect_changed(c.handler);
            w.release_container_parent(self.owner);
            w.destroy();
        }
    }
}

struct EventBoxWidgetClass(Weak<Inner>);
impl EventBoxWidgetClass {
    fn owner(&self) -> Result<EventBox, ToolkitError> {
        self.0.upgrade().map(|inner| EventBox { inner })
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Stale, "widget native: stale operation"))
    }
    fn measure(&self, axis: WidgetLayoutAxis, for_size: i32) -> (WidgetAxisSize, WidgetBaselines) {
        let Some(inner) = self.0.upgrade() else { return (WidgetAxisSize { minimum: -1, natural: -1 }, NO_BASELINES); };
        let owner = EventBox { inner };
        let Some(child) = owner.child().map(|c| c.widget_state()).filter(WidgetState::is_visible) else {
            return (WidgetAxisSize { minimum: 0, natural: 0 }, NO_BASELINES);
        };
        let res = if axis == WidgetLayoutAxis::Vertical { child.preferred_height_and_baseline_for_width(for_size) }
            else { child.preferred_axis(axis, for_size).map(|s| (s, NO_BASELINES)) };
        res.unwrap_or_else(|e| { owner.inner.class_error.replace(Some(e)); (WidgetAxisSize { minimum: -1, natural: -1 }, NO_BASELINES) })
    }
}

impl WidgetClass for EventBoxWidgetClass {
    fn realize(&self, _: &WidgetState) -> Result<(), ToolkitError> { self.owner()?.realize_native() }
    fn map<'a>(&'a self, _: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(async move { self.owner()?.map_native().await }) }
    fn unmap<'a>(&'a self, _: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(async move { self.owner()?.unmap_native().await }) }
    fn unrealize<'a>(&'a self, _: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(async move { self.owner()?.unrealize_native().await }) }
    fn get_request_mode(&self, _: &WidgetState) -> WidgetRequestMode {
        let Some(inner) = self.0.upgrade() else { return WidgetRequestMode::ConstantSize; };
        let owner = EventBox { inner };
        let Some(c) = owner.child() else { return WidgetRequestMode::ConstantSize; };
        c.widget_state().request_mode().unwrap_or_else(|e| { owner.inner.class_error.replace(Some(e)); WidgetRequestMode::ConstantSize })
    }
    fn get_preferred_width(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Horizontal, -1).0 }
    fn get_preferred_height(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Vertical, -1).0 }
    fn get_preferred_width_for_height(&self, _: &WidgetState, h: i32) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Horizontal, h).0 }
    fn get_preferred_height_for_width(&self, _: &WidgetState, w: i32) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Vertical, w).0 }
    fn has_baseline_support(&self, _: &WidgetState) -> bool { true }
    fn get_preferred_height_and_baseline_for_width(&self, _: &WidgetState, w: i32) -> (WidgetAxisSize, WidgetBaselines) { self.measure(WidgetLayoutAxis::Vertical, w) }
    fn size_allocate(&self, w: &WidgetState, rect: GdkRectangle, baseline: i32) -> Result<(), ToolkitError> {
        let owner = EventBox { inner: self.0.upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation"))? };
        w.set_allocation(rect)?;
        if w.get_realized() {
            owner.configure_native(rect).map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Native, format!("widget class: native: {:?}", Box::new(e))))?;
        }
        if let Some(child) = owner.child() {
            let mut cr = rect;
            if owner.visible_window() { cr.x = 0; cr.y = 0; }
            child.widget_state().size_allocate_with_baseline(cr, baseline)?;
        }
        Ok(())
    }
    fn draw(&self, draw: &crate::widget::WidgetDraw) -> bool {
        let Some(owner) = self.0.upgrade().map(|inner| EventBox { inner }) else { return false; };
        if !owner.visible_window() {
            if let Some(c) = owner.child().map(|c| c.widget_state()).filter(WidgetState::is_drawable) {
                if let Err(e) = c.draw(&draw.context) { owner.inner.class_error.replace(Some(e.into())); }
            }
        }
        false
    }
}

#[derive(Clone)]
pub struct EventBox { inner: Rc<Inner> }
crate::impl_rc_handle!(EventBox => Inner, inner);
pub type WeakEventBox = crate::handle::WeakHandle<EventBox>;
impl Default for EventBox { fn default() -> Self { Self::new() } }

impl WidgetObject for EventBox {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn remove_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        self.remove(child).map_err(|e| if e.has_tag("event box: missing child") {
            ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "widget child removal: not child")
        } else { ToolkitError::class(e) })
    }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { Ok(self.child().into_iter().collect()) }
}

impl EventBox {
    pub fn new() -> Self {
        let eb = Self {
            inner: Rc::new_cyclic(|weak| Inner {
                widget: WidgetState::with_builtin_class(Rc::new(EventBoxWidgetClass(weak.clone())), "GtkEventBox", "widget"),
                owner: OwnerId::new(),
                state: RefCell::new(State { child: None, visible_window: true, above_child: false }),
                base_handler: RefCell::new(None), class_error: RefCell::new(None), native: RefCell::new(None),
            }),
        };
        let w = eb.widget();
        w.set_has_window(true).expect("fresh event box window policy");
        let body = eb.downgrade();
        w.set_owned_body_capture(move || body.upgrade().map(OwnedWidget::new)).expect("fresh concrete body capture");
        let weak = eb.downgrade();
        let h = w.connect_changed(move |c| { if let (WidgetChange::Destroyed, Some(o)) = (c, weak.upgrade()) { let _ = o.detach(true); } }).expect("new event box state is live");
        eb.inner.base_handler.replace(Some(h));
        eb
    }

    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn take_class_error(&self) -> Option<ToolkitError> { self.inner.class_error.borrow_mut().take() }
    pub fn downgrade(&self) -> WeakEventBox { crate::handle::RcHandle::downgrade(self) }
    pub fn child(&self) -> Option<OwnedWidget> { self.inner.state.borrow().child.as_ref().map(|c| c.object.clone()) }
    pub fn visible_window(&self) -> bool { self.inner.state.borrow().visible_window }
    pub fn above_child(&self) -> bool { self.inner.state.borrow().above_child }

    pub fn add(&self, object: &OwnedWidget) -> Result<(), ToolkitError> {
        if self.inner.state.borrow().child.is_some() { return Err(ToolkitError::new(ErrorDomain::Input, ErrorKind::AlreadyAttached, "event box: occupied")); }
        let w = object.widget_state();
        let tr = w.prepare_parent_transition(Some(&self.widget()))?;
        w.claim_container_parent(self.inner.owner, &self.widget())?;
        let weak = self.downgrade();
        let handler = match w.connect_changed(move |c| { if let (WidgetChange::Destroyed, Some(o)) = (c, weak.upgrade()) { let _ = o.detach(false); } }) {
            Ok(h) => h,
            Err(e) => { w.release_container_parent(self.inner.owner); return Err(e.into()); }
        };
        self.inner.state.borrow_mut().child = Some(Child { object: object.clone(), handler });
        tr.publish_now()?;
        Ok(())
    }

    pub fn remove(&self, object: &OwnedWidget) -> Result<(), ToolkitError> {
        if !self.child().is_some_and(|c| c.widget_state().shares_state_with(&object.widget_state())) {
            return Err(ToolkitError::new(ErrorDomain::Input, ErrorKind::NotFound, "event box: missing child"));
        }
        self.detach(false)
    }

    fn detach(&self, destroy: bool) -> Result<(), ToolkitError> {
        let Some(w) = self.child().map(|c| c.widget_state()) else { return Ok(()); };
        let tr = (!w.is_destroyed() && !destroy).then(|| w.prepare_parent_transition(None)).transpose()?;
        let Some(child) = self.inner.state.borrow_mut().child.take() else { return Ok(()); };
        w.disconnect_changed(child.handler);
        w.release_container_parent(self.inner.owner);
        if let Some(tr) = tr { tr.publish_now()?; }
        if w.is_visible() && !self.widget().is_destroyed() { self.widget().queue_resize()?; }
        if destroy { w.destroy(); }
        Ok(())
    }

    pub fn set_visible_window(&self, visible: bool) -> Result<(), ToolkitError> { self.set_policy(true, visible) }
    pub fn set_above_child(&self, above: bool) -> Result<(), ToolkitError> { self.set_policy(false, above) }

    fn set_policy(&self, is_visible_win: bool, value: bool) -> Result<(), ToolkitError> {
        let w = self.widget();
        w.ensure_live()?;
        let changed = {
            let mut s = self.inner.state.borrow_mut();
            let slot = if is_visible_win { &mut s.visible_window } else { &mut s.above_child };
            std::mem::replace(slot, value) != value
        };
        if !changed { return Ok(()); }
        if is_visible_win && !w.get_realized() { w.set_has_window(value)?; }
        if w.get_realized() {
            if let Some(ctx) = w.native_work_context()? {
                let weak = self.downgrade();
                ctx.spawn_local(async move { if let Some(o) = weak.upgrade() { let _ = o.apply_realized_policy(is_visible_win).await; } });
            }
        }
        if w.is_visible() { w.queue_resize()?; }
        w.notify_property(if is_visible_win { "visible-window" } else { "above-child" });
        Ok(())
    }

    async fn apply_realized_policy(&self, is_visible_win: bool) -> Result<(), ToolkitError> {
        let w = self.widget();
        if !w.get_realized() { return Ok(()); }
        if !is_visible_win && !w.get_has_window() {
            if let (_, Some(ev), _) = self.native_parts()? {
                if self.above_child() { ev.raise().await?; } else { ev.lower().await?; }
            }
            if let Some(wins) = self.inner.native.borrow_mut().as_mut() { wins.above = self.above_child(); }
            return Ok(());
        }
        let vis = w.is_visible();
        if vis { w.hide()?; }
        w.unrealize().await?;
        w.realize()?;
        if vis { w.show()?; }
        Ok(())
    }

    pub fn measure(
        &self, axis: WidgetLayoutAxis, for_size: i32,
        provider: impl FnOnce(&OwnedWidget, WidgetLayoutAxis, i32) -> Result<(WidgetAxisSize, WidgetBaselines), ToolkitError>,
    ) -> Result<EventBoxRequest, ToolkitError> {
        self.widget().ensure_live()?;
        if for_size < crate::widget_layout::UNSET_WIDGET_SIZE_REQUEST {
            return Err(ToolkitError::new(ErrorDomain::Input, ErrorKind::InvalidArgument, "event box: invalid request"));
        }
        let zero = EventBoxRequest { axis, for_size, size: WidgetAxisSize { minimum: 0, natural: 0 }, baselines: NO_BASELINES };
        let Some(child) = self.child() else { return Ok(zero); };
        let state = child.widget_state();
        if !state.is_visible() { return Ok(zero); }
        let cap = crate::widget_object::WidgetCapture::new(&self.widget(), [&state], ())
            .map_err(|e| ToolkitError::message(ErrorDomain::Input, ErrorKind::Stale, format!("event box: stale: {e:?}")))?;
        let (size, baselines) = provider(&child, axis, for_size)?;
        cap.check(&self.widget()).map_err(|e| ToolkitError::message(ErrorDomain::Input, ErrorKind::Stale, format!("event box: stale: {e:?}")))?;
        let ok_b = |b: i32, ext: i32| b == NO_WIDGET_BASELINE || (0..=ext).contains(&b);
        if size.minimum < 0 || size.natural < size.minimum || !ok_b(baselines.minimum, size.minimum) || !ok_b(baselines.natural, size.natural)
            || (axis == WidgetLayoutAxis::Horizontal && baselines != NO_BASELINES)
        {
            return Err(ToolkitError::new(ErrorDomain::Input, ErrorKind::InvalidArgument, "event box: invalid request"));
        }
        Ok(EventBoxRequest { axis, for_size, size, baselines })
    }

    pub fn pick(&self, x: i32, y: i32, child_hit: bool) -> Option<EventBoxHit> {
        let w = self.widget();
        let b = w.allocation();
        if !w.is_effectively_visible() || !w.is_effectively_sensitive() || x < b.x || y < b.y || x - b.x >= b.width || y - b.y >= b.height {
            return None;
        }
        let child = self.child().filter(|c| { let s = c.widget_state(); s.is_effectively_visible() && s.is_effectively_sensitive() });
        if let (false, true, Some(object)) = (self.above_child(), child_hit, child) {
            let (cx, cy) = if self.visible_window() { (x - b.x, y - b.y) } else { (x, y) };
            return Some(EventBoxHit::Child { object, x: cx, y: cy });
        }
        Some(EventBoxHit::EventBox { object: self.clone(), x: x - b.x, y: y - b.y })
    }

    fn native_parts(&self) -> Result<(Option<GdkWindow>, Option<GdkWindow>, bool), ToolkitError> {
        let n = self.inner.native.borrow();
        let w = n.as_ref().ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window"))?;
        Ok((w.output.clone(), w.event.clone(), w.above))
    }

    async fn create_native_windows(&self, parent: &GdkWindow) -> Result<NativeWindows, ToolkitError> {
        let (w, alloc, vis, above) = (self.widget(), self.widget().allocation(), self.visible_window(), self.above_child());
        let events = w.get_events().union(EVENT_BOX_EVENTS);
        let backend = parent.native_display();
        let mut wins = NativeWindows { output: None, event: None, above };
        if vis {
            if w.get_visual().await? != parent.get_visual().await? {
                return Err(ToolkitError::new(ErrorDomain::Window, ErrorKind::Unsupported, "gdk window: unsupported visual"));
            }
            wins.output = Some(backend.create_child_logical(parent, alloc, events, false).await?.window);
        }
        if !vis || above {
            let target = wins.output.clone().unwrap_or_else(|| parent.clone());
            let mut geom = alloc;
            if vis { geom.x = 0; geom.y = 0; }
            wins.event = Some(backend.create_child_logical(&target, geom, events, true).await?.window);
        }
        Ok(wins)
    }

    fn realize_native(&self) -> Result<(), ToolkitError> {
        let w = self.widget();
        w.ensure_live()?;
        if w.get_realized() || self.inner.native.borrow().is_some() {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::AlreadyAttached, "widget native: already realized"));
        }
        let parent = w.get_parent_window()?.ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window"))?;
        w.set_has_window(self.visible_window())?;
        let wins = parent.native_display().worker().wait_native(self.create_native_windows(&parent))
            .map_err(|e| ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("gdk window: worker: {:?}", e)))??;
        let (output, event) = (wins.output.clone(), wins.event.clone());
        self.inner.native.replace(Some(wins));
        let res = (|| -> Result<(), ToolkitError> {
            w.set_realized(true)?;
            w.set_window(Some(output.clone().unwrap_or(parent)))?;
            for win in output.iter().chain(event.iter()) { w.register_window(win.clone())?; }
            Ok(())
        })();
        if res.is_err() {
            for win in output.iter().chain(event.iter()) { if w.owns_registered_window(win) { let _ = w.unregister_window(win); } }
            drop(self.inner.native.take());
            let _ = w.set_window(None);
            let _ = w.set_realized(false);
        }
        res
    }

    fn configure_native(&self, g: GdkRectangle) -> Result<(), ToolkitError> {
        let (output, event, _) = match self.native_parts() {
            Err(ref e) if (format!("{e:?}").contains("MissingWindow") || format!("{e:?}").contains("missing window")) && self.widget().in_raster_toplevel() => return Ok(()),
            p => p?,
        };
        let Some(any) = output.as_ref().or(event.as_ref()) else { return Ok(()); };
        let (w, h) = (f64::from(g.width), f64::from(g.height));
        crate::container::wait_window(any, async {
            if let Some(o) = &output { o.move_resize(f64::from(g.x), f64::from(g.y), w, h).await?; }
            if let Some(ev) = &event {
                let (x, y) = if output.is_some() { (0.0, 0.0) } else { (f64::from(g.x), f64::from(g.y)) };
                ev.move_resize(x, y, w, h).await?;
            }
            Ok(())
        })
    }

    async fn map_native(&self) -> Result<Option<X11Request>, ToolkitError> {
        let (output, event, above) = self.native_parts()?;
        if let (false, Some(ev)) = (above, &event) { ev.show().await?; }
        self.widget().set_mapped(true)?;
        let mut first = None;
        if let Some(c) = self.child().map(|c| c.widget_state()) {
            if c.is_visible() && c.is_child_visible() && !c.get_mapped() { first = c.map().await?; }
        }
        if let Some(o) = &output { o.show().await?; }
        if let (true, Some(ev)) = (above, &event) { ev.show().await?; }
        Ok(first)
    }

    async fn unmap_native(&self) -> Result<Option<X11Request>, ToolkitError> {
        let (output, event, _) = self.native_parts()?;
        let mut first = match &event { Some(ev) => Some(ev.hide().await?), None => None };
        self.widget().set_mapped(false)?;
        if let Some(o) = &output { first = first.or(Some(o.hide().await?)); }
        if let Some(c) = self.child() { first = first.or(c.widget_state().unmap().await?); }
        Ok(first)
    }

    async fn unrealize_native(&self) -> Result<Option<X11Request>, ToolkitError> {
        let (_, event, _) = self.native_parts()?;
        let w = self.widget();
        let mut first = None;
        if let Some(ev) = event {
            if w.owns_registered_window(&ev) { w.unregister_window(&ev)?; }
            first = ev.destroy().await?;
            if let Some(wins) = self.inner.native.borrow_mut().as_mut() { wins.event = None; }
        }
        first = first.or(w.unrealize_default().await?);
        drop(self.inner.native.take());
        Ok(first)
    }
}
