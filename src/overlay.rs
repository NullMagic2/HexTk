//! Module: hex_toolkit.overlay
//! Purpose: Own stacked concrete children with provider-driven placement and native overlay windows.

use crate::container::{
    create_widget_child_window, destroy_widget_child_window, draw_container_children, wait_window,
};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_event::GdkEventMask;
use crate::gdk_window::GdkWindow;
use crate::geometry::{GdkRectangle, PixelRect};
use crate::identity::OwnerId;
use crate::layout::MAX_PIXEL_COUNT;
use crate::signal::{HandledSignal, HandlerId};
use crate::widget::{
    WidgetChange, WidgetClass, WidgetDraw, WidgetError, WidgetNativeClassFuture, WidgetState,
    WidgetWindowOrigin,
};
use crate::widget_layout::{
    WidgetAlignment, WidgetAxisSize, WidgetLayoutAxis, WidgetLayoutDirection,
    WidgetLayoutProperties, WidgetRequestMode,
};
use crate::widget_object::{OwnedWidget, WeakOwnedWidget, WidgetObject};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

const BORDER_EDGES: i32 = 2;
const OVERLAY_EDGE_CLASSES: [&str; 4] = ["left", "right", "top", "bottom"];

#[inline]
fn overflow_err() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Layout, ErrorKind::Overflow, "overlay: arithmetic overflow")
}
#[inline]
fn foreign_err() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Layout, ErrorKind::ForeignChild, "overlay: foreign child")
}
#[inline]
fn invalid_pos_err() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidGeometry, "overlay: invalid position")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OverlayChildRole { Main, Overlay }

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct OverlayChildId { owner: OwnerId, sequence: u64 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OverlayChildCapability {
    pub id: OverlayChildId,
    pub mode: WidgetRequestMode,
    pub direction: WidgetLayoutDirection,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct OverlayEdges { pub left: bool, pub right: bool, pub top: bool, pub bottom: bool }

#[derive(Clone)]
pub struct OverlayHit {
    pub id: OverlayChildId,
    pub role: OverlayChildRole,
    pub object: OwnedWidget,
    pub x: i64,
    pub y: i64,
}

#[derive(Clone)]
pub struct OverlayPositionQuery {
    pub id: OverlayChildId,
    pub object: WeakOwnedWidget,
    pub bounds: PixelRect,
    pub reference: PixelRect,
    pub layout: WidgetLayoutProperties,
    pub direction: WidgetLayoutDirection,
}

struct OverlayPositionRequest {
    query: OverlayPositionQuery,
    result: RefCell<Option<Result<PixelRect, ToolkitError>>>,
}

#[derive(Clone)]
struct ChildEntry {
    id: OverlayChildId,
    object: OwnedWidget,
    widget: WidgetState,
    role: OverlayChildRole,
    pass_through: bool,
    handler: HandlerId,
    window: Option<GdkWindow>,
}

#[derive(Clone)]
struct State {
    children: Vec<ChildEntry>,
    border_width: u16,
    direction: WidgetLayoutDirection,
}

impl State {
    fn main(&self) -> Option<&ChildEntry> {
        self.children.first().filter(|c| c.role == OverlayChildRole::Main)
    }
    fn overlays(&self) -> &[ChildEntry] {
        &self.children[usize::from(self.main().is_some())..]
    }
}

#[doc(hidden)]
pub struct Inner {
    owner: OwnerId,
    widget: WidgetState,
    state: RefCell<State>,
    next_child: Cell<u64>,
    position: HandledSignal<OverlayPositionRequest>,
    base_handler: Cell<Option<HandlerId>>,
    class_error: RefCell<Option<ToolkitError>>,
    placements: RefCell<Vec<(OverlayChildId, WidgetWindowOrigin)>>,
    shaped_bounds: RefCell<Vec<(OverlayChildId, u32, u32, [u32; 4])>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(h) = self.base_handler.take() { self.widget.disconnect_changed(h); }
        for c in &self.state.get_mut().children {
            c.widget.disconnect_changed(c.handler);
            c.widget.release_container_parent(self.owner);
        }
    }
}

#[derive(Clone)]
pub struct Overlay { inner: Rc<Inner> }

crate::impl_rc_handle!(Overlay => Inner, inner);
pub type WeakOverlay = crate::handle::WeakHandle<Overlay>;

impl Default for Overlay { fn default() -> Self { Self::new() } }

impl WidgetObject for Overlay {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn add_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        self.add(child).map(drop).map_err(ToolkitError::class)
    }
    fn remove_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        let target = child.widget_state();
        let id = self.inner.state.borrow().children.iter()
            .find(|e| e.widget.shares_state_with(&target)).map(|e| e.id)
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "widget child removal: not child"))?;
        self.remove(id).map(drop).map_err(ToolkitError::class)
    }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        let st = self.inner.state.borrow();
        crate::widget_object::collect_show_all_children(st.children.iter().map(|c| &c.object))
    }
}

