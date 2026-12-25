//! Module: hex_toolkit.revealer
//! Purpose: Own a concrete child and GTK-derived caller-clock reveal transitions.

use crate::container::{
    create_widget_child_window, destroy_widget_child_window, draw_container_children,
    realize_own_window, wait_window,
};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_event::GdkEventMask;
use crate::gdk_window::GdkWindow;
use crate::geometry::{GdkRectangle, PixelRect};
use crate::identity::OwnerId;
use crate::layout::RequestedSize;
use crate::revealer_layout::{
    RevealerAllocation, RevealerChildMeasureSpec, RevealerLayoutStyle, RevealerMeasureContext,
    RevealerMeasureQuery, RevealerPadding,
};
use crate::signal::{HandlerId, Signal};
use crate::widget::{
    PropertyChange, WidgetChange, WidgetClass, WidgetDraw, WidgetError, WidgetNativeClassFuture,
    WidgetParentTransition, WidgetState, WidgetTickId,
};
use crate::widget_layout::{
    WidgetAxisSize, WidgetLayoutAxis, WidgetLayoutDirection, WidgetRequestMode,
};
use crate::widget_object::{OwnedWidget, WidgetObject};
use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::{Rc, Weak};

pub const DEFAULT_REVEALER_DURATION_MS: u32 = 250;
pub const REVEALER_NANOSECONDS_PER_MILLISECOND: u64 = 1_000_000;
pub const REVEALER_OPACITY_STEPS: u8 = u8::MAX;
const COMPLETE_REVEALER_ITERATION: f64 = 1.0;
const NANOS_PER_MICROSECOND: u64 = 1000;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RevealerTransitionType {
    None,
    Crossfade,
    SlideRight,
    SlideLeft,
    SlideUp,
    #[default]
    SlideDown,
}

impl RevealerTransitionType {
    pub const fn effective(self, direction: WidgetLayoutDirection) -> Self {
        match (self, direction) {
            (Self::SlideLeft, WidgetLayoutDirection::RightToLeft) => Self::SlideRight,
            (Self::SlideRight, WidgetLayoutDirection::RightToLeft) => Self::SlideLeft,
            _ => self,
        }
    }
}

