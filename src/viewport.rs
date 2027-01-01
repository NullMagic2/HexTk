//! Module: hex_toolkit.viewport
//! Purpose: Own one scrollable child and source-derived contextual viewport geometry.

use crate::adjustment::{Adjustment, AdjustmentSnapshot};
use crate::box_layout::BoxOrientation;
use crate::container::{
    Container, ContainerClass, ContainerClassMetadata, adjust_container_baseline_allocation,
    adjust_container_baseline_request, adjust_container_size_allocation,
    adjust_container_size_request, draw_css_box, wait_window,
};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_event::GdkEventMask;
use crate::gdk_window::GdkWindow;
use crate::geometry::{GdkRectangle, PixelRect};
use crate::identity::OwnerId;
use crate::layout::{MAX_PIXEL_COUNT, RequestedSize};
use crate::range::{RangeAction, RangeChange, RangeModel};
use crate::signal::{HandlerId, Signal};
use crate::style_context::StyleCapture;
use crate::widget::{
    WidgetChange, WidgetClass, WidgetDraw, WidgetError, WidgetFocusRequest,
    WidgetNativeClassFuture, WidgetState, WidgetWindowOrigin,
};
use crate::widget_box::WidgetBox;
use crate::widget_layout::{
    FrameShadowType, NO_WIDGET_BASELINE, UNSET_WIDGET_SIZE_REQUEST, WidgetAxisAllocation,
    WidgetAxisSize, WidgetBaselines, WidgetLayoutAxis, WidgetLayoutDirection, WidgetRequestMode,
};
use crate::widget_object::{OwnedWidget, WidgetObject};
use crate::widget_paint::WidgetPaintPadding;
use crate::x11::X11Request;
use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::{Rc, Weak};

pub const VIEWPORT_STEP_FRACTION: f64 = 0.1;
pub const VIEWPORT_PAGE_FRACTION: f64 = 0.9;
const VIEWPORT_FRAME_CLASS: &str = "frame";
const AXES: [WidgetLayoutAxis; 2] = [WidgetLayoutAxis::Horizontal, WidgetLayoutAxis::Vertical];

#[inline]
fn overflow_err() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Layout, ErrorKind::Overflow, "viewport: arithmetic overflow")
}
#[inline]
fn missing_window_err() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window")
}
#[inline]
fn foreign_child_err() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "container: not child")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ViewportProperty { Hadjustment, Vadjustment, ShadowType, HscrollPolicy, VscrollPolicy }

#[derive(Clone)]
pub enum ViewportValue {
    Hadjustment(Option<Adjustment>),
    Vadjustment(Option<Adjustment>),
    ShadowType(FrameShadowType),
    HscrollPolicy(ViewportScrollPolicy),
    VscrollPolicy(ViewportScrollPolicy),
}

impl fmt::Debug for ViewportValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Hadjustment(s) => write!(f, "Hadjustment({:?})", s.as_ref().map(Adjustment::snapshot)),
            Self::Vadjustment(s) => write!(f, "Vadjustment({:?})", s.as_ref().map(Adjustment::snapshot)),
            Self::ShadowType(v) => write!(f, "ShadowType({v:?})"),
            Self::HscrollPolicy(v) => write!(f, "HscrollPolicy({v:?})"),
            Self::VscrollPolicy(v) => write!(f, "VscrollPolicy({v:?})"),
        }
    }
}

