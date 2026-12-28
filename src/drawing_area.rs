//! Custom vector drawing area widget with child window lifecycle and clipped paint capture.

use crate::color::ProfiledColor;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::{MAX_PIXEL_DIMENSION, PixelRect};
use crate::signal::HandlerId;
use crate::vector_path::{FlattenOptions, FlattenedPath, PathBuilder, PathCommand, PathFillRule, PathPoint};
use crate::vector_render::{
    MAX_VECTOR_FILL_JOBS, MAX_VECTOR_GPU_EDGES, MAX_VECTOR_SCENE_GRADIENT_STOPS, VectorClipRect,
    VectorClippedFill, VectorClippedPaintFill, VectorCompositing, VectorFill, VectorPaint, VectorPaintFill,
};
use crate::vector_transform::VectorTransform;
use crate::widget::{WeakWidgetState, WidgetChange, WidgetClass, WidgetDraw, WidgetState};
use crate::widget_layout::{
    WidgetAxisAllocation, WidgetAxisSize, WidgetLayoutAxis, WidgetLayoutDirection,
    WidgetLayoutProperties, WidgetRequestMode,
};
use crate::widget_object::WidgetObject;
use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::{Rc, Weak};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum DrawingAreaWindowPolicy { #[default] ChildWindow, ParentWindow }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DrawingAreaSnapshot {
    pub window_policy: DrawingAreaWindowPolicy,
    pub direction: WidgetLayoutDirection,
    pub requested_bounds: Option<PixelRect>,
    pub bounds: Option<PixelRect>,
    pub destroyed: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DrawingAreaDrawHandlerId(u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DrawingAreaDrawControl { Continue, Handled }

type DrawCallback = dyn Fn(&DrawingAreaDrawContext, &mut DrawingAreaCanvas) -> Result<DrawingAreaDrawControl, ToolkitError>;

#[derive(Clone)]
struct DrawHandler { id: DrawingAreaDrawHandlerId, callback: Rc<DrawCallback> }

struct DrawingAreaClass(Weak<Inner>);
impl DrawingAreaClass { fn area(&self) -> Option<DrawingArea> { self.0.upgrade().map(|inner| DrawingArea { inner }) } }

impl WidgetClass for DrawingAreaClass {
    fn can_draw_directly(&self) -> bool { false }
    fn realize(&self, w: &WidgetState) -> Result<(), ToolkitError> {
        if w.get_has_window() { crate::container::realize_own_window(w, crate::gdk_event::GdkEventMask::EXPOSURE)?; }
        else { w.realize_default()?; }
        if let Some(win) = w.get_window() { crate::container::send_configure(w, &win)?; }
        Ok(())
    }
    fn size_allocate(&self, w: &WidgetState, a: crate::geometry::GdkRectangle, _: i32) -> Result<(), ToolkitError> {
        w.size_allocate_default(a)?;
        if let Some(area) = self.area() { area.commit_class_allocation(a); }
        if w.get_realized() {
            if let Some(win) = w.get_window() {
                crate::container::send_configure(w, &win).map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Native, format!("widget class: native: {:?}", Box::new(e))))?;
            }
        }
        Ok(())
    }
    fn draw(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        if let Some(area) = self.area() {
            area.draw_class(draw).map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", Box::new(e))))?;
        }
        Ok(false)
    }
}

#[doc(hidden)]
pub struct Inner {
    widget: WidgetState,
    snapshot: Cell<DrawingAreaSnapshot>,
    next_handler: Cell<u64>,
    handlers: RefCell<Vec<DrawHandler>>,
    base_handler: Cell<Option<HandlerId>>,
}
impl Drop for Inner {
    fn drop(&mut self) { if let Some(h) = self.base_handler.take() { self.widget.disconnect_changed(h); } }
}

#[derive(Clone)]
pub struct DrawingArea { inner: Rc<Inner> }
crate::impl_rc_handle!(DrawingArea => Inner, inner);
pub type WeakDrawingArea = crate::handle::WeakHandle<DrawingArea>;
impl Default for DrawingArea { fn default() -> Self { Self::new() } }
impl WidgetObject for DrawingArea { fn widget_state(&self) -> WidgetState { self.widget() } }

