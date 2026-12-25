//! Module: hex_toolkit.fixed
//! Purpose: Own fixed-position concrete children and GtkLayout scrolled canvas.

use crate::adjustment::{Adjustment, AdjustmentProperty as AP};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_event::GdkEventMask;
use crate::gdk_window::GdkWindow;
use crate::geometry::{GdkRectangle, PixelRect};
use crate::identity::OwnerId;
use crate::signal::HandlerId;
use crate::viewport::{Scrollable, ScrollablePolicies, ViewportScrollPolicy};
use crate::widget::{
    WidgetChange, WidgetClass, WidgetDraw, WidgetError, WidgetNativeClassFuture, WidgetState,
    WidgetWindowOrigin,
};
use crate::widget_layout::{WidgetAxisSize, WidgetLayoutAxis};
use crate::widget_object::{OwnedWidget, WidgetObject};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

const BORDER_EDGES: i32 = 2;
const DEFAULT_EXTENT: u32 = 100;
const LAYOUT_STEP_FRACTION: f64 = 0.1;
const LAYOUT_PAGE_FRACTION: f64 = 0.9;

fn missing_window() -> ToolkitError { ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window") }
fn native_wrap(e: ToolkitError) -> ToolkitError { ToolkitError::message(ErrorDomain::Widget, ErrorKind::Native, format!("widget class: native: {:?}", Box::new(e))) }
fn worker_err(e: impl std::fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("gdk window: worker: {e:?}")) }

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct FixedChildId { owner: OwnerId, sequence: u64 }

struct FixedChild {
    id: FixedChildId,
    object: OwnedWidget,
    widget: WidgetState,
    x: i32,
    y: i32,
    handler: HandlerId,
}

#[doc(hidden)]
pub struct Inner {
    owner: OwnerId,
    widget: WidgetState,
    children: RefCell<Vec<FixedChild>>,
    next_child: Cell<u64>,
    border_width: Cell<u16>,
    class_error: RefCell<Option<ToolkitError>>,
    base_handler: Cell<Option<HandlerId>>,
    canvas: RefCell<Weak<LayoutCanvasInner>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(h) = self.base_handler.take() { self.widget.disconnect_changed(h); }
        for c in self.children.get_mut().drain(..) {
            c.widget.disconnect_changed(c.handler);
            c.widget.release_container_parent(self.owner);
        }
    }
}

struct FixedWidgetClass(Weak<Inner>);

impl FixedWidgetClass {
    fn owner(&self) -> Option<Fixed> { self.0.upgrade().map(|inner| Fixed { inner }) }
    fn canvas(&self) -> Option<LayoutCanvas> { self.0.upgrade()?.canvas.borrow().upgrade().map(LayoutCanvas) }
    fn measure(&self, axis: WidgetLayoutAxis) -> WidgetAxisSize {
        if self.canvas().is_some() { return WidgetAxisSize { minimum: 0, natural: 0 }; }
        let Some(owner) = self.owner() else { return WidgetAxisSize { minimum: 0, natural: 0 }; };
        owner.measure_widgets(axis).unwrap_or_else(|e| {
            owner.retain_class_error(e);
            WidgetAxisSize { minimum: -1, natural: -1 }
        })
    }
}

impl WidgetClass for FixedWidgetClass {
    fn can_draw_directly(&self) -> bool { self.canvas().is_none() }
    fn get_preferred_width(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Horizontal) }
    fn get_preferred_height(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Vertical) }

    fn realize(&self, w: &WidgetState) -> Result<(), ToolkitError> {
        if let Some(c) = self.canvas() { return c.realize_native(); }
        if w.get_has_window() { crate::container::realize_own_window(w, GdkEventMask::EXPOSURE)?; return Ok(()); }
        w.realize_default()
    }
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            match self.canvas() { Some(c) => c.map_native().await, None => w.map_container_default().await }
        })
    }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(w.unmap_container_default()) }
    fn unrealize<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            if let Some(c) = self.canvas() { c.unrealize_bin().await?; }
            w.unrealize_default().await
        })
    }
    fn size_allocate(&self, w: &WidgetState, rect: GdkRectangle, _: i32) -> Result<(), ToolkitError> {
        if let Some(c) = self.canvas() { return c.allocate_class(rect); }
        let stale = || ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation");
        let owner = self.owner().ok_or_else(stale)?;
        w.size_allocate_default(rect)?;
        owner.allocate_widgets(rect).map_err(|e| { owner.retain_class_error(e); stale() })
    }
    fn raster_child_window_origin(&self, _: &WidgetState, _: &WidgetState) -> Option<WidgetWindowOrigin> {
        let Some(c) = self.canvas() else { return Some(WidgetWindowOrigin::default()); };
        let [x, y] = c.bin_position().ok()?;
        Some(WidgetWindowOrigin { x, y })
    }
    fn draw_checked(&self, ev: &WidgetDraw) -> Result<bool, ToolkitError> {
        if self.canvas().is_some() { return crate::container::draw_container_children(ev); }
        if let Some(owner) = self.owner() {
            for w in owner.child_widgets() {
                if w.is_effectively_visible() {
                    if let Err(e) = crate::container::draw_raster_child(&w, &ev.context) {
                        owner.retain_class_error(ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: container draw: {:?}", Box::new(e))));
                    }
                }
            }
        }
        Ok(false)
    }
}