fn shown(c: &ChildEntry) -> bool { c.widget.is_visible() && !c.widget.is_destroyed() }

impl Overlay {
    pub fn new() -> Self {
        let overlay = Self {
            inner: Rc::new_cyclic(|weak| Inner {
                owner: OwnerId::new(),
                widget: WidgetState::with_builtin_class(Rc::new(OverlayWidgetClass(weak.clone())), "GtkOverlay", "overlay"),
                state: RefCell::new(State { children: Vec::new(), border_width: 0, direction: WidgetLayoutDirection::LeftToRight }),
                next_child: Cell::new(0),
                position: HandledSignal::new(),
                base_handler: Cell::new(None),
                class_error: RefCell::new(None),
                placements: RefCell::new(Vec::new()),
                shaped_bounds: RefCell::new(Vec::new()),
            }),
        };
        let body = overlay.downgrade();
        overlay.widget().set_owned_body_capture(move || body.upgrade().map(OwnedWidget::new)).expect("fresh concrete body capture");
        let weak = overlay.downgrade();
        let h = overlay.widget().connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(o)) = (c, weak.upgrade()) { o.destroy_children(); }
        }).expect("new overlay base is live");
        overlay.inner.base_handler.set(Some(h));
        overlay
    }

    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn downgrade(&self) -> WeakOverlay { crate::handle::RcHandle::downgrade(self) }
    pub fn border_width(&self) -> u16 { self.inner.state.borrow().border_width }
    pub fn direction(&self) -> WidgetLayoutDirection { self.inner.state.borrow().direction }
    pub fn take_class_error(&self) -> Option<ToolkitError> { self.inner.class_error.borrow_mut().take() }
    fn live(&self) -> Result<(), ToolkitError> { self.widget().ensure_live() }

    fn index(&self, st: &State, id: OverlayChildId) -> Result<usize, ToolkitError> {
        if id.owner != self.inner.owner { return Err(foreign_err()); }
        st.children.iter().position(|c| c.id == id)
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::NotFound, "overlay: missing child"))
    }

    pub fn add(&self, object: &OwnedWidget) -> Result<OverlayChildId, ToolkitError> {
        self.admit(object, OverlayChildRole::Main)
    }
    pub fn add_overlay(&self, object: &OwnedWidget) -> Result<OverlayChildId, ToolkitError> {
        self.admit(object, OverlayChildRole::Overlay)
    }

    fn admit(&self, object: &OwnedWidget, role: OverlayChildRole) -> Result<OverlayChildId, ToolkitError> {
        self.live()?;
        if role == OverlayChildRole::Main && self.inner.state.borrow().main().is_some() {
            return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::AlreadyAttached, "overlay: main occupied"));
        }
        let w = object.widget_state();
        let transition = w.prepare_parent_transition(Some(&self.inner.widget))?;
        w.claim_container_parent(self.inner.owner, &self.inner.widget)?;
        let seq = self.inner.next_child.get() + 1;
        self.inner.next_child.set(seq);
        let id = OverlayChildId { owner: self.inner.owner, sequence: seq };
        let weak = self.downgrade();
        let handler = match w.connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(o)) = (c, weak.upgrade()) { let _ = o.remove(id); }
        }) {
            Ok(h) => h,
            Err(e) => { w.release_container_parent(self.inner.owner); return Err(e); }
        };
        let window = if role == OverlayChildRole::Overlay && self.widget().get_realized() {
            match self.create_child_window(&w, false) {
                Ok(win) => Some(win),
                Err(e) => { w.disconnect_changed(handler); w.release_container_parent(self.inner.owner); return Err(e); }
            }
        } else { None };
        let entry = ChildEntry { id, object: object.clone(), widget: w, role, pass_through: false, handler, window };
        let idx = {
            let mut st = self.inner.state.borrow_mut();
            if role == OverlayChildRole::Main { st.children.insert(0, entry); 0 }
            else { st.children.push(entry); st.children.len() - 1 }
        };
        transition.publish_now()?;
        self.widget().queue_resize()?;
        if role == OverlayChildRole::Overlay { self.notify_indices(idx)?; }
        Ok(id)
    }

    fn notify_indices(&self, start: usize) -> Result<(), ToolkitError> {
        let ws: Vec<_> = self.inner.state.borrow().children.get(start..).unwrap_or_default().iter().map(|c| c.widget.clone()).collect();
        for w in ws { w.child_notify("index")?; }
        Ok(())
    }

    pub fn child_index(&self, id: OverlayChildId) -> Result<i32, ToolkitError> {
        let st = self.inner.state.borrow();
        let idx = self.index(&st, id)?;
        if st.children[idx].role == OverlayChildRole::Main { Ok(-1) }
        else { Ok((idx - usize::from(st.main().is_some())) as i32) }
    }

    pub fn reorder_overlay(&self, id: OverlayChildId, req: i32) -> Result<(), ToolkitError> {
        self.live()?;
        let (old_idx, clamped, widget) = {
            let mut st = self.inner.state.borrow_mut();
            let idx = self.index(&st, id)?;
            if st.children[idx].role == OverlayChildRole::Main { return Ok(()); }
            let off = usize::from(st.main().is_some());
            let old_idx = idx - off;
            let len = st.children.len() - off;
            let target = usize::try_from(req).unwrap_or(len);
            let clamped = target.min(len - 1);
            if clamped == old_idx { return Ok(()); }
            let new_idx = if target >= len { len - 1 } else { target - usize::from(old_idx < target) };
            let moved = st.children.remove(idx);
            let w = moved.widget.clone();
            st.children.insert(off + new_idx, moved);
            (old_idx, clamped, w)
        };
        let ws: Vec<_> = {
            let st = self.inner.state.borrow();
            let off = usize::from(st.main().is_some());
            let (first, last) = (old_idx.min(clamped), old_idx.max(clamped));
            st.children.get(off + first..=off + last).unwrap_or_default().iter().map(|c| c.widget.clone()).collect()
        };
        for w in ws { w.child_notify("index")?; }
        if widget.is_visible() && self.widget().is_visible() { self.widget().queue_resize()?; }
        Ok(())
    }

    pub fn overlay_pass_through(&self, id: OverlayChildId) -> Result<bool, ToolkitError> {
        let st = self.inner.state.borrow();
        Ok(st.children[self.index(&st, id)?].pass_through)
    }

    pub fn set_overlay_pass_through(&self, id: OverlayChildId, pass_through: bool) -> Result<(), ToolkitError> {
        self.live()?;
        let (widget, window) = {
            let mut st = self.inner.state.borrow_mut();
            let idx = self.index(&st, id)?;
            let c = &mut st.children[idx];
            if c.role == OverlayChildRole::Main { return Ok(()); }
            if c.pass_through == pass_through {
                let w = c.widget.clone();
                drop(st);
                w.child_notify("pass-through")?;
                return Ok(());
            }
            c.pass_through = pass_through;
            (c.widget.clone(), c.window.clone())
        };
        if let Some(w) = window { wait_window(&w, w.set_pass_through(pass_through))?; }
        widget.child_notify("pass-through")?;
        Ok(())
    }

    pub fn remove(&self, id: OverlayChildId) -> Result<OwnedWidget, ToolkitError> {
        self.live()?;
        let widget = {
            let st = self.inner.state.borrow();
            st.children[self.index(&st, id)?].widget.clone()
        };
        let was_visible = widget.is_visible();
        let transition = if widget.is_destroyed() { None } else { Some(widget.prepare_parent_transition(None)?) };
        let (idx, child) = {
            let mut st = self.inner.state.borrow_mut();
            let idx = self.index(&st, id)?;
            (idx, st.children.remove(idx))
        };
        child.widget.release_container_parent(self.inner.owner);
        child.widget.disconnect_changed(child.handler);
        self.inner.placements.borrow_mut().retain(|(k, _)| *k != id);
        if let Some(t) = transition { t.publish_now()?; }
        if let Some(win) = &child.window {
            let w = self.widget();
            wait_window(win, destroy_widget_child_window(&w, win))?;
            if !child.widget.is_destroyed() && !child.widget.get_realized() {
                child.widget.set_parent_window(None)?;
            }
        }
        let main = child.role == OverlayChildRole::Main;
        if was_visible && (main || self.widget().is_visible()) { self.widget().queue_resize()?; }
        if !main { self.notify_indices(idx)?; }
        Ok(child.object)
    }

    pub fn set_border_width(&self, border_width: u16) -> Result<(), ToolkitError> {
        self.live()?;
        if std::mem::replace(&mut self.inner.state.borrow_mut().border_width, border_width) != border_width {
            self.widget().notify_property("border-width");
            self.widget().queue_resize()?;
        }
        Ok(())
    }

    pub fn set_direction(&self, direction: WidgetLayoutDirection) -> Result<(), ToolkitError> {
        self.live()?;
        if std::mem::replace(&mut self.inner.state.borrow_mut().direction, direction) != direction {
            self.widget().queue_resize()?;
        }
        Ok(())
    }

    fn destroy_children(&self) {
        self.inner.position.disconnect_all();
        let children = std::mem::take(&mut self.inner.state.borrow_mut().children);
        for c in &children {
            c.widget.release_container_parent(self.inner.owner);
            c.widget.disconnect_changed(c.handler);
        }
        for c in &children { c.widget.destroy(); }
    }

    pub fn connect_get_child_position(
        &self,
        cb: impl Fn(&OverlayPositionQuery) -> Result<Option<PixelRect>, ToolkitError> + 'static,
    ) -> HandlerId {
        self.inner.position.connect(move |req| {
            let res = match cb(&req.query) {
                Ok(None) => return false,
                Ok(Some(r)) => check_rectangle(r).map(|()| r),
                Err(e) => Err(e),
            };
            req.result.replace(Some(res));
            true
        })
    }

    pub fn disconnect_get_child_position(&self, handler: HandlerId) -> bool {
        self.inner.position.disconnect(handler)
    }

    pub fn get_child_position(
        &self,
        query: &OverlayPositionQuery,
        default: impl FnOnce() -> Result<PixelRect, ToolkitError>,
    ) -> Result<PixelRect, ToolkitError> {
        self.live()?;
        {
            let st = self.inner.state.borrow();
            if st.children[self.index(&st, query.id)?].role != OverlayChildRole::Overlay {
                return Err(foreign_err());
            }
        }
        let req = OverlayPositionRequest { query: query.clone(), result: RefCell::new(None) };
        let rect = match self.inner.position.emit_handled(&req) {
            Some(_) => req.result.take().ok_or_else(invalid_pos_err)??,
            None => default()?,
        };
        check_rectangle(rect)?;
        Ok(rect)
    }

    fn class_request_mode(&self) -> Result<WidgetRequestMode, ToolkitError> {
        let (mut h, mut v) = (0, 0);
        for c in self.inner.state.borrow().children.clone() {
            match c.widget.request_mode()? {
                WidgetRequestMode::HeightForWidth => h += 1,
                WidgetRequestMode::WidthForHeight => v += 1,
                WidgetRequestMode::ConstantSize => {}
            }
        }
        Ok(if h == 0 && v == 0 { WidgetRequestMode::ConstantSize }
            else if v > h { WidgetRequestMode::WidthForHeight }
            else { WidgetRequestMode::HeightForWidth })
    }

    fn class_measure(&self, axis: WidgetLayoutAxis, for_size: i32) -> Result<WidgetAxisSize, ToolkitError> {
        let border = i32::from(self.border_width()) * BORDER_EDGES;
        let main = self.inner.state.borrow().main().filter(|c| shown(c)).cloned();
        let Some(main) = main else { return Ok(WidgetAxisSize { minimum: border, natural: border }); };
        let fs = if for_size < 0 { -1 } else { (for_size - border).max(0) };
        let sz = main.widget.preferred_axis(axis, fs)?;
        Ok(WidgetAxisSize {
            minimum: sz.minimum.checked_add(border).ok_or_else(overflow_err)?,
            natural: sz.natural.checked_add(border).ok_or_else(overflow_err)?,
        })
    }

    fn child_windows(&self) -> Vec<(WidgetState, GdkWindow)> {
        self.inner.state.borrow().children.iter()
            .filter_map(|c| Some((c.widget.clone(), c.window.clone()?)))
            .collect()
    }

    fn create_child_window(&self, child: &WidgetState, pass_through: bool) -> Result<GdkWindow, ToolkitError> {
        let w = self.widget();
        let parent = w.get_window()
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window"))?;
        let win = create_widget_child_window(&w, &parent, child.allocation(), GdkEventMask::EXPOSURE, false)?;
        win.mark_overlay();
        let cfg = wait_window(&win, win.set_pass_through(pass_through))
            .and_then(|()| child.set_parent_window(Some(win.clone())));
        if let Err(e) = cfg {
            let _ = wait_window(&win, win.destroy());
            return Err(e);
        }
        Ok(win)
    }

    fn realize_child_windows(&self) -> Result<(), ToolkitError> {
        let pending: Vec<_> = self.inner.state.borrow().overlays().iter()
            .filter(|c| c.window.is_none())
            .map(|c| (c.id, c.widget.clone(), c.pass_through))
            .collect();
        for (id, child, pt) in pending {
            let win = self.create_child_window(&child, pt)?;
            if let Some(e) = self.inner.state.borrow_mut().children.iter_mut().find(|e| e.id == id) {
                e.window = Some(win);
            }
        }
        Ok(())
    }

    async fn retire_child_windows(&self) -> Result<(), ToolkitError> {
        let retired: Vec<_> = self.inner.state.borrow_mut().children.iter_mut()
            .filter_map(|c| Some((c.widget.clone(), c.window.take()?)))
            .collect();
        let w = self.widget();
        for (child, win) in retired {
            destroy_widget_child_window(&w, &win).await?;
            if !child.is_destroyed() && !child.get_realized() { child.set_parent_window(None)?; }
        }
        Ok(())
    }

    fn allocate_class(&self, allocation: GdkRectangle) -> Result<(), ToolkitError> {
        let snap = self.inner.state.borrow().clone();
        if let Some(main) = snap.main().filter(|c| c.widget.is_visible()) {
            main.widget.size_allocate(allocation)?;
        }
        let reference = self.main_reference(&snap)?;
        let mapped = self.widget().get_mapped();
        let count = snap.overlays().len();
        for child in snap.overlays() {
            if let (true, Some(win)) = (mapped, &child.window) {
                if child.widget.is_visible() {
                    if count > 1 || !win.is_logically_mapped() { wait_window(win, win.show())?; }
                } else if win.is_logically_mapped() {
                    wait_window(win, win.hide())?;
                    if win.native_display().worker().is_wayland() {
                        if let Some(main) = snap.main() { main.widget.queue_draw()?; }
                    }
                }
            }
            if !child.widget.is_visible() { continue; }
            let rect = self.class_child_position(child, allocation, reference)?;
            let mut placed = GdkRectangle {
                x: narrow(rect.x())?, y: narrow(rect.y())?,
                width: narrow(i64::from(rect.width()))?, height: narrow(i64::from(rect.height()))?,
            };
            self.update_edge_classes(child, placed, allocation)?;
            if !self.widget().get_has_window() {
                placed.x = placed.x.saturating_add(allocation.x);
                placed.y = placed.y.saturating_add(allocation.y);
            }
            {
                let mut pl = self.inner.placements.borrow_mut();
                pl.retain(|(id, _)| *id != child.id);
                pl.push((child.id, WidgetWindowOrigin { x: placed.x, y: placed.y }));
            }
            if let Some(win) = &child.window {
                wait_window(win, win.move_resize(f64::from(placed.x), f64::from(placed.y), f64::from(placed.width), f64::from(placed.height)))?;
                self.sync_overlay_corner_shape(child, win, placed);
            }
            child.widget.size_allocate(GdkRectangle { x: 0, y: 0, width: placed.width, height: placed.height })?;
        }
        Ok(())
    }

    fn sync_overlay_corner_shape(&self, child: &ChildEntry, win: &GdkWindow, placed: GdkRectangle) {
        let (w, h) = (placed.width.max(0) as u32, placed.height.max(0) as u32);
        let radii = child.widget.get_style_context().ok().and_then(|c| c.capture().ok()).map(|s| {
            let css = s.computed();
            let (wf, hf) = (f64::from(w), f64::from(h));
            let res = |c: crate::css::CssCornerRadius| c.x.resolve(wf).min(c.y.resolve(hf)).max(0.0);
            [res(css.border_radii.top_left), res(css.border_radii.top_right), res(css.border_radii.bottom_right), res(css.border_radii.bottom_left)]
        }).unwrap_or([0.0; 4]);
        let key = radii.map(|r| (r.clamp(0.0, 4096.0) * 16.0).round() as u32);
        let has_radius = key.iter().any(|&v| v > 0);
        let mut cache = self.inner.shaped_bounds.borrow_mut();
        let prev = cache.iter().find(|(id, _, _, _)| *id == child.id).copied();
        if prev == Some((child.id, w, h, key)) || (!has_radius && prev.is_none()) { return; }
        if win.queue_rounded_bounding_shape(w, h, radii).is_ok() {
            cache.retain(|(id, _, _, _)| *id != child.id);
            if has_radius { cache.push((child.id, w, h, key)); }
        }
    }

    fn main_reference(&self, snap: &State) -> Result<PixelRect, ToolkitError> {
        let a = self.widget().allocation();
        let whole = PixelRect::new(0, 0, a.width.max(0) as u32, a.height.max(0) as u32)?;
        let Some(main) = snap.main() else { return Ok(whole); };
        let scrolled = main.object.downcast_ref::<crate::scrolled_window::ScrolledWindow>()
            .and_then(crate::scrolled_window::ScrolledWindow::child);
        let Some(content) = scrolled.map(|c| c.widget_state()) else { return Ok(whole); };
        let (x, y) = content.translate_coordinates(&main.widget, 0, 0)?.unwrap_or((0, 0));
        PixelRect::new(i64::from(x), i64::from(y), content.allocated_width().max(0) as u32, content.allocated_height().max(0) as u32)
    }

    fn class_child_position(&self, child: &ChildEntry, alloc: GdkRectangle, reference: PixelRect) -> Result<PixelRect, ToolkitError> {
        let bounds = PixelRect::new(i64::from(alloc.x), i64::from(alloc.y), alloc.width.max(0) as u32, alloc.height.max(0) as u32)?;
        let (layout, direction) = (child.widget.layout_properties(), child.widget.direction());
        let query = OverlayPositionQuery { id: child.id, object: child.object.downgrade(), bounds, reference, layout, direction };
        self.get_child_position(&query, || {
            let (min, nat) = child.widget.get_preferred_size()?;
            default_position(reference, (min.width.max(0) as u32, min.height.max(0) as u32), (nat.width.max(0) as u32, nat.height.max(0) as u32), layout, direction)
        })
    }

    fn update_edge_classes(&self, child: &ChildEntry, placed: GdkRectangle, alloc: GdkRectangle) -> Result<(), ToolkitError> {
        let local = PixelRect::new(i64::from(placed.x), i64::from(placed.y), placed.width.max(0) as u32, placed.height.max(0) as u32)?;
        let owner = PixelRect::new(0, 0, alloc.width.max(0) as u32, alloc.height.max(0) as u32)?;
        let edges = edge_flags(local, owner, child.widget.layout_properties(), child.widget.direction());
        let se = |e: ToolkitError| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Style, format!("widget class: style: {e:?}"));
        let ctx = child.widget.get_style_context().map_err(se)?;
        for (cls, want) in OVERLAY_EDGE_CLASSES.into_iter().zip([edges.left, edges.right, edges.top, edges.bottom]) {
            if want && !ctx.has_class(cls) { ctx.add_class(cls).map_err(se)?; }
            else if !want && ctx.has_class(cls) { ctx.remove_class(cls); }
        }
        Ok(())
    }
}

