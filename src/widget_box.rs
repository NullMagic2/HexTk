//! Ordered GTK3 box container (`GtkBox`/`GtkHBox`/`GtkVBox`) with Start/Center/End packing,
//! homogeneous/expand distribution, baseline alignment, RTL mirroring, and CSS sibling order.

#![deny(unsafe_code)]

use crate::box_layout::{BOX_PADDING_EDGES, BoxChild, BoxLayout, BoxMeasurement, BoxOrientation};
use crate::container::{
    adjust_container_baseline_allocation, adjust_container_baseline_request,
    adjust_container_size_allocation, adjust_container_size_request, bordered_content_axis,
    bordered_content_height_and_baseline, draw_container_children,
};
use crate::css::{CssNode, CssSiblingPosition};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::{GdkRectangle, PixelRect};
use crate::identity::OwnerId;
use crate::layout::{MAX_PIXEL_COUNT, RequestedSize, distribute_natural_allocation};
use crate::signal::{HandlerId, Signal};
use crate::widget::{
    WidgetChange, WidgetClass, WidgetDraw, WidgetError, WidgetNativeClassFuture,
    WidgetOrientationStyle, WidgetState, WidgetStyleClass,
};
use crate::widget_box_measure::{
    WidgetBoxAxisMeasurement, WidgetBoxChildMeasureSpec, WidgetBoxChildMeasurement,
    WidgetBoxMeasureContext, WidgetBoxMeasureQuery,
};
use crate::widget_layout::{
    NO_WIDGET_BASELINE, WidgetAlignment, WidgetAxisAllocation, WidgetAxisSize, WidgetBaselines,
    WidgetLayoutAxis, WidgetLayoutDirection, WidgetLayoutProperties, WidgetRequestMode,
};
use crate::widget_object::{OwnedWidget, WidgetObject, collect_show_all_children};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

const MIN_CONTENT_EXTENT: u32 = 1;

fn box_err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Layout, kind, msg)
}
fn overflow_err() -> ToolkitError { box_err(ErrorKind::Overflow, "widget box: arithmetic overflow") }
fn missing_child() -> ToolkitError { box_err(ErrorKind::NotFound, "widget box: missing child") }
fn missing_req() -> ToolkitError { box_err(ErrorKind::NotFound, "widget box: missing request") }
fn below_min() -> ToolkitError { box_err(ErrorKind::InvalidArgument, "box layout: below minimum") }
fn box_class_error(error: ToolkitError) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Layout, ErrorKind::InvalidArgument, format!("widget box measure: callback rejected: {:?}", error.to_string()))
}
fn shown(widget: &WidgetState) -> bool { widget.is_visible() && !widget.is_destroyed() }
fn replace_changed<T: Copy + PartialEq>(slot: &mut T, value: T) -> bool { std::mem::replace(slot, value) != value }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum WidgetBoxBaselinePosition {
    Top,
    #[default]
    Center,
    Bottom,
}