crate::define_property_enum! {
    pub enum RevealerProperty {
        TransitionType => "transition-type",
        TransitionDuration => "transition-duration",
        RevealChild => "reveal-child",
        @readonly
        ChildRevealed => "child-revealed",
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RevealerPropertyValue {
    Transition(RevealerTransitionType),
    Milliseconds(u32),
    Boolean(bool),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RevealerProperties {
    pub transition_type: RevealerTransitionType,
    pub transition_duration_ms: u32,
    pub reveal_child: bool,
}

impl Default for RevealerProperties {
    fn default() -> Self {
        Self { transition_type: RevealerTransitionType::default(), transition_duration_ms: DEFAULT_REVEALER_DURATION_MS, reveal_child: false }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RevealerPropertyNotification {
    pub property: RevealerProperty,
    pub previous: RevealerPropertyValue,
    pub current: RevealerPropertyValue,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RevealerChildId { owner: OwnerId, sequence: u64 }

#[derive(Clone)]
pub struct RevealerChildSnapshot {
    pub id: RevealerChildId,
    pub object: OwnedWidget,
    pub widget: WidgetState,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RevealerAnimationSnapshot {
    pub source_position: f64,
    pub duration_ns: u64,
    pub first_frame_ns: Option<u64>,
    pub last_frame_ns: Option<u64>,
    pub iteration: f64,
}

#[derive(Clone)]
pub struct RevealerSnapshot {
    pub revision: u64,
    pub child: Option<RevealerChildSnapshot>,
    pub transition: RevealerTransitionType,
    pub duration_ms: u32,
    pub direction: WidgetLayoutDirection,
    pub mapped: bool,
    pub animations_enabled: bool,
    pub position: f64,
    pub target_position: f64,
    pub child_visible: bool,
    pub opacity: f64,
    pub animation: Option<RevealerAnimationSnapshot>,
    pub allocation: Option<RevealerAllocation>,
}

impl RevealerSnapshot {
    pub fn reveal_child(&self) -> bool { self.target_position != 0.0 }
    pub fn child_revealed(&self) -> bool { (self.position == self.target_position) == self.reveal_child() }
    pub fn effective_transition(&self) -> RevealerTransitionType { self.transition.effective(self.direction) }
    pub fn property(&self, prop: RevealerProperty) -> RevealerPropertyValue {
        match prop {
            RevealerProperty::TransitionType => RevealerPropertyValue::Transition(self.transition),
            RevealerProperty::TransitionDuration => RevealerPropertyValue::Milliseconds(self.duration_ms),
            RevealerProperty::RevealChild => RevealerPropertyValue::Boolean(self.reveal_child()),
            RevealerProperty::ChildRevealed => RevealerPropertyValue::Boolean(self.child_revealed()),
        }
    }
    fn same_values(&self, o: &Self) -> bool {
        self.child.as_ref().map(|c| c.id) == o.child.as_ref().map(|c| c.id)
            && self.transition == o.transition && self.duration_ms == o.duration_ms
            && self.direction == o.direction && self.mapped == o.mapped
            && self.animations_enabled == o.animations_enabled && self.position == o.position
            && self.target_position == o.target_position && self.child_visible == o.child_visible
            && self.opacity == o.opacity && self.animation == o.animation && self.allocation == o.allocation
    }
}

struct State {
    owner: OwnerId,
    next_child: u64,
    last_observed_ns: Option<u64>,
    snapshot: RevealerSnapshot,
    child_handler: Option<HandlerId>,
}

#[doc(hidden)]
pub struct Inner {
    widget: WidgetState,
    state: RefCell<State>,
    property_notified: Signal<RevealerPropertyNotification>,
    base_handler: Cell<Option<HandlerId>>,
    mapping_handler: Cell<Option<HandlerId>>,
    tick: Cell<Option<WidgetTickId>>,
    creating_tick: Cell<bool>,
    bin_window: RefCell<Option<GdkWindow>>,
    class_error: RefCell<Option<ToolkitError>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(t) = self.tick.take() { self.widget.remove_tick_callback(t); }
        if let Some(h) = self.mapping_handler.take() { self.widget.disconnect_mapping_changed(h); }
        if let Some(h) = self.base_handler.take() { self.widget.disconnect_changed(h); }
        let st = self.state.get_mut();
        if let Some(c) = &st.snapshot.child {
            if let Some(h) = st.child_handler.take() { c.widget.disconnect_changed(h); }
            c.widget.release_container_parent(st.owner);
        }
    }
}

#[derive(Clone)]
pub struct Revealer { inner: Rc<Inner> }

crate::impl_rc_handle!(Revealer => Inner, inner);
pub type WeakRevealer = crate::handle::WeakHandle<Revealer>;

impl Default for Revealer { fn default() -> Self { Self::new() } }

impl WidgetObject for Revealer {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn add_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        if self.child().is_some() {
            return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::InvalidArgument, "widget child addition: refused"));
        }
        self.set_child(Some(child.clone())).map_err(ToolkitError::class)
    }
    fn remove_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        let id = self.child()
            .filter(|e| e.widget.shares_state_with(&child.widget_state())).map(|e| e.id)
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "widget child removal: not child"))?;
        self.remove(id).map_err(ToolkitError::class)
    }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        let st = self.inner.state.borrow();
        crate::widget_object::collect_show_all_children(st.snapshot.child.iter().map(|c| &c.object))
    }
}

#[derive(Default)]
struct Intents { resize: bool, draw: bool, child_revealed: bool, assign_visibility: bool }

fn assign_position(snap: &mut RevealerSnapshot, position: f64) -> Intents {
    snap.position = position;
    snap.child_visible = snap.child.is_some() && (position != 0.0 || snap.target_position != 0.0);
    let crossfade = snap.effective_transition() == RevealerTransitionType::Crossfade;
    if crossfade {
        let steps = f64::from(REVEALER_OPACITY_STEPS);
        snap.opacity = (position * steps).round() / steps;
    }
    snap.allocation = None;
    Intents { resize: !crossfade, draw: crossfade, child_revealed: position == snap.target_position, assign_visibility: true }
}