#[derive(Clone)]
pub struct Fixed { inner: Rc<Inner> }

crate::impl_rc_handle!(Fixed => Inner, inner);
pub type WeakFixed = crate::handle::WeakHandle<Fixed>;

impl Default for Fixed { fn default() -> Self { Self::new() } }

impl WidgetObject for Fixed {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn remove_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        let id = self.child_id(child).ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "widget child removal: not child"))?;
        self.remove(id).map(drop).map_err(ToolkitError::class)
    }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { Ok(self.children()) }
}

impl Fixed {
    pub fn new() -> Self {
        let fixed = Self {
            inner: Rc::new_cyclic(|weak| Inner {
                owner: OwnerId::new(),
                widget: WidgetState::with_builtin_class(Rc::new(FixedWidgetClass(weak.clone())), "GtkFixed", "widget"),
                children: RefCell::new(Vec::new()),
                next_child: Cell::new(0),
                border_width: Cell::new(0),
                class_error: RefCell::new(None),
                base_handler: Cell::new(None),
                canvas: RefCell::new(Weak::new()),
            }),
        };
        let body = fixed.downgrade();
        fixed.widget().set_owned_body_capture(move || body.upgrade().map(OwnedWidget::new)).expect("fresh concrete body capture");
        let weak = fixed.downgrade();
        let h = fixed.widget().connect_changed(move |c| {
            if let (Some(f), WidgetChange::Destroyed) = (weak.upgrade(), c) { f.destroy_children(); }
        }).expect("new fixed base is live");
        fixed.inner.base_handler.set(Some(h));
        fixed
    }

    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn downgrade(&self) -> WeakFixed { crate::handle::RcHandle::downgrade(self) }
    pub fn border_width(&self) -> u16 { self.inner.border_width.get() }
    pub fn take_class_error(&self) -> Option<ToolkitError> { self.inner.class_error.borrow_mut().take() }
    fn retain_class_error(&self, e: ToolkitError) { self.inner.class_error.replace(Some(e)); }