impl DrawingArea {
    pub fn new() -> Self {
        let area = Self {
            inner: Rc::new_cyclic(|weak| Inner {
                widget: WidgetState::with_builtin_class(Rc::new(DrawingAreaClass(weak.clone())), "GtkDrawingArea", "widget"),
                snapshot: Cell::new(DrawingAreaSnapshot {
                    window_policy: DrawingAreaWindowPolicy::ChildWindow,
                    direction: WidgetLayoutDirection::LeftToRight,
                    requested_bounds: None, bounds: None, destroyed: false,
                }),
                next_handler: Cell::new(0),
                handlers: RefCell::new(Vec::new()),
                base_handler: Cell::new(None),
            }),
        };
        area.widget().set_has_window(true).expect("fresh unrealized drawing area");
        let body = area.downgrade();
        area.widget().set_owned_body_capture(move || body.upgrade().map(crate::widget_object::OwnedWidget::new)).expect("fresh drawing area body");
        let weak = area.downgrade();
        let h = area.widget().connect_changed(move |c| { if let Some(a) = weak.upgrade() { a.observe_base(c); } }).expect("new drawing area base is live");
        area.inner.base_handler.set(Some(h));
        area
    }

    fn set_snapshot(&self, after: DrawingAreaSnapshot) {
        if !self.snapshot().destroyed { self.inner.snapshot.set(after); }
    }
    fn commit_class_allocation(&self, a: crate::geometry::GdkRectangle) {
        let bounds = PixelRect::new(i64::from(a.x), i64::from(a.y), a.width.max(1) as u32, a.height.max(1) as u32).ok();
        self.set_snapshot(DrawingAreaSnapshot { requested_bounds: bounds, bounds, ..self.snapshot() });
    }

    fn draw_class(&self, draw: &WidgetDraw) -> Result<(), ToolkitError> {
        let Some(bounds) = self.snapshot().bounds else { return Ok(()); };
        if self.inner.handlers.borrow().is_empty() { return Ok(()); }
        let Some(exposed) = bounds.intersection(draw.context.clip) else { return Ok(()); };
        let damage = VectorClipRect::from_rect(PixelRect::new(exposed.x() - bounds.x(), exposed.y() - bounds.y(), exposed.width(), exposed.height())?)?;
        let paint = self.capture(Some(damage))?.draw()?;
        let xform = VectorTransform::translation(bounds.x() as f64, bounds.y() as f64)?;
        let paints: Vec<_> = paint.paints().iter().map(|f| f.transformed(xform)).collect::<Result<_, _>>()?;
        let comp = if paint.requires_linear_samples() { VectorCompositing::LinearSamples } else { VectorCompositing::QuantizedLayers };
        draw.context.paint_vector_paints_with_compositing(&paints, comp)
            .map_err(|e| ToolkitError::message(ErrorDomain::Render, ErrorKind::Render, format!("drawing area: paint: {:?}", e.to_string())))
    }

    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn downgrade(&self) -> WeakDrawingArea { crate::handle::RcHandle::downgrade(self) }
    pub fn snapshot(&self) -> DrawingAreaSnapshot { self.inner.snapshot.get() }
    pub const fn request_mode(&self) -> WidgetRequestMode { WidgetRequestMode::ConstantSize }
    pub fn preferred_size(&self, axis: WidgetLayoutAxis) -> Result<WidgetAxisSize, ToolkitError> {
        self.widget().layout_properties().adjust_size_request(axis, WidgetAxisSize { minimum: 0, natural: 0 })
    }

    fn observe_base(&self, change: &WidgetChange) {
        let before = self.snapshot();
        if before.destroyed { return; }
        let destroyed = matches!(change, WidgetChange::Destroyed);
        let inv = destroyed || matches!(change, WidgetChange::Layout(_));
        if destroyed { drop(self.inner.handlers.replace(Vec::new())); }
        self.set_snapshot(DrawingAreaSnapshot {
            destroyed, requested_bounds: before.requested_bounds.filter(|_| !inv), bounds: before.bounds.filter(|_| !inv), ..before
        });
    }