fn capture_shared_visibility(snap: &mut RevealerSnapshot) {
    let cur = snap.child.as_ref().is_some_and(|c| c.widget.is_child_visible());
    if snap.child_visible != cur { snap.child_visible = cur; snap.allocation = None; }
}

fn commit_visibility(owner: OwnerId, snap: &RevealerSnapshot) -> Result<Option<(WidgetState, PropertyChange<bool>)>, ToolkitError> {
    match &snap.child {
        Some(c) => Ok(c.widget.commit_child_visible_for_parent(owner, snap.child_visible)?.map(|ch| (c.widget.clone(), ch))),
        None => Ok(None),
    }
}

struct RevealerWidgetClass(Weak<Inner>);
impl RevealerWidgetClass {
    fn revealer(&self) -> Option<Revealer> { self.0.upgrade().map(|inner| Revealer { inner }) }
    fn measure(&self, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize {
        let Some(r) = self.revealer() else { return WidgetAxisSize { minimum: 0, natural: 0 }; };
        r.class_measure(axis, for_size).unwrap_or_else(|e| {
            r.inner.class_error.replace(Some(e));
            WidgetAxisSize { minimum: -1, natural: -1 }
        })
    }
}

impl WidgetClass for RevealerWidgetClass {
    fn get_request_mode(&self, _: &WidgetState) -> WidgetRequestMode {
        self.revealer().and_then(|r| r.child()).and_then(|c| c.widget.request_mode().ok())
            .unwrap_or(WidgetRequestMode::ConstantSize)
    }
    fn get_preferred_width(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Horizontal, -1) }
    fn get_preferred_height(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Vertical, -1) }
    fn get_preferred_width_for_height(&self, _: &WidgetState, h: i32) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Horizontal, h) }
    fn get_preferred_height_for_width(&self, _: &WidgetState, w: i32) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Vertical, w) }
    fn realize(&self, _: &WidgetState) -> Result<(), ToolkitError> {
        self.revealer().ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Native, "widget native: wrong window"))?.realize_native()
    }
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(w.map_container_default()) }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(w.unmap_container_default()) }
    fn unrealize<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            if let Some(bin) = self.revealer().and_then(|r| r.inner.bin_window.take()) {
                destroy_widget_child_window(w, &bin).await?;
            }
            w.unrealize_default().await
        })
    }
    fn size_allocate(&self, w: &WidgetState, alloc: GdkRectangle, _: i32) -> Result<(), ToolkitError> {
        w.set_allocation(alloc)?;
        let r = self.revealer().ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation"))?;
        r.allocate_class(alloc).inspect_err(|e| {
            r.inner.class_error.replace(Some(ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", e.to_string()))));
        })
    }
    fn draw_checked(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> { draw_container_children(draw) }
}

fn measure_failure(e: impl fmt::Display) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Layout, ErrorKind::InvalidArgument, format!("revealer measure: provider rejected: {:?}", e.to_string()))
}

fn query_child(q: &RevealerMeasureQuery) -> Result<RequestedSize, ToolkitError> {
    let child = q.object.upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::NotFound, "revealer measure: missing child"))?;
    let fs = match q.for_size { Some(s) => i32::try_from(s).map_err(measure_failure)?, None => -1 };
    let sz = child.widget_state().preferred_axis(q.axis, fs).map_err(measure_failure)?;
    let nat = u32::try_from(sz.natural.max(0)).map_err(measure_failure)?;
    let min = u32::try_from(sz.minimum.max(0)).map_err(measure_failure)?;
    RequestedSize::new(min.min(nat), nat)
}