    pub fn set_border_width(&self, bw: u16) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.inner.border_width.replace(bw) != bw {
            self.widget().notify_property("border-width");
            self.widget().queue_resize()?;
        }
        Ok(())
    }

    pub fn children(&self) -> Vec<OwnedWidget> { self.inner.children.borrow().iter().map(|c| c.object.clone()).collect() }
    fn child_widgets(&self) -> Vec<WidgetState> { self.inner.children.borrow().iter().map(|c| c.widget.clone()).collect() }
    fn placed_children(&self) -> Vec<(WidgetState, i32, i32)> { self.inner.children.borrow().iter().map(|c| (c.widget.clone(), c.x, c.y)).collect() }

    pub fn child_id(&self, obj: &OwnedWidget) -> Option<FixedChildId> {
        let w = obj.widget_state();
        self.inner.children.borrow().iter().find(|c| c.widget.shares_state_with(&w)).map(|c| c.id)
    }

    pub fn child_position(&self, id: FixedChildId) -> Result<(i32, i32), ToolkitError> {
        let children = self.inner.children.borrow();
        let c = &children[self.index(&children, id)?];
        Ok((c.x, c.y))
    }

    fn index(&self, children: &[FixedChild], id: FixedChildId) -> Result<usize, ToolkitError> {
        if id.owner != self.inner.owner { return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::ForeignChild, "foreign fixed child")); }
        children.iter().position(|c| c.id == id).ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::NotFound, "missing fixed child"))
    }

    fn measure_widgets(&self, axis: WidgetLayoutAxis) -> Result<WidgetAxisSize, ToolkitError> {
        let mut size = WidgetAxisSize { minimum: 0, natural: 0 };
        for (w, x, y) in self.placed_children() {
            if !w.is_visible() { continue; }
            let (req, pos) = match axis {
                WidgetLayoutAxis::Horizontal => (w.get_preferred_width()?, x),
                WidgetLayoutAxis::Vertical => (w.get_preferred_height()?, y),
            };
            size.minimum = size.minimum.max(pos.saturating_add(req.minimum));
            size.natural = size.natural.max(pos.saturating_add(req.natural));
        }
        let b = i32::from(self.border_width()) * BORDER_EDGES;
        size.minimum = size.minimum.saturating_add(b);
        size.natural = size.natural.saturating_add(b);
        Ok(size)
    }

    fn allocate_widgets(&self, alloc: GdkRectangle) -> Result<(), ToolkitError> {
        let b = i32::from(self.border_width());
        let (ox, oy) = if self.widget().get_has_window() { (0, 0) } else { (alloc.x, alloc.y) };
        for (w, x, y) in self.placed_children() {
            if !w.is_visible() { continue; }
            let req = w.get_child_requisition()?;
            w.size_allocate(GdkRectangle {
                x: ox.saturating_add(b).saturating_add(x),
                y: oy.saturating_add(b).saturating_add(y),
                width: req.width, height: req.height,
            })?;
        }
        Ok(())
    }

    pub fn put(&self, obj: &OwnedWidget, x: i32, y: i32) -> Result<FixedChildId, ToolkitError> {
        let (id, published) = self.attach(obj, x, y)?;
        if published? { obj.widget_state().finish_parent_native()?; }
        Ok(id)
    }

    pub fn add(&self, obj: &OwnedWidget) -> Result<FixedChildId, ToolkitError> { self.put(obj, 0, 0) }

    fn attach(&self, obj: &OwnedWidget, x: i32, y: i32) -> Result<(FixedChildId, Result<bool, ToolkitError>), ToolkitError> {
        self.widget().ensure_live()?;
        let w = obj.widget_state();
        let trans = w.prepare_parent_transition(Some(&self.inner.widget))?;
        w.claim_container_parent(self.inner.owner, &self.inner.widget)?;
        let seq = self.inner.next_child.get() + 1;
        self.inner.next_child.set(seq);
        let id = FixedChildId { owner: self.inner.owner, sequence: seq };
        let weak = self.downgrade();
        let handler = match w.connect_changed(move |c| {
            if let (Some(f), WidgetChange::Destroyed) = (weak.upgrade(), c) { let _ = f.remove(id); }
        }) {
            Ok(h) => h,
            Err(e) => { w.release_container_parent(self.inner.owner); return Err(e); }
        };
        if let Some(bin) = self.inner.canvas.borrow().upgrade().and_then(|c| LayoutCanvas(c).get_bin_window()) {
            if let Err(e) = w.set_parent_window(Some(bin)) {
                w.disconnect_changed(handler);
                w.release_container_parent(self.inner.owner);
                return Err(native_wrap(e));
            }
        }
        self.inner.children.borrow_mut().push(FixedChild { id, object: obj.clone(), widget: w, x, y, handler });
        Ok((id, trans.publish()))
    }

    pub fn move_child(&self, id: FixedChildId, x: i32, y: i32) -> Result<(), ToolkitError> {
        self.move_child_with_policy(id, x, y, false)
    }

    fn move_child_with_policy(&self, id: FixedChildId, x: i32, y: i32, layout: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let (w, xc, yc) = {
            let mut children = self.inner.children.borrow_mut();
            let idx = self.index(&children, id)?;
            let c = &mut children[idx];
            let ch = (c.x != x, c.y != y);
            c.x = x; c.y = y;
            (c.widget.clone(), ch.0, ch.1)
        };
        w.freeze_child_notify();
        let mut res = Ok(());
        if xc || layout { res = w.child_notify("x"); }
        if res.is_ok() && (yc || layout) { res = w.child_notify("y"); }
        let thawed = w.thaw_child_notify();
        res?;
        thawed?;
        if w.is_visible() && self.widget().is_visible() {
            if layout { w.queue_resize()?; } else { self.widget().queue_resize()?; }
        }
        Ok(())
    }

    pub fn remove(&self, id: FixedChildId) -> Result<OwnedWidget, ToolkitError> {
        let w = {
            let children = self.inner.children.borrow();
            children[self.index(&children, id)?].widget.clone()
        };
        let trans = (!w.is_destroyed()).then(|| w.prepare_parent_transition(None)).transpose()?;
        let child = {
            let mut children = self.inner.children.borrow_mut();
            let idx = self.index(&children, id)?;
            children.remove(idx)
        };
        child.widget.release_container_parent(self.inner.owner);
        child.widget.disconnect_changed(child.handler);
        let published = trans.map(|t| t.publish());
        if child.widget.is_visible() && self.widget().is_visible() { self.widget().queue_resize()?; }
        if let Some(p) = published { p?; }
        Ok(child.object)
    }

    fn destroy_children(&self) {
        let children = std::mem::take(&mut *self.inner.children.borrow_mut());
        for c in &children {
            c.widget.release_container_parent(self.inner.owner);
            c.widget.disconnect_changed(c.handler);
        }
        for c in &children { c.widget.destroy(); }
    }
}