    pub fn set_window_policy(&self, policy: DrawingAreaWindowPolicy) -> Result<(), ToolkitError> {
        let before = self.snapshot();
        if before.window_policy != policy {
            self.widget().set_has_window(policy == DrawingAreaWindowPolicy::ChildWindow)
                .map_err(|e| ToolkitError::message(ErrorDomain::Render, ErrorKind::Native, format!("drawing area: native: {:?}", e.to_string())))?;
            self.set_snapshot(DrawingAreaSnapshot { window_policy: policy, ..before });
        }
        Ok(())
    }

    pub fn set_direction(&self, direction: WidgetLayoutDirection) {
        let before = self.snapshot();
        if before.direction != direction {
            self.set_snapshot(DrawingAreaSnapshot { direction, requested_bounds: None, bounds: None, ..before });
        }
    }

    pub fn allocate(&self, req: PixelRect) -> Result<(), ToolkitError> {
        check_bounds(req)?;
        let before = self.snapshot();
        if before.destroyed { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed")); }
        let props = self.widget().layout_properties();
        let h = adjusted_axis(props, before.direction, WidgetLayoutAxis::Horizontal, req.x(), req.width())?;
        let v = adjusted_axis(props, before.direction, WidgetLayoutAxis::Vertical, req.y(), req.height())?;
        let (x, y) = (i64::from(h.position), i64::from(v.position));
        let inside = x >= req.x() && y >= req.y() && x + i64::from(h.size) <= req.right() && y + i64::from(v.size) <= req.bottom();
        let bounds = if inside { PixelRect::new(x, y, h.size.max(1) as u32, v.size.max(1) as u32)? }
            else { PixelRect::new(req.x(), req.y(), req.width().max(1), req.height().max(1))? };
        check_bounds(bounds)?;
        self.set_snapshot(DrawingAreaSnapshot { requested_bounds: Some(req), bounds: Some(bounds), ..before });
        Ok(())
    }

    pub fn queue_draw(&self) {}

    pub fn connect_draw(&self, cb: impl Fn(&DrawingAreaDrawContext, &mut DrawingAreaCanvas) -> Result<DrawingAreaDrawControl, ToolkitError> + 'static) -> DrawingAreaDrawHandlerId {
        let seq = self.inner.next_handler.get() + 1;
        self.inner.next_handler.set(seq);
        let id = DrawingAreaDrawHandlerId(seq);
        if !self.snapshot().destroyed { self.inner.handlers.borrow_mut().push(DrawHandler { id, callback: Rc::new(cb) }); }
        id
    }

    pub fn disconnect_draw(&self, handler: DrawingAreaDrawHandlerId) -> bool {
        let idx = self.inner.handlers.borrow().iter().position(|e| e.id == handler);
        idx.map(|i| drop(self.inner.handlers.borrow_mut().remove(i))).is_some()
    }

    pub fn capture(&self, damage: Option<VectorClipRect>) -> Result<DrawingAreaCapture, ToolkitError> {
        if self.widget().is_destroyed() { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed")); }
        let snapshot = self.snapshot();
        let bounds = snapshot.bounds.ok_or_else(|| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidGeometry, "drawing area: not allocated"))?;
        let local_bounds = PixelRect::new(0, 0, bounds.width(), bounds.height())?;
        let body_clip = VectorClipRect::from_rect(local_bounds)?;
        let damage = damage.map_or(body_clip, |d| body_clip.intersection(d));
        let guard = CaptureGuard::new(self)?;
        let ancs = || guard.ancestors.iter().filter_map(|i| i.widget.upgrade());
        let context = DrawingAreaDrawContext {
            snapshot, local_bounds, damage,
            drawable: ancs().all(|w| w.is_visible() && w.is_child_visible()),
            sensitive: ancs().all(|w| w.is_sensitive()),
        };
        Ok(DrawingAreaCapture { guard, handlers: self.inner.handlers.borrow().clone(), context })
    }
}

fn check_bounds(b: PixelRect) -> Result<(), ToolkitError> {
    if b.width() > MAX_PIXEL_DIMENSION || b.height() > MAX_PIXEL_DIMENSION
        || [b.x(), b.y(), b.right(), b.bottom()].into_iter().any(|v| i32::try_from(v).is_err())
    {
        return Err(ToolkitError::new(ErrorDomain::Render, ErrorKind::Overflow, "drawing area: extent limit"));
    }
    Ok(())
}

fn adjusted_axis(props: WidgetLayoutProperties, dir: WidgetLayoutDirection, axis: WidgetLayoutAxis, pos: i64, size: u32) -> Result<WidgetAxisAllocation, ToolkitError> {
    let lim = || ToolkitError::new(ErrorDomain::Render, ErrorKind::Overflow, "drawing area: extent limit");
    let request = props.adjust_size_request(axis, WidgetAxisSize { minimum: 0, natural: 0 })?;
    props.adjust_size_allocation(axis, dir, WidgetAxisAllocation {
        request, position: i32::try_from(pos).map_err(|_| lim())?, size: i32::try_from(size).map_err(|_| lim())?,
    })
}

struct Ancestor { widget: WeakWidgetState, parent: Option<WeakWidgetState>, handler: HandlerId }
struct CaptureGuard { owner: WeakDrawingArea, dirty: Rc<Cell<bool>>, ancestors: Vec<Ancestor> }
impl Drop for CaptureGuard {
    fn drop(&mut self) { for a in &self.ancestors { if let Some(w) = a.widget.upgrade() { w.disconnect_changed(a.handler); } } }
}
impl CaptureGuard {
    fn new(owner: &DrawingArea) -> Result<Self, ToolkitError> {
        let mut guard = Self { owner: owner.downgrade(), dirty: Rc::new(Cell::new(false)), ancestors: Vec::new() };
        let mut cur = Some(owner.widget());
        while let Some(w) = cur {
            if w.is_destroyed() { return Err(ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "drawing area: obsolete capture")); }
            let parent = w.container_parent();
            let flag = guard.dirty.clone();
            let handler = w.connect_changed(move |_| flag.set(true))?;
            guard.ancestors.push(Ancestor { widget: w.downgrade(), parent: parent.as_ref().map(WidgetState::downgrade), handler });
            cur = parent;
        }
        Ok(guard)
    }
    fn check(&self) -> Result<(), ToolkitError> {
        let ok = !self.dirty.get()
            && self.owner.upgrade().is_some_and(|o| !o.widget().is_destroyed())
            && self.ancestors.iter().all(|a| {
                let Some(w) = a.widget.upgrade() else { return false; };
                !w.is_destroyed() && match (w.container_parent(), a.parent.as_ref().map(WeakWidgetState::upgrade)) {
                    (None, None) => true,
                    (Some(now), Some(Some(then))) => now.shares_state_with(&then),
                    _ => false,
                }
            });
        if ok { Ok(()) } else { Err(ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "drawing area: obsolete capture")) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawingAreaDrawContext {
    pub snapshot: DrawingAreaSnapshot,
    pub local_bounds: PixelRect,
    pub damage: VectorClipRect,
    pub drawable: bool,
    pub sensitive: bool,
}

pub struct DrawingAreaCapture { guard: CaptureGuard, handlers: Vec<DrawHandler>, context: DrawingAreaDrawContext }
impl DrawingAreaCapture {
    pub fn draw(&self) -> Result<DrawingAreaPaint, ToolkitError> {
        self.guard.check()?;
        let mut canvas = DrawingAreaCanvas::new(self.context.damage);
        if self.context.drawable && !self.context.damage.is_empty() {
            for h in &self.handlers {
                let ctrl = (h.callback)(&self.context, &mut canvas)?;
                self.guard.check()?;
                if ctrl == DrawingAreaDrawControl::Handled { break; }
            }
        }
        Ok(DrawingAreaPaint { context: self.context, paints: canvas.paints })
    }
}

fn solid_fills(paints: &[VectorClippedPaintFill]) -> Result<Vec<VectorClippedFill>, ToolkitError> {
    paints.iter().map(|p| match &p.fill.paint {
        VectorPaint::Solid(color) => Ok(VectorClippedFill { fill: VectorFill { path: Arc::clone(&p.fill.path), color: *color, rule: p.fill.rule }, clip: p.clip }),
        _ => Err(ToolkitError::new(ErrorDomain::Render, ErrorKind::Render, "drawing area: mixed paint inventory")),
    }).collect()
}
fn paint_stops(p: &VectorPaint) -> usize {
    match p { VectorPaint::Solid(_) | VectorPaint::Image(_) => 0, VectorPaint::LinearGradient(g) => g.stops().len(), VectorPaint::RadialGradient(g) => g.stops().len() }
}

pub struct DrawingAreaCanvas {
    damage: VectorClipRect,
    clip: VectorClipRect,
    paints: Vec<VectorClippedPaintFill>,
    edges: usize,
    gradient_stops: usize,
}
impl DrawingAreaCanvas {
    fn new(damage: VectorClipRect) -> Self { Self { damage, clip: damage, paints: Vec::new(), edges: 0, gradient_stops: 0 } }
    fn record(&mut self, paints: Vec<VectorClippedPaintFill>) -> Result<Range<usize>, ToolkitError> {
        let edges: usize = paints.iter().map(|p| p.fill.path.fill_edge_count()).sum();
        let stops: usize = paints.iter().map(|p| paint_stops(&p.fill.paint)).sum();
        if self.paints.len() + paints.len() > MAX_VECTOR_FILL_JOBS || self.edges + edges > MAX_VECTOR_GPU_EDGES || self.gradient_stops + stops > MAX_VECTOR_SCENE_GRADIENT_STOPS {
            return Err(ToolkitError::new(ErrorDomain::Render, ErrorKind::Overflow, "drawing area: capacity"));
        }
        let start = self.paints.len();
        self.paints.extend(paints);
        self.edges += edges;
        self.gradient_stops += stops;
        Ok(start..self.paints.len())
    }
    pub fn clip(&self) -> VectorClipRect { self.clip }
    pub fn set_clip(&mut self, clip: VectorClipRect) { self.clip = self.damage.intersection(clip); }
    pub fn reset_clip(&mut self) { self.clip = self.damage; }
    pub fn paints(&self) -> &[VectorClippedPaintFill] { &self.paints }
    pub fn requires_linear_samples(&self) -> bool { false }
    pub fn fills(&self) -> Result<Vec<VectorClippedFill>, ToolkitError> { solid_fills(&self.paints) }
    pub fn fill_paint(&mut self, fill: VectorPaintFill) -> Result<usize, ToolkitError> { self.record(vec![fill.with_clip(self.clip)]).map(|r| r.start) }
    pub fn append_paints(&mut self, paints: Vec<VectorClippedPaintFill>) -> Result<Range<usize>, ToolkitError> {
        let clip = self.clip;
        self.record(paints.into_iter().map(|p| p.with_clip(clip)).collect())
    }
    pub fn fill_path(&mut self, path: Arc<FlattenedPath>, color: ProfiledColor, rule: PathFillRule) -> Result<(), ToolkitError> {
        self.fill_paint(VectorFill { path, color, rule }.into()).map(drop)
    }
    pub fn fill_rectangle(&mut self, bounds: VectorClipRect, color: ProfiledColor) -> Result<(), ToolkitError> {
        let [l, t, r, b] = bounds.bounds();
        let mut builder = PathBuilder::new();
        if !bounds.is_empty() {
            for cmd in [PathCommand::Move(PathPoint::new(l, t)?), PathCommand::Line(PathPoint::new(r, t)?), PathCommand::Line(PathPoint::new(r, b)?), PathCommand::Line(PathPoint::new(l, b)?), PathCommand::Close] {
                builder.push(cmd)?;
            }
        }
        self.fill_path(Arc::new(builder.snapshot().flatten(FlattenOptions::default())?), color, PathFillRule::NonZero)
    }
}

#[derive(Debug)]
pub struct DrawingAreaPaint { context: DrawingAreaDrawContext, paints: Vec<VectorClippedPaintFill> }
impl DrawingAreaPaint {
    pub fn context(&self) -> DrawingAreaDrawContext { self.context }
    pub fn paints(&self) -> &[VectorClippedPaintFill] { &self.paints }
    pub fn requires_linear_samples(&self) -> bool { false }
    pub fn fills(&self) -> Result<Vec<VectorClippedFill>, ToolkitError> { solid_fills(&self.paints) }
}