fn pixel_rectangle(r: PixelRect) -> Result<GdkRectangle, ToolkitError> {
    let n = |v: i64| i32::try_from(v).map_err(|_| ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request"));
    Ok(GdkRectangle { x: n(r.x())?, y: n(r.y())?, width: n(i64::from(r.width()))?, height: n(i64::from(r.height()))? })
}

impl Revealer {
    pub fn new() -> Self { Self::with_properties(RevealerProperties::default()) }

    pub fn with_properties(props: RevealerProperties) -> Self {
        let pos = if props.reveal_child { 1.0 } else { 0.0 };
        let rev = Self {
            inner: Rc::new_cyclic(|weak| Inner {
                widget: WidgetState::with_builtin_class(Rc::new(RevealerWidgetClass(weak.clone())), "GtkRevealer", "revealer"),
                state: RefCell::new(State {
                    owner: OwnerId::new(), next_child: 0, last_observed_ns: None, child_handler: None,
                    snapshot: RevealerSnapshot {
                        revision: 0, child: None, transition: props.transition_type,
                        duration_ms: props.transition_duration_ms, direction: WidgetLayoutDirection::LeftToRight,
                        mapped: false, animations_enabled: true, position: pos, target_position: pos,
                        child_visible: false, opacity: 1.0, animation: None, allocation: None,
                    },
                }),
                property_notified: Signal::new(),
                base_handler: Cell::new(None), mapping_handler: Cell::new(None),
                tick: Cell::new(None), creating_tick: Cell::new(false),
                bin_window: RefCell::new(None), class_error: RefCell::new(None),
            }),
        };
        rev.widget().set_has_window(true).expect("fresh unrealized revealer");
        let body = rev.downgrade();
        rev.widget().set_owned_body_capture(move || body.upgrade().map(OwnedWidget::new)).expect("fresh concrete body capture");
        let w1 = rev.downgrade();
        let h1 = rev.inner.widget.connect_changed(move |c| {
            let Some(r) = w1.upgrade() else { return; };
            match c {
                WidgetChange::Destroyed => r.destroy_child(),
                WidgetChange::Visible(ch) if !ch.current => { let _ = r.set_mapped(false); }
                _ => {}
            }
        }).expect("new revealer state is live");
        rev.inner.base_handler.set(Some(h1));
        let w2 = rev.downgrade();
        let h2 = rev.widget().connect_mapping_changed(move |c| {
            if let Some(r) = w2.upgrade() { let _ = r.set_mapped(c.current); }
        }).expect("fresh revealer mapping observer");
        rev.inner.mapping_handler.set(Some(h2));
        rev
    }

    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn downgrade(&self) -> WeakRevealer { crate::handle::RcHandle::downgrade(self) }
    pub fn take_class_error(&self) -> Option<ToolkitError> { self.inner.class_error.borrow_mut().take() }
    pub fn current_revision(&self) -> u64 { self.inner.state.borrow().snapshot.revision }
    pub fn last_observed_time_ns(&self) -> Option<u64> { self.inner.state.borrow().last_observed_ns }
    pub fn reveal_child(&self) -> bool { self.inner.state.borrow().snapshot.reveal_child() }
    pub fn child_revealed(&self) -> bool { self.inner.state.borrow().snapshot.child_revealed() }
    pub fn transition_type(&self) -> RevealerTransitionType { self.inner.state.borrow().snapshot.transition }
    pub fn transition_duration(&self) -> u32 { self.inner.state.borrow().snapshot.duration_ms }
    pub fn child(&self) -> Option<RevealerChildSnapshot> { self.inner.state.borrow().snapshot.child.clone() }

    pub fn snapshot(&self) -> RevealerSnapshot {
        let mut s = self.inner.state.borrow().snapshot.clone();
        capture_shared_visibility(&mut s);
        s
    }

    fn live(&self) -> Result<(), ToolkitError> {
        if self.inner.widget.is_destroyed() {
            Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed"))
        } else { Ok(()) }
    }
    fn animating(&self) -> bool { self.inner.state.borrow().snapshot.animation.is_some() }

    fn class_context(&self) -> Result<RevealerMeasureContext, ToolkitError> {
        let w = self.widget();
        let se = |e: ToolkitError| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Style, format!("widget class: style: {e:?}"));
        let pad = w.get_style_context().map_err(se)?.capture().map_err(se)?.computed().padding;
        let edge = |v: u32| u16::try_from(v).map_err(|_| ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request"));
        let style = RevealerLayoutStyle {
            padding: RevealerPadding { left: edge(pad.left)?, right: edge(pad.right)?, top: edge(pad.top)?, bottom: edge(pad.bottom)? },
            bin_border_width: w.automatic_container_border_width(),
        };
        let spec = match self.child() {
            Some(c) => Some(RevealerChildMeasureSpec { id: c.id, mode: c.widget.request_mode()? }),
            None => None,
        };
        RevealerMeasureContext::new(self, spec, style)
            .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", Box::new(e))))
    }

    fn class_measure(&self, axis: WidgetLayoutAxis, for_size: i32) -> Result<WidgetAxisSize, ToolkitError> {
        let sz = self.class_context()?.measure(axis, u32::try_from(for_size).ok(), &mut query_child)
            .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", Box::new(e))))?;
        let ext = |v: u32| i32::try_from(v).map_err(|_| ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request"));
        Ok(WidgetAxisSize { minimum: ext(sz.minimum())?, natural: ext(sz.natural())? })
    }

    fn class_allocation(&self, a: GdkRectangle) -> Result<RevealerAllocation, ToolkitError> {
        let de = |e: ToolkitError| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", Box::new(e)));
        let bounds = PixelRect::new(i64::from(a.x), i64::from(a.y), a.width.max(0) as u32, a.height.max(0) as u32).map_err(de)?;
        self.class_context()?.allocate(bounds, &mut query_child).map_err(de)
    }

    fn realize_native(&self) -> Result<(), ToolkitError> {
        let w = self.widget();
        let layout = self.class_allocation(w.allocation())?;
        let view = realize_own_window(&w, GdkEventMask::EXPOSURE)?;
        let bin = create_widget_child_window(&w, &view, pixel_rectangle(layout.bin)?, GdkEventMask::EXPOSURE, false)?;
        self.inner.bin_window.replace(Some(bin.clone()));
        if let Some(c) = self.child().filter(|c| !c.widget.get_realized()) {
            c.widget.set_parent_window(Some(bin.clone()))?;
        }
        wait_window(&bin, bin.show())
    }

    fn allocate_class(&self, alloc: GdkRectangle) -> Result<(), ToolkitError> {
        let layout = self.class_allocation(alloc)?;
        if let (Some(c), Some(r)) = (self.child(), layout.child) {
            if c.widget.is_visible() {
                let mut r = pixel_rectangle(r)?;
                r.x = 0; r.y = 0;
                c.widget.size_allocate(r)?;
            }
        }
        let w = self.widget();
        if !w.get_realized() || w.in_raster_toplevel() { return Ok(()); }
        let nat = |e: ToolkitError| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Native, format!("widget class: native: {:?}", Box::new(e)));
        let view = w.get_window().ok_or_else(|| nat(ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window")))?;
        if w.get_mapped() {
            let vis = alloc.width > 0 && alloc.height > 0;
            let shown = wait_window(&view, view.is_visible()).map_err(nat)?;
            if !vis && shown { wait_window(&view, view.hide()).map_err(nat)?; }
            else if vis && !shown { wait_window(&view, view.show()).map_err(nat)?; }
        }
        wait_window(&view, view.move_resize(f64::from(alloc.x), f64::from(alloc.y), f64::from(alloc.width), f64::from(alloc.height))).map_err(nat)?;
        let bin = self.inner.bin_window.borrow().clone();
        if let Some(bin) = bin {
            let b = pixel_rectangle(layout.bin)?;
            wait_window(&bin, bin.move_resize(f64::from(b.x), f64::from(b.y), f64::from(b.width), f64::from(b.height))).map_err(nat)?;
        }
        Ok(())
    }

    fn commit(&self, edit: impl FnOnce(&mut RevealerSnapshot) -> Intents) -> Result<(), ToolkitError> {
        self.live()?;
        let (before, after, intents, visibility) = {
            let mut st = self.inner.state.borrow_mut();
            let before = st.snapshot.clone();
            let mut after = before.clone();
            capture_shared_visibility(&mut after);
            let intents = edit(&mut after);
            let changed = !before.same_values(&after);
            if changed { after.revision = before.revision.wrapping_add(1); }
            let vis = if intents.assign_visibility || before.child_visible != after.child_visible {
                commit_visibility(st.owner, &after)?
            } else { None };
            if changed { st.snapshot = after.clone(); }
            (before, after, intents, vis)
        };
        let w = self.widget();
        let inv = (|| {
            if before.opacity != after.opacity { w.set_opacity(after.opacity); }
            if intents.resize { w.queue_resize()?; }
            if intents.draw { w.queue_draw()?; }
            self.synchronize_tick()
        })();
        if before.target_position != after.target_position { self.notify_property(RevealerProperty::RevealChild, &before, &after); }
        if let Some((cw, ch)) = visibility { cw.emit_child_visible_change(ch); }
        if before.transition != after.transition { self.notify_property(RevealerProperty::TransitionType, &before, &after); }
        if before.duration_ms != after.duration_ms { self.notify_property(RevealerProperty::TransitionDuration, &before, &after); }
        if intents.child_revealed { self.notify_property(RevealerProperty::ChildRevealed, &before, &after); }
        inv
    }

    fn notify_property(&self, prop: RevealerProperty, before: &RevealerSnapshot, after: &RevealerSnapshot) {
        self.widget().notify_property(prop.name());
        self.inner.property_notified.emit(&RevealerPropertyNotification {
            property: prop, previous: before.property(prop), current: after.property(prop),
        });
    }

    fn observe_child_visibility(&self, id: RevealerChildId) -> Result<(), ToolkitError> {
        let cur = self.inner.state.borrow().snapshot.child.as_ref().filter(|c| c.id == id)
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::NotFound, "revealer: missing child"))?
            .widget.is_child_visible();
        self.commit(|s| {
            if s.child_visible != cur { s.child_visible = cur; s.allocation = None; }
            Intents::default()
        })
    }

    pub fn set_child(&self, object: Option<OwnedWidget>) -> Result<(), ToolkitError> {
        self.live()?;
        let widget = object.as_ref().map(OwnedWidget::widget_state);
        let current = self.child();
        let same = match (current.as_ref(), widget.as_ref()) {
            (None, None) => true,
            (Some(old), Some(w)) => old.widget.shares_state_with(w),
            _ => false,
        };
        if same { return Ok(()); }
        let mut transitions = Vec::new();
        if let Some(old) = current.as_ref().filter(|c| !c.widget.is_destroyed()) {
            transitions.push(old.widget.prepare_parent_transition(None)?);
        }
        if let Some(w) = &widget { transitions.push(w.prepare_parent_transition(Some(&self.widget()))?); }
        let removed_visible = current.as_ref().is_some_and(|c| c.widget.is_visible());
        let (new_child, detached, handler, visibility) = {
            let mut st = self.inner.state.borrow_mut();
            let seq = st.next_child + u64::from(object.is_some());
            let child = match (object, widget) {
                (Some(o), Some(w)) => Some(RevealerChildSnapshot { id: RevealerChildId { owner: st.owner, sequence: seq }, object: o, widget: w }),
                _ => None,
            };
            let new_h = match &child { Some(c) => Some(self.adopt(st.owner, c)?), None => None };
            let before = st.snapshot.clone();
            let mut after = before.clone();
            after.child_visible = child.is_some() && after.position != 0.0;
            after.child = child;
            let vis = commit_visibility(st.owner, &after)?;
            let old_h = st.child_handler.take();
            if let Some(old) = &before.child { old.widget.release_container_parent(st.owner); }
            after.revision = before.revision.wrapping_add(1);
            after.allocation = None;
            st.next_child = seq;
            st.child_handler = new_h;
            let new_c = after.child.clone();
            st.snapshot = after;
            (new_c, before.child, old_h, vis)
        };
        if let (Some(c), Some(h)) = (&detached, handler) { c.widget.disconnect_changed(h); }
        drop(detached);
        let bin = self.inner.bin_window.borrow().clone();
        if let (Some(bin), Some(c)) = (bin, &new_child) {
            if !c.widget.get_realized() {
                c.widget.set_parent_window(Some(bin)).map_err(|_| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Native, "revealer: native"))?;
            }
        }
        self.publish_parent_change(transitions, visibility, removed_visible)
    }

    fn adopt(&self, owner: OwnerId, child: &RevealerChildSnapshot) -> Result<HandlerId, ToolkitError> {
        child.widget.claim_container_parent(owner, &self.inner.widget)?;
        let id = child.id;
        let weak = self.downgrade();
        child.widget.connect_changed(move |c| {
            let Some(r) = weak.upgrade() else { return; };
            let _ = match c {
                WidgetChange::Destroyed => r.remove(id),
                WidgetChange::ChildVisible(_) => r.observe_child_visibility(id),
                _ => Ok(()),
            };
        }).map_err(|e| { child.widget.release_container_parent(owner); e })
    }

    pub fn remove(&self, id: RevealerChildId) -> Result<(), ToolkitError> {
        self.live()?;
        let child = {
            let st = self.inner.state.borrow();
            if id.owner != st.owner { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "revealer: foreign child")); }
            st.snapshot.child.as_ref().filter(|c| c.id == id)
                .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::NotFound, "revealer: missing child"))?.widget.clone()
        };
        let transition = if child.is_destroyed() { None } else { Some(child.prepare_parent_transition(None)?) };
        let removed_visible = child.is_visible();
        let handler = {
            let mut st = self.inner.state.borrow_mut();
            child.release_container_parent(st.owner);
            let h = st.child_handler.take();
            st.snapshot.child = None;
            st.snapshot.child_visible = false;
            st.snapshot.allocation = None;
            st.snapshot.revision = st.snapshot.revision.wrapping_add(1);
            h
        };
        if let Some(h) = handler { child.disconnect_changed(h); }
        self.publish_parent_change(transition.into_iter().collect(), None, removed_visible)
    }

    fn publish_parent_change(
        &self,
        transitions: Vec<WidgetParentTransition>,
        visibility: Option<(WidgetState, PropertyChange<bool>)>,
        removed_visible: bool,
    ) -> Result<(), ToolkitError> {
        for t in transitions { t.publish_now()?; }
        if let Some((w, ch)) = visibility { w.emit_child_visible_change(ch); }
        if removed_visible { self.widget().queue_resize()?; }
        Ok(())
    }

    pub fn set_reveal_child(&self, reveal: bool) -> Result<(), ToolkitError> {
        self.live()?;
        let target = if reveal { 1.0 } else { 0.0 };
        let (before, after) = {
            let mut st = self.inner.state.borrow_mut();
            if st.snapshot.target_position == target { return Ok(()); }
            let before = st.snapshot.clone();
            let mut after = before.clone();
            capture_shared_visibility(&mut after);
            after.target_position = target;
            after.revision = before.revision.wrapping_add(1);
            st.snapshot = after.clone();
            (before, after)
        };
        self.notify_property(RevealerProperty::RevealChild, &before, &after);
        let animations = self.widget().setting_boolean("gtk-enable-animations", true);
        self.commit(|s| {
            if s.mapped && s.animations_enabled && animations && s.duration_ms != 0 && s.effective_transition() != RevealerTransitionType::None {
                s.allocation = None;
                s.animation = Some(RevealerAnimationSnapshot {
                    source_position: s.position,
                    duration_ns: u64::from(s.duration_ms) * REVEALER_NANOSECONDS_PER_MILLISECOND,
                    first_frame_ns: None, last_frame_ns: None, iteration: 0.0,
                });
                Intents::default()
            } else { assign_position(s, target) }
        })
    }

    pub fn advance_frame(&self, now_ns: u64) -> Result<(), ToolkitError> {
        self.live()?;
        {
            let mut st = self.inner.state.borrow_mut();
            if st.last_observed_ns.is_some_and(|prev| now_ns < prev) {
                return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "revealer: time went backwards"));
            }
            st.last_observed_ns = Some(now_ns);
        }
        self.commit(|after| {
            let Some(mut anim) = after.animation else { return Intents::default(); };
            match anim.last_frame_ns {
                Some(prev) => anim.iteration += (now_ns - prev) as f64 / anim.duration_ns.max(1) as f64,
                None => anim.first_frame_ns = Some(now_ns),
            }
            anim.last_frame_ns = Some(now_ns);
            let off = anim.iteration.clamp(0.0, COMPLETE_REVEALER_ITERATION) - COMPLETE_REVEALER_ITERATION;
            let ease = off * off * off + COMPLETE_REVEALER_ITERATION;
            let pos = anim.source_position + ease * (after.target_position - anim.source_position);
            after.animation = (anim.iteration <= COMPLETE_REVEALER_ITERATION).then_some(anim);
            assign_position(after, pos)
        })
    }

    pub fn set_transition_duration(&self, duration_ms: u32) {
        let _ = self.commit(|s| { s.duration_ms = duration_ms; Intents::default() });
    }
    pub fn set_transition_type(&self, t: RevealerTransitionType) -> Result<(), ToolkitError> {
        self.commit(|s| {
            let changed = std::mem::replace(&mut s.transition, t) != t;
            if changed { s.allocation = None; }
            Intents { resize: changed, ..Intents::default() }
        })
    }
    pub fn set_direction(&self, d: WidgetLayoutDirection) -> Result<(), ToolkitError> {
        self.commit(|s| {
            let changed = std::mem::replace(&mut s.direction, d) != d;
            if changed { s.allocation = None; }
            Intents { resize: changed, ..Intents::default() }
        })
    }
    pub fn set_animations_enabled(&self, enabled: bool) -> Result<(), ToolkitError> {
        self.commit(|s| { s.animations_enabled = enabled; Intents::default() })
    }
    pub fn set_mapped(&self, mapped: bool) -> Result<(), ToolkitError> {
        self.live()?;
        if mapped && !self.inner.widget.is_visible() {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "revealer: cannot map hidden"));
        }
        self.commit(|s| {
            if s.mapped == mapped { return Intents::default(); }
            s.mapped = mapped;
            s.allocation = None;
            if mapped { return Intents::default(); }
            s.animation = None;
            let target = s.target_position;
            if s.position != target { assign_position(s, target) } else { Intents::default() }
        })
    }

    pub(crate) fn commit_allocation(&self, expected_revision: u64, allocation: RevealerAllocation) -> Result<(), ToolkitError> {
        if self.current_revision() != expected_revision {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "revealer: obsolete snapshot"));
        }
        self.commit(|s| { s.allocation = Some(allocation); Intents::default() })
    }

    crate::signal_methods! {
        pub connect connect_property_notified(&RevealerPropertyNotification) => [inner.property_notified];
        pub disconnect disconnect_property_notified => [inner.property_notified];
    }

    fn destroy_child(&self) {
        let (child, handler) = {
            let mut st = self.inner.state.borrow_mut();
            let child = st.snapshot.child.take();
            st.snapshot.child_visible = false;
            st.snapshot.mapped = false;
            st.snapshot.animation = None;
            st.snapshot.revision = st.snapshot.revision.wrapping_add(1);
            let h = st.child_handler.take();
            if let Some(c) = &child { c.widget.release_container_parent(st.owner); }
            (child, h)
        };
        if let Some(c) = child {
            if let Some(h) = handler { c.widget.disconnect_changed(h); }
            c.widget.destroy();
        }
    }

    fn synchronize_tick(&self) -> Result<(), ToolkitError> {
        if !self.animating() || self.widget().is_destroyed() {
            if let Some(t) = self.inner.tick.take() { self.widget().remove_tick_callback(t); }
            return Ok(());
        }
        if self.inner.tick.get().is_some() || self.inner.creating_tick.replace(true) { return Ok(()); }
        let weak = self.downgrade();
        let tick = self.widget().add_tick_callback(move |ev| {
            let Some(r) = weak.upgrade() else { return false; };
            if let Some(t) = ev.clock.get_frame_time().ok().and_then(|t| u64::try_from(t).ok()?.checked_mul(NANOS_PER_MICROSECOND)) {
                let _ = r.advance_frame(t);
            }
            let active = !r.widget().is_destroyed() && r.animating();
            if !active { r.inner.tick.set(None); }
            active
        });
        self.inner.creating_tick.set(false);
        let tick = tick?;
        if !self.widget().is_destroyed() && self.animating() { self.inner.tick.set(Some(tick)); }
        else { self.widget().remove_tick_callback(tick); }
        Ok(())
    }
}