crate::define_property_enum! {
    pub enum LayoutCanvasProperty { Width => "width", Height => "height" }
}

struct LayoutCanvasState {
    width: u32,
    height: u32,
    viewport: Option<PixelRect>,
    bin_window: Option<GdkWindow>,
    horizontal: Adjustment,
    vertical: Adjustment,
}

struct LayoutCanvasInner {
    fixed: Fixed,
    state: RefCell<LayoutCanvasState>,
    adjustment_handlers: [Cell<Option<HandlerId>>; 2],
    scroll_error: RefCell<Option<ToolkitError>>,
    scroll_policies: ScrollablePolicies,
}

impl Drop for LayoutCanvasInner {
    fn drop(&mut self) {
        let s = self.state.get_mut();
        for (i, adj) in [&s.horizontal, &s.vertical].into_iter().enumerate() {
            if let Some(h) = self.adjustment_handlers[i].take() { adj.disconnect_value_changed(h); }
        }
    }
}

#[derive(Clone)]
pub struct LayoutCanvas(Rc<LayoutCanvasInner>);

#[derive(Clone)]
pub struct LayoutCanvasChild {
    pub id: FixedChildId,
    pub object: OwnedWidget,
    pub x: f64,
    pub y: f64,
    pub clip: PixelRect,
}

impl WidgetObject for LayoutCanvas {
    fn widget_state(&self) -> WidgetState { self.0.fixed.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.fixed.show_all_children() }
    fn scrollable(&self) -> Option<&dyn Scrollable> { Some(self) }
}

impl Scrollable for LayoutCanvas {
    fn scroll_adjustment(&self, axis: WidgetLayoutAxis) -> Adjustment { self.adjustment(axis == WidgetLayoutAxis::Horizontal) }
    fn set_scroll_adjustment(&self, axis: WidgetLayoutAxis, adj: Option<Adjustment>) -> Result<(), Box<dyn std::error::Error>> {
        Ok(self.replace_adjustment(adj, axis == WidgetLayoutAxis::Horizontal)?)
    }
    fn scroll_policy(&self, axis: WidgetLayoutAxis) -> ViewportScrollPolicy { self.0.scroll_policies.get(axis) }
}

impl LayoutCanvas {
    pub fn get_scroll_policy(&self, axis: WidgetLayoutAxis) -> ViewportScrollPolicy { self.0.scroll_policies.get(axis) }
    pub fn set_scroll_policy(&self, axis: WidgetLayoutAxis, p: ViewportScrollPolicy) -> Result<(), ToolkitError> {
        self.0.scroll_policies.set(&self.widget(), axis, p)
    }