impl PartialEq for ViewportValue {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Hadjustment(l), Self::Hadjustment(r))
            | (Self::Vadjustment(l), Self::Vadjustment(r)) => match (l, r) {
                (Some(l), Some(r)) => l.same_owner(r),
                (None, None) => true,
                _ => false,
            },
            (Self::ShadowType(l), Self::ShadowType(r)) => l == r,
            (Self::HscrollPolicy(l), Self::HscrollPolicy(r))
            | (Self::VscrollPolicy(l), Self::VscrollPolicy(r)) => l == r,
            _ => false,
        }
    }
}
impl Eq for ViewportValue {}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ViewportScrollPolicy { #[default] Minimum, Natural }

impl ViewportScrollPolicy {
    fn select(self, size: RequestedSize) -> u32 {
        match self { Self::Minimum => size.minimum(), Self::Natural => size.natural() }
    }
}

pub trait Scrollable {
    fn scroll_adjustment(&self, axis: WidgetLayoutAxis) -> Adjustment;
    fn set_scroll_adjustment(
        &self,
        axis: WidgetLayoutAxis,
        adjustment: Option<Adjustment>,
    ) -> Result<(), Box<dyn std::error::Error>>;
    fn scroll_policy(&self, _axis: WidgetLayoutAxis) -> ViewportScrollPolicy {
        ViewportScrollPolicy::Minimum
    }
    fn scroll_border(&self) -> Option<WidgetPaintPadding> { None }
}

impl Scrollable for Viewport {
    fn scroll_adjustment(&self, axis: WidgetLayoutAxis) -> Adjustment {
        self.inner.ranges[axis_index(axis)].adjustment()
    }
    fn set_scroll_adjustment(
        &self,
        axis: WidgetLayoutAxis,
        adjustment: Option<Adjustment>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        Ok(self.set_adjustment(axis, adjustment)?)
    }
    fn scroll_policy(&self, axis: WidgetLayoutAxis) -> ViewportScrollPolicy {
        self.inner.state.borrow().policies[axis_index(axis)]
    }
}

#[derive(Debug, Default)]
pub struct ScrollablePolicies(Cell<[ViewportScrollPolicy; 2]>);

impl ScrollablePolicies {
    pub fn get(&self, axis: WidgetLayoutAxis) -> ViewportScrollPolicy {
        self.0.get()[axis_index(axis)]
    }
    pub fn set(
        &self,
        widget: &WidgetState,
        axis: WidgetLayoutAxis,
        policy: ViewportScrollPolicy,
    ) -> Result<(), WidgetError> {
        let mut policies = self.0.get();
        if std::mem::replace(&mut policies[axis_index(axis)], policy) == policy {
            return Ok(());
        }
        self.0.set(policies);
        widget.queue_resize()?;
        widget.notify_property(match axis {
            WidgetLayoutAxis::Horizontal => "hscroll-policy",
            WidgetLayoutAxis::Vertical => "vscroll-policy",
        });
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ViewportContentSize { pub width: u32, pub height: u32 }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportAllocation {
    pub clip: PixelRect,
    pub content_size: ViewportContentSize,
    pub horizontal_value: f64,
    pub vertical_value: f64,
    pub content: PixelRect,
    pub child_slot: Option<PixelRect>,
    pub child_local: Option<PixelRect>,
    pub child: Option<PixelRect>,
}

impl ViewportAllocation {
    fn with_values(mut self, horizontal: f64, vertical: f64) -> Result<Self, ToolkitError> {
        let x = self.clip.x() + integer_offset(horizontal)?;
        let y = self.clip.y() + integer_offset(vertical)?;
        self.horizontal_value = horizontal;
        self.vertical_value = vertical;
        self.content = PixelRect::new(x, y, self.content_size.width, self.content_size.height)?;
        self.child = self.child_local.map(|r| r.translated(x, y)).transpose()?;
        Ok(self)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ViewportPoint { pub x: i64, pub y: i64 }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportFractionalOffset { pub x: f64, pub y: f64 }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewportFractionalPoint { pub x: f64, pub y: f64 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ViewportScrollUnit { Logical, Steps, Pages }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ViewportAxisChangeKind { Parameters, Value, Replaced }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ViewportChangeKind {
    Child,
    ScrollPolicy(WidgetLayoutAxis),
    Direction,
    Shadow,
    Axis { axis: WidgetLayoutAxis, kind: ViewportAxisChangeKind },
    Allocated,
    Destroyed,
}

struct Child { object: OwnedWidget, handler: HandlerId }

struct State {
    child: Option<Child>,
    policies: [ViewportScrollPolicy; 2],
    direction: WidgetLayoutDirection,
    shadow: FrameShadowType,
    allocation: Option<ViewportAllocation>,
}

struct NativeWindows {
    outer: GdkWindow,
    view: Option<GdkWindow>,
    bin: Option<GdkWindow>,
}

impl Drop for NativeWindows {
    fn drop(&mut self) {
        for w in [self.bin.take(), self.view.take(), Some(self.outer.clone())].into_iter().flatten() {
            let _ = w.destroy_queued();
        }
    }
}

#[doc(hidden)]
pub struct Inner {
    widget: WidgetState,
    owner: OwnerId,
    container: RefCell<Option<Container>>,
    state: RefCell<State>,
    ranges: [RangeModel; 2],
    axis_handlers: Cell<[Option<(HandlerId, HandlerId)>; 2]>,
    destroy_handler: Cell<Option<HandlerId>>,
    changed: Signal<ViewportChangeKind>,
    native: RefCell<Option<NativeWindows>>,
    gadget_allocation: Cell<Option<GdkRectangle>>,
    class_error: RefCell<Option<ToolkitError>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(h) = self.destroy_handler.take() {
            self.widget.disconnect_changed(h);
        }
        for (i, handlers) in self.axis_handlers.take().into_iter().enumerate() {
            if let Some((changed, value)) = handlers {
                self.ranges[i].disconnect_changed(changed);
                self.ranges[i].disconnect_value_changed(value);
            }
        }
        if let Some(child) = self.state.get_mut().child.take() {
            let w = child.object.widget_state();
            w.release_container_parent(self.owner);
            w.disconnect_changed(child.handler);
        }
    }
}

fn viewport_container_failure(err: ToolkitError) -> ToolkitError {
    if err.is(ErrorKind::Destroyed) {
        ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed")
    } else {
        ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("container: layout: {:?}", err.to_string()))
    }
}

struct ViewportContainerClass(Weak<Inner>);
impl ViewportContainerClass {
    fn owner(&self) -> Result<Viewport, ToolkitError> {
        self.0.upgrade().map(|inner| Viewport { inner })
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "container: obsolete"))
    }
}

impl ContainerClass for ViewportContainerClass {
    fn forall(&self, _: &Container, _: bool) -> Result<Vec<OwnedWidget>, ToolkitError> {
        Ok(self.owner()?.child().into_iter().collect())
    }
    fn add(&self, _: &Container, child: &OwnedWidget) -> Result<(), ToolkitError> {
        let owner = self.owner()?;
        if owner.child().is_some() { return Err(foreign_child_err()); }
        owner.set_child(Some(child.clone())).map_err(viewport_container_failure)
    }
    fn remove(&self, _: &Container, child: &OwnedWidget) -> Result<(), ToolkitError> {
        let owner = self.owner()?;
        if !owner.is_child(child) { return Err(foreign_child_err()); }
        owner.set_child(None).map_err(viewport_container_failure)
    }
    fn set_focus_child(&self, container: &Container, child: Option<&OwnedWidget>) -> Result<(), ToolkitError> {
        if child.is_some_and(|c| !self.owner().is_ok_and(|o| o.is_child(c))) {
            return Err(foreign_child_err());
        }
        container.set_focus_child_default(child)
    }
}

struct ViewportWidgetClass(Weak<Inner>);
impl ViewportWidgetClass {
    fn owner(&self) -> Option<Viewport> { self.0.upgrade().map(|inner| Viewport { inner }) }
    fn native_owner(&self) -> Result<Viewport, ToolkitError> {
        self.owner().ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Stale, "widget native: stale operation"))
    }
    fn measure(&self, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize {
        let unset = WidgetAxisSize { minimum: UNSET_WIDGET_SIZE_REQUEST, natural: UNSET_WIDGET_SIZE_REQUEST };
        let Some(owner) = self.owner() else { return unset; };
        owner.measure_class(axis, for_size).unwrap_or_else(|e| { owner.inner.class_error.replace(Some(e)); unset })
    }
}

impl WidgetClass for ViewportWidgetClass {
    fn draw(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        if let Some(owner) = self.owner() {
            if let Err(e) = owner.draw_class(draw) { owner.inner.class_error.replace(Some(e)); }
        }
        Ok(false)
    }
    fn adjust_size_request(&self, w: &WidgetState, a: WidgetLayoutAxis, r: WidgetAxisSize) -> Result<WidgetAxisSize, ToolkitError> {
        adjust_container_size_request(w, a, r)
    }
    fn raster_child_clip(&self) -> Option<PixelRect> { Some(self.owner()?.allocation()?.clip) }
    fn raster_child_window_origin(&self, _: &WidgetState, _: &WidgetState) -> Option<WidgetWindowOrigin> {
        let (view, bin) = self.owner()?.native_geometry().ok()?;
        Some(WidgetWindowOrigin { x: view.x.checked_add(bin.x)?, y: view.y.checked_add(bin.y)? })
    }
    fn adjust_size_allocation(&self, w: &WidgetState, a: WidgetLayoutAxis, al: WidgetAxisAllocation) -> Result<WidgetAxisAllocation, ToolkitError> {
        adjust_container_size_allocation(w, a, al)
    }
    fn adjust_baseline_request(&self, w: &WidgetState, b: WidgetBaselines) -> Result<WidgetBaselines, ToolkitError> {
        adjust_container_baseline_request(w, b)
    }
    fn adjust_baseline_allocation(&self, w: &WidgetState, b: i32) -> Result<i32, ToolkitError> {
        adjust_container_baseline_allocation(w, b)
    }
    fn get_request_mode(&self, _: &WidgetState) -> WidgetRequestMode {
        let Some(owner) = self.owner() else { return WidgetRequestMode::ConstantSize; };
        let Some(child) = owner.child() else { return WidgetRequestMode::ConstantSize; };
        child.widget_state().request_mode().unwrap_or_else(|e| {
            owner.inner.class_error.replace(Some(e));
            WidgetRequestMode::ConstantSize
        })
    }
    fn preferred_size(&self, _: &WidgetState, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize { self.measure(axis, for_size) }
    fn realize(&self, _: &WidgetState) -> Result<(), ToolkitError> { self.native_owner()?.realize_native() }
    fn map<'a>(&'a self, _: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(async move { self.native_owner()?.map_native().await }) }
    fn unmap<'a>(&'a self, _: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(async move { self.native_owner()?.unmap_native().await }) }
    fn unrealize<'a>(&'a self, _: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(async move { self.native_owner()?.unrealize_native().await }) }
    fn size_allocate(&self, widget: &WidgetState, allocation: GdkRectangle, _: i32) -> Result<(), ToolkitError> {
        let owner = self.owner().ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation"))?;
        if !widget.shares_state_with(&owner.widget()) {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request"));
        }
        owner.allocate_from_class(allocation).map_err(|e| {
            owner.inner.class_error.replace(Some(e));
            ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request")
        })
    }
    fn focus(&self, req: &WidgetFocusRequest) -> Result<bool, WidgetError> {
        let owner = self.owner().ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget: hierarchy unavailable"))?;
        owner.as_container().focus(req.direction).map_err(|e| {
            owner.inner.class_error.replace(Some(e));
            ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget: hierarchy unavailable")
        })
    }
}