struct OverlayWidgetClass(Weak<Inner>);
impl OverlayWidgetClass {
    fn overlay(&self) -> Option<Overlay> { self.0.upgrade().map(|inner| Overlay { inner }) }
    fn run<T>(&self, fallback: T, step: impl FnOnce(&Overlay) -> Result<T, ToolkitError>) -> T {
        let Some(o) = self.overlay() else { return fallback; };
        step(&o).unwrap_or_else(|e| { o.inner.class_error.replace(Some(e)); fallback })
    }
    fn measure(&self, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize {
        self.run(WidgetAxisSize { minimum: -1, natural: -1 }, |o| o.class_measure(axis, for_size))
    }
}

impl WidgetClass for OverlayWidgetClass {
    fn can_draw_directly(&self) -> bool { true }
    fn raster_child_window_origin(&self, _: &WidgetState, child: &WidgetState) -> Option<WidgetWindowOrigin> {
        let o = self.overlay()?;
        let id = o.inner.state.borrow().children.iter()
            .find(|e| e.role == OverlayChildRole::Overlay && e.widget.shares_state_with(child))
            .map(|e| e.id);
        let placed = id.and_then(|id| o.inner.placements.borrow().iter().find(|(k, _)| *k == id).map(|(_, orig)| *orig));
        Some(placed.unwrap_or_default())
    }
    fn get_request_mode(&self, _: &WidgetState) -> WidgetRequestMode { self.run(WidgetRequestMode::ConstantSize, Overlay::class_request_mode) }
    fn get_preferred_width(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Horizontal, -1) }
    fn get_preferred_height(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Vertical, -1) }
    fn get_preferred_width_for_height(&self, _: &WidgetState, h: i32) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Horizontal, h) }
    fn get_preferred_height_for_width(&self, _: &WidgetState, w: i32) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Vertical, w) }
    fn realize(&self, w: &WidgetState) -> Result<(), ToolkitError> {
        w.realize_default()?;
        self.overlay().map_or(Ok(()), |o| o.realize_child_windows())
    }
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let first = w.map_container_default().await?;
            if let Some(o) = self.overlay() {
                for (c, win) in o.child_windows() {
                    if c.is_visible() && c.is_child_visible() { win.show().await?; }
                }
            }
            Ok(first)
        })
    }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            if let Some(o) = self.overlay() {
                for (_, win) in o.child_windows() { if win.is_visible().await? { win.hide().await?; } }
            }
            w.unmap_container_default().await
        })
    }
    fn unrealize<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let first = w.unrealize_default().await?;
            if let Some(o) = self.overlay() { o.retire_child_windows().await?; }
            Ok(first)
        })
    }
    fn size_allocate(&self, w: &WidgetState, alloc: GdkRectangle, _: i32) -> Result<(), ToolkitError> {
        w.set_allocation(alloc)?;
        let o = self.overlay().ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation"))?;
        o.allocate_class(alloc).map_err(|e| {
            o.inner.class_error.replace(Some(e));
            ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request")
        })
    }
    fn draw_checked(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> { draw_container_children(draw) }
}