    pub fn new(horizontal: Option<Adjustment>, vertical: Option<Adjustment>) -> Result<Self, ToolkitError> {
        let mk = |g: Option<Adjustment>| match g {
            Some(v) => Ok(v),
            None => Adjustment::new(0.0, 0.0, f64::from(DEFAULT_EXTENT), 0.0, 0.0, 0.0),
        };
        let fixed = Fixed::new();
        fixed.widget().set_constructed_type("GtkLayout", "widget");
        fixed.widget().set_has_window(true)?;
        let owner = Self(Rc::new(LayoutCanvasInner {
            fixed,
            state: RefCell::new(LayoutCanvasState {
                width: DEFAULT_EXTENT, height: DEFAULT_EXTENT,
                viewport: None, bin_window: None,
                horizontal: mk(horizontal)?, vertical: mk(vertical)?,
            }),
            adjustment_handlers: [Cell::new(None), Cell::new(None)],
            scroll_error: RefCell::new(None),
            scroll_policies: ScrollablePolicies::default(),
        }));
        *owner.0.fixed.inner.canvas.borrow_mut() = Rc::downgrade(&owner.0);
        owner.observe_adjustment(true);
        owner.observe_adjustment(false);
        owner.configure_adjustments()?;
        Ok(owner)
    }

    fn bin_position(&self) -> Result<[i32; 2], ToolkitError> {
        let mut pos = [0; 2];
        for (i, v) in [-self.get_hadjustment().get_value(), -self.get_vadjustment().get_value()].into_iter().enumerate() {
            let v = v.trunc();
            if !v.is_finite() || v < f64::from(i32::MIN) || v > f64::from(i32::MAX) {
                return Err(ToolkitError::new(ErrorDomain::Window, ErrorKind::InvalidGeometry, "gdk window: coordinate range"));
            }
            pos[i] = v as i32;
        }
        Ok(pos)
    }

    fn bin_geometry(&self) -> Result<GdkRectangle, ToolkitError> {
        let [x, y] = self.bin_position()?;
        let (w, h) = self.get_size();
        let alloc = self.widget().allocation();
        let ext = |v: u32, p: i32| i32::try_from(v).unwrap_or(i32::MAX).max(p.max(0));
        Ok(GdkRectangle { x, y, width: ext(w, alloc.width), height: ext(h, alloc.height) })
    }

    fn realize_native(&self) -> Result<(), ToolkitError> {
        let w = self.widget();
        let outer = crate::container::realize_own_window(&w, GdkEventMask::VISIBILITY_NOTIFY)?;
        let created = self.bin_geometry().and_then(|g| {
            crate::container::create_widget_child_window(&w, &outer, g, GdkEventMask::EXPOSURE.union(GdkEventMask::SCROLL), false)
        });
        let bin = match created {
            Ok(b) => b,
            Err(e) => {
                let _ = w.unregister_window(&outer);
                let _ = w.set_window(None);
                let _ = w.set_realized(false);
                let _ = crate::container::wait_window(&outer, outer.destroy());
                return Err(e);
            }
        };
        self.0.state.borrow_mut().bin_window = Some(bin.clone());
        crate::container::wait_window(&bin, bin.show())?;
        for c in self.0.fixed.child_widgets() {
            if !c.get_realized() { c.set_parent_window(Some(bin.clone()))?; }
        }
        Ok(())
    }

    async fn map_native(&self) -> Result<Option<crate::x11::X11Request>, ToolkitError> {
        let w = self.widget();
        let outer = w.get_window().ok_or_else(missing_window)?;
        w.set_mapped(true)?;
        let mut first = None;
        for c in self.0.fixed.child_widgets() {
            if c.is_visible() && c.is_child_visible() && !c.get_mapped() { first = first.or(c.map().await?); }
        }
        outer.show().await?;
        Ok(first)
    }

    async fn unrealize_bin(&self) -> Result<(), ToolkitError> {
        if let Some(bin) = self.0.state.borrow_mut().bin_window.take() {
            crate::container::destroy_widget_child_window(&self.widget(), &bin).await?;
        }
        Ok(())
    }

    fn allocate_class(&self, alloc: GdkRectangle) -> Result<(), ToolkitError> {
        let w = self.widget();
        w.set_allocation(alloc)?;
        for (c, x, y) in self.0.fixed.placed_children() {
            if !c.is_visible() { continue; }
            let req = c.get_child_requisition()?;
            c.size_allocate(GdkRectangle { x, y, width: req.width, height: req.height })?;
        }
        let raster = w.get_window().is_none() && w.in_raster_toplevel();
        if w.get_realized() && !raster {
            let outer = w.get_window().ok_or_else(|| native_wrap(missing_window()))?;
            crate::container::wait_window(&outer, outer.move_resize(
                f64::from(alloc.x), f64::from(alloc.y), f64::from(alloc.width), f64::from(alloc.height),
            )).map_err(native_wrap)?;
            let (bw, bh) = self.get_size();
            if self.get_bin_window().is_some() {
                outer.native_display().worker().wait_native(self.resize_bin(bw, bh))
                    .map_err(|e| native_wrap(worker_err(e)))?.map_err(native_wrap)?;
            }
        }
        self.configure_adjustments().map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", Box::new(e))))
    }