#[derive(Clone)]
pub struct Viewport { inner: Rc<Inner> }

crate::impl_rc_handle!(Viewport => Inner, inner);
pub type WeakViewport = crate::handle::WeakHandle<Viewport>;

impl Default for Viewport { fn default() -> Self { Self::new(None, None) } }

impl WidgetObject for Viewport {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn add_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        if self.child().is_some() {
            return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::InvalidArgument, "widget child addition: refused"));
        }
        self.set_child(Some(child.clone())).map_err(ToolkitError::class)
    }
    fn remove_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        let admitted = self.child()
            .filter(|a| a.widget_state().shares_state_with(&child.widget_state()))
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "widget child removal: not child"))?;
        self.remove(&admitted).map_err(ToolkitError::class)
    }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        Ok(self.child().into_iter().collect())
    }
    fn scrollable(&self) -> Option<&dyn Scrollable> { Some(self) }
}

impl Viewport {
    pub fn new(horizontal: Option<Adjustment>, vertical: Option<Adjustment>) -> Self {
        let vp = Self {
            inner: Rc::new_cyclic(|weak| Inner {
                widget: WidgetState::with_builtin_class(Rc::new(ViewportWidgetClass(weak.clone())), "GtkViewport", "viewport"),
                owner: OwnerId::new(),
                container: RefCell::new(None),
                state: RefCell::new(State {
                    child: None,
                    policies: [ViewportScrollPolicy::Minimum; 2],
                    direction: WidgetLayoutDirection::LeftToRight,
                    shadow: FrameShadowType::In,
                    allocation: None,
                }),
                ranges: [
                    RangeModel::new(zero_adjustment(), BoxOrientation::Horizontal),
                    RangeModel::new(zero_adjustment(), BoxOrientation::Vertical),
                ],
                axis_handlers: Cell::new([None, None]),
                destroy_handler: Cell::new(None),
                changed: Signal::new(),
                native: RefCell::new(None),
                gadget_allocation: Cell::new(None),
                class_error: RefCell::new(None),
            }),
        };
        let widget = vp.widget();
        widget.set_has_window(true).expect("fresh viewport window policy");
        widget.set_redraw_on_allocate(false).expect("fresh viewport redraw policy");
        let body = WidgetBox::with_widget(widget.clone(), BoxOrientation::Vertical, 0);
        let metadata = ContainerClassMetadata::new(None, None, None);
        metadata.handle_border_width().expect("fresh viewport border policy");
        let component = Container::component_for_body_with_metadata(
            &body, Rc::new(ViewportContainerClass(Rc::downgrade(&vp.inner))), Rc::downgrade(&vp.inner), metadata,
        ).expect("fresh viewport container component");
        vp.inner.container.replace(Some(component));
        widget.get_style_context().expect("fresh viewport style context")
            .add_class(VIEWPORT_FRAME_CLASS).expect("fresh viewport frame style");
        let body_src = vp.downgrade();
        widget.set_owned_body_capture(move || body_src.upgrade().map(OwnedWidget::new)).expect("fresh concrete body capture");
        let mut handlers = [None, None];
        for (i, axis) in AXES.into_iter().enumerate() {
            let w1 = vp.downgrade();
            let changed = vp.inner.ranges[i].connect_changed(move |c| {
                if let Some(v) = w1.upgrade() {
                    let k = if matches!(c, RangeChange::AdjustmentReplaced(_)) { ViewportAxisChangeKind::Replaced } else { ViewportAxisChangeKind::Parameters };
                    v.axis_changed(axis, k);
                }
            });
            let w2 = vp.downgrade();
            let value = vp.inner.ranges[i].connect_value_changed(move |_| {
                if let Some(v) = w2.upgrade() { v.axis_changed(axis, ViewportAxisChangeKind::Value); }
            });
            handlers[i] = Some((changed, value));
        }
        vp.inner.axis_handlers.set(handlers);
        let weak = vp.downgrade();
        let h = widget.connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(v)) = (c, weak.upgrade()) { v.destroy_child(); }
        }).expect("new viewport base state is live");
        vp.inner.destroy_handler.set(Some(h));
        let _freeze = widget.freeze_property_notify();
        for (axis, source) in AXES.into_iter().zip([horizontal, vertical]) {
            if let Err(e) = vp.set_adjustment(axis, source) {
                vp.inner.class_error.replace(Some(e));
                break;
            }
        }
        vp
    }

    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn as_container(&self) -> Container {
        self.inner.container.borrow().as_ref().expect("viewport container component").with_concrete_owner(self.inner.clone())
    }
    pub fn take_class_error(&self) -> Option<ToolkitError> { self.inner.class_error.borrow_mut().take() }
    pub fn downgrade(&self) -> WeakViewport { crate::handle::RcHandle::downgrade(self) }
    pub fn child(&self) -> Option<OwnedWidget> { self.inner.state.borrow().child.as_ref().map(|c| c.object.clone()) }
    fn is_child(&self, object: &OwnedWidget) -> bool { self.child().is_some_and(|c| c.shares_object_with(object)) }
    pub fn get_bin_window(&self) -> Option<GdkWindow> { self.inner.native.borrow().as_ref().and_then(|w| w.bin.clone()) }
    pub fn get_view_window(&self) -> Option<GdkWindow> { self.inner.native.borrow().as_ref().and_then(|w| w.view.clone()) }
    pub fn hadjustment(&self) -> Adjustment { self.inner.ranges[0].adjustment() }
    pub fn vadjustment(&self) -> Adjustment { self.inner.ranges[1].adjustment() }
    pub fn shadow_type(&self) -> FrameShadowType { self.inner.state.borrow().shadow }
    pub fn direction(&self) -> WidgetLayoutDirection { self.inner.state.borrow().direction }
    pub fn scroll_policy(&self, axis: WidgetLayoutAxis) -> ViewportScrollPolicy { self.inner.state.borrow().policies[axis_index(axis)] }
    fn emit(&self, kind: ViewportChangeKind) { self.inner.changed.emit(&kind); }

    fn style(&self) -> Result<StyleCapture, ToolkitError> {
        self.widget().get_style_context()?.capture()
            .map_err(|e| ToolkitError::message(ErrorDomain::Layout, ErrorKind::InvalidText, format!("viewport: context: {e:?}")))
    }

    fn draw_class(&self, draw: &WidgetDraw) -> Result<(), ToolkitError> {
        draw_css_box(&draw.widget, &draw.context, draw.widget.allocation())?;
        let Some(child) = self.child().filter(|c| c.widget_state().is_drawable()) else { return Ok(()); };
        let geometry = self.allocation().ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidGeometry, "viewport: allocation required"))?;
        let Some(clip) = draw.context.clip.intersection(geometry.clip) else { return Ok(()); };
        let mut ctx = draw.context.clone();
        ctx.clip = clip;
        // Native scrolling moves the bin window. On a shared surface the container
        // adds the viewport's origin, so apply just the content offset here.
        if self.inner.native.borrow().is_none() {
            let outer = draw.widget.allocation();
            ctx = ctx.translated(
                geometry.content.x() - i64::from(outer.x),
                geometry.content.y() - i64::from(outer.y),
            )?;
        }
        self.as_container().propagate_draw(&child, &ctx, None)
            .map_err(|e| ToolkitError::message(ErrorDomain::Layout, ErrorKind::Render, format!("viewport: child draw: {:?}", Box::new(e))))
    }

    fn measure_class(&self, axis: WidgetLayoutAxis, for_size: i32) -> Result<WidgetAxisSize, ToolkitError> {
        let style = self.style()?;
        let ext = viewport_style_extents(&style)?;
        let (h, v) = (ext.left + ext.right, ext.top + ext.bottom);
        let (extra, opposite, minimum) = match axis {
            WidgetLayoutAxis::Horizontal => (h, v, style.computed().minimum_width),
            WidgetLayoutAxis::Vertical => (v, h, style.computed().minimum_height),
        };
        let constraint = if for_size < 0 { UNSET_WIDGET_SIZE_REQUEST } else {
            i32::try_from((for_size as u32).saturating_sub(opposite)).map_err(|_| overflow_err())?
        };
        let req = match self.child().map(|c| c.widget_state()) {
            Some(c) if c.is_visible() => c.preferred_axis(axis, constraint)?,
            _ => WidgetAxisSize { minimum: 0, natural: 0 },
        };
        let finish = |val: i32| -> Result<i32, ToolkitError> {
            let val = u32::try_from(val).map_err(|_| overflow_err())?
                .max(minimum).checked_add(extra).ok_or_else(overflow_err)?;
            check_extent(Some(val))?;
            Ok(val as i32)
        };
        Ok(WidgetAxisSize { minimum: finish(req.minimum)?, natural: finish(req.natural)? })
    }

    fn content_clip(&self) -> Result<PixelRect, ToolkitError> {
        let WidgetPaintPadding { left, right, top, bottom } = viewport_style_extents(&self.style()?)?;
        let a = self.inner.gadget_allocation.get().unwrap_or(GdkRectangle { x: 0, y: 0, width: 0, height: 0 });
        PixelRect::new(
            i64::from(a.x) + i64::from(left),
            i64::from(a.y) + i64::from(top),
            (a.width.max(0) as u32).saturating_sub(left + right),
            (a.height.max(0) as u32).saturating_sub(top + bottom),
        )
    }

    fn allocate_from_class(&self, allocation: GdkRectangle) -> Result<(), ToolkitError> {
        let widget = self.widget();
        widget.set_allocation(allocation)?;
        self.configure_native(true, false)?;
        self.inner.gadget_allocation.set(Some(allocation));
        let child = self.child().map(|c| c.widget_state());
        let clip = self.content_clip()?;
        check_extent(Some(clip.width()))?;
        check_extent(Some(clip.height()))?;
        let policies = self.inner.state.borrow().policies;
        let rtl = widget.direction() == WidgetLayoutDirection::RightToLeft;

        let mut content = ViewportContentSize { width: clip.width(), height: clip.height() };
        let mut child_slot = None;
        if let Some(ref ch) = child.as_ref().filter(|c| c.is_visible() && !c.is_destroyed()) {
            let mode = ch.request_mode()?;
            let mut cache: Vec<(WidgetLayoutAxis, Option<u32>, RequestedSize)> = Vec::new();
            let mut query = |axis: WidgetLayoutAxis, constraint: Option<u32>| -> Result<RequestedSize, ToolkitError> {
                let c = constraint.filter(|_| mode != WidgetRequestMode::ConstantSize);
                if let Some(&(_, _, r)) = cache.iter().find(|e| e.0 == axis && e.1 == c) {
                    return Ok(r);
                }
                let for_sz = c.map(i32::try_from).transpose().map_err(|_| overflow_err())?.unwrap_or(UNSET_WIDGET_SIZE_REQUEST);
                let req = ch.preferred_axis(axis, for_sz)?;
                let rs = RequestedSize::new(req.minimum as u32, req.natural as u32)?;
                cache.push((axis, c, rs));
                Ok(rs)
            };
            let [hp, vp] = policies;
            let sh = vp.select(query(WidgetLayoutAxis::Vertical, None)?).max(clip.height());
            content.width = hp.select(query(WidgetLayoutAxis::Horizontal, Some(sh))?).max(clip.width());
            let sw = hp.select(query(WidgetLayoutAxis::Horizontal, None)?).max(clip.width());
            content.height = vp.select(query(WidgetLayoutAxis::Vertical, Some(sw))?).max(clip.height());
            child_slot = Some(PixelRect::new(0, 0, content.width, content.height)?);
        }

        let _freezes = [self.hadjustment().freeze_notifications(), self.vadjustment().freeze_notifications()];
        let h_cfg = configured_axis(self.hadjustment().snapshot(), clip.width(), content.width, rtl)?;
        let v_cfg = configured_axis(self.vadjustment().snapshot(), clip.height(), content.height, false)?;
        configure(&self.hadjustment(), h_cfg)?;
        configure(&self.vadjustment(), v_cfg)?;

        let hv = self.hadjustment().get_value();
        let vv = self.vadjustment().get_value();
        let mut geometry = ViewportAllocation {
            clip, content_size: content, horizontal_value: hv, vertical_value: vv,
            content: PixelRect::new(clip.x(), clip.y(), content.width, content.height)?,
            child_slot, child_local: None, child: None,
        }.with_values(hv, vv)?;
        self.inner.state.borrow_mut().allocation = Some(geometry);
        self.configure_native(false, true)?;
        self.emit(ViewportChangeKind::Allocated);

        if let (Some(ch), Some(slot)) = (&child, child_slot) {
            let rect = GdkRectangle {
                x: slot.x() as i32,
                y: slot.y() as i32,
                width: i32::try_from(slot.width()).map_err(|_| overflow_err())?,
                height: i32::try_from(slot.height()).map_err(|_| overflow_err())?,
            };
            ch.size_allocate_with_baseline(rect, NO_WIDGET_BASELINE)?;
            let actual = ch.allocation();
            geometry.child_local = Some(PixelRect::new(
                i64::from(actual.x), i64::from(actual.y), actual.width.max(0) as u32, actual.height.max(0) as u32,
            )?);
            let resolved = geometry.with_values(self.hadjustment().get_value(), self.vadjustment().get_value())?;
            self.inner.state.borrow_mut().allocation = Some(resolved);
            self.emit(ViewportChangeKind::Allocated);
        }
        Ok(())
    }

    fn native_windows(&self) -> Option<(GdkWindow, GdkWindow, GdkWindow)> {
        let n = self.inner.native.borrow();
        let w = n.as_ref()?;
        Some((w.outer.clone(), w.view.clone()?, w.bin.clone()?))
    }

    fn native_geometry(&self) -> Result<(GdkRectangle, GdkRectangle), ToolkitError> {
        let outer = self.widget().allocation();
        let range = || ToolkitError::new(ErrorDomain::Window, ErrorKind::InvalidGeometry, "gdk window: coordinate range");
        let coord = |v: f64| -> Result<i32, ToolkitError> {
            if !v.is_finite() || v < f64::from(i32::MIN) || v > f64::from(i32::MAX) { Err(range()) } else { Ok(v as i32) }
        };
        let view = match self.allocation() {
            Some(a) => GdkRectangle {
                x: i32::try_from(a.clip.x() - i64::from(outer.x)).map_err(|_| range())?,
                y: i32::try_from(a.clip.y() - i64::from(outer.y)).map_err(|_| range())?,
                width: i32::try_from(a.clip.width()).map_err(|_| range())?.max(1),
                height: i32::try_from(a.clip.height()).map_err(|_| range())?.max(1),
            },
            None => GdkRectangle { x: 0, y: 0, width: outer.width.max(1), height: outer.height.max(1) },
        };
        let [h, v] = [self.hadjustment().snapshot(), self.vadjustment().snapshot()];
        let bin = GdkRectangle {
            x: coord(-h.value)?, y: coord(-v.value)?,
            width: coord(h.upper)?.max(1), height: coord(v.upper)?.max(1),
        };
        Ok((view, bin))
    }

    fn realize_native(&self) -> Result<(), ToolkitError> {
        let widget = self.widget();
        widget.ensure_live()?;
        if widget.get_realized() || self.inner.native.borrow().is_some() {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::AlreadyAttached, "widget native: already realized"));
        }
        let parent = widget.get_parent_window()?.ok_or_else(missing_window_err)?;
        let events = widget.get_events();
        let outer_events = events.union(GdkEventMask::SCROLL).union(GdkEventMask::SMOOTH_SCROLL);
        let allocation = widget.allocation();
        let backend = parent.native_display();
        let windows = wait_window(&parent, async {
            if widget.get_visual().await? != parent.get_visual().await? {
                return Err(ToolkitError::new(ErrorDomain::Window, ErrorKind::Unsupported, "gdk window: unsupported visual"));
            }
            let outer = backend.create_child_logical(&parent, allocation, outer_events, false).await?.window;
            let mut w = NativeWindows { outer, view: None, bin: None };
            let (vg, bg) = self.native_geometry()?;
            let view = backend.create_child_logical(&w.outer, vg, GdkEventMask::default(), false).await?.window;
            w.view = Some(view.clone());
            w.bin = Some(backend.create_child_logical(&view, bg, events, false).await?.window);
            Ok(w)
        })?;
        let all = [windows.outer.clone(), windows.view.clone().expect("view"), windows.bin.clone().expect("bin")];
        self.inner.native.replace(Some(windows));
        let res = (|| -> Result<(), ToolkitError> {
            widget.set_realized(true)?;
            widget.set_window(Some(all[0].clone()))?;
            for w in &all { widget.register_window(w.clone())?; }
            if let Some(c) = self.child() { c.widget_state().set_parent_window(Some(all[2].clone()))?; }
            wait_window(&parent, async { all[2].show().await?; all[1].show().await.map(|_| ()) })
        })();
        if res.is_err() {
            for w in &all {
                if widget.owns_registered_window(w) { let _ = widget.unregister_window(w); }
            }
            drop(self.inner.native.take());
            let _ = widget.set_window(None);
            let _ = widget.set_realized(false);
        }
        res
    }

    fn configure_native(&self, outer: bool, contents: bool) -> Result<(), ToolkitError> {
        let Some((outer_w, view, bin)) = self.native_windows() else { return Ok(()); };
        let mut tasks = Vec::new();
        if outer { tasks.push((outer_w.clone(), self.widget().allocation())); }
        if contents {
            let (vg, bg) = self.native_geometry()?;
            tasks.push((view, vg));
            tasks.push((bin, bg));
        }
        wait_window(&outer_w, async {
            for (w, g) in tasks {
                w.move_resize(f64::from(g.x), f64::from(g.y), f64::from(g.width), f64::from(g.height)).await?;
            }
            Ok(())
        })
    }

    fn move_native_bin(&self) -> Result<(), ToolkitError> {
        if !self.child().is_some_and(|c| c.widget_state().is_visible()) { return Ok(()); }
        let Some((_, view, bin)) = self.native_windows() else { return self.widget().queue_draw(); };
        let coord = |v: f64| -> Result<f64, ToolkitError> {
            if !v.is_finite() || v < f64::from(i32::MIN) || v > f64::from(i32::MAX) {
                Err(ToolkitError::new(ErrorDomain::Window, ErrorKind::InvalidGeometry, "gdk window: coordinate range"))
            } else { Ok(f64::from(v as i32)) }
        };
        let (x, y) = (coord(-self.hadjustment().get_value())?, coord(-self.vadjustment().get_value())?);
        wait_window(&bin, async {
            if bin.get_position().await? != (x, y) {
                bin.move_window(x, y).await?;
                if bin.native_display().worker().is_wayland() {
                    view.invalidate_rect(None, true).await?;
                    self.widget().queue_draw()?;
                }
            }
            Ok(())
        })
    }

    async fn map_native(&self) -> Result<Option<X11Request>, ToolkitError> {
        let (outer, _, bin) = self.native_windows().ok_or_else(missing_window_err)?;
        self.widget().set_mapped(true)?;
        let mut first = None;
        if let Some(c) = self.child().map(|c| c.widget_state()) {
            if c.is_visible() && c.is_child_visible() {
                if !c.get_parent_window()?.is_some_and(|w| w.shares_object_with(&bin)) {
                    c.set_parent_window(Some(bin))?;
                }
                first = c.map().await?;
            }
        }
        outer.show().await?;
        Ok(first)
    }

    async fn unmap_native(&self) -> Result<Option<X11Request>, ToolkitError> {
        let outer = self.widget().get_window().ok_or_else(missing_window_err)?;
        self.widget().set_mapped(false)?;
        let first = outer.hide().await?;
        if let Some(c) = self.child() { c.widget_state().unmap().await?; }
        Ok(Some(first))
    }

    async fn unrealize_native(&self) -> Result<Option<X11Request>, ToolkitError> {
        let widget = self.widget();
        if widget.get_mapped() {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::AlreadyAttached, "widget native: already mapped"));
        }
        let mut first = None;
        if let Some(c) = self.child().map(|c| c.widget_state()) {
            first = c.unrealize().await?;
            if let (Some(bin), Some(p)) = (self.get_bin_window(), c.get_parent_window()?) {
                if p.shares_object_with(&bin) { c.set_parent_window(None)?; }
            }
        }
        for w in [self.get_bin_window(), self.get_view_window()].into_iter().flatten() {
            if widget.owns_registered_window(&w) { widget.unregister_window(&w)?; }
            first = first.or(w.destroy().await?);
        }
        if let Some(windows) = self.inner.native.borrow_mut().as_mut() {
            windows.bin = None;
            windows.view = None;
        }
        first = first.or(widget.unrealize_default().await?);
        drop(self.inner.native.take());
        Ok(first)
    }

    pub fn set_child(&self, object: Option<OwnedWidget>) -> Result<(), ToolkitError> {
        let same = match (self.child(), &object) {
            (None, None) => true,
            (Some(old), Some(new)) => old.shares_object_with(new),
            _ => false,
        };
        if same { return Ok(()); }
        let transition = object.as_ref()
            .map(|o| o.widget_state().prepare_parent_transition(Some(&self.widget())))
            .transpose()?;
        self.detach(false)?;
        let (Some(object), Some(transition)) = (object, transition) else { return Ok(()); };
        let w = object.widget_state();
        w.claim_container_parent(self.inner.owner, &self.widget())?;
        let weak = self.downgrade();
        let handler = match w.connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(v)) = (c, weak.upgrade()) {
                if let Err(e) = v.detach(false) { v.inner.class_error.replace(Some(e)); }
            }
        }) {
            Ok(h) => h,
            Err(e) => { w.release_container_parent(self.inner.owner); return Err(e); }
        };
        {
            let mut st = self.inner.state.borrow_mut();
            st.child = Some(Child { object, handler });
            st.allocation = None;
        }
        if let Some(bin) = self.get_bin_window() { w.set_parent_window(Some(bin))?; }
        transition.publish_now()?;
        self.emit(ViewportChangeKind::Child);
        Ok(())
    }

    pub fn remove(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        if !self.is_child(child) {
            return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::NotFound, "viewport: missing child"));
        }
        self.detach(false)
    }

    fn detach(&self, destroy: bool) -> Result<(), ToolkitError> {
        let Some(w) = self.child().map(|c| c.widget_state()) else { return Ok(()); };
        if w.is_destroyed() || destroy {
            let c = self.as_container();
            if c.focus_child().is_some() { c.set_focus_child(None)?; }
        }
        let transition = if w.is_destroyed() || destroy { None } else { Some(w.prepare_parent_transition(None)?) };
        let Some(child) = ({
            let mut st = self.inner.state.borrow_mut();
            st.allocation = None;
            st.child.take()
        }) else { return Ok(()); };
        w.disconnect_changed(child.handler);
        w.release_container_parent(self.inner.owner);
        if let Some(t) = transition { t.publish_now()?; }
        if w.is_visible() && !self.widget().is_destroyed() { self.widget().queue_resize()?; }
        if destroy { w.destroy(); }
        self.emit(ViewportChangeKind::Child);
        Ok(())
    }

    fn destroy_child(&self) {
        for (i, handlers) in self.inner.axis_handlers.take().into_iter().enumerate() {
            if let Some((changed, value)) = handlers {
                self.inner.ranges[i].disconnect_changed(changed);
                self.inner.ranges[i].disconnect_value_changed(value);
            }
        }
        if let Err(e) = self.detach(true) { self.inner.class_error.replace(Some(e)); }
        drop(self.inner.native.take());
        self.emit(ViewportChangeKind::Destroyed);
    }

    pub fn set_scroll_policy(&self, axis: WidgetLayoutAxis, next: ViewportScrollPolicy) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        {
            let mut st = self.inner.state.borrow_mut();
            if std::mem::replace(&mut st.policies[axis_index(axis)], next) == next { return Ok(()); }
            st.allocation = None;
        }
        self.widget().queue_resize()?;
        self.widget().notify_property(match axis {
            WidgetLayoutAxis::Horizontal => "hscroll-policy",
            WidgetLayoutAxis::Vertical => "vscroll-policy",
        });
        self.emit(ViewportChangeKind::ScrollPolicy(axis));
        Ok(())
    }

    pub fn set_direction(&self, next: WidgetLayoutDirection) {
        {
            let mut st = self.inner.state.borrow_mut();
            if std::mem::replace(&mut st.direction, next) == next { return; }
            st.allocation = None;
        }
        self.emit(ViewportChangeKind::Direction);
    }

    pub fn set_shadow_type(&self, next: FrameShadowType) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        {
            let mut st = self.inner.state.borrow_mut();
            if std::mem::replace(&mut st.shadow, next) == next { return Ok(()); }
            st.allocation = None;
        }
        let ctx = self.widget().get_style_context()?;
        if next == FrameShadowType::None { ctx.remove_class(VIEWPORT_FRAME_CLASS); } else {
            ctx.add_class(VIEWPORT_FRAME_CLASS)
                .map_err(|e| ToolkitError::message(ErrorDomain::Layout, ErrorKind::InvalidText, format!("viewport: context: {e:?}")))?;
        }
        self.widget().queue_resize()?;
        self.widget().notify_property("shadow-type");
        self.emit(ViewportChangeKind::Shadow);
        Ok(())
    }

    pub fn property(&self, prop: ViewportProperty) -> ViewportValue {
        match prop {
            ViewportProperty::Hadjustment => ViewportValue::Hadjustment(Some(self.hadjustment())),
            ViewportProperty::Vadjustment => ViewportValue::Vadjustment(Some(self.vadjustment())),
            ViewportProperty::ShadowType => ViewportValue::ShadowType(self.shadow_type()),
            ViewportProperty::HscrollPolicy => ViewportValue::HscrollPolicy(self.scroll_policy(WidgetLayoutAxis::Horizontal)),
            ViewportProperty::VscrollPolicy => ViewportValue::VscrollPolicy(self.scroll_policy(WidgetLayoutAxis::Vertical)),
        }
    }

    pub fn set_property(&self, value: ViewportValue) -> Result<(), ToolkitError> {
        let _freeze = self.widget().freeze_property_notify();
        match value {
            ViewportValue::Hadjustment(v) => self.set_hadjustment(v),
            ViewportValue::Vadjustment(v) => self.set_vadjustment(v),
            ViewportValue::ShadowType(v) => self.set_shadow_type(v),
            ViewportValue::HscrollPolicy(v) => self.set_scroll_policy(WidgetLayoutAxis::Horizontal, v),
            ViewportValue::VscrollPolicy(v) => self.set_scroll_policy(WidgetLayoutAxis::Vertical, v),
        }
    }

    pub fn set_hadjustment(&self, source: Option<Adjustment>) -> Result<(), ToolkitError> {
        self.set_adjustment(WidgetLayoutAxis::Horizontal, source)
    }
    pub fn set_vadjustment(&self, source: Option<Adjustment>) -> Result<(), ToolkitError> {
        self.set_adjustment(WidgetLayoutAxis::Vertical, source)
    }

    fn set_adjustment(&self, axis: WidgetLayoutAxis, source: Option<Adjustment>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let i = axis_index(axis);
        let source = source.unwrap_or_else(zero_adjustment);
        if !self.inner.ranges[i].adjustment().same_owner(&source) {
            let clip = match (self.inner.gadget_allocation.get(), self.allocation()) {
                (None, Some(a)) => a.clip,
                _ => self.content_clip()?,
            };
            self.inner.ranges[i].set_adjustment(source.clone());
            let content = ViewportContentSize { width: clip.width(), height: clip.height() };
            let upper = self.adjustment_upper(axis, content)?;
            let rtl = axis == WidgetLayoutAxis::Horizontal && self.widget().direction() == WidgetLayoutDirection::RightToLeft;
            configure(&source, configured_axis(source.snapshot(), extent(content, axis), upper, rtl)?)?;
            self.move_native_bin()?;
        }
        self.widget().notify_property(match axis {
            WidgetLayoutAxis::Horizontal => "hadjustment",
            WidgetLayoutAxis::Vertical => "vadjustment",
        });
        Ok(())
    }

    fn adjustment_upper(&self, axis: WidgetLayoutAxis, content: ViewportContentSize) -> Result<u32, ToolkitError> {
        let page = extent(content, axis);
        let Some(child) = self.child().map(|c| c.widget_state()).filter(WidgetState::is_visible) else { return Ok(page); };
        let opp = match axis { WidgetLayoutAxis::Horizontal => WidgetLayoutAxis::Vertical, WidgetLayoutAxis::Vertical => WidgetLayoutAxis::Horizontal };
        let select = |a, s: WidgetAxisSize| match self.scroll_policy(a) {
            ViewportScrollPolicy::Minimum => s.minimum, ViewportScrollPolicy::Natural => s.natural,
        };
        let opp_req = child.preferred_axis(opp, UNSET_WIDGET_SIZE_REQUEST)?;
        let constraint = i32::try_from(extent(content, opp)).map_err(|_| overflow_err())?.max(select(opp, opp_req));
        let req = child.preferred_axis(axis, constraint)?;
        let upper = u32::try_from(select(axis, req)).map_err(|_| overflow_err())?.max(page);
        check_extent(Some(upper))?;
        Ok(upper)
    }

    fn axis_changed(&self, axis: WidgetLayoutAxis, kind: ViewportAxisChangeKind) {
        if self.inner.widget.is_destroyed() { return; }
        let [h, v] = [self.hadjustment().snapshot(), self.vadjustment().snapshot()];
        let mut error = None;
        {
            let mut st = self.inner.state.borrow_mut();
            st.allocation = match st.allocation {
                Some(a) if kind != ViewportAxisChangeKind::Replaced
                    && h.upper == f64::from(a.content_size.width)
                    && v.upper == f64::from(a.content_size.height)
                    && h.page_size == f64::from(a.clip.width())
                    && v.page_size == f64::from(a.clip.height()) =>
                {
                    a.with_values(h.value, v.value).map_err(|e| error = Some(e)).ok()
                }
                _ => None,
            };
        }
        if kind == ViewportAxisChangeKind::Value { error = error.or(self.move_native_bin().err()); }
        if let Some(e) = error { self.inner.class_error.replace(Some(e)); }
        self.emit(ViewportChangeKind::Axis { axis, kind });
    }

    pub fn scroll(&self, axis: WidgetLayoutAxis, action: RangeAction) -> Result<bool, ToolkitError> {
        self.inner.widget.ensure_interactive()?;
        self.inner.ranges[axis_index(axis)].apply(action)
    }
    pub fn allocation(&self) -> Option<ViewportAllocation> { self.inner.state.borrow().allocation }

    pub fn scroll_delta(&self, axis: WidgetLayoutAxis, delta: f64, unit: ViewportScrollUnit) -> Result<(), ToolkitError> {
        check_scroll_value(delta)?;
        let n = self.inner.ranges[axis_index(axis)].adjustment().snapshot();
        let mult = match unit {
            ViewportScrollUnit::Logical => 1.0,
            ViewportScrollUnit::Steps => n.step_increment,
            ViewportScrollUnit::Pages => n.page_increment,
        };
        self.scroll_to(axis, n.value + delta * mult)
    }

    pub fn scroll_to(&self, axis: WidgetLayoutAxis, position: f64) -> Result<(), ToolkitError> {
        check_scroll_value(position)?;
        self.inner.widget.ensure_interactive()?;
        self.allocation().ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidGeometry, "viewport: allocation required"))?;
        let source = self.inner.ranges[axis_index(axis)].adjustment();
        let n = source.snapshot();
        let val = position.min(n.upper - n.page_size).max(n.lower);
        check_scroll_value(val)?;
        source.set_value(val)
    }

    crate::signal_methods! {
        pub connect connect_changed(&ViewportChangeKind) => [inner.changed];
        pub disconnect disconnect_changed => [inner.changed];
    }
}