crate::define_property_enum! {
    pub enum WidgetBoxProperty {
        Orientation => "orientation",
        Spacing => "spacing",
        Homogeneous => "homogeneous",
        BaselinePosition => "baseline-position",
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PropVal {
    Orientation(BoxOrientation),
    Spacing(i32),
    Homogeneous(bool),
    BaselinePosition(WidgetBoxBaselinePosition),
}

impl WidgetBoxProperty {
    fn value_in(self, s: &WidgetBoxSnapshot) -> PropVal {
        match self {
            Self::Orientation => PropVal::Orientation(s.orientation),
            Self::Spacing => PropVal::Spacing(i32::from(s.spacing)),
            Self::Homogeneous => PropVal::Homogeneous(s.homogeneous),
            Self::BaselinePosition => PropVal::BaselinePosition(s.baseline_position),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WidgetBoxPack {
    Start,
    End,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WidgetBoxPacking {
    pub expand: bool,
    pub fill: bool,
    pub padding: u16,
    pub pack: WidgetBoxPack,
}

impl Default for WidgetBoxPacking {
    fn default() -> Self {
        Self { expand: false, fill: true, padding: 0, pack: WidgetBoxPack::Start }
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct WidgetBoxChildId {
    owner: OwnerId,
    sequence: u64,
}

#[derive(Clone)]
pub struct WidgetBoxChildSnapshot {
    pub id: WidgetBoxChildId,
    pub object: OwnedWidget,
    pub widget: WidgetState,
    pub packing: WidgetBoxPacking,
    pub visible: bool,
    pub child_visible: bool,
    pub layout: WidgetLayoutProperties,
}

#[derive(Clone)]
pub struct WidgetBoxSnapshot {
    pub revision: u64,
    pub children: Vec<WidgetBoxChildSnapshot>,
    pub center: Option<WidgetBoxChildId>,
    pub orientation: BoxOrientation,
    pub spacing: i16,
    pub homogeneous: bool,
    pub baseline_position: WidgetBoxBaselinePosition,
    pub direction: WidgetLayoutDirection,
    pub allocation: Option<WidgetBoxAllocation>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WidgetBoxChildRequest {
    pub id: WidgetBoxChildId,
    pub horizontal: RequestedSize,
    pub vertical: RequestedSize,
    pub computed_expand: bool,
    pub baselines: Option<WidgetBaselines>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WidgetBoxMeasurement {
    pub horizontal: RequestedSize,
    pub vertical_minimum: u32,
    pub vertical_natural: u32,
    pub baselines: Option<WidgetBaselines>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WidgetBoxChildAllocation {
    pub id: WidgetBoxChildId,
    pub slot: PixelRect,
    pub content: PixelRect,
    pub baseline: Option<i32>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WidgetBoxAllocation {
    pub parent: PixelRect,
    pub children: Vec<WidgetBoxChildAllocation>,
    pub unused_main: u32,
    pub baseline: Option<i32>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WidgetBoxChangeKind {
    PropertyNotified(WidgetBoxProperty),
    Added(WidgetBoxChildId),
    Removed(WidgetBoxChildId),
    Packing(WidgetBoxChildId),
    Reordered(WidgetBoxChildId),
    ChildProperties(WidgetBoxChildId),
    Policy,
    Invalidated,
    Allocated,
    Destroyed,
}

#[derive(Clone)]
pub struct WidgetBoxChange {
    pub kind: WidgetBoxChangeKind,
    pub before: WidgetBoxSnapshot,
    pub after: WidgetBoxSnapshot,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct WidgetBoxCssObservation {
    pub target: Option<WidgetBoxChildId>,
    pub position: Option<CssSiblingPosition>,
    pub nodes: Vec<CssNode>,
}

struct State {
    owner: OwnerId,
    next_child: u64,
    snapshot: WidgetBoxSnapshot,
    handlers: BTreeMap<WidgetBoxChildId, HandlerId>,
    css_order: Vec<WidgetBoxChildId>,
    css_direction: WidgetLayoutDirection,
}

#[doc(hidden)]
pub struct Inner {
    widget: WidgetState,
    child_properties: bool,
    orientation_style: WidgetOrientationStyle,
    style_error: RefCell<Option<ToolkitError>>,
    default_expand: Cell<bool>,
    state: RefCell<State>,
    changed: Signal<WidgetBoxChange>,
    base_handler: Cell<Option<HandlerId>>,
    layout_error: RefCell<Option<ToolkitError>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(h) = self.base_handler.take() { self.widget.disconnect_changed(h); }
        let st = self.state.get_mut();
        for c in &st.snapshot.children {
            if let Some(h) = st.handlers.remove(&c.id) { c.widget.disconnect_changed(h); }
            c.widget.release_container_parent(st.owner);
        }
    }
}

struct ChildNotifyFreeze(WidgetState);
impl ChildNotifyFreeze {
    fn new(w: &WidgetState) -> Self { w.freeze_child_notify(); Self(w.clone()) }
}
impl Drop for ChildNotifyFreeze {
    fn drop(&mut self) { let _ = self.0.thaw_child_notify(); }
}

struct BoxWidgetClass(RefCell<Weak<Inner>>);
impl BoxWidgetClass {
    fn owner(&self) -> Option<WidgetBox> { self.0.borrow().upgrade().map(|inner| WidgetBox { inner }) }
    fn measure(&self, axis: WidgetLayoutAxis, constraint: i32) -> (WidgetAxisSize, WidgetBaselines) {
        let unset = WidgetBaselines { minimum: NO_WIDGET_BASELINE, natural: NO_WIDGET_BASELINE };
        let fallback = WidgetAxisSize { minimum: -1, natural: -1 };
        let Some(o) = self.owner() else { return (fallback, unset) };
        match o.measure_widgets(axis, constraint) {
            Ok(m) => (m.size, m.baselines.unwrap_or(unset)),
            Err(e) => { o.inner.layout_error.replace(Some(e)); (fallback, unset) }
        }
    }
}

impl WidgetClass for BoxWidgetClass {
    fn covers_clip(&self, _: &WidgetState, clip: crate::geometry::PixelRect) -> bool {
        self.owner().is_some_and(|o| {
            o.inner.state.borrow().snapshot.children.iter().any(|c| c.widget.covers_clip(clip))
        })
    }
    fn draw(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> { draw_container_children(draw) }
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(w.map_container_default()) }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(w.unmap_container_default()) }
    fn adjust_size_request(&self, w: &WidgetState, axis: WidgetLayoutAxis, req: WidgetAxisSize) -> Result<WidgetAxisSize, ToolkitError> {
        adjust_container_size_request(w, axis, req)
    }
    fn adjust_size_allocation(&self, w: &WidgetState, axis: WidgetLayoutAxis, alloc: WidgetAxisAllocation) -> Result<WidgetAxisAllocation, ToolkitError> {
        adjust_container_size_allocation(w, axis, alloc)
    }
    fn adjust_baseline_request(&self, w: &WidgetState, b: WidgetBaselines) -> Result<WidgetBaselines, ToolkitError> {
        adjust_container_baseline_request(w, b)
    }
    fn adjust_baseline_allocation(&self, w: &WidgetState, b: i32) -> Result<i32, ToolkitError> {
        adjust_container_baseline_allocation(w, b)
    }
    fn direction_changed(&self, w: &WidgetState, _: WidgetLayoutDirection) {
        if let Some(o) = self.owner().filter(|o| o.widget().shares_state_with(w)) { o.reverse_css_children(w.direction()); }
    }
    fn get_request_mode(&self, _: &WidgetState) -> WidgetRequestMode {
        let Some(o) = self.owner() else { return WidgetRequestMode::ConstantSize };
        o.request_mode_widgets().unwrap_or_else(|e| { o.inner.layout_error.replace(Some(e)); WidgetRequestMode::ConstantSize })
    }
    fn preferred_size(&self, _: &WidgetState, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize { self.measure(axis, for_size).0 }
    fn has_baseline_support(&self, _: &WidgetState) -> bool { true }
    fn get_preferred_height_and_baseline_for_width(&self, _: &WidgetState, w: i32) -> (WidgetAxisSize, WidgetBaselines) { self.measure(WidgetLayoutAxis::Vertical, w) }
    fn size_allocate(&self, w: &WidgetState, alloc: GdkRectangle, baseline: i32) -> Result<(), ToolkitError> {
        w.set_allocation(alloc)?;
        let o = self.owner().ok_or(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request"))?;
        o.allocate_widgets(alloc, baseline).map_err(|e| {
            o.inner.layout_error.replace(Some(e));
            ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request")
        })
    }
}

#[derive(Clone)]
pub struct WidgetBox {
    inner: Rc<Inner>,
}

crate::impl_rc_handle!(WidgetBox => Inner, inner);
pub type WeakWidgetBox = crate::handle::WeakHandle<WidgetBox>;

impl Default for WidgetBox {
    fn default() -> Self { Self::new(BoxOrientation::Horizontal, 0) }
}

impl WidgetObject for WidgetBox {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn add_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        self.add(child.clone()).map(|_| ()).map_err(ToolkitError::class)
    }
    fn remove_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        let id = self.child_id_of(&child.widget_state())
            .ok_or(ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "widget child removal: not child"))?;
        self.remove(id).map_err(ToolkitError::class)
    }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        let st = self.inner.state.borrow();
        let s = &st.snapshot;
        let side = |pack| s.children.iter().filter(move |c| Some(c.id) != s.center && c.packing.pack == pack);
        let center = s.children.iter().filter(|c| Some(c.id) == s.center);
        collect_show_all_children(side(WidgetBoxPack::Start).chain(center).chain(side(WidgetBoxPack::End).rev()).map(|c| &c.object))
    }
}

fn capture_properties(s: &mut WidgetBoxSnapshot) {
    for c in &mut s.children {
        c.visible = shown(&c.widget);
        c.child_visible = c.widget.is_child_visible();
        c.layout = c.widget.layout_properties();
    }
}

fn same_layout(a: &WidgetBoxSnapshot, b: &WidgetBoxSnapshot) -> bool {
    a.center == b.center
        && a.orientation == b.orientation
        && a.spacing == b.spacing
        && a.homogeneous == b.homogeneous
        && a.baseline_position == b.baseline_position
        && a.direction == b.direction
        && a.children.len() == b.children.len()
        && a.children.iter().zip(&b.children).all(|(x, y)| {
            x.id == y.id && x.packing == y.packing && x.visible == y.visible
                && x.child_visible == y.child_visible && x.layout == y.layout
        })
}

impl WidgetBox {
    pub fn new(orientation: BoxOrientation, spacing: i16) -> Self { Self::with_class_wrapper(orientation, spacing, |c| c) }
    pub fn new_with_spacing(orientation: BoxOrientation, spacing: i32) -> Result<Self, ToolkitError> {
        Self::construct_named(orientation, spacing, false, "GtkBox", false)
    }
    pub fn horizontal(homogeneous: bool, spacing: i32) -> Result<Self, ToolkitError> {
        Self::construct_named(BoxOrientation::Horizontal, spacing, homogeneous, "GtkHBox", true)
    }
    pub fn vertical(homogeneous: bool, spacing: i32) -> Result<Self, ToolkitError> {
        Self::construct_named(BoxOrientation::Vertical, spacing, homogeneous, "GtkVBox", true)
    }

    fn construct_named(orientation: BoxOrientation, spacing: i32, homogeneous: bool, nominal: &'static str, default_expand: bool) -> Result<Self, ToolkitError> {
        let o = Self::with_class(|c| WidgetState::with_builtin_class(c, nominal, "box"), orientation, spacing.max(0) as i16, true);
        o.inner.default_expand.set(default_expand);
        o.inner.state.borrow_mut().snapshot.homogeneous = homogeneous;
        o.sync_orientation_style()?;
        Ok(o)
    }

    pub(crate) fn with_class_wrapper(o: BoxOrientation, s: i16, wrap: impl FnOnce(Rc<dyn WidgetClass>) -> Rc<dyn WidgetClass>) -> Self {
        Self::with_wrapped_class(o, s, true, wrap)
    }
    pub(crate) fn with_internal_class_wrapper(o: BoxOrientation, s: i16, wrap: impl FnOnce(Rc<dyn WidgetClass>) -> Rc<dyn WidgetClass>) -> Self {
        Self::with_wrapped_class(o, s, false, wrap)
    }
    fn with_wrapped_class(o: BoxOrientation, s: i16, child_props: bool, wrap: impl FnOnce(Rc<dyn WidgetClass>) -> Rc<dyn WidgetClass>) -> Self {
        let owner = Self::with_class(|c| WidgetState::with_builtin_class(wrap(c), "GtkBox", "box"), o, s, child_props);
        owner.retain_orientation_style();
        owner
    }
    pub fn with_style_class(o: BoxOrientation, s: i16, meta: WidgetStyleClass) -> Self {
        let owner = Self::with_class(|c| WidgetState::with_style_class(c, meta), o, s, true);
        owner.retain_orientation_style();
        owner
    }
    fn with_class(widget: impl FnOnce(Rc<dyn WidgetClass>) -> WidgetState, o: BoxOrientation, s: i16, child_props: bool) -> Self {
        let cls = Rc::new(BoxWidgetClass(RefCell::new(Weak::new())));
        let owner = Self::with_widget_policy(widget(cls.clone()), o, s, child_props);
        *cls.0.borrow_mut() = Rc::downgrade(&owner.inner);
        owner.widget().bind_box_style_owner(owner.downgrade());
        owner
    }
    pub(crate) fn with_widget(w: WidgetState, o: BoxOrientation, s: i16) -> Self { Self::with_widget_policy(w, o, s, true) }
    pub(crate) fn with_internal_widget(w: WidgetState, o: BoxOrientation, s: i16) -> Self { Self::with_widget_policy(w, o, s, false) }

    fn with_widget_policy(widget: WidgetState, orientation: BoxOrientation, spacing: i16, child_properties: bool) -> Self {
        let css_direction = widget.direction();
        let wb = Self {
            inner: Rc::new(Inner {
                widget,
                child_properties,
                orientation_style: WidgetOrientationStyle::new(),
                style_error: RefCell::new(None),
                default_expand: Cell::new(false),
                state: RefCell::new(State {
                    owner: OwnerId::new(),
                    next_child: 0,
                    handlers: BTreeMap::new(),
                    css_order: Vec::new(),
                    css_direction,
                    snapshot: WidgetBoxSnapshot {
                        revision: 0,
                        children: Vec::new(),
                        center: None,
                        orientation,
                        spacing,
                        homogeneous: false,
                        baseline_position: WidgetBoxBaselinePosition::Center,
                        direction: WidgetLayoutDirection::LeftToRight,
                        allocation: None,
                    },
                }),
                changed: Signal::new(),
                base_handler: Cell::new(None),
                layout_error: RefCell::new(None),
            }),
        };
        let body = wb.downgrade();
        wb.widget().set_owned_body_capture(move || body.upgrade().map(OwnedWidget::new)).expect("live");
        let weak = wb.downgrade();
        let h = wb.widget().connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) && let Some(b) = weak.upgrade() { b.destroy_children(); }
        }).expect("live");
        wb.inner.base_handler.set(Some(h));
        wb
    }

    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn border_width(&self) -> u16 { self.widget().container_border_width() }
    pub fn set_border_width(&self, width: u16) { self.widget().set_container_border_width(width); }
    pub fn downgrade(&self) -> WeakWidgetBox { crate::handle::RcHandle::downgrade(self) }
    pub fn disconnect_property_notify(&self, h: HandlerId) -> bool { self.widget().disconnect_notify(h) }
    pub fn set_property_handler_blocked(&self, h: HandlerId, b: bool) -> bool { self.widget().set_notify_handler_blocked(h, b) }
    pub fn current_revision(&self) -> u64 { self.inner.state.borrow().snapshot.revision }
    pub fn orientation(&self) -> BoxOrientation { self.inner.state.borrow().snapshot.orientation }
    pub fn spacing(&self) -> i16 { self.inner.state.borrow().snapshot.spacing }
    pub fn homogeneous(&self) -> bool { self.inner.state.borrow().snapshot.homogeneous }
    pub fn baseline_position(&self) -> WidgetBoxBaselinePosition { self.inner.state.borrow().snapshot.baseline_position }
    pub fn center_child_id(&self) -> Option<WidgetBoxChildId> { self.inner.state.borrow().snapshot.center }
    pub fn center_widget(&self) -> Option<OwnedWidget> {
        let st = self.inner.state.borrow();
        st.snapshot.children.iter().find(|c| Some(c.id) == st.snapshot.center).map(|c| c.object.clone())
    }

    pub fn snapshot(&self) -> WidgetBoxSnapshot {
        let mut s = self.inner.state.borrow().snapshot.clone();
        let before = s.clone();
        capture_properties(&mut s);
        if !same_layout(&before, &s) { s.allocation = None; }
        s
    }

    pub(crate) fn reverse_css_children(&self, direction: WidgetLayoutDirection) {
        let mut st = self.inner.state.borrow_mut();
        if st.snapshot.orientation == BoxOrientation::Horizontal { st.css_order.reverse(); }
        st.css_direction = direction;
    }

    fn walk_css_order<'a>(st: &'a State, target: WidgetBoxChildId, mut on_visible: impl FnMut(&'a WidgetBoxChildSnapshot, bool) -> Result<(), ToolkitError>) -> Result<(u32, u32), ToolkitError> {
        let children = &st.snapshot.children;
        let mut by_id: Option<BTreeMap<WidgetBoxChildId, usize>> = None;
        let (mut index, mut count) = (None, 0u32);
        for (pos, id) in st.css_order.iter().enumerate() {
            let entry = if let Some(d) = children.get(pos).filter(|c| c.id == *id) {
                d
            } else {
                let map = by_id.get_or_insert_with(|| children.iter().enumerate().map(|(i, c)| (c.id, i)).collect());
                &children[*map.get(id).ok_or_else(missing_child)?]
            };
            let is_target = *id == target;
            if is_target || shown(&entry.widget) {
                if is_target { index = Some(count); }
                on_visible(entry, is_target)?;
                count += 1;
            }
        }
        Ok((index.ok_or_else(missing_child)?, count))
    }

    pub(crate) fn css_child_position(&self, child: &WidgetState) -> Result<CssSiblingPosition, ToolkitError> {
        let st = self.inner.state.borrow();
        let target = st.snapshot.children.iter().find(|c| c.widget.shares_state_with(child)).map(|c| c.id).ok_or_else(missing_child)?;
        let (idx, count) = Self::walk_css_order(&st, target, |_, _| Ok(()))?;
        CssSiblingPosition::new(idx, count).map_err(|_| box_err(ErrorKind::Style, "widget box: style"))
    }

    pub(crate) fn css_child_observation(&self, child: &WidgetState) -> Result<WidgetBoxCssObservation, ToolkitError> {
        self.css_observation(Some(self.child_id_of(child).ok_or_else(missing_child)?))
    }

    pub(crate) fn css_observation(&self, target: Option<WidgetBoxChildId>) -> Result<WidgetBoxCssObservation, ToolkitError> {
        let st = self.inner.state.borrow();
        let (mut nodes, mut position) = (Vec::new(), None);
        if let Some(target) = target {
            Self::child_index(&st, target)?;
            let (idx, count) = Self::walk_css_order(&st, target, |c, _| { nodes.push(c.widget.css_sibling_node()?); Ok(()) })?;
            position = Some(CssSiblingPosition::new(idx, count).map_err(|_| box_err(ErrorKind::Style, "widget box: style"))?);
        }
        Ok(WidgetBoxCssObservation { target, position, nodes })
    }

    fn sync_orientation_style(&self) -> Result<(), ToolkitError> {
        let o = self.orientation();
        self.inner.orientation_style.synchronize(&self.widget(), o, || self.orientation() == o)
    }
    fn retain_orientation_style(&self) -> bool {
        match self.sync_orientation_style() {
            Ok(()) => true,
            Err(e) => { self.inner.style_error.replace(Some(e)); false }
        }
    }

    fn widget_measure_context(&self) -> Result<WidgetBoxMeasureContext, ToolkitError> {
        let s = self.snapshot();
        let specs = s.children.iter().map(|c| Ok(WidgetBoxChildMeasureSpec {
            id: c.id,
            mode: c.widget.request_mode().map_err(box_class_error)?,
            direction: c.widget.direction(),
            horizontal_expand: c.widget.compute_expand(WidgetLayoutAxis::Horizontal).map_err(box_class_error)?,
            vertical_expand: c.widget.compute_expand(WidgetLayoutAxis::Vertical).map_err(box_class_error)?,
        })).collect::<Result<Vec<_>, ToolkitError>>()?;
        let mut ctx = WidgetBoxMeasureContext::new(self, &specs)?;
        ctx.set_native_direction(self.widget().direction());
        Ok(ctx)
    }

    fn measure_widget_child(ctx: &WidgetBoxMeasureContext, q: &WidgetBoxMeasureQuery) -> Result<WidgetBoxChildMeasurement, ToolkitError> {
        let c = ctx.snapshot().children.iter().find(|c| c.id == q.id).ok_or_else(missing_child)?;
        let constraint = q.for_size.map_or(-1, |v| v as i32);
        let (size, baselines) = match q.axis {
            WidgetLayoutAxis::Horizontal => (bordered_content_axis(&c.widget, q.axis, constraint).map_err(box_class_error)?, None),
            WidgetLayoutAxis::Vertical => {
                let (sz, bl) = bordered_content_height_and_baseline(&c.widget, constraint).map_err(box_class_error)?;
                let bl = match (bl.minimum, bl.natural) {
                    (NO_WIDGET_BASELINE, NO_WIDGET_BASELINE) => None,
                    (m, n) if m >= 0 && n >= 0 => Some(bl),
                    _ => return Err(box_err(ErrorKind::Unsupported, "widget box measure: unsupported baseline")),
                };
                (sz, bl)
            }
        };
        Ok(WidgetBoxChildMeasurement { size: RequestedSize::new(size.minimum as u32, size.natural as u32)?, baselines })
    }

    pub(crate) fn request_mode_widgets(&self) -> Result<WidgetRequestMode, ToolkitError> {
        Ok(self.widget_measure_context()?.request_mode())
    }

    pub fn measure_widgets(&self, axis: WidgetLayoutAxis, for_size: i32) -> Result<WidgetBoxAxisMeasurement, ToolkitError> {
        if for_size < -1 { return Err(overflow_err()); }
        let ctx = self.widget_measure_context()?;
        ctx.measure_axis(axis, u32::try_from(for_size).ok(), 0, &mut |q| Self::measure_widget_child(&ctx, q))
    }

    pub fn allocate_widgets(&self, bounds: GdkRectangle, baseline: i32) -> Result<(), ToolkitError> {
        if bounds.width < 0 || bounds.height < 0 || baseline < NO_WIDGET_BASELINE { return Err(overflow_err()); }
        let rect = PixelRect::new(i64::from(bounds.x), i64::from(bounds.y), bounds.width as u32, bounds.height as u32).map_err(|_| overflow_err())?;
        let ctx = self.widget_measure_context()?;
        let alloc = ctx.allocate(rect, 0, (baseline >= 0).then_some(baseline), &mut |q| Self::measure_widget_child(&ctx, q))?;
        let rev = self.current_revision();
        let snap = ctx.snapshot();
        let mut delivery = Vec::with_capacity(alloc.children.len());
        for ca in &alloc.children {
            let c = snap.children.iter().find(|c| c.id == ca.id).ok_or_else(missing_child)?;
            let rank = if Some(c.id) == snap.center { 2 } else { usize::from(c.packing.pack == WidgetBoxPack::End) };
            delivery.push((rank, c, ca));
        }
        delivery.sort_by_key(|(r, _, _)| *r);
        for (_, c, ca) in delivery {
            if self.current_revision() != rev && Self::child_index(&self.inner.state.borrow(), c.id).is_err() { continue; }
            let ct = ca.content;
            let r = GdkRectangle {
                x: i32::try_from(ct.x()).map_err(|_| overflow_err())?,
                y: i32::try_from(ct.y()).map_err(|_| overflow_err())?,
                width: ct.width() as i32,
                height: ct.height() as i32,
            };
            c.widget.size_allocate_with_baseline(r, ca.baseline.unwrap_or(NO_WIDGET_BASELINE)).map_err(box_class_error)?;
        }
        Ok(())
    }

    pub fn set_center_widget(&self, object: Option<&OwnedWidget>) -> Result<Option<WidgetBoxChildId>, ToolkitError> {
        if let Some(id) = self.center_child_id() { self.remove(id)?; }
        let Some(object) = object else { return Ok(None) };
        let id = self.pack_now(object.clone(), WidgetBoxPacking::default(), false)?;
        let mut st = self.inner.state.borrow_mut();
        Self::child_index(&st, id)?;
        st.snapshot.center = Some(id);
        st.snapshot.allocation = None;
        st.snapshot.revision += 1;
        Ok(Some(id))
    }

    fn live(&self) -> Result<(), ToolkitError> {
        if self.inner.widget.is_destroyed() { Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed")) } else { Ok(()) }
    }
    fn child_index(st: &State, id: WidgetBoxChildId) -> Result<usize, ToolkitError> {
        if id.owner != st.owner { return Err(box_err(ErrorKind::ForeignChild, "widget box: foreign child")); }
        st.snapshot.children.iter().position(|c| c.id == id).ok_or_else(missing_child)
    }
    pub(crate) fn child_id_of(&self, w: &WidgetState) -> Option<WidgetBoxChildId> {
        self.inner.state.borrow().snapshot.children.iter().find(|c| c.widget.shares_state_with(w)).map(|c| c.id)
    }

    fn update_css_order(st: &mut State, before: &WidgetBoxSnapshot, after: &WidgetBoxSnapshot, kind: WidgetBoxChangeKind) {
        let reposition = match kind {
            WidgetBoxChangeKind::Added(id) | WidgetBoxChangeKind::Reordered(id) => Some(id),
            WidgetBoxChangeKind::Packing(id) => before.children.iter().find(|c| c.id == id)
                .zip(after.children.iter().find(|c| c.id == id))
                .filter(|(a, b)| a.packing.pack != b.packing.pack)
                .map(|_| id),
            WidgetBoxChangeKind::Removed(id) => { st.css_order.retain(|c| *c != id); None }
            WidgetBoxChangeKind::Destroyed => { st.css_order.clear(); None }
            _ => None,
        };
        let Some(id) = reposition else { return };
        let Some(idx) = after.children.iter().position(|c| c.id == id) else { return };
        let pack = after.children[idx].packing.pack;
        let prev = after.children[..idx].iter().rev().find(|c| c.packing.pack == pack).map(|c| c.id);
        st.css_order.retain(|c| *c != id);
        let rev = (pack == WidgetBoxPack::End) ^ (after.orientation == BoxOrientation::Horizontal && st.css_direction == WidgetLayoutDirection::RightToLeft);
        let ins = match (rev, prev.and_then(|p| st.css_order.iter().position(|c| *c == p))) {
            (true, Some(i)) => i,
            (false, Some(i)) => i + 1,
            (true, None) => st.css_order.len(),
            (false, None) => 0,
        };
        st.css_order.insert(ins, id);
    }

    fn commit_locked(st: &mut State, kind: WidgetBoxChangeKind, edit: impl FnOnce(&mut WidgetBoxSnapshot)) -> Option<WidgetBoxChange> {
        let before = st.snapshot.clone();
        let mut after = before.clone();
        capture_properties(&mut after);
        edit(&mut after);
        let same = same_layout(&before, &after);
        if !same && kind != WidgetBoxChangeKind::Allocated { after.allocation = None; }
        let forced = matches!(kind, WidgetBoxChangeKind::Invalidated | WidgetBoxChangeKind::Destroyed | WidgetBoxChangeKind::PropertyNotified(_));
        Self::update_css_order(st, &before, &after, kind);
        if !forced && same && before.allocation == after.allocation { return None; }
        after.revision = before.revision + 1;
        st.snapshot = after.clone();
        Some(WidgetBoxChange { kind, before, after })
    }

    fn deliver(&self, change: Option<WidgetBoxChange>, resize: bool) -> Result<(), ToolkitError> {
        if let Some(c) = &change {
            for &p in WidgetBoxProperty::ALL {
                if p.value_in(&c.before) != p.value_in(&c.after) || c.kind == WidgetBoxChangeKind::PropertyNotified(p) {
                    self.widget().notify_property(p.name());
                }
            }
        }
        let resized = if resize { self.widget().queue_resize() } else { Ok(()) };
        if let Some(c) = &change { self.inner.changed.emit(c); }
        resized
    }

    fn commit(&self, kind: WidgetBoxChangeKind, edit: impl FnOnce(&mut WidgetBoxSnapshot) -> bool) -> Result<(), ToolkitError> {
        self.live()?;
        let mut resize = false;
        let change = Self::commit_locked(&mut self.inner.state.borrow_mut(), kind, |s| resize = edit(s));
        self.deliver(change, resize)
    }

    fn finish_child_change(&self, change: Option<WidgetBoxChange>, w: &WidgetState, notices: &[&'static str], freeze: Option<ChildNotifyFreeze>, resize: bool) -> Result<(), ToolkitError> {
        if self.inner.child_properties {
            for n in notices { w.child_notify(n)?; }
        }
        if resize && w.is_visible() && self.widget().is_visible() { w.queue_resize()?; }
        drop(freeze);
        if let Some(c) = &change { self.inner.changed.emit(c); }
        Ok(())
    }

    pub fn add(&self, object: OwnedWidget) -> Result<WidgetBoxChildId, ToolkitError> {
        let p = WidgetBoxPacking { expand: self.inner.default_expand.get(), ..WidgetBoxPacking::default() };
        self.pack_now(object, p, false)
    }
    pub fn pack_start(&self, object: OwnedWidget, expand: bool, fill: bool, padding: u16) -> Result<WidgetBoxChildId, ToolkitError> {
        self.pack_now(object, WidgetBoxPacking { expand, fill, padding, pack: WidgetBoxPack::Start }, padding != 0)
    }
    pub fn pack_end(&self, object: OwnedWidget, expand: bool, fill: bool, padding: u16) -> Result<WidgetBoxChildId, ToolkitError> {
        self.pack_now(object, WidgetBoxPacking { expand, fill, padding, pack: WidgetBoxPack::End }, padding != 0)
    }

    fn pack_now(&self, object: OwnedWidget, packing: WidgetBoxPacking, pad_notify: bool) -> Result<WidgetBoxChildId, ToolkitError> {
        self.live()?;
        let w = object.widget_state();
        let tr = w.prepare_parent_transition(Some(&self.widget()))?;
        let freeze = ChildNotifyFreeze::new(&w);
        let (id, change) = {
            let mut st = self.inner.state.borrow_mut();
            st.next_child += 1;
            let id = WidgetBoxChildId { owner: st.owner, sequence: st.next_child };
            w.claim_container_parent(st.owner, &self.inner.widget)?;
            let weak = self.downgrade();
            let handler = match w.connect_changed(move |c| {
                let Some(b) = weak.upgrade() else { return };
                match c {
                    WidgetChange::Destroyed => { let _ = b.remove(id); }
                    WidgetChange::Visible(_) | WidgetChange::ChildVisible(_) | WidgetChange::Layout(_) => { let _ = b.child_properties_changed(id); }
                    _ => {}
                }
            }) {
                Ok(h) => h,
                Err(e) => { w.release_container_parent(st.owner); return Err(e); }
            };
            st.handlers.insert(id, handler);
            let rec = WidgetBoxChildSnapshot {
                id, object, widget: w.clone(), packing,
                visible: w.is_visible(), child_visible: w.is_child_visible(), layout: w.layout_properties(),
            };
            (id, Self::commit_locked(&mut st, WidgetBoxChangeKind::Added(id), |a| a.children.push(rec)))
        };
        let published = tr.publish();
        let native = if matches!(published, Ok(true)) { w.finish_parent_native() } else { Ok(()) };
        let notices: Vec<_> = [
            (packing.expand, "expand"), (!packing.fill, "fill"), (pad_notify, "padding"),
            (packing.pack != WidgetBoxPack::Start, "pack-type"), (true, "position"),
        ].into_iter().filter_map(|(n, name)| n.then_some(name)).collect();
        self.finish_child_change(change, &w, &notices, Some(freeze), false)?;
        published?;
        native?;
        Ok(id)
    }

    pub fn remove(&self, id: WidgetBoxChildId) -> Result<(), ToolkitError> {
        let w = {
            let st = self.inner.state.borrow();
            st.snapshot.children[Self::child_index(&st, id)?].widget.clone()
        };
        let tr = (!w.is_destroyed()).then(|| w.prepare_parent_transition(None)).transpose()?;
        let (change, handler) = {
            let mut st = self.inner.state.borrow_mut();
            let idx = Self::child_index(&st, id)?;
            w.release_container_parent(st.owner);
            let h = st.handlers.remove(&id);
            let c = Self::commit_locked(&mut st, WidgetBoxChangeKind::Removed(id), |a| {
                a.children.remove(idx);
                if a.center == Some(id) { a.center = None; }
            });
            (c, h)
        };
        let resize = w.is_visible();
        if let Some(h) = handler { w.disconnect_changed(h); }
        let published = tr.map(crate::widget::WidgetParentTransition::publish);
        self.deliver(change, resize)?;
        if let Some(p) = published { p?; }
        Ok(())
    }

    fn child_properties_changed(&self, id: WidgetBoxChildId) -> Result<(), ToolkitError> {
        Self::child_index(&self.inner.state.borrow(), id)?;
        self.commit(WidgetBoxChangeKind::ChildProperties(id), |s| { s.allocation = None; false })
    }

    pub fn query_child_packing(&self, id: WidgetBoxChildId) -> Result<WidgetBoxPacking, ToolkitError> {
        let st = self.inner.state.borrow();
        Ok(st.snapshot.children[Self::child_index(&st, id)?].packing)
    }

    pub fn set_child_packing(&self, id: WidgetBoxChildId, packing: WidgetBoxPacking) -> Result<(), ToolkitError> {
        let (w, change, notices) = {
            let mut st = self.inner.state.borrow_mut();
            let idx = Self::child_index(&st, id)?;
            let old = st.snapshot.children[idx].packing;
            let w = st.snapshot.children[idx].widget.clone();
            let notices: Vec<_> = [
                (old.expand != packing.expand, "expand"), (old.fill != packing.fill, "fill"),
                (old.padding != packing.padding, "padding"), (old.pack != packing.pack, "pack-type"),
            ].into_iter().filter_map(|(ch, n)| ch.then_some(n)).collect();
            let c = Self::commit_locked(&mut st, WidgetBoxChangeKind::Packing(id), |a| a.children[idx].packing = packing);
            (w, c, notices)
        };
        let freeze = ChildNotifyFreeze::new(&w);
        self.finish_child_change(change, &w, &notices, Some(freeze), true)
    }

    pub fn reorder_child(&self, id: WidgetBoxChildId, position: i32) -> Result<(), ToolkitError> {
        let (w, change) = {
            let mut st = self.inner.state.borrow_mut();
            let old = Self::child_index(&st, id)?;
            if position == old as i32 { return Ok(()); }
            let w = st.snapshot.children[old].widget.clone();
            let c = Self::commit_locked(&mut st, WidgetBoxChangeKind::Reordered(id), |a| {
                let last = a.children.len() - 1;
                let target = usize::try_from(position).ok().filter(|p| *p <= last).unwrap_or(last);
                let child = a.children.remove(old);
                a.children.insert(target, child);
            });
            (w, c)
        };
        self.finish_child_change(change, &w, &["position"], None, true)
    }

    pub fn set_orientation(&self, orientation: BoxOrientation) -> Result<(), ToolkitError> {
        self.commit(WidgetBoxChangeKind::Policy, |s| replace_changed(&mut s.orientation, orientation))?;
        if self.orientation() == orientation && !self.retain_orientation_style() {
            return Err(box_err(ErrorKind::Style, "widget box: style"));
        }
        Ok(())
    }
    pub fn set_spacing(&self, spacing: i16) { self.set_spacing_raw(i32::from(spacing)); }
    pub(crate) fn set_spacing_raw(&self, spacing: i32) {
        let clamped = spacing.clamp(0, i32::from(i16::MAX)) as i16;
        if self.spacing() == clamped { return; }
        let _ = self.commit(WidgetBoxChangeKind::PropertyNotified(WidgetBoxProperty::Spacing), |s| {
            s.spacing = clamped; s.allocation = None; true
        });
    }
    pub fn set_homogeneous(&self, v: bool) -> Result<(), ToolkitError> { self.commit(WidgetBoxChangeKind::Policy, |s| replace_changed(&mut s.homogeneous, v)) }
    pub fn set_baseline_position(&self, p: WidgetBoxBaselinePosition) -> Result<(), ToolkitError> { self.commit(WidgetBoxChangeKind::Policy, |s| replace_changed(&mut s.baseline_position, p)) }
    pub fn set_direction(&self, d: WidgetLayoutDirection) -> Result<(), ToolkitError> { self.commit(WidgetBoxChangeKind::Policy, |s| replace_changed(&mut s.direction, d)) }
    pub fn invalidate_layout(&self) -> Result<(), ToolkitError> { self.commit(WidgetBoxChangeKind::Invalidated, |s| { s.allocation = None; true }) }

    pub fn capture_layout(&self) -> Result<WidgetBoxLayoutCapture, ToolkitError> {
        self.live()?;
        Ok(WidgetBoxLayoutCapture { owner: self.downgrade(), snapshot: self.snapshot() })
    }

    crate::signal_methods! {
        pub connect connect_changed(&WidgetBoxChange) => [inner.changed];
        pub disconnect disconnect_changed => [inner.changed];
    }

    fn destroy_children(&self) {
        let (change, handlers) = {
            let mut st = self.inner.state.borrow_mut();
            for c in &st.snapshot.children { c.widget.release_container_parent(st.owner); }
            let handlers = std::mem::take(&mut st.handlers);
            let c = Self::commit_locked(&mut st, WidgetBoxChangeKind::Destroyed, |a| { a.children.clear(); a.center = None; a.allocation = None; });
            (c, handlers)
        };
        if let Some(c) = &change {
            for ch in &c.before.children {
                if let Some(&h) = handlers.get(&ch.id) { ch.widget.disconnect_changed(h); }
                ch.widget.destroy();
            }
        }
        let _ = self.deliver(change, false);
    }
}

pub struct WidgetBoxLayoutCapture {
    owner: WeakWidgetBox,
    snapshot: WidgetBoxSnapshot,
}

impl WidgetBoxLayoutCapture {
    pub fn snapshot(&self) -> &WidgetBoxSnapshot { &self.snapshot }
    fn owner(&self) -> Result<WidgetBox, ToolkitError> {
        self.owner.upgrade()
            .filter(|o| !o.widget().is_destroyed() && o.current_revision() == self.snapshot.revision)
            .ok_or_else(|| box_err(ErrorKind::InvalidArgument, "widget box: obsolete snapshot"))
    }
    pub fn check_current(&self) -> Result<(), ToolkitError> { self.owner().map(|_| ()) }
    pub(crate) fn set_native_direction(&mut self, direction: WidgetLayoutDirection) { self.snapshot.direction = direction; }
    pub(crate) fn main_plan(&self, reqs: &[WidgetBoxChildRequest], extent: u32, pad: u32) -> Result<WidgetBoxMainPlan, ToolkitError> {
        plan_main_axis(&self.snapshot, &requests_by_id(&self.snapshot, reqs)?, extent, pad)
    }
    pub(crate) fn allocation_plan(&self, reqs: &[WidgetBoxChildRequest], extent: u32, pad: u32) -> Result<WidgetBoxMainPlan, ToolkitError> {
        plan_allocation_axis(&self.snapshot, &requests_by_id(&self.snapshot, reqs)?, extent, pad)
    }
    pub(crate) fn measure_ordinary(&self, reqs: &[WidgetBoxChildRequest], pad: u32) -> Result<WidgetBoxMeasurement, ToolkitError> {
        let mut s = self.snapshot.clone();
        s.center = None;
        measure_box(&s, reqs, pad)
    }
    pub fn measure(&self, reqs: &[WidgetBoxChildRequest], pad: u32) -> Result<WidgetBoxMeasurement, ToolkitError> {
        self.check_current()?;
        measure_box(&self.snapshot, reqs, pad)
    }
    pub fn allocate(&self, reqs: &[WidgetBoxChildRequest], rect: PixelRect, pad: u32, baseline: Option<i32>) -> Result<WidgetBoxAllocation, ToolkitError> {
        let owner = self.owner()?;
        let alloc = allocate_box(&self.snapshot, reqs, rect, pad, baseline)?;
        let committed = alloc.clone();
        owner.commit(WidgetBoxChangeKind::Allocated, |s| { s.allocation = Some(committed); false })?;
        Ok(alloc)
    }
}

pub(crate) struct WidgetBoxMainSlot {
    pub(crate) id: WidgetBoxChildId,
    pub(crate) slot_extent: i64,
    pub(crate) content_extent: u32,
}

pub(crate) struct WidgetBoxMainPlan {
    pub(crate) slots: Vec<WidgetBoxMainSlot>,
    pub(crate) unused_main: u32,
}

fn main_req(o: BoxOrientation, r: &WidgetBoxChildRequest) -> RequestedSize {
    match o { BoxOrientation::Horizontal => r.horizontal, BoxOrientation::Vertical => r.vertical }
}
fn unsigned_spacing(s: &WidgetBoxSnapshot) -> Result<u32, ToolkitError> {
    u32::try_from(s.spacing).map_err(|_| box_err(ErrorKind::Unsupported, "widget box: negative spacing unsupported"))
}
fn visible_center(s: &WidgetBoxSnapshot) -> Option<&WidgetBoxChildSnapshot> {
    s.children.iter().find(|c| Some(c.id) == s.center && c.visible)
}
fn signed_gint(v: i64) -> Result<i64, ToolkitError> { i32::try_from(v).map_err(|_| overflow_err())?; Ok(v) }
fn checked_size(v: u64) -> Result<u32, ToolkitError> { if v > u64::from(MAX_PIXEL_COUNT) { Err(overflow_err()) } else { Ok(v as u32) } }

fn plan_main_axis(s: &WidgetBoxSnapshot, reqs: &BTreeMap<WidgetBoxChildId, WidgetBoxChildRequest>, extent: u32, pad: u32) -> Result<WidgetBoxMainPlan, ToolkitError> {
    if extent > MAX_PIXEL_COUNT || pad > MAX_PIXEL_COUNT { return Err(overflow_err()); }
    checked_size(u64::from(pad) * u64::from(BOX_PADDING_EDGES))?;
    let spacing = unsigned_spacing(s)?;
    let visible: Vec<_> = s.children.iter().filter(|c| c.visible).map(|c| Ok((c, reqs.get(&c.id).ok_or_else(missing_req)?))).collect::<Result<_, ToolkitError>>()?;
    let count = visible.len();
    let (mut sizes, mut min, mut expands) = (Vec::with_capacity(count), 0u64, 0usize);
    for (c, r) in &visible {
        let sz = main_req(s.orientation, r);
        min = min.checked_add(u64::from(sz.minimum()) + u64::from(c.packing.padding) * u64::from(BOX_PADDING_EDGES)).ok_or_else(overflow_err)?;
        sizes.push(sz);
        expands += usize::from(c.packing.expand || r.computed_expand);
    }
    checked_size(min)?;
    let avail = i64::from(extent) - i64::from(pad) * i64::from(BOX_PADDING_EDGES) - i64::from(spacing) * count.saturating_sub(1) as i64;
    signed_gint(avail)?;
    // A native resize can offer less than the requested minimum. Fit the
    // available space up to each minimum before distributing natural sizes.
    let mut extra = signed_gint(avail - min as i64)?;
    if extra < 0 && !s.homogeneous {
        for size in &mut sizes {
            let floor = size.minimum().min(MIN_CONTENT_EXTENT);
            extra += i64::from(size.minimum() - floor);
            *size = RequestedSize::new(floor, size.minimum())?;
        }
    }
    let rem_space = if s.homogeneous || count == 0 { 0 } else { distribute_natural_allocation(extra.max(0) as u32, &mut sizes)? };
    let (share, mut rem) = if s.homogeneous && count > 0 { (avail / count as i64, avail % count as i64) }
        else if expands > 0 { (i64::from(rem_space) / expands as i64, i64::from(rem_space) % expands as i64) }
        else { (0, 0) };
    let mut slots: Vec<Option<WidgetBoxMainSlot>> = (0..count).map(|_| None).collect();
    for pack in [WidgetBoxPack::Start, WidgetBoxPack::End] {
        for (i, (c, r)) in visible.iter().enumerate() {
            if c.packing.pack != pack { continue; }
            let exp = c.packing.expand || r.computed_expand;
            let p = i64::from(c.packing.padding) * i64::from(BOX_PADDING_EDGES);
            let mut slot = if s.homogeneous { share } else { i64::from(sizes[i].minimum()) + p + if exp { share } else { 0 } };
            if (s.homogeneous || exp) && rem > 0 { slot += 1; rem -= 1; }
            signed_gint(slot)?;
            signed_gint(slot - p)?;
            let content = if c.packing.fill { (slot - p).max(i64::from(MIN_CONTENT_EXTENT)) } else { i64::from(sizes[i].minimum()) };
            slots[i] = Some(WidgetBoxMainSlot { id: c.id, slot_extent: slot, content_extent: checked_size(content as u64)? });
        }
    }
    let unused_main = if count == 0 { checked_size(avail.max(0) as u64)? } else if s.homogeneous || expands > 0 { 0 } else { rem_space };
    Ok(WidgetBoxMainPlan { slots: slots.into_iter().flatten().collect(), unused_main })
}

fn plan_allocation_axis(s: &WidgetBoxSnapshot, reqs: &BTreeMap<WidgetBoxChildId, WidgetBoxChildRequest>, extent: u32, pad: u32) -> Result<WidgetBoxMainPlan, ToolkitError> {
    let Some(center) = visible_center(s) else { return plan_main_axis(s, reqs, extent, pad) };
    if extent > MAX_PIXEL_COUNT || pad > MAX_PIXEL_COUNT { return Err(overflow_err()); }
    let spacing = i64::from(unsigned_spacing(s)?);
    let main = signed_gint(i64::from(extent) - i64::from(pad) * i64::from(BOX_PADDING_EDGES))?;
    let csz = main_req(s.orientation, reqs.get(&center.id).ok_or_else(missing_req)?);
    let (mut sizes, mut sides) = ([Vec::new(), Vec::new()], [Vec::new(), Vec::new()]);
    let (mut min, mut nat, mut expands) = ([0i64; 2], [0i64; 2], [0usize; 2]);
    for (side, pack) in [WidgetBoxPack::Start, WidgetBoxPack::End].into_iter().enumerate() {
        for c in s.children.iter().filter(|c| c.visible && c.id != center.id && c.packing.pack == pack) {
            let r = reqs.get(&c.id).ok_or_else(missing_req)?;
            sizes[side].push(main_req(s.orientation, r));
            sides[side].push((c, r));
        }
        min[side] = signed_gint(sides[side].len() as i64 * spacing)?;
        nat[side] = min[side];
        for (i, (c, r)) in sides[side].iter().enumerate() {
            let p = i64::from(c.packing.padding) * i64::from(BOX_PADDING_EDGES);
            min[side] = signed_gint(min[side] + i64::from(sizes[side][i].minimum()) + p)?;
            nat[side] = signed_gint(nat[side] + i64::from(sizes[side][i].natural()) + p)?;
            expands[side] += usize::from(c.packing.expand || r.computed_expand);
        }
    }
    let centered = signed_gint(if center.packing.expand {
        signed_gint(main - signed_gint(2 * nat[0].max(nat[1]))?)?.max(i64::from(csz.minimum()))
    } else {
        i64::from(csz.natural()).min(signed_gint(main - min[0] - min[1])?).max(i64::from(csz.minimum()))
    })?;
    let (mut share, mut rem) = ([0i64; 2], [0i64; 2]);
    if s.homogeneous {
        for side in 0..2 {
            let cnt = sides[side].len() as i64;
            share[side] = if cnt == 0 { 0 } else { signed_gint((main - centered) / 2 - cnt * spacing)? / cnt };
        }
        share[0] = share[0].min(share[1]);
        share[1] = share[0];
    } else {
        for side in 0..2 {
            let av = signed_gint((main - centered) / 2 - min[side])?.min(signed_gint(main - centered - min[0] - min[1])?);
            let left = distribute_natural_allocation(checked_size(av.max(0) as u64)?, &mut sizes[side])?;
            if expands[side] > 0 { share[side] = i64::from(left) / expands[side] as i64; rem[side] = i64::from(left) % expands[side] as i64; }
        }
    }
    let mut slots = Vec::with_capacity(sides[0].len() + sides[1].len() + 1);
    let mut used = centered;
    for side in 0..2 {
        for (i, (c, r)) in sides[side].iter().enumerate() {
            let exp = c.packing.expand || r.computed_expand;
            let p = i64::from(c.packing.padding) * i64::from(BOX_PADDING_EDGES);
            let mut slot = if s.homogeneous { share[side] } else { i64::from(sizes[side][i].minimum()) + p + if exp { share[side] } else { 0 } };
            if !s.homogeneous && exp && rem[side] > 0 { slot += 1; rem[side] -= 1; }
            slot = signed_gint(slot)?;
            let content = if c.packing.fill { signed_gint(slot - p)?.max(i64::from(MIN_CONTENT_EXTENT)) } else { i64::from(sizes[side][i].minimum()) };
            slots.push(WidgetBoxMainSlot { id: c.id, slot_extent: slot, content_extent: checked_size(content as u64)? });
            used = signed_gint(used + slot + spacing)?;
        }
    }
    slots.push(WidgetBoxMainSlot { id: center.id, slot_extent: centered, content_extent: checked_size(centered as u64)? });
    Ok(WidgetBoxMainPlan { slots, unused_main: checked_size((main - used).max(0) as u64)? })
}

fn requests_by_id(s: &WidgetBoxSnapshot, reqs: &[WidgetBoxChildRequest]) -> Result<BTreeMap<WidgetBoxChildId, WidgetBoxChildRequest>, ToolkitError> {
    let mut idx = BTreeMap::new();
    for r in reqs {
        let c = s.children.iter().find(|c| c.id == r.id).ok_or_else(missing_child)?;
        let bad_bl = r.baselines.is_some_and(|b| b.minimum < 0 || b.natural < 0 || b.minimum as u32 > r.vertical.minimum() || b.natural as u32 > r.vertical.natural());
        if c.visible && bad_bl { return Err(box_err(ErrorKind::InvalidArgument, "widget box: invalid baseline")); }
        if idx.insert(r.id, *r).is_some() { return Err(box_err(ErrorKind::AlreadyAttached, "widget box: duplicate request")); }
    }
    if s.children.iter().any(|c| c.visible && !idx.contains_key(&c.id)) { return Err(missing_req()); }
    Ok(idx)
}

fn baseline_at(pos: WidgetBoxBaselinePosition, above: i64, below: i64, height: i64) -> Result<i32, ToolkitError> {
    let b = match pos {
        WidgetBoxBaselinePosition::Top => above,
        WidgetBoxBaselinePosition::Center => above + (height - above - below) / i64::from(BOX_PADDING_EDGES),
        WidgetBoxBaselinePosition::Bottom => height - below,
    };
    i32::try_from(b).map_err(|_| overflow_err())
}

fn baseline_extents(s: &WidgetBoxSnapshot, reqs: &BTreeMap<WidgetBoxChildId, WidgetBoxChildRequest>, alloc: bool) -> Option<[i64; 4]> {
    if s.orientation != BoxOrientation::Horizontal { return None; }
    let mut ext: Option<[i64; 4]> = None;
    for c in s.children.iter().filter(|c| c.visible && (!alloc || (Some(c.id) != s.center && c.layout.vertical_alignment_with_baseline() == WidgetAlignment::Baseline))) {
        let Some(r) = reqs.get(&c.id) else { continue };
        let Some(b) = r.baselines else { continue };
        let [ma, mb, na, nb] = ext.get_or_insert([0; 4]);
        *ma = (*ma).max(i64::from(b.minimum));
        *na = (*na).max(i64::from(b.natural));
        *mb = (*mb).max(i64::from(r.vertical.minimum()) - i64::from(b.minimum));
        *nb = (*nb).max(i64::from(r.vertical.natural()) - i64::from(b.natural));
    }
    ext
}

fn measure_box(s: &WidgetBoxSnapshot, reqs: &[WidgetBoxChildRequest], pad: u32) -> Result<WidgetBoxMeasurement, ToolkitError> {
    let idx = requests_by_id(s, reqs)?;
    let edges = u64::from(pad) * u64::from(BOX_PADDING_EDGES);
    let center = visible_center(s).filter(|_| s.homogeneous);
    let mut size = if center.is_some() {
        let mut cross = [0u32; 2];
        for c in s.children.iter().filter(|c| c.visible) {
            let r = idx.get(&c.id).ok_or_else(missing_req)?;
            let sz = match s.orientation { BoxOrientation::Horizontal => r.vertical, BoxOrientation::Vertical => r.horizontal };
            cross[0] = cross[0].max(sz.minimum());
            cross[1] = cross[1].max(sz.natural());
        }
        let cross = RequestedSize::new(checked_size(u64::from(cross[0]) + edges)?, checked_size(u64::from(cross[1]) + edges)?)?;
        let zero = RequestedSize::new(0, 0)?;
        match s.orientation {
            BoxOrientation::Horizontal => BoxMeasurement { horizontal: zero, vertical: cross },
            BoxOrientation::Vertical => BoxMeasurement { horizontal: cross, vertical: zero },
        }
    } else {
        let zero = RequestedSize::new(0, 0)?;
        let children: Vec<_> = s.children.iter().map(|c| {
            let (h, v) = idx.get(&c.id).map_or((zero, zero), |r| (r.horizontal, r.vertical));
            BoxChild::new(h, v, u32::from(c.packing.padding), c.visible, false, true)
        }).collect::<Result<_, _>>()?;
        BoxLayout::new(s.orientation, unsigned_spacing(s)?, pad, s.homogeneous)?.measure(&children)?
    };
    if let Some(center) = center {
        let csz = main_req(s.orientation, idx.get(&center.id).ok_or_else(missing_req)?);
        let ce = u64::from(center.packing.padding) * u64::from(BOX_PADDING_EDGES);
        let (cmin, cnat) = (u64::from(csz.minimum()) + ce, u64::from(csz.natural()) + ce);
        let (mut largest, mut count) = ([0u64; 2], 0u64);
        for c in s.children.iter().filter(|c| c.visible && c.id != center.id) {
            let sz = main_req(s.orientation, idx.get(&c.id).ok_or_else(missing_req)?);
            let p = u64::from(c.packing.padding) * u64::from(BOX_PADDING_EDGES);
            largest[0] = largest[0].max(u64::from(sz.minimum()) + p);
            largest[1] = largest[1].max(u64::from(sz.natural()) + p);
            count += 1;
        }
        let inset = edges + count * u64::from(unsigned_spacing(s)?);
        let agg = if cmin > 0 {
            RequestedSize::new(checked_size(largest[0] * count + cmin + inset)?, checked_size(largest[1] * count + cnat + inset)?)?
        } else {
            RequestedSize::new(checked_size(largest[0] * (count + 1) + inset)?, checked_size(largest[1] * (count + 1) + inset)?)?
        };
        match s.orientation { BoxOrientation::Horizontal => size.horizontal = agg, BoxOrientation::Vertical => size.vertical = agg }
    }
    let (mut min, mut nat, mut baselines) = (size.vertical.minimum(), size.vertical.natural(), None);
    if let Some([a, b, na, nb]) = baseline_extents(s, &idx, false) {
        min = min.max(checked_size((a + b) as u64 + edges)?);
        nat = nat.max(checked_size((na + nb) as u64 + edges)?);
        let off = |bl: i32| bl.checked_add(pad as i32).ok_or_else(overflow_err);
        baselines = Some(WidgetBaselines {
            minimum: off(baseline_at(s.baseline_position, a, b, i64::from(min) - edges as i64)?)?,
            natural: off(baseline_at(s.baseline_position, na, nb, i64::from(nat) - edges as i64)?)?,
        });
    }
    Ok(WidgetBoxMeasurement { horizontal: size.horizontal, vertical_minimum: min, vertical_natural: nat, baselines })
}

fn axis_rect(parent: PixelRect, o: BoxOrientation, main: u32, msz: u32, cross: u32, csz: u32) -> Result<PixelRect, ToolkitError> {
    let (x, y, w, h) = match o { BoxOrientation::Horizontal => (main, cross, msz, csz), BoxOrientation::Vertical => (cross, main, csz, msz) };
    PixelRect::new(parent.x().checked_add(i64::from(x)).ok_or_else(overflow_err)?, parent.y().checked_add(i64::from(y)).ok_or_else(overflow_err)?, w, h)
}
fn mirror_rect(r: PixelRect, parent: PixelRect) -> Result<PixelRect, ToolkitError> {
    let off = r.x().checked_sub(parent.x()).ok_or_else(overflow_err)?;
    let x = parent.right().checked_sub(off).and_then(|v| v.checked_sub(i64::from(r.width()))).ok_or_else(overflow_err)?;
    PixelRect::new(x, r.y(), r.width(), r.height())
}
fn contained_in(c: PixelRect, p: PixelRect) -> bool {
    c.x() >= p.x() && c.y() >= p.y() && c.right() <= p.right() && c.bottom() <= p.bottom()
}

fn allocate_box(s: &WidgetBoxSnapshot, reqs: &[WidgetBoxChildRequest], rect: PixelRect, pad: u32, parent_bl: Option<i32>) -> Result<WidgetBoxAllocation, ToolkitError> {
    if parent_bl.is_some_and(|b| b < 0) { return Err(box_err(ErrorKind::InvalidArgument, "widget box: invalid baseline")); }
    let idx = requests_by_id(s, reqs)?;
    let padding = pad.checked_mul(BOX_PADDING_EDGES).ok_or_else(overflow_err)?;
    let (main, cross) = match s.orientation { BoxOrientation::Horizontal => (rect.width(), rect.height()), BoxOrientation::Vertical => (rect.height(), rect.width()) };
    let imain = main.checked_sub(padding).ok_or_else(overflow_err)?;
    let icross = cross.checked_sub(padding).ok_or_else(overflow_err)?;
    let csz = icross.max(MIN_CONTENT_EXTENT);
    let spacing = unsigned_spacing(s)?;
    let plan = plan_allocation_axis(s, &idx, main, pad)?;
    let inset_bl = parent_bl.map(|b| b.checked_sub(pad as i32).ok_or_else(overflow_err)).transpose()?;
    let baseline = match baseline_extents(s, &idx, true) {
        Some([a, b, _, _]) if inset_bl.is_none() => Some(baseline_at(s.baseline_position, a, b, i64::from(csz))?),
        _ => inset_bl,
    };
    let rtl = s.orientation == BoxOrientation::Horizontal && s.direction == WidgetLayoutDirection::RightToLeft;
    let slot_of = |id| plan.slots.iter().find(|sl| sl.id == id).ok_or_else(missing_req);
    let center = visible_center(s);
    let (mut side_pos, mut positioned) = ([pad, main - pad], BTreeMap::new());
    for pack in [WidgetBoxPack::Start, WidgetBoxPack::End] {
        let mut cur = if pack == WidgetBoxPack::Start { pad } else { main - pad };
        let mut group = s.children.iter().filter(|c| c.visible && c.packing.pack == pack && center.is_none_or(|ct| c.id != ct.id)).peekable();
        while let Some(c) = group.next() {
            let pl = slot_of(c.id)?;
            let ssz = u32::try_from(pl.slot_extent).map_err(|_| overflow_err())?;
            let cts = pl.content_extent;
            let floor_only = cts == MIN_CONTENT_EXTENT && ssz == 0;
            if cts > ssz && !floor_only { return Err(below_min()); }
            let off = if c.packing.fill { u32::from(c.packing.padding) } else {
                let sp = ssz - cts;
                if rtl && center.is_some() { sp - sp / BOX_PADDING_EDGES } else { sp / BOX_PADDING_EDGES }
            };
            let start = if pack == WidgetBoxPack::Start { cur } else { cur.checked_sub(ssz).ok_or_else(overflow_err)? };
            let cstart = start.checked_add(off).ok_or_else(overflow_err)?;
            let place = |o, e| {
                let r = axis_rect(rect, s.orientation, o, e, pad, csz)?;
                if rtl { mirror_rect(r, rect) } else { Ok(r) }
            };
            let (slot, content) = (place(start, ssz)?, place(cstart, cts)?);
            if !contained_in(slot, rect) || (!floor_only && !contained_in(content, rect)) { return Err(below_min()); }
            positioned.insert(c.id, WidgetBoxChildAllocation { id: c.id, slot, content, baseline });
            if center.is_some() || group.peek().is_some() {
                cur = if pack == WidgetBoxPack::Start {
                    start.checked_add(ssz).and_then(|e| e.checked_add(spacing)).ok_or_else(overflow_err)?
                } else {
                    start.checked_sub(spacing).ok_or_else(overflow_err)?
                };
            }
        }
        side_pos[usize::from(pack == WidgetBoxPack::End)] = cur;
    }
    if let Some(center) = center {
        let cts = slot_of(center.id)?.content_extent;
        let mut pos = pad.checked_add(imain.checked_sub(cts).ok_or_else(below_min)? / BOX_PADDING_EDGES).ok_or_else(overflow_err)?;
        let (lo, hi) = if rtl {
            (main.checked_sub(side_pos[1]).ok_or_else(overflow_err)?, main.checked_sub(side_pos[0]).ok_or_else(overflow_err)?)
        } else {
            (side_pos[0], side_pos[1])
        };
        if pos < lo { pos = lo; }
        else if pos.checked_add(cts).ok_or_else(overflow_err)? > hi { pos = hi.checked_sub(cts).ok_or_else(below_min)?; }
        let content = axis_rect(rect, s.orientation, pos, cts, pad, csz)?;
        if !contained_in(content, rect) { return Err(below_min()); }
        positioned.insert(center.id, WidgetBoxChildAllocation { id: center.id, slot: content, content, baseline });
    }
    Ok(WidgetBoxAllocation {
        parent: rect,
        children: s.children.iter().filter_map(|c| positioned.remove(&c.id)).collect(),
        unused_main: plan.unused_main,
        baseline,
    })
}