    pub fn widget(&self) -> WidgetState { self.0.fixed.widget() }
    pub fn get_size(&self) -> (u32, u32) { let s = self.0.state.borrow(); (s.width, s.height) }
    pub fn get_hadjustment(&self) -> Adjustment { self.0.state.borrow().horizontal.clone() }
    pub fn get_vadjustment(&self) -> Adjustment { self.0.state.borrow().vertical.clone() }
    fn adjustment(&self, horiz: bool) -> Adjustment { if horiz { self.get_hadjustment() } else { self.get_vadjustment() } }
    pub fn disconnect_property_notify(&self, h: HandlerId) -> bool { self.widget().disconnect_notify(h) }
    pub fn set_hadjustment(&self, a: Option<Adjustment>) -> Result<(), ToolkitError> { self.replace_adjustment(a, true) }
    pub fn set_vadjustment(&self, a: Option<Adjustment>) -> Result<(), ToolkitError> { self.replace_adjustment(a, false) }
    pub fn put(&self, o: &OwnedWidget, x: i32, y: i32) -> Result<FixedChildId, ToolkitError> { self.0.fixed.put(o, x, y) }
    pub fn move_child(&self, id: FixedChildId, x: i32, y: i32) -> Result<(), ToolkitError> { self.0.fixed.move_child_with_policy(id, x, y, true) }
    pub fn remove(&self, id: FixedChildId) -> Result<OwnedWidget, ToolkitError> { self.0.fixed.remove(id) }

    pub fn get_bin_window(&self) -> Option<GdkWindow> {
        if self.widget().is_destroyed() || !self.widget().get_realized() { return None; }
        self.0.state.borrow().bin_window.clone().filter(|w| !w.is_destroyed())
    }

    pub fn get_property(&self, prop: LayoutCanvasProperty) -> u32 {
        let (w, h) = self.get_size();
        match prop { LayoutCanvasProperty::Width => w, LayoutCanvasProperty::Height => h }
    }

    pub async fn set_property(&self, prop: LayoutCanvasProperty, val: u32) -> Result<(), ToolkitError> {
        let (w, h) = self.get_size();
        match prop { LayoutCanvasProperty::Width => self.set_size_async(val, h).await, LayoutCanvasProperty::Height => self.set_size_async(w, val).await }
    }

    fn commit_size(&self, w: u32, h: u32) {
        let widget = self.widget();
        let _f = widget.freeze_property_notify();
        let (wc, hc) = {
            let mut s = self.0.state.borrow_mut();
            let ch = (s.width != w, s.height != h);
            s.width = w; s.height = h;
            ch
        };
        if wc { widget.notify_property("width"); }
        if hc { widget.notify_property("height"); }
    }