fn narrow(v: i64) -> Result<i32, ToolkitError> { i32::try_from(v).map_err(|_| overflow_err()) }

fn check_rectangle(r: PixelRect) -> Result<(), ToolkitError> {
    if r.width() > MAX_PIXEL_COUNT || r.height() > MAX_PIXEL_COUNT { return Err(overflow_err()); }
    narrow(r.x())?; narrow(r.y())?; narrow(r.right())?; narrow(r.bottom())?;
    Ok(())
}

fn effective_alignment(a: WidgetAlignment, d: WidgetLayoutDirection) -> WidgetAlignment {
    match (a, d) {
        (WidgetAlignment::Start, WidgetLayoutDirection::RightToLeft) => WidgetAlignment::End,
        (WidgetAlignment::End, WidgetLayoutDirection::RightToLeft) => WidgetAlignment::Start,
        _ => a,
    }
}

fn default_position(reference: PixelRect, min: (u32, u32), nat: (u32, u32), layout: WidgetLayoutProperties, dir: WidgetLayoutDirection) -> Result<PixelRect, ToolkitError> {
    let axis = |orig: i64, avail: u32, mn: u32, nt: u32, align| -> Result<(i64, u32), ToolkitError> {
        let mut sz = mn.max(avail.min(nt));
        let off = match align {
            WidgetAlignment::Start => 0,
            WidgetAlignment::Fill => { sz = sz.max(avail); 0 }
            WidgetAlignment::Center => i64::from(avail / 2) - i64::from(sz / 2),
            WidgetAlignment::End => i64::from(avail) - i64::from(sz),
            WidgetAlignment::Baseline => return Err(invalid_pos_err()),
        };
        Ok((orig + off, sz))
    };
    let (x, w) = axis(reference.x(), reference.width(), min.0, nat.0, effective_alignment(layout.horizontal_alignment(), dir))?;
    let (y, h) = axis(reference.y(), reference.height(), min.1, nat.1, layout.vertical_alignment())?;
    let r = PixelRect::new(x, y, w, h)?;
    check_rectangle(r)?;
    Ok(r)
}

fn edge_flags(rect: PixelRect, reference: PixelRect, layout: WidgetLayoutProperties, dir: WidgetLayoutDirection) -> OverlayEdges {
    let h = effective_alignment(layout.horizontal_alignment(), dir);
    let v = layout.vertical_alignment();
    OverlayEdges {
        left: h == WidgetAlignment::Start && rect.x() == reference.x(),
        right: h == WidgetAlignment::End && rect.right() == reference.right(),
        top: v == WidgetAlignment::Start && rect.y() == reference.y(),
        bottom: v == WidgetAlignment::End && rect.bottom() == reference.bottom(),
    }
}