fn zero_adjustment() -> Adjustment {
    Adjustment::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0).expect("zero viewport adjustment is valid")
}
fn configure(source: &Adjustment, n: AdjustmentSnapshot) -> Result<(), ToolkitError> {
    source.configure(n.value, n.lower, n.upper, n.step_increment, n.page_increment, n.page_size)
}
fn viewport_style_extents(style: &StyleCapture) -> Result<WidgetPaintPadding, ToolkitError> {
    let c = style.computed();
    let inset = |m: i32, p: u32| {
        u32::try_from((i64::from(m) + i64::from(p) + i64::from(c.border_width)).max(0))
            .ok().filter(|v| *v <= MAX_PIXEL_COUNT).ok_or_else(overflow_err)
    };
    Ok(WidgetPaintPadding {
        left: inset(c.margin.left, c.padding.left)?,
        right: inset(c.margin.right, c.padding.right)?,
        top: inset(c.margin.top, c.padding.top)?,
        bottom: inset(c.margin.bottom, c.padding.bottom)?,
    })
}
fn axis_index(axis: WidgetLayoutAxis) -> usize {
    match axis { WidgetLayoutAxis::Horizontal => 0, WidgetLayoutAxis::Vertical => 1 }
}
fn extent(c: ViewportContentSize, axis: WidgetLayoutAxis) -> u32 {
    match axis { WidgetLayoutAxis::Horizontal => c.width, WidgetLayoutAxis::Vertical => c.height }
}
fn check_extent(ext: Option<u32>) -> Result<(), ToolkitError> {
    if ext.is_some_and(|e| e > MAX_PIXEL_COUNT) { Err(overflow_err()) } else { Ok(()) }
}
fn check_scroll_value(v: f64) -> Result<(), ToolkitError> {
    if v.is_finite() && v.abs() <= f64::from(MAX_PIXEL_COUNT) { Ok(()) } else {
        Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidArgument, "viewport: invalid scroll value"))
    }
}
fn integer_offset(v: f64) -> Result<i64, ToolkitError> {
    let o = -v;
    if !o.is_finite() || o < f64::from(i32::MIN) || o > f64::from(i32::MAX) { Err(overflow_err()) } else { Ok(i64::from(o as i32)) }
}
fn configured_axis(old: AdjustmentSnapshot, page: u32, upper: u32, preserve_right: bool) -> Result<AdjustmentSnapshot, ToolkitError> {
    let value = if preserve_right { f64::from(upper) - (old.upper - old.value - old.page_size) - f64::from(page) } else { old.value };
    if !value.is_finite() { return Err(overflow_err()); }
    let avail = upper.checked_sub(page).ok_or_else(overflow_err)?;
    Ok(AdjustmentSnapshot {
        value: value.min(f64::from(avail)).max(0.0),
        lower: 0.0,
        upper: f64::from(upper),
        step_increment: f64::from(page) * VIEWPORT_STEP_FRACTION,
        page_increment: f64::from(page) * VIEWPORT_PAGE_FRACTION,
        page_size: f64::from(page),
    })
}
