//! Split-pane container (`GtkPaned`) with two slots, divider history, CSS separator node,
//! native handle/slot windows, drag/pan gestures, and keyboard focus cycling.

use crate::box_layout::BoxOrientation;
use crate::container::{
    bordered_content_axis, container_focus, destroy_widget_child_window, propagate_bin_draw,
    wait_window,
};
use crate::css::{CssComputedStyle, CssInsets, CssNode, CssSiblingPosition, CssState};
use crate::css_paint::{css_gadget_insets, paint_css_box};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::event_controller::PropagationPhase;
use crate::gdk_desktop::{GdkCursor, GdkCursorTheme};
use crate::gdk_device::GdkInputSource;
use crate::gdk_event::{GdkEvent, GdkEventMask, GdkEventPoint, GdkEventType};
use crate::gdk_window::GdkWindow;
use crate::geometry::{GdkRectangle, PixelRect};
use crate::gesture::{EventSequenceState, Gesture, GestureDrag, GesturePan};
use crate::identity::OwnerId;
use crate::keysym::keyval_from_name;
use crate::layout::RequestedSize;
use crate::paned_layout::{
    PANED_CHILD_SLOTS, PanedAllocation, PanedChildPolicy, PanedChildRequest, PanedLayout,
    PanedMeasurement, PanedPositionHistory,
};
use crate::paned_measure::{
    PanedChildMeasureSpec, PanedMeasureContext, PanedMeasureQuery, PanedMeasureTarget,
};
use crate::range::RangeAction;
use crate::signal::{HandlerId, Signal};
use crate::widget::{
    WeakWidgetState, WidgetChange, WidgetClass, WidgetDraw, WidgetDrawContext, WidgetError,
    WidgetEvent, WidgetFocusDirection, WidgetFocusRequest, WidgetNativeClassFuture,
    WidgetOrientationStyle, WidgetState, WidgetStateFlagsChange, WidgetTickId,
};
use crate::widget_layout::{
    UNSET_WIDGET_SIZE_REQUEST, WidgetAxisSize, WidgetLayoutAxis, WidgetLayoutDirection,
    WidgetRequestMode,
};
use crate::widget_object::{OwnedWidget, WidgetObject, collect_show_all_children};
use crate::widget_path::WidgetPathState;
use crate::x11::X11Request;
use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::{Rc, Weak};

const PANED_HANDLE_CSS_NAME: &str = "separator";
const SINGLE_STEP: i64 = 1;
const PAGE_STEP: i64 = 75;
const SHIFT_MASK: u32 = 1;
const LOCK_MASK: u32 = 1 << 1;
const CONTROL_MASK: u32 = 1 << 2;
const NATIVE_WINDOW_COUNT: usize = PANED_CHILD_SLOTS + 1;
const NATIVE_HANDLE: usize = 0;
const NATIVE_FIRST: usize = 1;
const TOUCH_EXTRA_AREA: i32 = 50;
const HANDLE_EXTRA_SIZE: i64 = 6;
const HANDLE_EVENTS: GdkEventMask = GdkEventMask::BUTTON_PRESS
    .union(GdkEventMask::BUTTON_RELEASE)
    .union(GdkEventMask::ENTER_NOTIFY)
    .union(GdkEventMask::LEAVE_NOTIFY)
    .union(GdkEventMask::POINTER_MOTION);