    pub fn set_size(&self, w: u32, h: u32) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        self.commit_size(w, h);
        let native = if self.widget().get_realized() {
            match self.get_bin_window() {
                Some(bin) => bin.native_display().worker().wait_native(self.resize_bin(w, h)).map_err(worker_err).and_then(|r| r),
                None => Err(missing_window()),
            }
        } else { Ok(()) };
        self.configure_adjustments()?;
        native
    }

    pub(crate) async fn set_size_async(&self, w: u32, h: u32) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        self.commit_size(w, h);
        let native = if self.widget().get_realized() { self.resize_bin(w, h).await } else { Ok(()) };
        self.configure_adjustments()?;
        native
    }

    async fn resize_bin(&self, w: u32, h: u32) -> Result<(), ToolkitError> {
        let bin = self.get_bin_window().ok_or_else(missing_window)?;
        let a = self.widget().allocation();
        bin.resize(f64::from(w.max(a.width.max(0) as u32)), f64::from(h.max(a.height.max(0) as u32))).await?;
        Ok(())
    }

    fn replace_adjustment(&self, adj: Option<Adjustment>, horiz: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let adj = match adj { Some(v) => v, None => Adjustment::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0)? };
        if self.adjustment(horiz).same_owner(&adj) { return Ok(()); }
        let old = {
            let mut s = self.0.state.borrow_mut();
            std::mem::replace(if horiz { &mut s.horizontal } else { &mut s.vertical }, adj)
        };
        if let Some(h) = self.0.adjustment_handlers[usize::from(!horiz)].take() { old.disconnect_value_changed(h); }
        self.observe_adjustment(horiz);
        self.configure_adjustment(horiz)?;
        self.widget().notify_property(if horiz { "hadjustment" } else { "vadjustment" });
        Ok(())
    }

    fn configure_adjustments(&self) -> Result<(), ToolkitError> {
        self.configure_adjustment(true)?;
        self.configure_adjustment(false)
    }

    fn configure_adjustment(&self, horiz: bool) -> Result<(), ToolkitError> {
        let adj = self.adjustment(horiz);
        let (ext, page) = {
            let s = self.0.state.borrow();
            let a = self.widget().allocation();
            if horiz { (s.width, a.width.max(0) as u32) } else { (s.height, a.height.max(0) as u32) }
        };
        let old = adj.get_value();
        let upper = f64::from(ext.max(page));
        let page = f64::from(page);
        let freeze = adj.freeze_notifications();
        for (p, v) in [(AP::Lower, 0.0), (AP::Upper, upper), (AP::PageSize, page), (AP::StepIncrement, page * LAYOUT_STEP_FRACTION), (AP::PageIncrement, page * LAYOUT_PAGE_FRACTION)] {
            adj.set_numeric_property(p, v)?;
        }
        freeze.finish();
        let clamped = old.max(0.0).min(upper - page);
        if clamped != old { adj.set_value(clamped)?; }
        Ok(())
    }

    fn observe_adjustment(&self, horiz: bool) {
        let adj = self.adjustment(horiz);
        let weak = Rc::downgrade(&self.0);
        let obs = adj.downgrade();
        let h = adj.connect_value_changed(move |_| {
            let (Some(inner), Some(obs)) = (weak.upgrade(), obs.upgrade()) else { return; };
            let owner = LayoutCanvas(inner);
            if owner.adjustment(horiz).same_owner(&obs) {
                if let Err(e) = owner.scroll_bin() { owner.0.scroll_error.replace(Some(e)); }
            }
        });
        self.0.adjustment_handlers[usize::from(!horiz)].set(Some(h));
    }

    fn scroll_bin(&self) -> Result<(), ToolkitError> {
        let w = self.widget();
        if w.is_destroyed() || !w.get_realized() { return Ok(()); }
        let pos = self.bin_position()?;
        let Some(bin) = self.get_bin_window() else {
            if w.get_window().is_none() && w.in_raster_toplevel() { return Ok(()); }
            return Err(missing_window());
        };
        bin.native_display().worker().wait_native(bin.move_window(f64::from(pos[0]), f64::from(pos[1]))).map_err(worker_err)??;
        Ok(())
    }

    pub fn allocate_viewport(&self, vp: PixelRect) -> Result<Vec<LayoutCanvasChild>, ToolkitError> {
        let narrow = |v: i64| i32::try_from(v).map_err(|_| ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidGeometry, "invalid canvas viewport"));
        self.widget().set_allocation_unchecked(GdkRectangle {
            x: narrow(vp.x())?, y: narrow(vp.y())?,
            width: narrow(i64::from(vp.width()))?, height: narrow(i64::from(vp.height()))?,
        })?;
        self.0.state.borrow_mut().viewport = Some(vp);
        self.configure_adjustments()?;
        Ok(self.children_in_viewport())
    }

    pub fn children_in_viewport(&self) -> Vec<LayoutCanvasChild> {
        let s = self.0.state.borrow();
        let Some(clip) = s.viewport else { return Vec::new(); };
        let (x, y) = (s.horizontal.get_value(), s.vertical.get_value());
        self.0.fixed.inner.children.borrow().iter()
            .filter(|c| c.widget.is_visible() && !c.widget.is_destroyed())
            .map(|c| LayoutCanvasChild {
                id: c.id, object: c.object.clone(),
                x: clip.x() as f64 + f64::from(c.x) - x,
                y: clip.y() as f64 + f64::from(c.y) - y,
                clip,
            }).collect()
    }
}