fn layout_err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Layout, kind, msg)
}
fn missing_child() -> ToolkitError { layout_err(ErrorKind::NotFound, "paned: missing child") }
fn overflow_err() -> ToolkitError { layout_err(ErrorKind::Overflow, "paned layout: arithmetic overflow") }
fn style_err() -> ToolkitError { layout_err(ErrorKind::Style, "paned: style") }
fn paint_err(e: impl fmt::Display) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Layout, ErrorKind::Render, format!("paned: paint: {:?}", e.to_string()))
}
fn box_axis(axis: WidgetLayoutAxis) -> BoxOrientation {
    match axis { WidgetLayoutAxis::Horizontal => BoxOrientation::Horizontal, WidgetLayoutAxis::Vertical => BoxOrientation::Vertical }
}
fn gdk_rect(x: i64, y: i64, r: PixelRect) -> Result<GdkRectangle, ToolkitError> {
    let n = |v: i64| i32::try_from(v).map_err(|_| overflow_err());
    Ok(GdkRectangle { x: n(x)?, y: n(y)?, width: n(i64::from(r.width()))?, height: n(i64::from(r.height()))? })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PanedSlot {
    First,
    Second,
}
impl PanedSlot {
    fn index(self) -> usize { self as usize }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PanedChildId {
    owner: OwnerId,
    sequence: u64,
}

#[derive(Clone)]
pub struct PanedChildSnapshot {
    pub id: PanedChildId,
    pub object: OwnedWidget,
    pub widget: WidgetState,
    pub policy: PanedChildPolicy,
}

#[derive(Clone)]
pub struct PanedSnapshot {
    pub orientation: WidgetLayoutAxis,
    pub children: [Option<PanedChildSnapshot>; PANED_CHILD_SLOTS],
    pub history: PanedPositionHistory,
    pub minimum_position: i32,
    pub maximum_position: i32,
    pub wide_handle: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PanedChangeKind {
    Attached(PanedSlot),
    Removed(PanedSlot),
    PackingChanged(PanedSlot),
    PositionChanged,
    OrientationChanged,
    WideHandleChanged,
    Allocated,
    Destroyed,
}

#[derive(Clone)]
pub struct PanedChange {
    pub kind: PanedChangeKind,
    pub before: PanedSnapshot,
    pub after: PanedSnapshot,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PanedMeasuredChild {
    pub id: PanedChildId,
    pub width: RequestedSize,
    pub height: RequestedSize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PanedProperty {
    MaximumPosition,
    MinimumPosition,
    Position,
    PositionSet,
    WideHandle,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PanedFocusAction {
    AcceptPosition,
    CancelPosition,
    CycleChildFocus { reversed: bool },
    CycleHandleFocus { reversed: bool },
    ToggleHandleFocus,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PanedCssNode {
    Handle,
    Child(PanedChildId),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PanedCssTarget {
    Handle,
    Child(PanedChildId),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct PanedCssObservation {
    pub target: PanedCssTarget,
    pub position: Option<CssSiblingPosition>,
    pub nodes: Vec<CssNode>,
}

#[derive(Default)]
struct FocusState {
    focus_child: Option<PanedChildId>,
    original_position: Option<i32>,
    saved_focus: Option<WeakWidgetState>,
    first: Option<WeakPaned>,
    last_child: [Option<WeakWidgetState>; PANED_CHILD_SLOTS],
}

#[derive(Default)]
struct PanedPointer {
    handle: Option<PixelRect>,
    drag_offset: i32,
    drag_root: Option<GdkEventPoint>,
    panning: bool,
    pending_drag: Option<(WidgetTickId, i32)>,
    prelit: bool,
    gestures: Vec<Gesture>,
}

struct PanedNative {
    windows: Vec<GdkWindow>,
}
impl Drop for PanedNative {
    fn drop(&mut self) {
        for w in &self.windows { let _ = w.destroy_queued(); }
    }
}

struct State {
    owner: OwnerId,
    next_child: u64,
    handle_node: CssNode,
    css_order: Vec<PanedCssNode>,
    snapshot: PanedSnapshot,
    child_handlers: [Option<HandlerId>; PANED_CHILD_SLOTS],
}

#[doc(hidden)]
pub struct Inner {
    widget: WidgetState,
    state: RefCell<State>,
    native: RefCell<Option<PanedNative>>,
    focus_state: RefCell<FocusState>,
    focus_cycle: Cell<bool>,
    focus_error: RefCell<Option<ToolkitError>>,
    class_error: RefCell<Option<ToolkitError>>,
    pointer: RefCell<PanedPointer>,
    changed: Signal<PanedChange>,
    destroy_handler: Cell<Option<HandlerId>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(h) = self.destroy_handler.take() { self.widget.disconnect_changed(h); }
        let st = self.state.get_mut();
        for (c, h) in st.snapshot.children.iter().zip(&mut st.child_handlers) {
            if let Some(c) = c {
                if let Some(h) = h.take() { c.widget.disconnect_changed(h); }
                c.widget.release_container_parent(st.owner);
            }
        }
    }
}

#[derive(Clone)]
pub struct Paned {
    inner: Rc<Inner>,
}

crate::impl_rc_handle!(Paned => Inner, inner);
pub type WeakPaned = crate::handle::WeakHandle<Paned>;

impl Default for Paned {
    fn default() -> Self { Self::new(WidgetLayoutAxis::Horizontal) }
}

impl Paned {
    pub fn new(orientation: WidgetLayoutAxis) -> Self { Self::construct(orientation, "GtkPaned") }
    pub fn horizontal() -> Self { Self::construct(WidgetLayoutAxis::Horizontal, "GtkHPaned") }
    pub fn vertical() -> Self { Self::construct(WidgetLayoutAxis::Vertical, "GtkVPaned") }

    fn construct(orientation: WidgetLayoutAxis, nominal: &'static str) -> Self {
        let paned = Self {
            inner: Rc::new_cyclic(|owner: &Weak<Inner>| Inner {
                widget: WidgetState::with_builtin_class(Rc::new(PanedWidgetClass(owner.clone())), nominal, "paned"),
                state: RefCell::new(State {
                    owner: OwnerId::new(),
                    next_child: 0,
                    handle_node: CssNode::new(PANED_HANDLE_CSS_NAME, None, &[], CssState::default()).expect("handle node"),
                    css_order: vec![PanedCssNode::Handle],
                    child_handlers: [None; PANED_CHILD_SLOTS],
                    snapshot: PanedSnapshot {
                        orientation,
                        children: [None, None],
                        history: PanedPositionHistory::default(),
                        minimum_position: 0,
                        maximum_position: i32::MAX,
                        wide_handle: false,
                    },
                }),
                native: RefCell::new(None),
                focus_state: RefCell::new(FocusState::default()),
                focus_cycle: Cell::new(false),
                focus_error: RefCell::new(None),
                class_error: RefCell::new(None),
                pointer: RefCell::new(PanedPointer::default()),
                changed: Signal::new(),
                destroy_handler: Cell::new(None),
            }),
        };
        let w = paned.widget();
        w.bind_paned_style_owner(paned.downgrade());
        let body = paned.downgrade();
        w.set_owned_body_capture(move || body.upgrade().map(OwnedWidget::new)).expect("live");
        let weak = paned.downgrade();
        let h = w.connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(p)) = (c, weak.upgrade()) { p.destroy_children(); }
        }).expect("live");
        paned.inner.destroy_handler.set(Some(h));
        w.set_can_focus(true).expect("live");
        paned.sync_orientation_style(orientation).expect("style");
        let weak = paned.downgrade();
        paned.inner.changed.connect(move |c| {
            if let Some(p) = weak.upgrade() { p.forward_allocated_properties(c); }
        });
        paned.install_drag_gestures().expect("gestures");
        paned
    }

    fn sync_orientation_style(&self, orientation: WidgetLayoutAxis) -> Result<(), ToolkitError> {
        WidgetOrientationStyle::new()
            .synchronize(&self.widget(), box_axis(orientation), || self.orientation() == orientation)
            .map_err(|_| style_err())
    }

    fn is(&self, other: &Paned) -> bool { Rc::ptr_eq(&self.inner, &other.inner) }
    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn downgrade(&self) -> WeakPaned { crate::handle::RcHandle::downgrade(self) }
    pub fn snapshot(&self) -> PanedSnapshot { self.inner.state.borrow().snapshot.clone() }
    pub fn position(&self) -> i32 { self.inner.state.borrow().snapshot.history.position }
    pub fn orientation(&self) -> WidgetLayoutAxis { self.inner.state.borrow().snapshot.orientation }
    pub fn wide_handle(&self) -> bool { self.inner.state.borrow().snapshot.wide_handle }
    pub fn child(&self, slot: PanedSlot) -> Option<PanedChildSnapshot> { self.inner.state.borrow().snapshot.children[slot.index()].clone() }
    pub fn take_class_error(&self) -> Option<ToolkitError> { self.inner.class_error.take() }
    fn get_handle_window(&self) -> Option<GdkWindow> { self.native_window(NATIVE_HANDLE) }

    fn live(&self) -> Result<(), ToolkitError> { self.inner.widget.ensure_live() }
    fn retain(&self, res: Result<(), ToolkitError>) { if let Err(e) = res { self.inner.class_error.replace(Some(e)); } }
    fn retained<T>(&self, res: Result<T, ToolkitError>) -> Option<T> { res.map_err(|e| self.inner.class_error.replace(Some(e))).ok() }

    fn commit(&self, kind: PanedChangeKind, edit: impl FnOnce(&mut PanedSnapshot) -> bool) -> Result<Option<PanedChange>, ToolkitError> {
        self.live()?;
        let mut st = self.inner.state.borrow_mut();
        let before = st.snapshot.clone();
        Ok(edit(&mut st.snapshot).then(|| PanedChange { kind, before, after: st.snapshot.clone() }))
    }

    fn emit_change(&self, change: Option<PanedChange>) {
        if let Some(c) = change { self.inner.changed.emit(&c); }
    }

    fn forward_allocated_properties(&self, c: &PanedChange) {
        if c.kind != PanedChangeKind::Allocated { return; }
        let w = self.widget();
        let freeze = w.freeze_notify();
        if c.before.history.position != c.after.history.position { w.notify_property("position"); }
        if c.before.minimum_position != c.after.minimum_position { w.notify_property("min-position"); }
        if c.before.maximum_position != c.after.maximum_position { w.notify_property("max-position"); }
        freeze.finish();
    }

    pub fn pack(&self, slot: PanedSlot, object: OwnedWidget, policy: PanedChildPolicy) -> Result<PanedChildId, ToolkitError> {
        let w = object.widget_state();
        let (id, published) = self.attach(slot, object, policy)?;
        if published? { w.finish_parent_native()?; }
        Ok(id)
    }
    pub fn add_first(&self, object: OwnedWidget) -> Result<PanedChildId, ToolkitError> {
        self.pack(PanedSlot::First, object, PanedChildPolicy::FIRST_DEFAULT)
    }
    pub fn add_second(&self, object: OwnedWidget) -> Result<PanedChildId, ToolkitError> {
        self.pack(PanedSlot::Second, object, PanedChildPolicy::SECOND_DEFAULT)
    }

    fn attach(&self, slot: PanedSlot, object: OwnedWidget, policy: PanedChildPolicy) -> Result<(PanedChildId, Result<bool, ToolkitError>), ToolkitError> {
        self.live()?;
        let idx = slot.index();
        if self.child(slot).is_some() { return Err(layout_err(ErrorKind::AlreadyAttached, "paned: occupied slot")); }
        let w = object.widget_state();
        let tr = w.prepare_parent_transition(Some(&self.inner.widget))?;
        let owner = self.inner.state.borrow().owner;
        w.claim_container_parent(owner, &self.inner.widget)?;
        let id = { let mut st = self.inner.state.borrow_mut(); st.next_child += 1; PanedChildId { owner, sequence: st.next_child } };
        let weak = self.downgrade();
        let handler = match w.connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(p)) = (c, weak.upgrade()) { let _ = p.remove(id); }
        }) {
            Ok(h) => h,
            Err(e) => { w.release_container_parent(owner); return Err(e); }
        };
        let before_handle = (slot == PanedSlot::First) != (self.widget().direction() == WidgetLayoutDirection::RightToLeft);
        let change = {
            let mut st = self.inner.state.borrow_mut();
            let before = st.snapshot.clone();
            st.snapshot.children[idx] = Some(PanedChildSnapshot { id, object, widget: w.clone(), policy });
            st.child_handlers[idx] = Some(handler);
            let at = st.css_order.iter().position(|n| *n == PanedCssNode::Handle).unwrap_or(0) + usize::from(!before_handle);
            st.css_order.insert(at, PanedCssNode::Child(id));
            PanedChange { kind: PanedChangeKind::Attached(slot), before, after: st.snapshot.clone() }
        };
        let published = (|| -> Result<bool, ToolkitError> {
            w.set_parent_window(self.native_window(NATIVE_FIRST + idx))?;
            let native = tr.publish()?;
            self.inner.changed.emit(&change);
            Ok(native)
        })();
        Ok((id, published))
    }

    fn slot(&self, id: PanedChildId) -> Result<PanedSlot, ToolkitError> {
        let st = self.inner.state.borrow();
        if st.owner != id.owner { return Err(layout_err(ErrorKind::ForeignChild, "paned: foreign child")); }
        [PanedSlot::First, PanedSlot::Second]
            .into_iter()
            .find(|s| st.snapshot.children[s.index()].as_ref().is_some_and(|c| c.id == id))
            .ok_or_else(missing_child)
    }

    pub fn remove(&self, id: PanedChildId) -> Result<(), ToolkitError> {
        self.live()?;
        let w = self.child(self.slot(id)?).ok_or_else(missing_child)?.widget;
        let tr = (!w.is_destroyed()).then(|| w.prepare_parent_transition(None)).transpose()?;
        let slot = self.slot(id)?;
        let was_visible = w.is_visible();
        let (change, handler, owner) = {
            let mut st = self.inner.state.borrow_mut();
            let before = st.snapshot.clone();
            st.snapshot.children[slot.index()] = None;
            st.css_order.retain(|n| *n != PanedCssNode::Child(id));
            let handler = st.child_handlers[slot.index()].take();
            (PanedChange { kind: PanedChangeKind::Removed(slot), before, after: st.snapshot.clone() }, handler, st.owner)
        };
        w.release_container_parent(owner);
        {
            let mut fs = self.inner.focus_state.borrow_mut();
            if fs.focus_child == Some(id) { fs.focus_child = None; }
        }
        if let Some(h) = handler { w.disconnect_changed(h); }
        if let Some(tr) = tr { tr.publish()?; }
        if let Some(win) = self.native_window(NATIVE_FIRST + slot.index()) {
            if !w.is_destroyed() && !w.get_realized() && !w.has_container_parent()
                && w.get_parent_window()?.is_some_and(|p| p.shares_object_with(&win))
            {
                w.set_parent_window(None)?;
            }
        }
        if was_visible && self.widget().is_visible() { self.widget().queue_resize_no_redraw()?; }
        self.inner.changed.emit(&change);
        Ok(())
    }

    pub fn set_child_policy(&self, id: PanedChildId, policy: PanedChildPolicy) -> Result<(), ToolkitError> {
        let slot = self.slot(id)?;
        let change = self.commit(PanedChangeKind::PackingChanged(slot), |s| {
            s.children[slot.index()].as_mut().is_some_and(|c| std::mem::replace(&mut c.policy, policy) != policy)
        })?;
        self.emit_change(change);
        Ok(())
    }

    pub fn child_property(&self, id: PanedChildId, name: &str) -> Result<bool, ToolkitError> {
        let p = self.child(self.slot(id)?).ok_or_else(missing_child)?.policy;
        match name {
            "resize" => Ok(p.resize),
            "shrink" => Ok(p.shrink),
            _ => Err(layout_err(ErrorKind::InvalidProperty, "paned: wrong property")),
        }
    }

    pub fn set_child_property(&self, id: PanedChildId, name: &str, value: bool) -> Result<(), ToolkitError> {
        self.live()?;
        let c = self.child(self.slot(id)?).ok_or_else(missing_child)?;
        let mut p = c.policy;
        match name {
            "resize" => p.resize = value,
            "shrink" => p.shrink = value,
            _ => return Err(layout_err(ErrorKind::InvalidProperty, "paned: wrong property")),
        }
        self.set_child_policy(id, p)?;
        c.widget.child_notify(name)
    }

    pub fn set_position(&self, position: i32) {
        let w = self.widget();
        if w.is_destroyed() { return; }
        let freeze = w.freeze_notify();
        let explicit = position >= 0;
        let before = self.inner.state.borrow().snapshot.history;
        let Ok(change) = self.commit(PanedChangeKind::PositionChanged, |s| {
            s.history.explicitly_set = explicit;
            if explicit { s.history.position = position; }
            s.history != before
        }) else { return };
        if before.explicitly_set != explicit { w.notify_property("position-set"); }
        if explicit && before.position != position {
            w.notify_property("position");
            let _ = w.queue_resize_no_redraw();
        }
        freeze.finish();
        self.emit_change(change);
    }

    pub fn set_orientation(&self, orientation: WidgetLayoutAxis) -> Result<(), ToolkitError> {
        let change = self.commit(PanedChangeKind::OrientationChanged, |s| {
            std::mem::replace(&mut s.orientation, orientation) != orientation
        })?;
        if change.is_some() {
            self.sync_orientation_style(orientation)?;
            if let Some(pan) = self.inner.pointer.borrow().gestures.first() { pan.set_orientation(box_axis(orientation)); }
            self.update_handle_cursor()?;
            self.widget().queue_resize_and_draw()?;
        }
        self.emit_change(change);
        Ok(())
    }

    fn layout(s: &PanedSnapshot, measured: &[PanedMeasuredChild], handle_size: u32) -> Result<PanedLayout, ToolkitError> {
        let mut reqs = [None; PANED_CHILD_SLOTS];
        for m in measured {
            let idx = s.children.iter().position(|c| c.as_ref().is_some_and(|c| c.id == m.id)).ok_or_else(missing_child)?;
            if reqs[idx].is_some() { return Err(layout_err(ErrorKind::AlreadyAttached, "paned: duplicate measurement")); }
            let c = s.children[idx].as_ref().ok_or_else(missing_child)?;
            reqs[idx] = Some(PanedChildRequest {
                visible: c.widget.is_visible() && !c.widget.is_destroyed(),
                width: m.width,
                height: m.height,
                policy: c.policy,
            });
        }
        if s.children.iter().zip(&reqs).any(|(c, r)| c.is_some() && r.is_none()) {
            return Err(layout_err(ErrorKind::NotFound, "paned: missing measurement"));
        }
        PanedLayout::new(s.orientation, reqs, handle_size)
    }

    pub fn measure(&self, measured: &[PanedMeasuredChild], handle_size: u32) -> Result<PanedMeasurement, ToolkitError> {
        self.live()?;
        Self::layout(&self.snapshot(), measured, handle_size)?.measurement()
    }

    pub fn allocate(&self, measured: &[PanedMeasuredChild], handle_size: u32, bounds: PixelRect, direction: WidgetLayoutDirection) -> Result<PanedAllocation, ToolkitError> {
        self.live()?;
        let s = self.snapshot();
        let alloc = Self::layout(&s, measured, handle_size)?.allocate(bounds, direction, s.history)?;
        if let Some(pos) = alloc.position {
            let change = self.commit(PanedChangeKind::Allocated, |snap| {
                let before = (snap.history, snap.minimum_position, snap.maximum_position);
                snap.history.position = pos.position;
                snap.history.last_allocation = Some(pos.allocation);
                snap.minimum_position = pos.minimum;
                snap.maximum_position = pos.maximum;
                before != (snap.history, snap.minimum_position, snap.maximum_position)
            })?;
            self.emit_change(change);
        }
        Ok(alloc)
    }

    crate::signal_methods! {
        pub connect connect_changed(&PanedChange) => [inner.changed];
        pub disconnect disconnect_changed => [inner.changed];
    }

    fn destroy_children(&self) {
        drop(self.inner.native.take());
        drop(self.inner.focus_state.take());
        let (change, handlers) = {
            let mut st = self.inner.state.borrow_mut();
            let before = st.snapshot.clone();
            st.snapshot.children = [None, None];
            st.css_order = vec![PanedCssNode::Handle];
            let handlers = std::mem::take(&mut st.child_handlers);
            for c in before.children.iter().flatten() { c.widget.release_container_parent(st.owner); }
            (PanedChange { kind: PanedChangeKind::Destroyed, before, after: st.snapshot.clone() }, handlers)
        };
        for (c, h) in change.before.children.iter().zip(handlers) {
            if let (Some(c), Some(h)) = (c, h) { c.widget.disconnect_changed(h); }
        }
        for c in change.before.children.iter().flatten() { c.widget.destroy(); }
        self.inner.changed.emit(&change);
    }

    fn current_focus(&self) -> Result<Option<WidgetState>, ToolkitError> {
        Ok(self.widget().containing_window()?.and_then(|w| w.get_focus()).map(|b| b.widget_state()))
    }
    pub(crate) fn focus_child(&self) -> Option<WidgetState> {
        self.child(self.slot(self.inner.focus_state.borrow().focus_child?).ok()?).map(|c| c.widget)
    }
    fn focused_child_slot(&self) -> Option<PanedSlot> {
        self.slot(self.inner.focus_state.borrow().focus_child?).ok()
    }
    fn child_id_of(&self, widget: &WidgetState) -> Option<PanedChildId> {
        self.inner.state.borrow().snapshot.children.iter().flatten().find(|c| c.widget.shares_state_with(widget)).map(|c| c.id)
    }

    pub(crate) fn set_focus_child(&self, child: Option<&WidgetState>) -> Result<(), ToolkitError> {
        self.live()?;
        let selected = child.map(|w| self.child_id_of(w).ok_or_else(missing_child)).transpose()?;
        if let (None, Some(slot), Some(focus)) = (selected, self.focused_child_slot(), self.current_focus()?) {
            let (mut last, mut cur) = (focus.clone(), Some(focus));
            while let Some(w) = cur {
                if w.shares_state_with(&self.widget()) {
                    self.inner.focus_state.borrow_mut().last_child[slot.index()] = Some(last.downgrade());
                    break;
                }
                if w.paned_style_owner().is_some() { last = w.clone(); }
                cur = w.container_parent();
            }
        }
        self.inner.focus_state.borrow_mut().focus_child = selected;
        Ok(())
    }

    fn restore_focus(&self) -> Result<(), ToolkitError> {
        if !self.widget().is_focus() { return Ok(()); }
        let saved = self.inner.focus_state.borrow().saved_focus.as_ref().and_then(WeakWidgetState::upgrade);
        let res = (|| -> Result<(), ToolkitError> {
            match saved.filter(|s| !s.is_destroyed() && s.is_sensitive()) {
                Some(s) => { s.grab_focus()?; }
                None if !self.widget().child_focus(WidgetFocusDirection::TabForward)? => {
                    if let Some(win) = self.widget().containing_window()? {
                        win.set_focus(None).map_err(|_| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget: hierarchy unavailable"))?;
                    }
                }
                None => {}
            }
            Ok(())
        })();
        let mut fs = self.inner.focus_state.borrow_mut();
        fs.saved_focus = None;
        fs.first = None;
        res
    }

    fn accept_position_default(&self) -> Result<bool, ToolkitError> {
        if !self.widget().is_focus() { return Ok(false); }
        self.inner.focus_state.borrow_mut().original_position = None;
        self.restore_focus()?;
        Ok(true)
    }
    fn cancel_position_default(&self) -> Result<bool, ToolkitError> {
        if !self.widget().is_focus() { return Ok(false); }
        if let Some(pos) = self.inner.focus_state.borrow_mut().original_position.take() { self.set_position(pos); }
        self.restore_focus()?;
        Ok(true)
    }

    fn focus_class(&self, direction: WidgetFocusDirection) -> Result<bool, WidgetError> {
        let w = self.widget();
        let children = self.snapshot().children.iter().flatten().map(|c| c.widget.clone()).collect();
        w.set_can_focus(false)?;
        let res = container_focus(&w, children, direction);
        w.set_can_focus(true)?;
        res.map_err(|e| e.to_widget_error())
    }

    fn nearest_parent_paned(&self) -> Option<Paned> {
        let mut p = self.widget().container_parent();
        while let Some(w) = p {
            if let Some(pane) = w.paned_style_owner() { return Some(pane); }
            p = w.container_parent();
        }
        None
    }

    fn cycle_child_chain(&self, reversed: bool, chain: &mut Vec<WidgetState>) {
        if self.inner.focus_cycle.replace(true) { return; }
        let (focused, snap, w) = (self.focused_child_slot(), self.snapshot(), self.widget());
        let [first_last, second_last]: [Option<WidgetState>; PANED_CHILD_SLOTS] = {
            let mut fs = self.inner.focus_state.borrow_mut();
            std::array::from_fn(|i| {
                let last = fs.last_child[i].as_ref().and_then(WeakWidgetState::upgrade)
                    .filter(|l| !l.is_destroyed() && l.is_ancestor(&w).unwrap_or(false));
                if last.is_none() { fs.last_child[i] = None; }
                last
            })
        };
        let anc = self.nearest_parent_paned().map(|p| p.widget());
        let first = [first_last, snap.children[0].as_ref().map(|c| c.widget.clone())];
        let second = [second_last, snap.children[1].as_ref().map(|c| c.widget.clone())];
        let mut cands = Vec::new();
        match (reversed, focused) {
            (false, Some(PanedSlot::First)) => { cands.extend(second); cands.push(anc); }
            (false, Some(PanedSlot::Second)) => { cands.push(anc); cands.extend(first); }
            (false, None) => { cands.extend(first); cands.extend(second); cands.push(anc); }
            (true, Some(PanedSlot::First)) => { cands.push(anc); cands.extend(second); }
            (true, Some(PanedSlot::Second)) => { cands.extend(first); cands.push(anc); }
            (true, None) => { cands.extend(second); cands.extend(first); cands.push(anc); }
        }
        for c in cands.into_iter().flatten() {
            match c.paned_style_owner() {
                Some(p) => p.cycle_child_chain(reversed, chain),
                None => chain.push(c),
            }
        }
        self.inner.focus_cycle.set(false);
    }

    fn cycle_child_focus_default(&self, reversed: bool) -> Result<bool, ToolkitError> {
        if self.widget().is_focus() { return Ok(true); }
        let mut chain = Vec::new();
        self.cycle_child_chain(reversed, &mut chain);
        let dir = if reversed { WidgetFocusDirection::TabBackward } else { WidgetFocusDirection::TabForward };
        for w in chain {
            if !w.is_destroyed() && w.child_focus(dir)? { break; }
        }
        Ok(true)
    }

    fn cycle_handle_focus_default(&self, reversed: bool) -> Result<bool, ToolkitError> {
        self.live()?;
        let focused = self.widget().is_focus();
        let first_pane = || self.inner.focus_state.borrow().first.as_ref().and_then(WeakPaned::upgrade);
        if focused && first_pane().is_none() { self.inner.focus_state.borrow_mut().first = Some(self.downgrade()); }
        let child = self.focused_child_slot();
        let mut top = self.clone();
        while let Some(p) = top.nearest_parent_paned() { top = p; }
        let mut panes = Vec::new();
        collect_panes(&OwnedWidget::new(top), &mut panes)?;
        let Some(idx) = panes.iter().position(|p| p.is(self)) else { return Ok(false) };
        let (next, prev) = (panes[(idx + 1) % panes.len()].clone(), panes[(idx + panes.len() - 1) % panes.len()].clone());
        let (target, saved, first) = if focused {
            let f = first_pane();
            let is_first = |p: &Paned| f.as_ref().is_some_and(|f| f.is(p));
            let target = if reversed && !prev.is(self) && !is_first(self) { prev }
                else if !reversed && !next.is(self) && !is_first(&next) { next }
                else { self.accept_position_default()?; return Ok(true); };
            let mut fs = self.inner.focus_state.borrow_mut();
            let f = fs.first.take();
            (target, Some(fs.saved_focus.take()), f)
        } else {
            let (target, first) = match (child, reversed) {
                (Some(PanedSlot::First), true) => (prev, self.clone()),
                (Some(PanedSlot::First), false) | (None, true) => (self.clone(), self.clone()),
                (Some(PanedSlot::Second), true) | (None, false) => (self.clone(), next),
                (Some(PanedSlot::Second), false) => (next.clone(), next),
            };
            let saved = self.widget().containing_window()?.map(|w| w.get_focus().map(|b| b.widget_state().downgrade()));
            (target, saved, Some(first.downgrade()))
        };
        {
            let mut fs = target.inner.focus_state.borrow_mut();
            if let Some(s) = saved { fs.saved_focus = s; }
            fs.first = first;
            if !focused { fs.original_position = Some(target.position()); }
        }
        target.widget().grab_focus()?;
        if focused && !self.widget().is_focus() {
            self.inner.focus_state.borrow_mut().original_position = None;
            let pos = target.position();
            target.inner.focus_state.borrow_mut().original_position = Some(pos);
        }
        Ok(true)
    }

    fn move_handle_default(&self, action: RangeAction) -> Result<bool, ToolkitError> {
        self.live()?;
        if !self.widget().is_focus() { return Ok(false); }
        let s = self.snapshot();
        let mut inc = match action {
            RangeAction::StepLeft | RangeAction::StepUp | RangeAction::StepBackward => -SINGLE_STEP,
            RangeAction::StepRight | RangeAction::StepDown | RangeAction::StepForward => SINGLE_STEP,
            RangeAction::PageLeft | RangeAction::PageUp | RangeAction::PageBackward => -PAGE_STEP,
            RangeAction::PageRight | RangeAction::PageDown | RangeAction::PageForward => PAGE_STEP,
            _ => 0,
        };
        if s.orientation == WidgetLayoutAxis::Horizontal && self.widget().direction() == WidgetLayoutDirection::RightToLeft {
            inc = -inc;
        }
        let pos = match action {
            RangeAction::Start => i64::from(s.minimum_position),
            RangeAction::End => i64::from(s.maximum_position),
            _ => i64::from(s.history.position) + inc,
        }
        .clamp(i64::from(s.minimum_position), i64::from(s.maximum_position)) as i32;
        if s.history.position != pos { self.set_position(pos); }
        Ok(true)
    }

    fn key_action(&self, event: &GdkEvent) -> Result<bool, ToolkitError> {
        let Some(key) = event.get_keyval() else { return Ok(false) };
        let mods = event.get_state().unwrap_or(0) & !LOCK_MASK;
        if mods & !(SHIFT_MASK | CONTROL_MASK) != 0 { return Ok(false); }
        let (rev, ctrl) = (mods & SHIFT_MASK != 0, mods & CONTROL_MASK != 0);
        let is = |names: &[&str]| names.iter().any(|n| key == keyval_from_name(n));
        if is(&["F6"]) && !ctrl { return self.cycle_child_focus_default(rev); }
        if is(&["F8"]) && !ctrl { return self.cycle_handle_focus_default(rev); }
        if is(&["Tab", "ISO_Left_Tab", "KP_Tab"]) {
            if self.widget().is_focus() { self.accept_position_default()?; }
            return Ok(false);
        }
        if mods == 0 && is(&["Escape"]) { return self.cancel_position_default(); }
        if mods == 0 && is(&["Return", "ISO_Enter", "KP_Enter", "space", "KP_Space"]) { return self.accept_position_default(); }
        if rev { return Ok(false); }
        let pick = |p, s| if ctrl { p } else { s };
        let mv = if is(&["Left", "KP_Left"]) { Some(pick(RangeAction::PageLeft, RangeAction::StepLeft)) }
            else if is(&["Right", "KP_Right"]) { Some(pick(RangeAction::PageRight, RangeAction::StepRight)) }
            else if is(&["Up", "KP_Up"]) { Some(pick(RangeAction::PageUp, RangeAction::StepUp)) }
            else if is(&["Down", "KP_Down"]) { Some(pick(RangeAction::PageDown, RangeAction::StepDown)) }
            else if ctrl { None }
            else if is(&["Page_Up", "KP_Page_Up"]) { Some(RangeAction::PageUp) }
            else if is(&["Page_Down", "KP_Page_Down"]) { Some(RangeAction::PageDown) }
            else if is(&["Home", "KP_Home"]) { Some(RangeAction::Start) }
            else if is(&["End", "KP_End"]) { Some(RangeAction::End) }
            else { None };
        match mv { Some(a) => self.move_handle_default(a), None => Ok(false) }
    }

    pub(crate) fn css_child_observation(&self, widget: &WidgetState) -> Result<PanedCssObservation, ToolkitError> {
        self.css_observation(PanedCssTarget::Child(self.child_id_of(widget).ok_or_else(missing_child)?))
    }

    pub(crate) fn css_observation(&self, target: PanedCssTarget) -> Result<PanedCssObservation, ToolkitError> {
        let queried = match target { PanedCssTarget::Handle => PanedCssNode::Handle, PanedCssTarget::Child(id) => PanedCssNode::Child(id) };
        let st = self.inner.state.borrow();
        let (mut nodes, mut idx) = (Vec::new(), None);
        for node in &st.css_order {
            let css = match node {
                PanedCssNode::Handle => st.handle_node.clone(),
                PanedCssNode::Child(id) => {
                    let c = st.snapshot.children.iter().flatten().find(|c| c.id == *id).ok_or_else(missing_child)?;
                    if *node != queried && !c.widget.is_visible() { continue; }
                    c.widget.css_sibling_node()?
                }
            };
            if *node == queried { idx = Some(nodes.len() as u32); }
            nodes.push(css);
        }
        let pos = CssSiblingPosition::new(idx.ok_or_else(missing_child)?, nodes.len() as u32).map_err(|_| style_err())?;
        Ok(PanedCssObservation { target, position: Some(pos), nodes })
    }

    fn reverse_css_children(&self) {
        let mut st = self.inner.state.borrow_mut();
        if st.snapshot.orientation == WidgetLayoutAxis::Horizontal { st.css_order.reverse(); }
    }

    fn handle_style(&self) -> Result<CssComputedStyle, ToolkitError> {
        let node = self.inner.state.borrow().handle_node.clone();
        let obs = self.css_observation(PanedCssTarget::Handle)?;
        let pos = obs.position.ok_or_else(style_err)?;
        let w = self.widget();
        let mut flags = WidgetPathState::from_bits(w.get_state_flags().bits()).map_err(|_| style_err())?;
        if w.is_focus() { flags = flags.union(WidgetPathState::SELECTED); }
        let pointer = self.inner.pointer.borrow();
        if pointer.prelit { flags = flags.union(WidgetPathState::PRELIGHT); }
        if pointer.panning { flags = flags.union(WidgetPathState::ACTIVE); }
        let classes: Vec<_> = node.classes().iter().map(String::as_str).collect();
        let style = w.get_style_context()?.capture()?.child(node.name(), &classes, flags)?.with_siblings(&obs.nodes, pos, flags)?;
        Ok(style.computed())
    }

    fn native_window(&self, idx: usize) -> Option<GdkWindow> {
        self.inner.native.borrow().as_ref().and_then(|n| n.windows.get(idx).cloned())
    }
    fn native_windows(&self) -> Result<Vec<GdkWindow>, ToolkitError> {
        self.inner.native.borrow().as_ref().map(|n| n.windows.clone()).ok_or(ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window"))
    }

    fn realize_native(&self) -> Result<(), ToolkitError> {
        let w = self.widget();
        w.ensure_live()?;
        if w.get_has_window() || self.inner.native.borrow().is_some() {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Native, "widget native: wrong window"));
        }
        let parent = w.get_parent_window()?.ok_or(ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window"))?;
        let (snap, alloc, interests) = (self.snapshot(), w.allocation(), w.get_events());
        self.inner.native.replace(Some(PanedNative { windows: Vec::new() }));
        let res = (|| -> Result<(), ToolkitError> {
            w.set_realized(true)?;
            w.set_window(Some(parent.clone()))?;
            let backend = parent.native_display();
            for i in 0..NATIVE_WINDOW_COUNT {
                let input_only = i == NATIVE_HANDLE;
                let geom = if input_only {
                    GdkRectangle { x: -1, y: -1, width: 5, height: 5 }
                } else if let Some(c) = &snap.children[i - NATIVE_FIRST] {
                    if c.widget.get_realized() {
                        return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::AlreadyAttached, "widget native: already realized"));
                    }
                    let ca = c.widget.allocation();
                    GdkRectangle { x: alloc.x, y: alloc.y, width: ca.width.max(1), height: ca.height.max(1) }
                } else {
                    GdkRectangle { x: 0, y: 0, width: 1, height: 1 }
                };
                let ev = if input_only { interests.union(HANDLE_EVENTS) } else { interests };
                let created = wait_window(&parent, async { backend.create_child_logical(&parent, geom, ev, input_only).await.map_err(ToolkitError::from) })?;
                if let Some(n) = self.inner.native.borrow_mut().as_mut() { n.windows.push(created.window.clone()); }
                w.register_window(created.window)?;
            }
            for (i, c) in snap.children.iter().enumerate() {
                if let Some(c) = c { c.widget.set_parent_window(self.native_window(NATIVE_FIRST + i))?; }
            }
            Ok(())
        })();
        if res.is_err() {
            let native = self.inner.native.take();
            for win in native.iter().flat_map(|n| &n.windows) {
                if w.owns_registered_window(win) { let _ = w.unregister_window(win); }
            }
            for c in snap.children.iter().flatten() {
                if !c.widget.is_destroyed() && !c.widget.get_realized() { let _ = c.widget.set_parent_window(None); }
            }
            let _ = w.set_window(None);
            let _ = w.set_realized(false);
        }
        res
    }

    async fn map_native(&self) -> Result<Option<X11Request>, ToolkitError> {
        let wins = self.native_windows()?;
        let snap = self.snapshot();
        let shown = |c: &PanedChildSnapshot| c.widget.is_visible() && c.widget.is_child_visible();
        let mut first = None;
        for (c, win) in snap.children.iter().zip(&wins[NATIVE_FIRST..]) {
            if c.as_ref().is_some_and(shown) { first = first.or(Some(win.show_unraised().await?)); }
        }
        if snap.children.iter().all(|c| c.as_ref().is_some_and(|c| c.widget.is_visible())) {
            first = first.or(Some(wins[NATIVE_HANDLE].show_unraised().await?));
            wins[NATIVE_HANDLE].raise().await?;
        }
        first = first.or(self.widget().map_default().await?);
        for c in snap.children.iter().flatten() {
            if shown(c) && !c.widget.get_mapped() { first = first.or(c.widget.map().await?); }
        }
        Ok(first)
    }

    async fn unmap_native(&self) -> Result<Option<X11Request>, ToolkitError> {
        if let Some((tick, _)) = self.inner.pointer.borrow_mut().pending_drag.take() {
            self.widget().remove_tick_callback(tick);
        }
        let mut first = None;
        for win in &self.native_windows()? { first = first.or(Some(win.hide().await?)); }
        for c in self.snapshot().children.iter().flatten() {
            if c.widget.get_mapped() { first = first.or(c.widget.unmap().await?); }
        }
        Ok(first.or(self.widget().unmap_default().await?))
    }

    async fn unrealize_native(&self) -> Result<Option<X11Request>, ToolkitError> {
        let (wins, w, snap) = (self.native_windows()?, self.widget(), self.snapshot());
        let mut first = None;
        for i in (0..PANED_CHILD_SLOTS).rev() {
            let win = &wins[NATIVE_FIRST + i];
            if let Some(c) = &snap.children[i] {
                first = first.or(c.widget.unrealize().await?);
                if c.widget.get_parent_window()?.is_some_and(|p| p.shares_object_with(win)) { c.widget.set_parent_window(None)?; }
            }
            first = first.or(destroy_widget_child_window(&w, win).await?);
        }
        first = first.or(destroy_widget_child_window(&w, &wins[NATIVE_HANDLE]).await?);
        drop(self.inner.native.take());
        {
            let mut fs = self.inner.focus_state.borrow_mut();
            fs.last_child = [None, None];
            fs.saved_focus = None;
            fs.first = None;
        }
        Ok(first.or(w.unrealize_default().await?))
    }

    fn own_insets(&self) -> Result<(CssComputedStyle, CssInsets), ToolkitError> {
        let style = self.widget().get_style_context().map_err(paint_err)?.capture().map_err(paint_err)?.computed();
        let insets = css_gadget_insets(style.clone()).map_err(paint_err)?;
        Ok((style, insets))
    }

    fn measure_context(&self) -> Result<PanedMeasureContext, ToolkitError> {
        let specs = self.snapshot().children.iter().flatten()
            .map(|c| Ok(PanedChildMeasureSpec { id: c.id, mode: c.widget.request_mode()?, direction: c.widget.direction() }))
            .collect::<Result<Vec<_>, ToolkitError>>()?;
        PanedMeasureContext::new(self, &specs, self.widget().direction())
    }

    fn handle_request(&self, axis: WidgetLayoutAxis) -> Result<u32, ToolkitError> {
        let style = self.handle_style().map_err(paint_err)?;
        let ins = css_gadget_insets(style.clone()).map_err(paint_err)?;
        let sz = match axis {
            WidgetLayoutAxis::Horizontal => i64::from(style.minimum_width) + ins.horizontal(),
            WidgetLayoutAxis::Vertical => i64::from(style.minimum_height) + ins.vertical(),
        };
        u32::try_from(sz.max(0)).map_err(|_| overflow_err())
    }

    fn class_request(&self, q: &PanedMeasureQuery) -> Result<RequestedSize, ToolkitError> {
        match q.target {
            PanedMeasureTarget::Handle => {
                let sz = self.handle_request(q.axis)?;
                RequestedSize::new(sz, sz)
            }
            PanedMeasureTarget::Child { slot, .. } => {
                let c = self.child(slot).ok_or_else(missing_child)?;
                let fs = q.for_size.map(i32::try_from).transpose().map_err(|_| overflow_err())?.unwrap_or(UNSET_WIDGET_SIZE_REQUEST);
                let raw = bordered_content_axis(&c.widget, q.axis, fs)?;
                RequestedSize::new(u32::try_from(raw.minimum).map_err(|_| overflow_err())?, u32::try_from(raw.natural).map_err(|_| overflow_err())?)
            }
        }
    }

    fn measure_class(&self, axis: WidgetLayoutAxis, for_size: i32) -> Result<WidgetAxisSize, ToolkitError> {
        let (style, ins) = self.own_insets()?;
        let (extra, opp, min_css) = match axis {
            WidgetLayoutAxis::Horizontal => (ins.horizontal(), ins.vertical(), style.minimum_width),
            WidgetLayoutAxis::Vertical => (ins.vertical(), ins.horizontal(), style.minimum_height),
        };
        let fs = u32::try_from(for_size).ok().map(|s| u32::try_from((i64::from(s) - opp).max(0)).unwrap_or(u32::MAX));
        let req = self.measure_context()?.measure(axis, fs, &mut |q| self.class_request(q))?;
        let fin = |v: u32| i32::try_from((i64::from(v.max(min_css)) + extra).max(0)).map_err(|_| overflow_err());
        Ok(WidgetAxisSize { minimum: fin(req.minimum())?, natural: fin(req.natural())? })
    }

    fn allocate_class(&self, alloc: GdkRectangle) -> Result<(), ToolkitError> {
        let (_, ins) = self.own_insets()?;
        let ext = |sz: i32, a: i32, b: i32| u32::try_from((i64::from(sz) - i64::from(a) - i64::from(b)).max(0)).unwrap_or(0);
        let bounds = PixelRect::new(
            i64::from(alloc.x) + i64::from(ins.left),
            i64::from(alloc.y) + i64::from(ins.top),
            ext(alloc.width, ins.left, ins.right),
            ext(alloc.height, ins.top, ins.bottom),
        ).map_err(|_| overflow_err())?;
        let layout = self.measure_context()?.allocate(bounds, &mut |q| self.class_request(q))?;
        let prev = std::mem::replace(&mut self.inner.pointer.borrow_mut().handle, layout.handle);
        self.configure_native(&layout)?;
        if prev != layout.handle { self.queue_handle_draw()?; }
        let owner = self.inner.state.borrow().owner;
        for (slot, placed) in [(PanedSlot::First, layout.first), (PanedSlot::Second, layout.second)] {
            let Some(c) = self.child(slot) else { continue };
            let vis = placed.is_none_or(|p| p.child_visible) || layout.handle.is_none();
            if let Some(ch) = c.widget.commit_child_visible_for_parent(owner, vis)? {
                c.widget.emit_child_visible_change(ch);
            }
            let Some(p) = placed else { continue };
            let in_win = self.native_window(NATIVE_FIRST + slot.index())
                .zip(c.widget.get_parent_window()?)
                .is_some_and(|(w, par)| par.shares_object_with(&w));
            let (x, y) = if in_win { (p.content.x() - p.viewport.x(), p.content.y() - p.viewport.y()) } else { (p.content.x(), p.content.y()) };
            c.widget.size_allocate(gdk_rect(x, y, p.content)?)?;
        }
        Ok(())
    }

    fn configure_native(&self, layout: &PanedAllocation) -> Result<(), ToolkitError> {
        let Ok(wins) = self.native_windows() else { return Ok(()) };
        let Some(handle_win) = self.native_window(NATIVE_HANDLE) else { return Ok(()) };
        let mapped = self.widget().get_mapped();
        let handle = layout.handle.map(|h| self.handle_area(h)).transpose()?;
        let slots = [layout.first, layout.second];
        wait_window(&handle_win, async move {
            let place = |r: PixelRect| (r.x() as f64, r.y() as f64, f64::from(r.width().max(1)), f64::from(r.height().max(1)));
            match handle {
                Some(h) => {
                    let (x, y, w, ht) = place(h);
                    wins[NATIVE_HANDLE].move_resize(x, y, w, ht).await?;
                    if mapped && !wins[NATIVE_HANDLE].is_visible().await? { wins[NATIVE_HANDLE].show().await?; }
                }
                None if wins[NATIVE_HANDLE].is_visible().await? => { wins[NATIVE_HANDLE].hide().await?; }
                None => {}
            }
            for (i, slot) in slots.into_iter().enumerate() {
                let Some(slot) = slot else { continue };
                let win = &wins[NATIVE_FIRST + i];
                let (x, y, w, ht) = place(slot.viewport);
                win.move_resize(x, y, w, ht).await?;
                if mapped && slot.child_visible != win.is_visible().await? {
                    if slot.child_visible { win.show().await?; } else { win.hide().await?; }
                }
            }
            Ok(())
        })
    }

    fn child_covers_clip(&self, clip: PixelRect) -> bool {
        // Realized panes route children to separate native windows.
        !self.inner.widget.get_realized() && self.inner.state.borrow().snapshot.children.iter()
            .flatten().any(|child| child.widget.covers_clip(clip))
    }

    fn draw_class(&self, ctx: &WidgetDrawContext) -> Result<(), ToolkitError> {
        if !ctx.can_skip_background() || !self.child_covers_clip(ctx.clip) {
            let a = self.widget().allocation();
            let style = self.widget().get_style_context().map_err(paint_err)?.capture().map_err(paint_err)?.computed();
            let bounds = PixelRect::new(i64::from(a.x), i64::from(a.y), u32::try_from(a.width).unwrap_or(0), u32::try_from(a.height).unwrap_or(0)).map_err(paint_err)?;
            #[cfg(feature = "render-diagnostics")]
            if style.background.alpha() > 0.0 || style.background_image.is_some() {
                crate::widget::RenderCounts::record(|c| c.paned_backgrounds += 1);
            }
            paint_margin_box(ctx, bounds, style)?;
        }
        if let Some(h) = self.inner.pointer.borrow().handle {
            paint_margin_box(ctx, h, self.handle_style().map_err(paint_err)?)?;
        }
        for slot in [PanedSlot::First, PanedSlot::Second] {
            if let Some(c) = self.child(slot) { propagate_bin_draw(&self.widget(), &c.object, ctx).map_err(paint_err)?; }
        }
        Ok(())
    }

    fn install_drag_gestures(&self) -> Result<(), ToolkitError> {
        let w = self.widget();
        let pan = GesturePan::new_with_orientation(&w, box_axis(self.orientation())).map_err(paint_err)?.gesture();
        pan.set_touch_only(true);
        let drag = GestureDrag::new(&w).map_err(paint_err)?.gesture();
        for g in [&pan, &drag] {
            g.controller().set_propagation_phase(PropagationPhase::Capture).map_err(paint_err)?;
            let (o, wg) = (self.downgrade(), g.downgrade());
            g.connect_drag_begin(move |pt| if let (Some(o), Some(g)) = (o.upgrade(), wg.upgrade()) { o.retain(o.drag_begin(&g, *pt)); });
            let (o, wg) = (self.downgrade(), g.downgrade());
            g.connect_drag_update(move |off| {
                if let (Some(o), Some(g)) = (o.upgrade(), wg.upgrade()) {
                    if !std::mem::replace(&mut o.inner.pointer.borrow_mut().panning, true) {
                        o.retain(o.queue_handle_draw());
                    }
                    o.retain(o.track_drag(&g, *off));
                }
            });
            let (o, wg) = (self.downgrade(), g.downgrade());
            g.connect_drag_end(move |off| {
                let (Some(o), Some(g)) = (o.upgrade(), wg.upgrade()) else { return };
                if !std::mem::take(&mut o.inner.pointer.borrow_mut().panning) {
                    o.retain(g.set_state(EventSequenceState::Denied).map(|_| ()).map_err(paint_err));
                } else {
                    if g.get_last_event(g.get_current_sequence()).is_some_and(|e| matches!(e.get_event_type(), GdkEventType::ButtonRelease | GdkEventType::TouchEnd)) {
                        o.retain(o.track_drag(&g, *off));
                    }
                    o.retain(o.queue_handle_draw());
                }
            });
        }
        self.inner.pointer.borrow_mut().gestures = vec![pan, drag];
        Ok(())
    }

    fn drag_begin(&self, g: &Gesture, pt: GdkEventPoint) -> Result<(), ToolkitError> {
        let ev = g.get_last_event(g.get_current_sequence());
        let alloc = self.widget().allocation();
        { let mut p = self.inner.pointer.borrow_mut(); p.panning = false; p.drag_root = None; }
        let Some(handle) = self.inner.pointer.borrow().handle else {
            g.set_state(EventSequenceState::Denied).map_err(paint_err)?;
            return Ok(());
        };
        let is_touch = ev.as_ref().is_some_and(|e| e.get_event_type() == GdkEventType::TouchBegin
            || e.get_source_device().is_some_and(|d| d.get_source() == GdkInputSource::Touchscreen));
        let (start, origin, size) = if self.orientation() == WidgetLayoutAxis::Horizontal {
            (pt.x as i32, handle.x() as i32 - alloc.x, handle.width())
        } else {
            (pt.y as i32, handle.y() as i32 - alloc.y, handle.height())
        };
        let on_handle = match (self.get_handle_window(), ev.as_ref().and_then(GdkEvent::get_window)) {
            (Some(w), Some(t)) => t.native_id() == u64::from(w.native_window().id()),
            _ => {
                let area = self.handle_area(handle)?;
                let (x, y) = (i64::from(alloc.x) + pt.x as i64, i64::from(alloc.y) + pt.y as i64);
                x >= area.x() && x < area.right() && y >= area.y() && y < area.bottom()
            }
        };
        let sz = i32::try_from(size).unwrap_or(i32::MAX);
        let near = start >= origin.saturating_sub(TOUCH_EXTRA_AREA) && start <= origin.saturating_add(sz).saturating_add(TOUCH_EXTRA_AREA);
        let state = if on_handle || (is_touch && near) {
            let mut p = self.inner.pointer.borrow_mut();
            p.drag_offset = start - origin;
            p.drag_root = ev.as_ref().and_then(GdkEvent::get_root_coords);
            EventSequenceState::Claimed
        } else {
            EventSequenceState::Denied
        };
        g.set_state(state).map_err(paint_err).map(|_| ())
    }

    fn root_offset(&self, g: &Gesture) -> Option<GdkEventPoint> {
        let start = self.inner.pointer.borrow().drag_root?;
        let root = g.get_last_event(g.get_current_sequence())?.get_root_coords()?;
        let win = self.get_handle_window()?;
        let ratio = win.get_scale_factor().physical_to_logical(1) / win.get_root_scale_factor().physical_to_logical(1);
        Some(GdkEventPoint { x: (root.x - start.x) * ratio, y: (root.y - start.y) * ratio })
    }

    fn handle_area(&self, h: PixelRect) -> Result<PixelRect, ToolkitError> {
        if self.wide_handle() { return Ok(h); }
        let grow = |e: u32| u32::try_from(i64::from(e) + HANDLE_EXTRA_SIZE * 2).map_err(|_| overflow_err());
        PixelRect::new(h.x() - HANDLE_EXTRA_SIZE, h.y() - HANDLE_EXTRA_SIZE, grow(h.width())?, grow(h.height())?).map_err(|_| overflow_err())
    }

    fn track_drag(&self, g: &Gesture, offset: GdkEventPoint) -> Result<(), ToolkitError> {
        let Some(start) = g.get_start_point() else { return Ok(()) };
        let off = self.root_offset(g).unwrap_or(offset);
        self.update_drag((start.x + off.x) as i32, (start.y + off.y) as i32)
    }

    fn update_drag(&self, x: i32, y: i32) -> Result<(), ToolkitError> {
        let s = self.snapshot();
        let horiz = s.orientation == WidgetLayoutAxis::Horizontal;
        let pos = if horiz { x } else { y }.saturating_sub(self.inner.pointer.borrow().drag_offset);
        let size = if horiz && self.widget().direction() == WidgetLayoutDirection::RightToLeft {
            let h = i32::try_from(self.handle_request(WidgetLayoutAxis::Horizontal)?).unwrap_or(i32::MAX);
            self.widget().allocation().width.saturating_sub(pos).saturating_sub(h)
        } else {
            pos
        }
        .clamp(s.minimum_position, s.maximum_position.max(s.minimum_position));
        if let Some((_, target)) = &mut self.inner.pointer.borrow_mut().pending_drag { *target = size; return Ok(()); }
        if size == s.history.position { return Ok(()); }
        let w = self.widget();
        if w.bound_frame_clock()?.is_none() { self.set_position(size); return Ok(()); }
        let weak = self.downgrade();
        let tick = w.add_tick_callback(move |_| {
            let Some(o) = weak.upgrade() else { return false };
            if o.widget().native_paint_in_flight() { return true; }
            if let Some((_, target)) = o.inner.pointer.borrow_mut().pending_drag.take() {
                if target != o.position() { o.set_position(target); }
            }
            false
        })?;
        self.inner.pointer.borrow_mut().pending_drag = Some((tick, size));
        Ok(())
    }

    fn queue_handle_draw(&self) -> Result<(), ToolkitError> {
        if let Some(h) = self.inner.pointer.borrow().handle {
            let alloc = self.widget().allocation();
            self.widget().queue_draw_region(&[gdk_rect(h.x() - i64::from(alloc.x), h.y() - i64::from(alloc.y), h)?])?;
        }
        Ok(())
    }

    fn crossing_handle(&self, ev: &GdkEvent, entered: bool) -> Result<(), ToolkitError> {
        let (Some(h), Some(t)) = (self.get_handle_window(), ev.get_window()) else { return Ok(()) };
        if t.native_id() != u64::from(h.native_window().id()) || self.inner.pointer.borrow().gestures.iter().any(Gesture::is_active) {
            return Ok(());
        }
        if std::mem::replace(&mut self.inner.pointer.borrow_mut().prelit, entered) != entered {
            self.queue_handle_draw()?;
        }
        Ok(())
    }

    fn update_handle_cursor(&self) -> Result<(), ToolkitError> {
        let Some(win) = self.get_handle_window() else { return Ok(()) };
        let cursor = if self.widget().is_effectively_sensitive() {
            let name = if self.orientation() == WidgetLayoutAxis::Horizontal { "col-resize" } else { "row-resize" };
            Some(GdkCursor::new_from_name(&win.get_display(), name, &GdkCursorTheme::default()).map_err(paint_err)?)
        } else {
            None
        };
        let target = win.clone();
        wait_window(&win, async move { target.set_cursor(cursor.as_ref()).await.map_err(ToolkitError::from) })
    }
}

struct PanedWidgetClass(Weak<Inner>);

impl PanedWidgetClass {
    fn owner(&self) -> Result<Paned, ToolkitError> {
        self.0.upgrade().map(|inner| Paned { inner }).ok_or(ToolkitError::new(ErrorDomain::Native, ErrorKind::Stale, "widget native: stale operation"))
    }
    fn measure(&self, axis: WidgetLayoutAxis, fs: i32) -> WidgetAxisSize {
        let unset = WidgetAxisSize { minimum: UNSET_WIDGET_SIZE_REQUEST, natural: UNSET_WIDGET_SIZE_REQUEST };
        self.owner().ok().and_then(|o| { let r = o.measure_class(axis, fs); o.retained(r) }).unwrap_or(unset)
    }
}

impl WidgetClass for PanedWidgetClass {
    fn covers_clip(&self, w: &WidgetState, clip: PixelRect) -> bool {
        let Ok(pane) = self.owner() else { return false };
        let Ok(style) = w.get_style_context().and_then(|s| s.capture()) else { return false };
        let css = style.computed();
        if css.background.alpha() == 1.0 && css.background_image.is_none()
            && css.background_clip == crate::css::CssBackgroundBox::Border
            && css.margin == CssInsets::default() && css.border_radii.is_right_angled()
            && css.border_image_source.is_none()
        {
            return true;
        }
        pane.child_covers_clip(clip)
    }
    fn realize(&self, _: &WidgetState) -> Result<(), ToolkitError> {
        let o = self.owner()?;
        o.realize_native()?;
        o.retain(o.update_handle_cursor());
        Ok(())
    }
    fn get_request_mode(&self, _: &WidgetState) -> WidgetRequestMode {
        self.owner().ok().and_then(|o| { let m = o.measure_context().map(|c| c.request_mode()); o.retained(m) }).unwrap_or(WidgetRequestMode::ConstantSize)
    }
    fn preferred_size(&self, _: &WidgetState, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize { self.measure(axis, for_size) }
    fn size_allocate(&self, w: &WidgetState, alloc: GdkRectangle, _: i32) -> Result<(), ToolkitError> {
        let o = self.owner().map_err(|_| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation"))?;
        w.set_allocation(alloc)?;
        let res = o.allocate_class(alloc);
        o.retained(res).ok_or(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request"))
    }
    fn draw(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        if let Ok(o) = self.owner() { o.retain(o.draw_class(&draw.context)); }
        Ok(false)
    }
    fn state_flags_changed(&self, _: &WidgetStateFlagsChange) {
        if let Ok(o) = self.owner() { o.retain(o.update_handle_cursor()); o.retain(o.widget().queue_draw()); }
    }
    fn enter_notify_event(&self, e: &WidgetEvent) -> bool {
        if let Ok(o) = self.owner() { o.retain(o.crossing_handle(&e.event, true)); }
        false
    }
    fn leave_notify_event(&self, e: &WidgetEvent) -> bool {
        if let Ok(o) = self.owner() { o.retain(o.crossing_handle(&e.event, false)); }
        false
    }
    fn map<'a>(&'a self, _: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(async move { self.owner()?.map_native().await }) }
    fn unmap<'a>(&'a self, _: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(async move { self.owner()?.unmap_native().await }) }
    fn unrealize<'a>(&'a self, _: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(async move { self.owner()?.unrealize_native().await }) }
    fn direction_changed(&self, w: &WidgetState, _: WidgetLayoutDirection) {
        if let Ok(o) = self.owner() { o.reverse_css_children(); }
        let _ = w.queue_resize();
    }
    fn focus(&self, req: &WidgetFocusRequest) -> Result<bool, WidgetError> {
        self.owner().map_or(Ok(false), |p| p.focus_class(req.direction))
    }
    fn key_press_event(&self, e: &WidgetEvent) -> bool {
        if e.widget.key_event_default(e) { return true; }
        self.owner().ok().is_some_and(|p| p.key_action(&e.event).unwrap_or_else(|err| { p.inner.focus_error.replace(Some(err)); false }))
    }
}

fn paint_margin_box(ctx: &WidgetDrawContext, bounds: PixelRect, style: CssComputedStyle) -> Result<(), ToolkitError> {
    let m = style.margin;
    let w = u32::try_from((i64::from(bounds.width()) - m.horizontal()).max(0)).map_err(paint_err)?;
    let h = u32::try_from((i64::from(bounds.height()) - m.vertical()).max(0)).map_err(paint_err)?;
    if w == 0 || h == 0 { return Ok(()); }
    let area = PixelRect::new(bounds.x() + i64::from(m.left), bounds.y() + i64::from(m.top), w, h).map_err(paint_err)?;
    paint_css_box(&style, ctx, area).map_err(paint_err)
}

impl WidgetObject for Paned {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn add_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        let added = if self.child(PanedSlot::First).is_none() { self.add_first(child.clone()) }
            else if self.child(PanedSlot::Second).is_none() { self.add_second(child.clone()) }
            else { Err(layout_err(ErrorKind::AlreadyAttached, "paned: occupied slot")) };
        added.map(drop).map_err(ToolkitError::class)
    }
    fn remove_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        let target = child.widget_state();
        let id = [PanedSlot::First, PanedSlot::Second].into_iter()
            .filter_map(|s| self.child(s))
            .find(|c| c.widget.shares_state_with(&target))
            .map(|c| c.id)
            .ok_or(ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "widget child removal: not child"))?;
        self.remove(id).map_err(ToolkitError::class)
    }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        let st = self.inner.state.borrow();
        collect_show_all_children(st.snapshot.children.iter().flatten().map(|c| &c.object))
    }
}

fn collect_panes(body: &OwnedWidget, panes: &mut Vec<Paned>) -> Result<(), ToolkitError> {
    let w = body.widget_state();
    if w.is_destroyed() || !w.get_realized() { return Ok(()); }
    let Some(paned) = body.downcast_ref::<Paned>() else {
        for c in body.all_children()? { collect_panes(&c, panes)?; }
        return Ok(());
    };
    let s = paned.snapshot();
    if let Some(c) = &s.children[PanedSlot::First.index()] { collect_panes(&c.object, panes)?; }
    panes.push(paned.clone());
    if let Some(c) = &s.children[PanedSlot::Second.index()] { collect_panes(&c.object, panes)?; }
    Ok(())
}

#[cfg(test)]
#[path = "../drawing_tests/unit/paned_drag.rs"]
mod drag_tests;
