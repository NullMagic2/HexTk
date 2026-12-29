//! Module: hex_toolkit.scrolled_window
//! Purpose: Compose scrolling content, scrollbar bodies, their layout, painting and windows.

use crate::adjustment::Adjustment;
use crate::box_layout::BoxOrientation;
use crate::color::GdkRgba;
use crate::container::{
    Container, ContainerClass, ContainerClassMetadata, CssBoxExtents,
    adjust_container_baseline_allocation, adjust_container_baseline_request,
    adjust_container_size_allocation, adjust_container_size_request, create_widget_child_window,
    destroy_widget_child_window, draw_container_children, draw_css_box, draw_css_style_box,
    realize_own_window, wait_window,
};
use crate::context::RuntimeTimer;
use crate::css::CssComputedStyle;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::event_controller::{ControllerError, EventController, EventControllerClass, PropagationPhase};
use crate::frame_pacing::GdkFrameClock;
use crate::gdk_device::{GdkDevice, GdkInputSource};
use crate::gdk_event::{
    GDK_BUTTON1_MASK, GDK_BUTTON2_MASK, GDK_BUTTON3_MASK, GdkCrossingMode, GdkEvent, GdkEventMask,
    GdkEventPayload, GdkEventPoint, GdkEventType, GdkNotifyType, GdkScrollDirection,
};
use crate::gdk_window::GdkWindow;
use crate::geometry::{GdkRectangle, GeometryError, PixelRect};
use crate::gesture::{
    DEFAULT_GESTURE_DISTANCE, EventSequenceState, Gesture, GestureDrag, GestureLongPress,
    GesturePan, GestureSwipe,
};
use crate::identity::OwnerId;
use crate::layout::MAX_PIXEL_COUNT;
use crate::range::{RangeAction, RangeTextDirection};
use crate::scrollbar::{Scrollbar, ScrollbarChangeKind};
use crate::settings::{DEFAULT_OVERLAY_SCROLLING, OVERLAY_SCROLLING_SETTING, Settings};
use crate::signal::{HandlerId, Signal};
use crate::style_values::StyleValue;
use crate::viewport::{Viewport, ViewportAllocation, ViewportScrollPolicy, ViewportScrollUnit};
use crate::widget::{
    WidgetChange, WidgetClass, WidgetDraw, WidgetDrawContext, WidgetError, WidgetEvent,
    WidgetFocusRequest, WidgetNativeClassFuture, WidgetState, WidgetTickId,
};
use crate::widget_box::WidgetBox;
use crate::widget_layout::{
    FrameShadowType, UNSET_WIDGET_SIZE_REQUEST, WidgetAxisAllocation, WidgetAxisSize,
    WidgetBaselines, WidgetLayoutAxis, WidgetLayoutDirection, WidgetRequestMode,
};
use crate::widget_object::{OwnedWidget, WeakOwnedWidget, WidgetAncestryGuard, WidgetObject};
use crate::widget_paint::WidgetPaintPadding;
use crate::widget_path::WidgetPathState;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

pub const SCROLLED_WINDOW_VISIBILITY_RETRY_THRESHOLD: usize = 3;
pub const MIN_SCROLLED_WINDOW_VIEW_EXTENT: u32 = 1;
pub const UNSET_SCROLLED_WINDOW_CONTENT_SIZE: i32 = -1;
const OVERSHOOT_DISTANCE: f64 = crate::kinetic_scroll::OVERSHOOT_DISTANCE;
pub const SCROLLED_WINDOW_SCROLLBAR_SPACING_PROPERTY: &str = "scrollbar-spacing";
pub const DEFAULT_SCROLLED_WINDOW_SCROLLBAR_SPACING: u32 = 3;

const UNDERSHOOT_SIZE: u32 = 40;
const ANIMATION_DURATION_MS: u32 = 200;
const ANIMATION_SETTING: &str = "gtk-enable-animations";
const INDICATOR_FADE_OUT_DELAY: Duration = Duration::from_millis(2000);
const INDICATOR_FADE_OUT_TIME_MS: u64 = 500;
const INDICATOR_FADE_OUT_DURATION_US: f64 = 1_000_000.0;
const INDICATOR_HOVER_DELAY_MS: u64 = 30;
const SCROLL_CAPTURE_THRESHOLD_MS: u32 = 150;
const SCROLL_DECELERATION_DELAY_MS: u64 = 50;

fn sw_err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Window, kind, msg)
}

fn style_err(error: impl std::fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Window, ErrorKind::Style, format!("scrolled window: style: {error:?}"))
}

fn scrolled_window_events() -> GdkEventMask {
    [
        GdkEventMask::EXPOSURE, GdkEventMask::VISIBILITY_NOTIFY, GdkEventMask::BUTTON_PRESS,
        GdkEventMask::BUTTON_RELEASE, GdkEventMask::BUTTON_MOTION, GdkEventMask::POINTER_MOTION,
        GdkEventMask::ENTER_NOTIFY, GdkEventMask::LEAVE_NOTIFY, GdkEventMask::SCROLL,
        GdkEventMask::SMOOTH_SCROLL,
    ]
    .into_iter()
    .fold(GdkEventMask::EXPOSURE, GdkEventMask::union)
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ScrolledWindowPolicy { Always, #[default] Automatic, Never, External }
impl ScrolledWindowPolicy {
    fn may_be_visible(self) -> bool { matches!(self, Self::Always | Self::Automatic) }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ScrolledWindowPolicies {
    pub horizontal: ScrolledWindowPolicy,
    pub vertical: ScrolledWindowPolicy,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ScrolledWindowPlacement { #[default] TopLeft, TopRight, BottomLeft, BottomRight }
impl ScrolledWindowPlacement {
    fn content_right(self) -> bool { matches!(self, Self::TopRight | Self::BottomRight) }
    fn content_bottom(self) -> bool { matches!(self, Self::BottomLeft | Self::BottomRight) }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScrolledWindowEdge { Left, Right, Top, Bottom }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ScrolledWindowAxisSizing {
    minimum: Option<u32>,
    maximum: Option<u32>,
    propagate_natural: bool,
    stored: [i32; 2],
}

impl Default for ScrolledWindowAxisSizing {
    fn default() -> Self {
        Self { minimum: None, maximum: None, propagate_natural: false, stored: [UNSET_SCROLLED_WINDOW_CONTENT_SIZE; 2] }
    }
}

impl ScrolledWindowAxisSizing {
    pub fn new(minimum: Option<u32>, maximum: Option<u32>, propagate_natural: bool) -> Result<Self, ToolkitError> {
        let bad = |v: Option<u32>| v.is_some_and(|v| v > MAX_PIXEL_COUNT);
        if bad(minimum) || bad(maximum) || minimum.zip(maximum).is_some_and(|(a, b)| a > b) {
            return Err(sw_err(ErrorKind::InvalidArgument, "scrolled window: invalid sizing"));
        }
        Ok(Self { minimum, maximum, propagate_natural, stored: [signed_size(minimum), signed_size(maximum)] })
    }
    pub const fn stored(self) -> [i32; 2] { self.stored }
    pub const fn minimum(self) -> Option<u32> { self.minimum }
    pub const fn maximum(self) -> Option<u32> { self.maximum }
    pub const fn propagate_natural(self) -> bool { self.propagate_natural }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScrolledWindowBody { Child, HorizontalScrollbar, VerticalScrollbar }

const SCROLLBAR_BODIES: [ScrolledWindowBody; 2] = [
    ScrolledWindowBody::HorizontalScrollbar, ScrolledWindowBody::VerticalScrollbar,
];

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ScrolledWindowVisibility { pub horizontal: bool, pub vertical: bool }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrolledWindowAllocation {
    pub bounds: PixelRect,
    pub viewport_slot: PixelRect,
    pub inner: PixelRect,
    pub viewport: Option<ViewportAllocation>,
    pub horizontal_scrollbar: Option<PixelRect>,
    pub vertical_scrollbar: Option<PixelRect>,
    pub junction: Option<PixelRect>,
    pub visibility: ScrolledWindowVisibility,
    pub use_overlay_indicators: bool,
}

#[derive(Clone, Copy)]
struct State {
    policies: ScrolledWindowPolicies,
    overlay_scrolling: bool,
    placement: ScrolledWindowPlacement,
    direction: WidgetLayoutDirection,
    horizontal_sizing: ScrolledWindowAxisSizing,
    vertical_sizing: ScrolledWindowAxisSizing,
    shadow: FrameShadowType,
    allocation: Option<ScrolledWindowAllocation>,
}

impl State {
    fn sizing(&self, axis: WidgetLayoutAxis) -> ScrolledWindowAxisSizing {
        match axis { WidgetLayoutAxis::Horizontal => self.horizontal_sizing, WidgetLayoutAxis::Vertical => self.vertical_sizing }
    }
    fn policy(&self, axis: WidgetLayoutAxis) -> ScrolledWindowPolicy {
        match axis { WidgetLayoutAxis::Horizontal => self.policies.horizontal, WidgetLayoutAxis::Vertical => self.policies.vertical }
    }
    fn content_right(&self) -> bool {
        self.placement.content_right() != (self.direction == WidgetLayoutDirection::RightToLeft)
    }
}

struct BinChild {
    widget: OwnedWidget,
    auto_viewport: Option<Viewport>,
    handler: HandlerId,
}

struct ScrolledNative { indicators: Vec<GdkWindow> }
impl Drop for ScrolledNative {
    fn drop(&mut self) {
        for w in &self.indicators { let _ = w.destroy_queued(); }
    }
}

#[doc(hidden)]
pub struct Inner {
    owner: OwnerId,
    widget: WidgetState,
    container: RefCell<Option<Container>>,
    child: RefCell<Option<BinChild>>,
    scrollbars: [Scrollbar; 2],
    state: RefCell<State>,
    scroll_visibility: Cell<ScrolledWindowVisibility>,
    allocating: Cell<bool>,
    animation_clock: RefCell<Option<GdkFrameClock>>,
    edge_reached: Signal<ScrolledWindowEdge>,
    kinetic: KineticState,
    use_indicators: Cell<bool>,
    indicators: [RefCell<Indicator>; 2],
    settings_watch: RefCell<Option<(Settings, HandlerId)>>,
    native: RefCell<Option<ScrolledNative>>,
    class_error: RefCell<Option<ToolkitError>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(t) = self.kinetic.tick.take() { self.widget.remove_tick_callback(t); }
        for (ind, bar) in self.indicators.iter_mut().zip(&self.scrollbars) {
            if let Some(t) = ind.get_mut().tick.take() { bar.widget().remove_tick_callback(t); }
        }
        if let Some((s, h)) = self.settings_watch.get_mut().take() { s.disconnect(h); }
        for bar in &self.scrollbars { bar.widget().release_container_parent(self.owner); }
        if let Some(ch) = self.child.get_mut().take() {
            let w = ch.widget.widget_state();
            w.disconnect_changed(ch.handler);
            w.release_container_parent(self.owner);
        }
    }
}

#[derive(Clone)]
pub struct ScrolledWindow { inner: Rc<Inner> }

crate::impl_rc_handle!(ScrolledWindow => Inner, inner);
pub type WeakScrolledWindow = crate::handle::WeakHandle<ScrolledWindow>;

impl WidgetObject for ScrolledWindow {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { Ok(self.child().into_iter().collect()) }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { Ok(self.internal_children()) }
    fn add_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> { self.add(child.clone()).map_err(ToolkitError::class) }
    fn remove_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        match self.remove(child) {
            Err(ref e) if e.has_tag("scrolled window: not child") => {
                Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "widget child removal: not child"))
            }
            res => res.map_err(ToolkitError::class),
        }
    }
}

fn with_owner(weak: &WeakScrolledWindow, action: impl FnOnce(&ScrolledWindow)) {
    if let Some(owner) = weak.upgrade() { action(&owner); }
}

impl ScrolledWindow {
    pub fn new() -> Result<Self, ToolkitError> { Self::new_with_adjustments(None, None) }

    pub fn new_with_adjustments(hadj: Option<Adjustment>, vadj: Option<Adjustment>) -> Result<Self, ToolkitError> {
        let [h, v] = [hadj, vadj].map(|g| g.map_or_else(zero_axis, Ok));
        let scrollbars = [Scrollbar::new(BoxOrientation::Horizontal, Some(h?))?, Scrollbar::new(BoxOrientation::Vertical, Some(v?))?];
        let owner = Self {
            inner: Rc::new_cyclic(|weak| Inner {
                owner: OwnerId::new(),
                widget: WidgetState::with_builtin_class(Rc::new(ScrolledWindowWidgetClass(weak.clone())), "GtkScrolledWindow", "scrolledwindow"),
                container: RefCell::new(None),
                child: RefCell::new(None),
                scrollbars,
                state: RefCell::new(State {
                    policies: ScrolledWindowPolicies::default(), overlay_scrolling: true,
                    placement: ScrolledWindowPlacement::TopLeft, direction: WidgetLayoutDirection::LeftToRight,
                    horizontal_sizing: ScrolledWindowAxisSizing::default(), vertical_sizing: ScrolledWindowAxisSizing::default(),
                    shadow: FrameShadowType::None, allocation: None,
                }),
                scroll_visibility: Cell::new(ScrolledWindowVisibility::default()),
                allocating: Cell::new(false),
                animation_clock: RefCell::new(None),
                edge_reached: Signal::new(),
                kinetic: KineticState::default(),
                use_indicators: Cell::new(false),
                indicators: Default::default(),
                settings_watch: RefCell::new(None),
                native: RefCell::new(None),
                class_error: RefCell::new(None),
            }),
        };
        owner.widget().set_has_window(true)?;
        let body = WidgetBox::with_widget(owner.widget(), BoxOrientation::Vertical, 0);
        let meta = ContainerClassMetadata::new(None, None, None);
        meta.handle_border_width()?;
        let comp = Container::component_for_body_with_metadata(
            &body, Rc::new(ScrolledContainerClass(Rc::downgrade(&owner.inner))), Rc::downgrade(&owner.inner), meta,
        )?;
        owner.inner.container.replace(Some(comp));
        owner.widget().set_can_focus(true)?;
        for bar in &owner.inner.scrollbars {
            let w = bar.widget();
            let tr = w.prepare_parent_transition(Some(&owner.inner.widget))?;
            w.claim_container_parent(owner.inner.owner, &owner.inner.widget)?;
            tr.publish_now()?;
            w.set_visible(true)?;
            if let Some(ch) = w.commit_child_visible_for_parent(owner.inner.owner, false)? {
                w.emit_child_visible_change(ch);
            }
        }
        let src = owner.downgrade();
        owner.widget().set_owned_body_capture(move || src.upgrade().map(OwnedWidget::new))?;
        owner.connect_bodies()?;
        owner.update_scrollbar_positions()?;
        let capture = EventController::with_class(&owner.widget(), Rc::new(IndicatorCapture(owner.downgrade())))?;
        capture.set_propagation_phase(PropagationPhase::Capture)?;
        owner.install_kinetic_gestures()?;
        owner.update_use_indicators();
        Ok(owner)
    }

    fn connect_bodies(&self) -> Result<(), ToolkitError> {
        for (idx, body) in SCROLLBAR_BODIES.iter().copied().enumerate() {
            let weak = self.downgrade();
            self.inner.scrollbars[idx].connect_changed(move |change| {
                with_owner(&weak, |owner| {
                    if *change == ScrollbarChangeKind::Value {
                        owner.maybe_emit_edge_reached(idx);
                        owner.indicator_value_changed(idx);
                    }
                    owner.internal_changed(body, *change == ScrollbarChangeKind::Parameters, *change == ScrollbarChangeKind::Value);
                });
            });
            let weak = self.downgrade();
            self.inner.scrollbars[idx].widget().connect_changed(move |c| {
                if matches!(c, WidgetChange::Destroyed) { with_owner(&weak, |o| o.inner.widget.destroy()); }
            })?;
        }
        let weak = self.downgrade();
        self.inner.widget.connect_changed(move |c| {
            with_owner(&weak, |o| {
                o.cancel_kinetic_activity();
                if matches!(c, WidgetChange::Destroyed) { o.destroy_bodies(); }
                else { o.update(false, |_| true); }
            });
        })?;
        Ok(())
    }

    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn downgrade(&self) -> WeakScrolledWindow { crate::handle::RcHandle::downgrade(self) }
    pub fn as_container(&self) -> Container {
        self.inner.container.borrow().as_ref().expect("container").with_concrete_owner(self.inner.clone())
    }
    pub fn child(&self) -> Option<OwnedWidget> { self.inner.child.borrow().as_ref().map(|c| c.widget.clone()) }
    pub fn viewport(&self) -> Option<Viewport> {
        let ch = self.inner.child.borrow();
        let ch = ch.as_ref()?;
        ch.auto_viewport.clone().or_else(|| ch.widget.downcast_ref::<Viewport>().cloned())
    }
    pub fn hscrollbar(&self) -> Scrollbar { self.inner.scrollbars[0].clone() }
    pub fn vscrollbar(&self) -> Scrollbar { self.inner.scrollbars[1].clone() }
    pub fn hadjustment(&self) -> Adjustment { self.inner.scrollbars[0].adjustment() }
    pub fn vadjustment(&self) -> Adjustment { self.inner.scrollbars[1].adjustment() }
    fn axis(&self, idx: usize) -> Adjustment { self.inner.scrollbars[idx].adjustment() }
    fn state(&self) -> State { *self.inner.state.borrow() }
    pub fn policies(&self) -> ScrolledWindowPolicies { self.state().policies }
    pub fn placement(&self) -> ScrolledWindowPlacement { self.state().placement }
    pub fn direction(&self) -> WidgetLayoutDirection { self.state().direction }
    pub fn shadow_type(&self) -> FrameShadowType { self.state().shadow }
    pub fn sizing(&self, axis: WidgetLayoutAxis) -> ScrolledWindowAxisSizing { self.state().sizing(axis) }
    pub fn min_content_width(&self) -> i32 { self.state().horizontal_sizing.stored[0] }
    pub fn min_content_height(&self) -> i32 { self.state().vertical_sizing.stored[0] }
    pub fn max_content_width(&self) -> i32 { self.state().horizontal_sizing.stored[1] }
    pub fn max_content_height(&self) -> i32 { self.state().vertical_sizing.stored[1] }
    pub fn propagate_natural_width(&self) -> bool { self.state().horizontal_sizing.propagate_natural }
    pub fn propagate_natural_height(&self) -> bool { self.state().vertical_sizing.propagate_natural }
    pub fn get_overlay_scrolling(&self) -> bool { self.state().overlay_scrolling }
    pub fn take_class_error(&self) -> Option<ToolkitError> { self.inner.class_error.take() }
    fn retain(&self, res: Result<(), ToolkitError>) { if let Err(e) = res { self.inner.class_error.replace(Some(e)); } }

    fn internal_children(&self) -> Vec<OwnedWidget> {
        let [h, v] = &self.inner.scrollbars;
        let mut out: Vec<_> = self.child().into_iter().collect();
        out.push(OwnedWidget::new(v.clone()));
        out.push(OwnedWidget::new(h.clone()));
        out
    }

    fn update(&self, keeps_geometry: bool, edit: impl FnOnce(&mut State) -> bool) -> bool {
        if self.inner.widget.is_destroyed() { return false; }
        let (before, after) = {
            let mut s = self.inner.state.borrow_mut();
            let before = *s;
            if !edit(&mut s) { return false; }
            if !keeps_geometry { s.allocation = None; }
            (before, *s)
        };
        self.notify_properties(&before, &after);
        true
    }

    fn set_scroll_visibility(&self, idx: usize, visible: bool) {
        let before = self.inner.scroll_visibility.get();
        let mut after = before;
        if idx == 0 { after.horizontal = visible; } else { after.vertical = visible; }
        self.inner.scroll_visibility.set(after);
        if before != after && !self.inner.allocating.get() { let _ = self.widget().queue_resize(); }
    }

    fn adjustment_changed(&self, idx: usize) {
        let axis = if idx == 0 { WidgetLayoutAxis::Horizontal } else { WidgetLayoutAxis::Vertical };
        if self.state().policy(axis) == ScrolledWindowPolicy::Automatic {
            let n = self.axis(idx).snapshot();
            self.set_scroll_visibility(idx, n.upper - n.lower > n.page_size);
        }
    }

    fn internal_changed(&self, body: ScrolledWindowBody, is_params: bool, is_value: bool) {
        if self.inner.widget.is_destroyed() { return; }
        if is_params && body != ScrolledWindowBody::Child {
            self.adjustment_changed(usize::from(body == ScrolledWindowBody::VerticalScrollbar));
        }
        let k = &self.inner.kinetic;
        let idle = k.drag.borrow().is_none() && k.animation.borrow().is_none();
        if !is_value { self.cancel_kinetic_activity(); }
        if !is_value || idle { k.positions.set([self.axis(0).snapshot().value, self.axis(1).snapshot().value]); }
        self.update(is_value, |_| true);
    }

    pub fn set_child(&self, child: Option<OwnedWidget>) -> Result<(), ToolkitError> {
        let cur = self.child();
        let same = match (&cur, &child) {
            (Some(a), Some(b)) => a.shares_object_with(b),
            (None, None) => true,
            _ => false,
        };
        if same { return Ok(()); }
        if let Some(cur) = cur { self.remove(&cur)?; }
        match child { Some(c) => self.add(c), None => Ok(()) }
    }

    pub fn add(&self, child: OwnedWidget) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.child().is_some() || child.widget_state().has_container_parent() {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::AlreadyAttached, "widget: already parented"));
        }
        let (h, v) = (self.hadjustment(), self.vadjustment());
        let (bin, auto_vp) = if child.scrollable().is_some() {
            (child, None)
        } else {
            let vp = Viewport::new(Some(h.clone()), Some(v.clone()));
            if let Some(e) = vp.take_class_error() { return Err(e); }
            vp.widget().set_visible(true)?;
            let comp = vp.as_container();
            comp.set_focus_hadjustment(Some(h.clone()));
            comp.set_focus_vadjustment(Some(v.clone()));
            vp.set_child(Some(child))?;
            (OwnedWidget::new(vp.clone()), Some(vp))
        };
        self.attach_child(bin.clone(), auto_vp)?;
        set_child_adjustments(&bin, Some(h), Some(v))
    }

    pub fn remove(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        let (bin, auto_vp) = {
            let cur = self.inner.child.borrow();
            let cur = cur.as_ref().ok_or_else(|| sw_err(ErrorKind::ForeignChild, "scrolled window: not child"))?;
            (cur.widget.clone(), cur.auto_viewport.clone())
        };
        match auto_vp {
            None if !bin.shares_object_with(child) => return Err(sw_err(ErrorKind::ForeignChild, "scrolled window: not child")),
            None => {}
            Some(vp) if bin.shares_object_with(child) => { if let Some(c) = vp.child() { vp.remove(&c)?; } }
            Some(vp) => {
                let c = vp.child().filter(|c| c.shares_object_with(child))
                    .ok_or_else(|| sw_err(ErrorKind::ForeignChild, "scrolled window: not child"))?;
                vp.remove(&c)?;
            }
        }
        set_child_adjustments(&bin, None, None)?;
        self.detach_child()
    }

    pub fn add_with_viewport(&self, child: OwnedWidget) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if child.widget_state().has_container_parent() {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::AlreadyAttached, "widget: already parented"));
        }
        let vp = match self.child() {
            Some(cur) => {
                let vp = cur.downcast_ref::<Viewport>().cloned()
                    .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::AlreadyAttached, "widget: already parented"))?;
                if vp.child().is_some() {
                    return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::AlreadyAttached, "widget: already parented"));
                }
                vp
            }
            None => {
                let vp = Viewport::new(Some(self.hadjustment()), Some(self.vadjustment()));
                if let Some(e) = vp.take_class_error() { return Err(e); }
                let comp = vp.as_container();
                comp.set_focus_hadjustment(Some(self.hadjustment()));
                comp.set_focus_vadjustment(Some(self.vadjustment()));
                self.add(OwnedWidget::new(vp.clone()))?;
                vp
            }
        };
        vp.widget().set_visible(true)?;
        vp.set_child(Some(child))
    }

    fn attach_child(&self, widget: OwnedWidget, auto_viewport: Option<Viewport>) -> Result<(), ToolkitError> {
        let st = widget.widget_state();
        let tr = st.prepare_parent_transition(Some(&self.inner.widget))?;
        st.claim_container_parent(self.inner.owner, &self.inner.widget)?;
        let weak = self.downgrade();
        let handler = match st.connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) { with_owner(&weak, |o| o.retain(o.detach_child())); }
        }) {
            Ok(h) => h,
            Err(e) => { st.release_container_parent(self.inner.owner); return Err(e); }
        };
        self.inner.child.replace(Some(BinChild { widget, auto_viewport, handler }));
        tr.publish_now()?;
        if st.has_style_type("GtkTextView") {
            self.widget().get_style_context()?.add_class("text-editor")?;
        }
        self.update_use_indicators();
        if st.is_visible() { self.widget().queue_resize()?; }
        self.internal_changed(ScrolledWindowBody::Child, false, false);
        Ok(())
    }

    fn detach_child(&self) -> Result<(), ToolkitError> {
        let Some(child) = self.child() else { return Ok(()); };
        let st = child.widget_state();
        let comp = self.as_container();
        if comp.focus_child().is_some_and(|f| f.shares_object_with(&child)) { comp.set_focus_child(None)?; }
        let tr = (!st.is_destroyed()).then(|| st.prepare_parent_transition(None)).transpose()?;
        let Some(bin) = self.inner.child.borrow_mut().take() else { return Ok(()); };
        if st.has_style_type("GtkTextView") && let Some(ctx) = self.widget().retained_style_context() {
            ctx.remove_class("text-editor");
        }
        st.disconnect_changed(bin.handler);
        st.release_container_parent(self.inner.owner);
        if let Some(tr) = tr { tr.publish_now()?; }
        self.update_use_indicators();
        if st.is_visible() && !self.widget().is_destroyed() { self.widget().queue_resize()?; }
        self.internal_changed(ScrolledWindowBody::Child, false, false);
        Ok(())
    }

    fn maybe_emit_edge_reached(&self, idx: usize) {
        let n = self.axis(idx).snapshot();
        let edge = if n.value == n.lower {
            if idx == 1 { ScrolledWindowEdge::Top } else { ScrolledWindowEdge::Left }
        } else if n.value == n.upper - n.page_size {
            if idx == 1 { ScrolledWindowEdge::Bottom } else { ScrolledWindowEdge::Right }
        } else { return; };
        self.inner.edge_reached.emit(&self.mirror_edge(edge));
    }

    fn mirror_edge(&self, edge: ScrolledWindowEdge) -> ScrolledWindowEdge {
        match (edge, self.direction()) {
            (ScrolledWindowEdge::Left, WidgetLayoutDirection::RightToLeft) => ScrolledWindowEdge::Right,
            (ScrolledWindowEdge::Right, WidgetLayoutDirection::RightToLeft) => ScrolledWindowEdge::Left,
            _ => edge,
        }
    }

    crate::signal_methods! {
        pub connect connect_edge_reached(&ScrolledWindowEdge) => [inner.edge_reached];
        pub disconnect disconnect_edge_reached => [inner.edge_reached];
    }

    pub fn set_policies(&self, policies: ScrolledWindowPolicies) -> Result<(), ToolkitError> {
        if self.update(false, |s| std::mem::replace(&mut s.policies, policies) != policies) {
            self.widget().queue_resize()?;
        }
        Ok(())
    }

    pub fn set_overlay_scrolling(&self, enabled: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.state().overlay_scrolling == enabled { return Ok(()); }
        { let mut s = self.inner.state.borrow_mut(); s.overlay_scrolling = enabled; s.allocation = None; }
        self.update_use_indicators();
        self.widget().notify_property("overlay-scrolling");
        Ok(())
    }

    fn reserves_scrollbar_space(&self) -> bool {
        self.child().is_some_and(|c| {
            let child = c.widget_state();
            child.has_style_type("GtkTreeView") || child.has_style_type("GtkTextView")
        })
    }

    pub fn use_overlay_indicators(&self) -> bool {
        if self.reserves_scrollbar_space() { return false; }
        let setting = self.widget().setting_boolean(OVERLAY_SCROLLING_SETTING, DEFAULT_OVERLAY_SCROLLING);
        let vetoed = std::env::var_os("GTK_OVERLAY_SCROLLING").as_deref() == Some(std::ffi::OsStr::new("0"));
        self.get_overlay_scrolling() && setting && !vetoed
    }

    pub fn set_placement(&self, placement: ScrolledWindowPlacement) -> Result<(), ToolkitError> {
        if self.update(false, |s| std::mem::replace(&mut s.placement, placement) != placement) {
            self.update_scrollbar_positions()?;
            self.widget().queue_resize()?;
        }
        Ok(())
    }

    pub fn unset_placement(&self) -> Result<(), ToolkitError> { self.set_placement(ScrolledWindowPlacement::TopLeft) }

    fn update_scrollbar_positions(&self) -> Result<(), ToolkitError> {
        let s = self.state();
        let sides = [
            if s.placement.content_bottom() { ("top", "bottom") } else { ("bottom", "top") },
            if s.content_right() { ("left", "right") } else { ("right", "left") },
        ];
        for (bar, (add, rem)) in self.inner.scrollbars.iter().zip(sides) {
            let ctx = bar.widget().get_style_context().map_err(style_err)?;
            ctx.add_class(add).map_err(style_err)?;
            ctx.remove_class(rem);
        }
        Ok(())
    }

    pub fn set_sizing(&self, axis: WidgetLayoutAxis, sizing: ScrolledWindowAxisSizing) -> Result<(), ToolkitError> {
        if self.update(false, |s| {
            let slot = match axis { WidgetLayoutAxis::Horizontal => &mut s.horizontal_sizing, WidgetLayoutAxis::Vertical => &mut s.vertical_sizing };
            std::mem::replace(slot, sizing) != sizing
        }) {
            self.widget().queue_resize()?;
        }
        Ok(())
    }

    pub fn set_shadow_type(&self, shadow: FrameShadowType) -> Result<(), ToolkitError> {
        if !self.update(false, |s| std::mem::replace(&mut s.shadow, shadow) != shadow) { return Ok(()); }
        let ctx = self.widget().get_style_context().map_err(style_err)?;
        if shadow == FrameShadowType::None { ctx.remove_class("frame"); } else { ctx.add_class("frame").map_err(style_err)?; }
        if self.widget().is_drawable() { self.widget().queue_draw()?; }
        self.widget().queue_resize()?;
        self.widget().notify_property("shadow-type");
        Ok(())
    }

    pub fn allocation(&self) -> Result<Option<ScrolledWindowAllocation>, ToolkitError> {
        let Some(mut alloc) = self.state().allocation else { return Ok(None); };
        if alloc.viewport.is_some() { alloc.viewport = self.viewport().and_then(|vp| vp.allocation()); }
        Ok(Some(alloc))
    }

    fn destroy_bodies(&self) {
        let comp = self.as_container();
        if comp.focus_child().is_some() { let _ = comp.set_focus_child(None); }
        if let Some(ch) = self.inner.child.borrow_mut().take() {
            let w = ch.widget.widget_state();
            w.disconnect_changed(ch.handler);
            w.release_container_parent(self.inner.owner);
            w.destroy();
        }
        for bar in &self.inner.scrollbars {
            let w = bar.widget();
            let tr = w.prepare_parent_transition(None).ok();
            w.release_container_parent(self.inner.owner);
            if let Some(tr) = tr { let _ = tr.publish_now(); }
            w.destroy();
        }
        self.inner.state.borrow_mut().allocation = None;
        self.inner.edge_reached.disconnect_all();
    }

    pub fn set_direction(&self, direction: WidgetLayoutDirection) -> Result<(), ToolkitError> {
        self.update(false, |s| std::mem::replace(&mut s.direction, direction) != direction);
        if let Some(vp) = self.viewport() { vp.set_direction(direction); }
        let rdir = match direction { WidgetLayoutDirection::LeftToRight => RangeTextDirection::LeftToRight, WidgetLayoutDirection::RightToLeft => RangeTextDirection::RightToLeft };
        for bar in &self.inner.scrollbars { bar.set_text_direction(rdir); }
        self.update_scrollbar_positions()
    }
}

fn set_child_adjustments(child: &OwnedWidget, h: Option<Adjustment>, v: Option<Adjustment>) -> Result<(), ToolkitError> {
    let Some(s) = child.scrollable() else { return Ok(()); };
    let map = |e| ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("scrolled window: scrollable: {e:?}"));
    s.set_scroll_adjustment(WidgetLayoutAxis::Horizontal, h).map_err(map)?;
    s.set_scroll_adjustment(WidgetLayoutAxis::Vertical, v).map_err(map)
}

#[derive(Clone, Copy)]
struct BarMetrics { height: u32, width: u32, spacing: u32 }
impl BarMetrics {
    fn hcost(self) -> u32 { self.height.saturating_add(self.spacing) }
    fn vcost(self) -> u32 { self.width.saturating_add(self.spacing) }
}

pub struct ScrolledWindowScrollContext {
    owner: WeakScrolledWindow,
    owner_guard: WidgetAncestryGuard,
    body: Option<(WeakOwnedWidget, WidgetAncestryGuard)>,
}

impl ScrolledWindowScrollContext {
    pub fn new(owner: &ScrolledWindow) -> Result<Self, ToolkitError> {
        owner.widget().ensure_interactive()?;
        let stale = |e| ToolkitError::message(ErrorDomain::Window, ErrorKind::Stale, format!("scrolled window: stale context: {e:?}"));
        let owner_guard = WidgetAncestryGuard::capture(&owner.widget()).map_err(stale)?;
        let body = match owner.child() {
            Some(b) => Some((b.downgrade(), WidgetAncestryGuard::capture(&b.widget_state()).map_err(stale)?)),
            None => None,
        };
        Ok(Self { owner: owner.downgrade(), owner_guard, body })
    }

    fn preflight(&self, axis: WidgetLayoutAxis) -> Result<ScrolledWindow, ToolkitError> {
        let owner = self.owner.upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed"))?;
        owner.widget().ensure_interactive()?;
        let stale = |e| ToolkitError::message(ErrorDomain::Window, ErrorKind::Stale, format!("scrolled window: stale context: {e:?}"));
        self.owner_guard.check(&owner.widget()).map_err(stale)?;
        match (&self.body, owner.child()) {
            (None, None) => {}
            (Some((w, g)), Some(cur)) if w.upgrade().is_some_and(|b| b.shares_object_with(&cur)) => g.check(&cur.widget_state()).map_err(stale)?,
            _ => return Err(stale(ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "widget ancestry: foreign"))),
        }
        let alloc = owner.state().allocation.ok_or_else(|| sw_err(ErrorKind::InvalidGeometry, "scrolled window: allocation required"))?;
        let vis = match axis { WidgetLayoutAxis::Horizontal => alloc.visibility.horizontal, WidgetLayoutAxis::Vertical => alloc.visibility.vertical };
        let pol = owner.state().policy(axis);
        if pol == ScrolledWindowPolicy::Never || !(vis || pol == ScrolledWindowPolicy::External) {
            return Err(sw_err(ErrorKind::Unavailable, "scrolled window: axis unavailable"));
        }
        Ok(owner)
    }

    pub fn scroll_delta(&self, axis: WidgetLayoutAxis, delta: f64, unit: ViewportScrollUnit) -> Result<(), ToolkitError> {
        if !delta.is_finite() { return Err(sw_err(ErrorKind::InvalidArgument, "scrolled window: invalid value")); }
        let owner = self.preflight(axis)?;
        let n = owner.axis(axis_index(axis)).snapshot();
        let mult = match unit { ViewportScrollUnit::Logical => 1.0, ViewportScrollUnit::Steps => n.step_increment, ViewportScrollUnit::Pages => n.page_increment };
        self.scroll_to(axis, n.value + delta * mult)
    }

    pub fn scroll_to(&self, axis: WidgetLayoutAxis, value: f64) -> Result<(), ToolkitError> {
        if !value.is_finite() { return Err(sw_err(ErrorKind::InvalidArgument, "scrolled window: invalid value")); }
        let owner = self.preflight(axis)?;
        let adj = owner.axis(axis_index(axis));
        let n = adj.snapshot();
        adj.set_value(value.min(n.upper - n.page_size).max(n.lower))
    }
}

fn zero_axis() -> Result<Adjustment, ToolkitError> { Adjustment::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0) }
fn axis_index(axis: WidgetLayoutAxis) -> usize { usize::from(axis == WidgetLayoutAxis::Vertical) }
fn signed_size(size: Option<u32>) -> i32 { size.map_or(UNSET_SCROLLED_WINDOW_CONTENT_SIZE, |s| s as i32) }
fn offset(origin: i64, delta: u32) -> Result<i64, ToolkitError> {
    origin.checked_add(i64::from(delta)).ok_or_else(|| sw_err(ErrorKind::Overflow, "scrolled window: arithmetic overflow"))
}
fn narrow_i32(v: i64) -> Result<i32, ToolkitError> {
    i32::try_from(v).map_err(|_| sw_err(ErrorKind::Overflow, "scrolled window: arithmetic overflow"))
}

fn relative_rectangle(bounds: PixelRect, vis: ScrolledWindowVisibility, state: &State, bars: BarMetrics, overlay: bool) -> Result<PixelRect, ToolkitError> {
    if overlay { return Ok(bounds); }
    let (hc, vc) = (bars.hcost(), bars.vcost());
    let dx = if vis.vertical && state.content_right() { vc } else { 0 };
    let dy = if vis.horizontal && state.placement.content_bottom() { hc } else { 0 };
    let shrink = |e: u32, v: bool, c: u32| if v { e.saturating_sub(c).max(MIN_SCROLLED_WINDOW_VIEW_EXTENT) } else { e };
    PixelRect::new(offset(bounds.x(), dx)?, offset(bounds.y(), dy)?, shrink(bounds.width(), vis.vertical, vc), shrink(bounds.height(), vis.horizontal, hc)).map_err(Into::into)
}

fn inner_rectangle(rel: PixelRect, b: WidgetPaintPadding) -> Result<PixelRect, ToolkitError> {
    PixelRect::new(offset(rel.x(), b.left)?, offset(rel.y(), b.top)?, rel.width().saturating_sub(b.left.saturating_add(b.right)), rel.height().saturating_sub(b.top.saturating_add(b.bottom))).map_err(Into::into)
}

fn horizontal_rectangle(view: PixelRect, pl: ScrolledWindowPlacement, bars: BarMetrics, overlay: bool) -> Result<PixelRect, ToolkitError> {
    let y = match (overlay, pl.content_bottom()) {
        (true, true) => Some(view.y()),
        (true, false) => view.bottom().checked_sub(i64::from(bars.height)),
        (false, true) => view.y().checked_sub(i64::from(bars.hcost())),
        (false, false) => view.bottom().checked_add(i64::from(bars.spacing)),
    }.ok_or_else(|| sw_err(ErrorKind::Overflow, "scrolled window: arithmetic overflow"))?;
    PixelRect::new(view.x(), y, view.width(), bars.height).map_err(Into::into)
}

fn vertical_rectangle(view: PixelRect, state: &State, bars: BarMetrics, overlay: bool) -> Result<PixelRect, ToolkitError> {
    let x = match (overlay, state.content_right()) {
        (true, true) => Some(view.x()),
        (true, false) => view.right().checked_sub(i64::from(bars.width)),
        (false, true) => view.x().checked_sub(i64::from(bars.vcost())),
        (false, false) => view.right().checked_add(i64::from(bars.spacing)),
    }.ok_or_else(|| sw_err(ErrorKind::Overflow, "scrolled window: arithmetic overflow"))?;
    PixelRect::new(x, view.y(), bars.width, view.height()).map_err(Into::into)
}

fn gdk_rectangle(r: PixelRect) -> Result<GdkRectangle, ToolkitError> {
    Ok(GdkRectangle { x: narrow_i32(r.x())?, y: narrow_i32(r.y())?, width: narrow_i32(i64::from(r.width()))?, height: narrow_i32(i64::from(r.height()))? })
}

fn pixel_rectangle(r: GdkRectangle) -> Result<PixelRect, ToolkitError> {
    let ext = |v: i32| u32::try_from(v.max(0)).map_err(|_| sw_err(ErrorKind::Overflow, "scrolled window: arithmetic overflow"));
    PixelRect::new(i64::from(r.x), i64::from(r.y), ext(r.width)?, ext(r.height)?).map_err(Into::into)
}

fn edge_rectangle(inner: PixelRect, side: &str, depth: u32) -> Result<PixelRect, GeometryError> {
    let (x, y, w, h) = (inner.x(), inner.y(), inner.width(), inner.height());
    match side {
        "right" => PixelRect::new(inner.right() - i64::from(depth), y, depth, h),
        "bottom" => PixelRect::new(x, inner.bottom() - i64::from(depth), w, depth),
        "left" => PixelRect::new(x, y, depth, h),
        _ => PixelRect::new(x, y, w, depth),
    }
}

fn container_failure(err: ToolkitError) -> ToolkitError {
    if err.is(ErrorKind::Destroyed) { ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed") }
    else if err.has_tag("scrolled window: not child") { ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "container: not child") }
    else { ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("container: layout: {:?}", err.to_string())) }
}

struct ScrolledContainerClass(Weak<Inner>);
impl ScrolledContainerClass {
    fn owner(&self) -> Result<ScrolledWindow, ToolkitError> {
        self.0.upgrade().map(|inner| ScrolledWindow { inner })
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "container: obsolete"))
    }
}
impl ContainerClass for ScrolledContainerClass {
    fn forall(&self, _: &Container, include_internals: bool) -> Result<Vec<OwnedWidget>, ToolkitError> {
        let o = self.owner()?;
        Ok(if include_internals { o.internal_children() } else { o.child().into_iter().collect() })
    }
    fn add(&self, _: &Container, child: &OwnedWidget) -> Result<(), ToolkitError> { self.owner()?.add(child.clone()).map_err(container_failure) }
    fn remove(&self, _: &Container, child: &OwnedWidget) -> Result<(), ToolkitError> { self.owner()?.remove(child).map_err(container_failure) }
    fn set_focus_child(&self, c: &Container, child: Option<&OwnedWidget>) -> Result<(), ToolkitError> {
        if let Some(ch) = child {
            if !self.owner()?.internal_children().iter().any(|b| b.shares_object_with(ch)) {
                return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "container: not child"));
            }
        }
        c.set_focus_child_default(child)
    }
}

struct ScrolledWindowWidgetClass(Weak<Inner>);
impl ScrolledWindowWidgetClass {
    fn owner(&self) -> Option<ScrolledWindow> { self.0.upgrade().map(|inner| ScrolledWindow { inner }) }
    fn measure(&self, axis: WidgetLayoutAxis) -> WidgetAxisSize {
        let unset = WidgetAxisSize { minimum: UNSET_WIDGET_SIZE_REQUEST, natural: UNSET_WIDGET_SIZE_REQUEST };
        let Some(o) = self.owner() else { return unset; };
        o.measure_class(axis).unwrap_or_else(|e| { o.inner.class_error.replace(Some(e)); unset })
    }
}

impl WidgetClass for ScrolledWindowWidgetClass {
    fn realize(&self, w: &WidgetState) -> Result<(), ToolkitError> {
        self.owner().ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::Stale, "widget native: stale operation"))?.realize_class(w)
    }
    fn unrealize<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            if let Some(o) = self.owner() { o.unrealize_class(w).await?; }
            w.unrealize_default().await
        })
    }
    fn get_request_mode(&self, _: &WidgetState) -> WidgetRequestMode {
        let Some(o) = self.owner() else { return WidgetRequestMode::ConstantSize; };
        match o.child().map(|c| c.widget_state()) {
            Some(c) if c.is_visible() => c.request_mode().unwrap_or_else(|e| { o.inner.class_error.replace(Some(e)); WidgetRequestMode::ConstantSize }),
            _ => WidgetRequestMode::ConstantSize,
        }
    }
    fn preferred_size(&self, _: &WidgetState, axis: WidgetLayoutAxis, _: i32) -> WidgetAxisSize { self.measure(axis) }
    fn adjust_size_request(&self, w: &WidgetState, a: WidgetLayoutAxis, r: WidgetAxisSize) -> Result<WidgetAxisSize, ToolkitError> { adjust_container_size_request(w, a, r) }
    fn adjust_size_allocation(&self, w: &WidgetState, a: WidgetLayoutAxis, al: WidgetAxisAllocation) -> Result<WidgetAxisAllocation, ToolkitError> { adjust_container_size_allocation(w, a, al) }
    fn adjust_baseline_request(&self, w: &WidgetState, b: WidgetBaselines) -> Result<WidgetBaselines, ToolkitError> { adjust_container_baseline_request(w, b) }
    fn adjust_baseline_allocation(&self, w: &WidgetState, b: i32) -> Result<i32, ToolkitError> { adjust_container_baseline_allocation(w, b) }
    fn size_allocate(&self, w: &WidgetState, alloc: GdkRectangle, _: i32) -> Result<(), ToolkitError> {
        let o = self.owner().ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation"))?;
        w.size_allocate_default(alloc)?;
        o.allocate_class(alloc).map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", Box::new(e))))
    }
    fn draw(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        match self.owner() { Some(o) => o.draw_class(draw), None => Ok(false) }
    }
    fn direction_changed(&self, w: &WidgetState, _: WidgetLayoutDirection) {
        if let Some(o) = self.owner() { o.retain(o.set_direction(w.direction())); }
        let _ = w.queue_resize();
    }
    fn key_press_event(&self, ev: &WidgetEvent) -> bool {
        if ev.widget.key_event_default(ev) { return true; }
        let Some(o) = self.owner() else { return false; };
        let Some(action) = crate::scrollbar::navigation_action(ev) else { return false; };
        let idx = match action {
            RangeAction::StepLeft | RangeAction::StepRight => 0,
            RangeAction::StepUp | RangeAction::StepDown => 1,
            _ => usize::from(o.can_scroll_axis(1)),
        };
        o.can_scroll_axis(idx) && o.inner.scrollbars[idx].range().move_slider(action).is_ok()
    }

    fn scroll_event(&self, ev: &WidgetEvent) -> bool {
        let Some(o) = self.owner() else { return false };
        let handled = o.scroll_event_class(&ev.event).unwrap_or_else(|_| { let _ = o.cancel_kinetic_scrolling(); false });
        handled || ev.widget.dispatch_event_controllers(&ev.event, PropagationPhase::Bubble)
    }
    fn leave_notify_event(&self, ev: &WidgetEvent) -> bool {
        if let Some(o) = self.owner() { o.indicator_leave(&ev.event); }
        ev.widget.dispatch_event_controllers(&ev.event, PropagationPhase::Bubble)
    }
    fn focus(&self, req: &WidgetFocusRequest) -> Result<bool, WidgetError> {
        let o = self.owner().ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget: hierarchy unavailable"))?;
        let had = o.as_container().focus_child().is_some();
        if req.widget.is_focus() { return Ok(false); }
        if let Some(ch) = o.child() { if ch.widget_state().child_focus(req.direction)? { return Ok(true); } }
        if !had && req.widget.can_focus() { req.widget.grab_focus()?; return Ok(true); }
        Ok(false)
    }
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let res = w.map_container_default().await;
            if let Some(o) = self.owner().filter(|_| w.get_mapped()) { let _ = o.synchronize_scroll_animation().await; }
            res
        })
    }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let res = w.unmap_container_default().await;
            if let Some(o) = self.owner().filter(|_| !w.get_mapped()) { let _ = o.synchronize_scroll_animation().await; }
            res
        })
    }
}

impl ScrolledWindow {
    fn scrollbar_spacing(&self) -> u32 {
        match self.widget().style_get_property(SCROLLED_WINDOW_SCROLLBAR_SPACING_PROPERTY) {
            Ok(StyleValue::Number(v)) if v.is_finite() && v >= 0.0 => (v as u32).min(MAX_PIXEL_COUNT),
            _ => DEFAULT_SCROLLED_WINDOW_SCROLLBAR_SPACING,
        }
    }

    fn bar_requisitions(&self) -> Result<([u32; 2], [u32; 2], u32), ToolkitError> {
        let sz = |i: usize| -> Result<[u32; 2], ToolkitError> {
            let w = self.inner.scrollbars[i].widget();
            Ok([w.preferred_axis(WidgetLayoutAxis::Horizontal, -1)?.minimum.max(0) as u32, w.preferred_axis(WidgetLayoutAxis::Vertical, -1)?.minimum.max(0) as u32])
        };
        Ok((sz(0)?, sz(1)?, self.scrollbar_spacing()))
    }

    fn scroll_border(&self) -> WidgetPaintPadding {
        self.child().and_then(|c| c.scrollable().and_then(|s| s.scroll_border())).unwrap_or_default()
    }

    fn child_scroll_policy(&self, axis: WidgetLayoutAxis) -> ViewportScrollPolicy {
        self.child().and_then(|c| c.scrollable().map(|s| s.scroll_policy(axis))).unwrap_or_default()
    }

    fn measure_class(&self, axis: WidgetLayoutAxis) -> Result<WidgetAxisSize, ToolkitError> {
        let s = self.state();
        let (hbar, vbar, spacing) = self.bar_requisitions()?;
        let border = self.scroll_border();
        let (mut min, mut nat) = (0i64, 0i64);
        if let Some(ch) = self.child().map(|c| c.widget_state()).filter(WidgetState::is_visible) {
            let req = ch.preferred_axis(axis, -1)?;
            let sz = s.sizing(axis);
            if sz.propagate_natural { nat += i64::from(req.natural); }
            if s.policy(axis) == ScrolledWindowPolicy::Never { min += i64::from(req.minimum); }
            else {
                let (lo, hi) = (i64::from(sz.minimum.unwrap_or(0)), sz.maximum.map_or(i64::from(i32::MAX), i64::from));
                min = min.clamp(lo, hi);
                nat = nat.clamp(lo, hi);
            }
        }
        nat = nat.max(min);
        let trad = !self.inner.use_indicators.get();
        if s.policies.horizontal.may_be_visible() {
            if axis == WidgetLayoutAxis::Horizontal {
                let f = i64::from(hbar[0]) + i64::from(border.left) + i64::from(border.right);
                min = min.max(f); nat = nat.max(f);
            } else if trad {
                min += i64::from(spacing) + i64::from(hbar[1]); nat += i64::from(spacing) + i64::from(hbar[1]);
            }
        }
        if s.policies.vertical.may_be_visible() {
            if axis == WidgetLayoutAxis::Vertical {
                let f = i64::from(vbar[1]) + i64::from(border.top) + i64::from(border.bottom);
                min = min.max(f); nat = nat.max(f);
            } else if trad {
                min += i64::from(spacing) + i64::from(vbar[0]); nat += i64::from(spacing) + i64::from(vbar[0]);
            }
        }
        CssBoxExtents::of(&self.widget())?.request(axis, WidgetAxisSize { minimum: narrow_i32(min)?, natural: narrow_i32(nat)? })
    }

    fn child_scroll_extent(&self, child: &WidgetState, axis: WidgetLayoutAxis, for_size: i32) -> Result<i64, ToolkitError> {
        let req = child.preferred_axis(axis, for_size)?;
        Ok(i64::from(match self.child_scroll_policy(axis) { ViewportScrollPolicy::Minimum => req.minimum, ViewportScrollPolicy::Natural => req.natural }))
    }

    fn guess_visibility(&self, child: &WidgetState, content: PixelRect, bars: BarMetrics, mut vis: ScrolledWindowVisibility) -> Result<ScrolledWindowVisibility, ToolkitError> {
        let p = self.policies();
        let (ah, av, ov) = (p.horizontal == ScrolledWindowPolicy::Automatic, p.vertical == ScrolledWindowPolicy::Automatic, self.inner.use_indicators.get());
        let (w, h, hc, vc) = (i64::from(content.width()), i64::from(content.height()), i64::from(bars.hcost()), i64::from(bars.vcost()));
        let less = |v: bool, c: i64| if v && !ov { c } else { 0 };
        if child.request_mode()? == WidgetRequestMode::HeightForWidth {
            let cw = self.child_scroll_extent(child, WidgetLayoutAxis::Horizontal, -1)?;
            if av {
                let ch = self.child_scroll_extent(child, WidgetLayoutAxis::Vertical, narrow_i32(w.max(cw))?)?;
                if ah {
                    vis.vertical = ch > h;
                    vis.horizontal = cw > w - less(vis.vertical, vc);
                    vis.vertical = ch > h - less(vis.horizontal, hc);
                    vis.horizontal = cw > w - less(vis.vertical, vc);
                } else {
                    vis.horizontal = p.horizontal.may_be_visible();
                    vis.vertical = ch > h - less(vis.horizontal, hc);
                }
            } else {
                vis.vertical = p.vertical.may_be_visible();
                vis.horizontal = if ah { cw > w - if vis.vertical && !ov { 0 } else { vc } } else { p.horizontal.may_be_visible() };
            }
        } else {
            let ch = self.child_scroll_extent(child, WidgetLayoutAxis::Vertical, -1)?;
            if ah {
                let cw = self.child_scroll_extent(child, WidgetLayoutAxis::Horizontal, narrow_i32(h.max(ch))?)?;
                if av {
                    vis.horizontal = cw > w;
                    vis.vertical = ch > h - less(vis.horizontal, hc);
                    vis.horizontal = cw > w - less(vis.vertical, vc);
                    vis.vertical = ch > h - less(vis.horizontal, hc);
                } else {
                    vis.vertical = p.vertical.may_be_visible();
                    vis.horizontal = cw > w - less(vis.vertical, vc);
                }
            } else {
                vis.horizontal = p.horizontal.may_be_visible();
                vis.vertical = if av { ch > h - less(vis.horizontal, hc) } else { p.vertical.may_be_visible() };
            }
        }
        Ok(vis)
    }

    fn allocate_child(&self, child: &WidgetState, content: PixelRect, bars: BarMetrics) -> Result<PixelRect, ToolkitError> {
        let rel = relative_rectangle(content, self.inner.scroll_visibility.get(), &self.state(), bars, self.inner.use_indicators.get())?;
        child.size_allocate(gdk_rectangle(rel)?)?;
        Ok(rel)
    }

    fn allocate_class(&self, alloc: GdkRectangle) -> Result<(), ToolkitError> {
        let was_allocating = self.inner.allocating.replace(true);
        let result = (|| {
        let content = pixel_rectangle(CssBoxExtents::of(&self.widget())?.content_box(GdkRectangle { x: 0, y: 0, ..alloc }))?;
        let (hbar, vbar, spacing) = self.bar_requisitions()?;
        let bars = BarMetrics { height: hbar[1], width: vbar[0], spacing };
        let state = self.state();
        let fixed = |pol: ScrolledWindowPolicy, cur: bool| match pol { ScrolledWindowPolicy::Always => true, ScrolledWindowPolicy::Automatic => cur, _ => false };
        let cur = self.inner.scroll_visibility.get();
        let mut vis = ScrolledWindowVisibility { horizontal: fixed(state.policies.horizontal, cur.horizontal), vertical: fixed(state.policies.vertical, cur.vertical) };
        let child = self.child().map(|c| c.widget_state()).filter(WidgetState::is_visible);
        let mut rel;
        if let Some(child) = &child {
            vis = self.guess_visibility(child, content, bars, vis)?;
            let adj_overflow = |idx: usize| {
                let n = self.axis(idx).snapshot();
                n.page_size > 0.0 && n.upper - n.lower > n.page_size
            };
            if state.policies.horizontal == ScrolledWindowPolicy::Automatic && !vis.horizontal && cur.horizontal && adj_overflow(0) {
                vis.horizontal = true;
            }
            if state.policies.vertical == ScrolledWindowPolicy::Automatic && !vis.vertical && cur.vertical && adj_overflow(1) {
                vis.vertical = true;
            }
            self.inner.scroll_visibility.set(vis);
            let mut count = 0;
            loop {
                let prev = self.inner.scroll_visibility.get();
                rel = self.allocate_child(child, content, bars)?;
                for idx in 0..2 {
                    let axis = [WidgetLayoutAxis::Horizontal, WidgetLayoutAxis::Vertical][idx];
                    if state.policy(axis) == ScrolledWindowPolicy::Automatic {
                        let n = self.axis(idx).snapshot();
                        let mut next = self.inner.scroll_visibility.get();
                        let shown = n.upper - n.lower > n.page_size;
                        if idx == 0 { next.horizontal = shown; } else { next.vertical = shown; }
                        self.inner.scroll_visibility.set(next);
                    }
                }
                let now = self.inner.scroll_visibility.get();
                if (count > 0 && prev.horizontal != now.horizontal && prev.vertical != now.vertical) || count > SCROLLED_WINDOW_VISIBILITY_RETRY_THRESHOLD {
                    self.inner.scroll_visibility.set(ScrolledWindowVisibility { horizontal: true, vertical: true });
                    rel = self.allocate_child(child, content, bars)?;
                    break;
                }
                count += 1;
                if prev == now { break; }
            }
            vis = self.inner.scroll_visibility.get();
        } else {
            vis = ScrolledWindowVisibility {
                horizontal: state.policies.horizontal == ScrolledWindowPolicy::Always,
                vertical: state.policies.vertical == ScrolledWindowPolicy::Always,
            };
            self.inner.scroll_visibility.set(vis);
            rel = relative_rectangle(content, vis, &state, bars, false)?;
        }
        let state = self.state();
        let overlay = self.inner.use_indicators.get();
        let inner = inner_rectangle(rel, self.scroll_border())?;
        let slots = [
            vis.horizontal.then(|| horizontal_rectangle(inner, state.placement, bars, overlay)).transpose()?,
            vis.vertical.then(|| vertical_rectangle(inner, &state, bars, overlay)).transpose()?,
        ];
        for (idx, slot) in slots.into_iter().enumerate() {
            self.apply_indicator_visibility(idx)?;
            let Some(slot) = slot else { continue; };
            let mut rect = gdk_rectangle(slot)?;
            if overlay {
                if let Some(win) = self.indicator_window(idx) {
                    wait_window(&win, win.move_resize(f64::from(rect.x), f64::from(rect.y), f64::from(rect.width.max(1)), f64::from(rect.height.max(1))))?;
                }
                rect.x = 0; rect.y = 0;
            }
            self.inner.scrollbars[idx].widget().size_allocate(rect)?;
        }
        let junction = match (slots, overlay) {
            ([Some(h), Some(v)], false) => Some(PixelRect::new(v.x(), h.y(), v.width(), h.height())?),
            _ => None,
        };
        let layout = ScrolledWindowAllocation {
            bounds: content, viewport_slot: rel, inner, viewport: self.viewport().and_then(|vp| vp.allocation()),
            horizontal_scrollbar: slots[0], vertical_scrollbar: slots[1], junction, visibility: vis, use_overlay_indicators: overlay,
        };
        self.update(true, |s| { s.allocation = Some(layout); true });
        self.check_attach_pan_gesture()
        })();
        self.inner.allocating.set(was_allocating);
        result
    }

    fn node_style(&self, name: &str, classes: &[&str]) -> Result<CssComputedStyle, ToolkitError> {
        let w = self.widget();
        let flags = WidgetPathState::from_bits(w.get_state_flags().bits())
            .map_err(|_| sw_err(ErrorKind::InvalidProperty, "scrolled window: invalid property"))?;
        let ctx = w.get_style_context().map_err(style_err)?;
        Ok(ctx.capture().and_then(|p| p.child(name, classes, flags)).map_err(style_err)?.computed())
    }

    fn paint_node(&self, ctx: &WidgetDrawContext, name: &str, classes: &[&str], rect: PixelRect) -> Result<(), ToolkitError> {
        let orig = self.widget().allocation();
        let mut target = gdk_rectangle(rect)?;
        target.x = target.x.saturating_add(orig.x);
        target.y = target.y.saturating_add(orig.y);
        draw_css_style_box(self.node_style(name, classes)?, ctx, target)
    }

    fn draw_class(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        draw_css_box(&draw.widget, &draw.context, draw.widget.allocation())?;
        let layout = self.state().allocation;
        let vis = self.inner.scroll_visibility.get();
        if vis.horizontal && vis.vertical && !self.inner.use_indicators.get() {
            let (h, v) = (self.inner.scrollbars[0].widget().allocation(), self.inner.scrollbars[1].widget().allocation());
            self.retain(pixel_rectangle(GdkRectangle { x: v.x, y: h.y, width: v.width, height: h.height })
                .and_then(|j| self.paint_node(&draw.context, "junction", &[], j)));
        }
        let drawn = draw_container_children(draw)?;
        if let Some(layout) = layout { self.retain(self.paint_edges(&draw.context, layout.inner)); }
        Ok(drawn)
    }

    fn paint_edges(&self, ctx: &WidgetDrawContext, inner: PixelRect) -> Result<(), ToolkitError> {
        let sides = [("left", "right"), ("top", "bottom")];
        let mut marks = Vec::new();
        for (idx, (start, end)) in sides.into_iter().enumerate() {
            let n = self.axis(idx).snapshot();
            if n.value < n.upper - n.page_size { marks.push(("undershoot", end, UNDERSHOOT_SIZE)); }
            if n.value > n.lower { marks.push(("undershoot", start, UNDERSHOOT_SIZE)); }
        }
        for (amt, (start, end)) in self.kinetic_overshoot().map(|v| v.clamp(-OVERSHOOT_DISTANCE, OVERSHOOT_DISTANCE).trunc() as i32).into_iter().zip(sides) {
            if amt > 0 { marks.push(("overshoot", end, amt.unsigned_abs())); }
            else if amt < 0 { marks.push(("overshoot", start, amt.unsigned_abs())); }
        }
        for (node, side, depth) in marks {
            self.paint_node(ctx, node, &[side], edge_rectangle(inner, side, depth)?)?;
        }
        Ok(())
    }

    fn indicator_window(&self, idx: usize) -> Option<GdkWindow> {
        self.inner.native.borrow().as_ref()?.indicators.get(idx).cloned()
    }

    fn realize_class(&self, widget: &WidgetState) -> Result<(), ToolkitError> {
        let window = realize_own_window(widget, scrolled_window_events())?;
        let transparent = GdkRgba::new(0.0, 0.0, 0.0, 0.0);
        let mut indicators = Vec::new();
        let created = (|| -> Result<(), ToolkitError> {
            for idx in 0..2 {
                let slot = self.state().allocation.and_then(|l| [l.horizontal_scrollbar, l.vertical_scrollbar][idx]);
                let geom = slot.and_then(|s| gdk_rectangle(s).ok())
                    .map_or(GdkRectangle { x: 0, y: 0, width: 1, height: 1 }, |s| GdkRectangle { width: s.width.max(1), height: s.height.max(1), ..s });
                let ind = create_widget_child_window(widget, &window, geom, GdkEventMask::EXPOSURE, false)?;
                indicators.push(ind.clone());
                ind.set_background_rgba(Some(transparent))?;
            }
            Ok(())
        })();
        if let Err(err) = created {
            for ind in &indicators {
                if widget.owns_registered_window(ind) { let _ = widget.unregister_window(ind); }
                let _ = ind.destroy_queued();
            }
            if widget.owns_registered_window(&window) { let _ = widget.unregister_window(&window); }
            let _ = window.destroy_queued();
            let _ = widget.set_window(None);
            let _ = widget.set_realized(false);
            return Err(err);
        }
        self.inner.native.replace(Some(ScrolledNative { indicators }));
        self.realize_indicators();
        Ok(())
    }

    async fn unrealize_class(&self, widget: &WidgetState) -> Result<(), ToolkitError> {
        self.unrealize_indicators();
        for bar in &self.inner.scrollbars {
            let w = bar.widget();
            w.unrealize().await?;
            w.set_parent_window(None)?;
        }
        let wins = self.inner.native.borrow_mut().as_mut().map(|n| std::mem::take(&mut n.indicators)).unwrap_or_default();
        self.inner.native.replace(None);
        for w in &wins { destroy_widget_child_window(widget, w).await?; }
        Ok(())
    }

    fn reparent_scrollbar(&self, idx: usize, window: Option<GdkWindow>) -> Result<(), ToolkitError> {
        let bar = self.inner.scrollbars[idx].widget();
        if !bar.get_realized() { return bar.set_parent_window(window); }
        let owner_win = self.widget().get_window().ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window"))?;
        let worker = owner_win.native_display().worker();
        let wait = |e| ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("gdk window: worker: {e:?}"));
        worker.wait_native(bar.unrealize()).map_err(wait)??;
        bar.set_parent_window(window)?;
        if self.widget().get_realized() { bar.realize()?; }
        if self.widget().get_mapped() && bar.is_visible() && bar.is_child_visible() {
            worker.wait_native(bar.map()).map_err(wait)??;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScrolledWindowProperty {
    HorizontalAdjustment, VerticalAdjustment, HorizontalPolicy, VerticalPolicy,
    MinimumContentWidth, MinimumContentHeight, MaximumContentWidth, MaximumContentHeight,
    PropagateNaturalWidth, PropagateNaturalHeight, ShadowType, Placement, PlacementSet,
    KineticScrolling, OverlayScrolling,
}

#[derive(Clone)]
pub enum ScrolledWindowValue {
    Adjustment(Option<Adjustment>),
    Policy(ScrolledWindowPolicy),
    ContentSize(i32),
    Boolean(bool),
    Shadow(FrameShadowType),
    Placement(ScrolledWindowPlacement),
}

impl ScrolledWindow {
    fn notify_properties(&self, before: &State, after: &State) {
        let w = self.widget();
        if before.policies != after.policies {
            w.notify_property("hscrollbar-policy");
            w.notify_property("vscrollbar-policy");
        }
        if before.placement != after.placement { w.notify_property("window-placement"); }
        for (old, new, names) in [
            (before.horizontal_sizing, after.horizontal_sizing, ["min-content-width", "max-content-width", "propagate-natural-width"]),
            (before.vertical_sizing, after.vertical_sizing, ["min-content-height", "max-content-height", "propagate-natural-height"]),
        ] {
            if old.stored[0] != new.stored[0] { w.notify_property(names[0]); }
            if old.stored[1] != new.stored[1] { w.notify_property(names[1]); }
            if old.propagate_natural != new.propagate_natural { w.notify_property(names[2]); }
        }
    }

    pub fn property(&self, property: ScrolledWindowProperty) -> ScrolledWindowValue {
        use ScrolledWindowProperty as P;
        use ScrolledWindowValue as V;
        match property {
            P::HorizontalAdjustment => V::Adjustment(Some(self.hadjustment())),
            P::VerticalAdjustment => V::Adjustment(Some(self.vadjustment())),
            P::HorizontalPolicy => V::Policy(self.policies().horizontal),
            P::VerticalPolicy => V::Policy(self.policies().vertical),
            P::MinimumContentWidth => V::ContentSize(self.min_content_width()),
            P::MinimumContentHeight => V::ContentSize(self.min_content_height()),
            P::MaximumContentWidth => V::ContentSize(self.max_content_width()),
            P::MaximumContentHeight => V::ContentSize(self.max_content_height()),
            P::PropagateNaturalWidth => V::Boolean(self.propagate_natural_width()),
            P::PropagateNaturalHeight => V::Boolean(self.propagate_natural_height()),
            P::ShadowType => V::Shadow(self.shadow_type()),
            P::Placement => V::Placement(self.placement()),
            P::PlacementSet => V::Boolean(true),
            P::KineticScrolling => V::Boolean(self.get_kinetic_scrolling()),
            P::OverlayScrolling => V::Boolean(self.get_overlay_scrolling()),
        }
    }

    pub fn set_property(&self, property: ScrolledWindowProperty, value: ScrolledWindowValue) -> Result<(), ToolkitError> {
        use ScrolledWindowProperty as P;
        use ScrolledWindowValue as V;
        let _freeze = self.widget().freeze_notify();
        match (property, value) {
            (P::HorizontalAdjustment, V::Adjustment(v)) => self.set_hadjustment(v),
            (P::VerticalAdjustment, V::Adjustment(v)) => self.set_vadjustment(v),
            (P::HorizontalPolicy, V::Policy(v)) => self.set_policies(ScrolledWindowPolicies { horizontal: v, ..self.policies() }),
            (P::VerticalPolicy, V::Policy(v)) => self.set_policies(ScrolledWindowPolicies { vertical: v, ..self.policies() }),
            (P::MinimumContentWidth, V::ContentSize(v)) => { self.set_min_content_width(v); Ok(()) }
            (P::MinimumContentHeight, V::ContentSize(v)) => { self.set_min_content_height(v); Ok(()) }
            (P::MaximumContentWidth, V::ContentSize(v)) => { self.set_max_content_width(v); Ok(()) }
            (P::MaximumContentHeight, V::ContentSize(v)) => { self.set_max_content_height(v); Ok(()) }
            (P::PropagateNaturalWidth, V::Boolean(v)) => self.set_propagate_natural_width(v),
            (P::PropagateNaturalHeight, V::Boolean(v)) => self.set_propagate_natural_height(v),
            (P::ShadowType, V::Shadow(v)) => self.set_shadow_type(v),
            (P::Placement, V::Placement(v)) => self.set_placement(v),
            (P::KineticScrolling, V::Boolean(v)) => self.set_kinetic_scrolling(v),
            (P::OverlayScrolling, V::Boolean(v)) => self.set_overlay_scrolling(v),
            (P::PlacementSet, V::Boolean(_)) => Ok(()),
            _ => Err(sw_err(ErrorKind::InvalidProperty, "scrolled window: invalid property")),
        }
    }

    fn write_limit(&self, axis: WidgetLayoutAxis, idx: usize, value: i32) {
        if self.widget().is_destroyed() { return; }
        let mut sz = self.sizing(axis);
        let other = sz.stored[1 - idx];
        let mut v = if value <= UNSET_SCROLLED_WINDOW_CONTENT_SIZE { UNSET_SCROLLED_WINDOW_CONTENT_SIZE } else { value.min(MAX_PIXEL_COUNT as i32) };
        if v != UNSET_SCROLLED_WINDOW_CONTENT_SIZE && other >= 0 {
            if idx == 0 && v > other { v = other; }
            else if idx == 1 && v < other { v = other; }
        }
        let lim = u32::try_from(v).ok();
        if idx == 0 { sz.minimum = lim; } else { sz.maximum = lim; }
        sz.stored[idx] = v;
        let _ = self.set_sizing(axis, sz);
    }

    pub fn set_min_content_width(&self, v: i32) { self.write_limit(WidgetLayoutAxis::Horizontal, 0, v); }
    pub fn set_min_content_height(&self, v: i32) { self.write_limit(WidgetLayoutAxis::Vertical, 0, v); }
    pub fn set_max_content_width(&self, v: i32) { self.write_limit(WidgetLayoutAxis::Horizontal, 1, v); }
    pub fn set_max_content_height(&self, v: i32) { self.write_limit(WidgetLayoutAxis::Vertical, 1, v); }
    pub fn set_propagate_natural_width(&self, v: bool) -> Result<(), ToolkitError> {
        let mut s = self.sizing(WidgetLayoutAxis::Horizontal); s.propagate_natural = v; self.set_sizing(WidgetLayoutAxis::Horizontal, s)
    }
    pub fn set_propagate_natural_height(&self, v: bool) -> Result<(), ToolkitError> {
        let mut s = self.sizing(WidgetLayoutAxis::Vertical); s.propagate_natural = v; self.set_sizing(WidgetLayoutAxis::Vertical, s)
    }
    pub fn set_hadjustment(&self, adj: Option<Adjustment>) -> Result<(), ToolkitError> { self.replace_adjustment(0, adj) }
    pub fn set_vadjustment(&self, adj: Option<Adjustment>) -> Result<(), ToolkitError> { self.replace_adjustment(1, adj) }

    fn replace_adjustment(&self, idx: usize, adj: Option<Adjustment>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let adj = adj.map_or_else(zero_axis, Ok)?;
        let before = self.axis(idx);
        if before.same_owner(&adj) { return Ok(()); }
        before.enable_animation(None, 0);
        self.inner.scrollbars[idx].set_adjustment(Some(adj.clone()))?;
        self.adjustment_changed(idx);
        if let Some(ch) = self.child() {
            if let Some(s) = ch.scrollable() {
                let axis = [WidgetLayoutAxis::Horizontal, WidgetLayoutAxis::Vertical][idx];
                s.set_scroll_adjustment(axis, Some(adj.clone()))
                    .map_err(|e| ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("scrolled window: scrollable: {e:?}")))?;
            }
        }
        self.update(false, |_| true);
        if self.animations_enabled() {
            let clock = self.widget().bound_frame_clock()?.or_else(|| self.inner.animation_clock.borrow().clone());
            if let Some(c) = clock { adj.enable_animation(Some(&c), ANIMATION_DURATION_MS); }
        }
        self.widget().notify_property(if idx == 0 { "hadjustment" } else { "vadjustment" });
        Ok(())
    }

    fn animations_enabled(&self) -> bool {
        let w = self.widget();
        w.get_mapped() && w.setting_boolean(ANIMATION_SETTING, true)
    }

    pub async fn synchronize_scroll_animation(&self) -> Result<(), ToolkitError> {
        let w = self.widget();
        let clock = if w.get_mapped() { w.get_frame_clock().await? } else { None };
        let enabled = self.animations_enabled();
        self.inner.animation_clock.replace(clock.clone());
        for idx in 0..2 {
            if enabled { self.axis(idx).enable_animation(clock.as_ref(), ANIMATION_DURATION_MS); }
            else { self.axis(idx).enable_animation(None, 0); }
        }
        Ok(())
    }
}

use crate::kinetic_scroll::KineticAxis;

fn kinetic_domain(adj: &Adjustment) -> (f64, f64) {
    let n = adj.snapshot();
    (n.lower, (n.upper - n.page_size).max(n.lower))
}

#[derive(Clone)]
struct KineticDrag { start: [f64; 2], moved: bool, long_press_drag: bool }

#[derive(Clone, Copy)]
struct KineticAnimation { axes: [Option<KineticAxis>; 2], last_time: Option<i64> }

struct KineticGestures { drag: Gesture, swipe: Gesture, long_press: Gesture, pan: Gesture }
impl KineticGestures {
    fn all(&self) -> [&Gesture; 4] { [&self.drag, &self.pan, &self.swipe, &self.long_press] }
}
impl Drop for KineticGestures {
    fn drop(&mut self) { for g in self.all() { let _ = g.controller().detach(); } }
}

#[derive(Clone, Copy)]
struct ScrollHistory { delta: [f64; 2], time: u32 }

struct KineticState {
    enabled: Cell<bool>,
    positions: Cell<[f64; 2]>,
    drag: RefCell<Option<KineticDrag>>,
    animation: RefCell<Option<KineticAnimation>>,
    gestures: RefCell<Option<KineticGestures>>,
    tick: Cell<Option<WidgetTickId>>,
    scroll_history: RefCell<Vec<ScrollHistory>>,
    scroll_device: RefCell<Option<GdkDevice>>,
    overshoot_timer: RefCell<Option<RuntimeTimer>>,
}

impl Default for KineticState {
    fn default() -> Self {
        Self {
            enabled: Cell::new(true), positions: Cell::new([0.0; 2]),
            drag: RefCell::new(None), animation: RefCell::new(None), gestures: RefCell::new(None),
            tick: Cell::new(None), scroll_history: RefCell::new(Vec::new()),
            scroll_device: RefCell::new(None), overshoot_timer: RefCell::new(None),
        }
    }
}

impl ScrolledWindow {
    pub fn get_kinetic_scrolling(&self) -> bool { self.inner.kinetic.enabled.get() }

    pub fn set_kinetic_scrolling(&self, enabled: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.get_kinetic_scrolling() == enabled { return Ok(()); }
        self.inner.kinetic.enabled.set(enabled);
        self.check_attach_pan_gesture()?;
        if !enabled { self.cancel_kinetic_activity(); }
        let phase = if enabled { PropagationPhase::Capture } else { PropagationPhase::None };
        if let Some(g) = self.inner.kinetic.gestures.borrow().as_ref() {
            for gesture in g.all() { gesture.controller().set_propagation_phase(phase)?; }
        }
        self.widget().notify_property("kinetic-scrolling");
        Ok(())
    }

    pub fn kinetic_overshoot(&self) -> [f64; 2] {
        let pos = self.inner.kinetic.positions.get();
        [0, 1].map(|i| { let (lo, hi) = kinetic_domain(&self.axis(i)); pos[i] - pos[i].clamp(lo, hi) })
    }

    fn may_kinetic_scroll(&self, idx: usize) -> bool {
        let s = self.state();
        let (axis, vis) = if idx == 0 {
            (WidgetLayoutAxis::Horizontal, s.allocation.is_some_and(|a| a.visibility.horizontal))
        } else {
            (WidgetLayoutAxis::Vertical, s.allocation.is_some_and(|a| a.visibility.vertical))
        };
        let pol = s.policy(axis);
        if pol == ScrolledWindowPolicy::Never { return false; }
        if pol == ScrolledWindowPolicy::External || vis { return true; }
        let n = self.axis(idx).snapshot();
        n.upper - n.lower > n.page_size + 0.5
    }

    fn cancel_kinetic_activity(&self) {
        let k = &self.inner.kinetic;
        k.drag.replace(None);
        k.animation.replace(None);
        if let Some(t) = k.tick.take() { self.widget().remove_tick_callback(t); }
    }

    pub fn cancel_kinetic_scrolling(&self) -> Result<(), ToolkitError> {
        self.cancel_kinetic_activity();
        self.inner.kinetic.positions.set([self.axis(0).snapshot().value, self.axis(1).snapshot().value]);
        self.widget().queue_draw()
    }

    fn kinetic_step(&self, step: impl FnOnce() -> Result<(), ToolkitError>) {
        if step().is_err() { let _ = self.cancel_kinetic_scrolling(); }
    }

    fn set_kinetic_position(&self, idx: usize, value: f64) -> Result<(), ToolkitError> {
        if !value.is_finite() { return Err(sw_err(ErrorKind::Overflow, "scrolled window: arithmetic overflow")); }
        let adj = self.axis(idx);
        let (lo, hi) = kinetic_domain(&adj);
        let val = value.clamp(lo - OVERSHOOT_DISTANCE, hi + OVERSHOOT_DISTANCE);
        let mut pos = self.inner.kinetic.positions.get();
        if pos[idx] == val { return Ok(()); }
        pos[idx] = val;
        self.inner.kinetic.positions.set(pos);
        adj.set_value(val)?;
        self.widget().queue_draw()
    }

    fn check_attach_pan_gesture(&self) -> Result<(), ToolkitError> {
        let Some(pan) = self.inner.kinetic.gestures.borrow().as_ref().map(|g| g.pan.clone()) else { return Ok(()); };
        let (h, v) = (self.may_kinetic_scroll(0), self.may_kinetic_scroll(1));
        let phase = if self.get_kinetic_scrolling() && h != v {
            pan.set_orientation(if h { BoxOrientation::Horizontal } else { BoxOrientation::Vertical });
            PropagationPhase::Capture
        } else { PropagationPhase::None };
        pan.controller().set_propagation_phase(phase)
    }

    fn install_kinetic_gestures(&self) -> Result<(), ToolkitError> {
        let w = self.widget();
        let drag = GestureDrag::new(&w)?.gesture();
        let pan = GesturePan::new_with_orientation(&w, BoxOrientation::Vertical)?.gesture();
        let swipe = GestureSwipe::new(&w)?.gesture();
        let long_press = GestureLongPress::new(&w)?.gesture();
        let gestures = KineticGestures { drag: drag.clone(), swipe: swipe.clone(), long_press: long_press.clone(), pan: pan.clone() };
        for g in gestures.all() {
            g.set_touch_only(true);
            g.controller().set_propagation_phase(PropagationPhase::Capture)?;
            if !std::ptr::eq(g, &gestures.drag) { g.group(&drag)?; }
        }
        let (o, wg) = (self.downgrade(), drag.downgrade());
        drag.connect_drag_begin(move |pt| { if let (Some(o), Some(g)) = (o.upgrade(), wg.upgrade()) { o.kinetic_step(|| o.begin_kinetic_drag(&g, *pt)); } });
        let (o, wg) = (self.downgrade(), drag.downgrade());
        drag.connect_drag_update(move |off| { if let (Some(o), Some(g)) = (o.upgrade(), wg.upgrade()) { o.kinetic_step(|| o.update_kinetic_drag(&g, *off)); } });
        let (o, wg) = (self.downgrade(), drag.downgrade());
        drag.connect_drag_end(move |_| { if let (Some(o), Some(g)) = (o.upgrade(), wg.upgrade()) { o.kinetic_step(|| o.end_kinetic_drag(&g)); } });
        let o = self.downgrade();
        drag.connect_cancel(move |_| with_owner(&o, ScrolledWindow::cancel_kinetic_activity));
        let o = self.downgrade();
        swipe.connect_swipe(move |vel| with_owner(&o, |o| o.kinetic_step(|| o.start_kinetic_deceleration([-vel.x, -vel.y]))));
        let (o, wg) = (self.downgrade(), long_press.downgrade());
        long_press.connect_long_pressed(move |_| {
            if let (Some(o), Some(g)) = (o.upgrade(), wg.upgrade()) {
                o.kinetic_step(|| g.set_sequence_state(g.get_current_sequence(), EventSequenceState::Denied).map(drop));
            }
        });
        let (o, wg) = (self.downgrade(), long_press.downgrade());
        long_press.connect_cancelled(move |_| {
            if let (Some(o), Some(g)) = (o.upgrade(), wg.upgrade()) {
                o.kinetic_step(|| {
                    let seq = g.get_last_updated_sequence();
                    if let Some(ev) = g.get_last_event(seq) {
                        match ev.get_event_type() {
                            GdkEventType::TouchBegin | GdkEventType::ButtonPress => { g.set_sequence_state(seq, EventSequenceState::Denied)?; }
                            GdkEventType::TouchEnd | GdkEventType::ButtonRelease => {}
                            _ => if let Some(d) = o.inner.kinetic.drag.borrow_mut().as_mut() { d.long_press_drag = true; }
                        }
                    }
                    Ok(())
                });
            }
        });
        self.inner.kinetic.gestures.replace(Some(gestures));
        Ok(())
    }

    fn begin_kinetic_drag(&self, gesture: &Gesture, pt: GdkEventPoint) -> Result<(), ToolkitError> {
        self.widget().ensure_interactive()?;
        if !self.get_kinetic_scrolling() { return Ok(()); }
        let ev = gesture.get_last_event(gesture.get_current_sequence());
        let touch = ev.as_ref().and_then(GdkEvent::get_source_device).is_some_and(|d| d.get_source() == GdkInputSource::Touchscreen);
        let alloc = self.state().allocation;
        let in_bar = alloc.is_some_and(|a| [a.horizontal_scrollbar, a.vertical_scrollbar].into_iter().flatten()
            .any(|r| pt.x >= r.x() as f64 && pt.x < r.right() as f64 && pt.y >= r.y() as f64 && pt.y < r.bottom() as f64));
        if !touch || alloc.is_none() || in_bar || !(self.may_kinetic_scroll(0) || self.may_kinetic_scroll(1)) {
            return gesture.set_state(EventSequenceState::Denied).map(drop);
        }
        self.cancel_kinetic_activity();
        self.inner.kinetic.drag.replace(Some(KineticDrag { start: self.inner.kinetic.positions.get(), moved: false, long_press_drag: false }));
        Ok(())
    }

    fn update_kinetic_drag(&self, gesture: &Gesture, off: GdkEventPoint) -> Result<(), ToolkitError> {
        let Some(mut drag) = self.inner.kinetic.drag.borrow().clone() else { return Ok(()); };
        if !off.x.is_finite() || !off.y.is_finite() { return Err(sw_err(ErrorKind::Overflow, "scrolled window: arithmetic overflow")); }
        if !drag.moved && off.x.abs().max(off.y.abs()) < DEFAULT_GESTURE_DISTANCE { return Ok(()); }
        drag.moved = true;
        self.inner.kinetic.drag.replace(Some(drag.clone()));
        gesture.set_state(EventSequenceState::Claimed)?;
        for (i, d) in [off.x, off.y].into_iter().enumerate() {
            if self.may_kinetic_scroll(i) { self.set_kinetic_position(i, drag.start[i] - d)?; }
        }
        Ok(())
    }

    fn end_kinetic_drag(&self, gesture: &Gesture) -> Result<(), ToolkitError> {
        let drag = self.inner.kinetic.drag.take();
        if drag.as_ref().is_some_and(|d| d.moved || d.long_press_drag) {
            return self.start_kinetic_deceleration([0.0; 2]);
        }
        gesture.set_state(EventSequenceState::Denied).map(drop)
    }

    pub fn start_kinetic_deceleration(&self, velocity: [f64; 2]) -> Result<(), ToolkitError> {
        if self.get_kinetic_scrolling() { self.start_deceleration(velocity) } else { Ok(()) }
    }

    fn start_deceleration(&self, velocity: [f64; 2]) -> Result<(), ToolkitError> {
        if velocity.into_iter().any(|v| !v.is_finite()) { return Err(sw_err(ErrorKind::Overflow, "scrolled window: arithmetic overflow")); }
        self.cancel_kinetic_activity();
        let pos = self.inner.kinetic.positions.get();
        let axes = [0, 1].map(|i| {
            let (lo, hi) = kinetic_domain(&self.axis(i));
            let moving = velocity[i] != 0.0 || pos[i] < lo || pos[i] > hi;
            (self.may_kinetic_scroll(i) && moving).then(|| KineticAxis::new(lo, hi, pos[i], velocity[i]))
        });
        if axes.iter().all(Option::is_none) { return Ok(()); }
        let last_time = self.widget().bound_frame_clock()?.map(|c| c.get_frame_time()).transpose()
            .map_err(|_| sw_err(ErrorKind::Overflow, "scrolled window: arithmetic overflow"))?;
        self.inner.kinetic.animation.replace(Some(KineticAnimation { axes, last_time }));
        let o = self.downgrade();
        let id = self.widget().add_tick_callback(move |t| {
            let Some(o) = o.upgrade() else { return false };
            o.tick_kinetic(&t.clock).unwrap_or_else(|_| { let _ = o.cancel_kinetic_scrolling(); false })
        })?;
        self.inner.kinetic.tick.set(Some(id));
        Ok(())
    }

    fn tick_kinetic(&self, clock: &GdkFrameClock) -> Result<bool, ToolkitError> {
        let Some(mut anim) = *self.inner.kinetic.animation.borrow() else { return Ok(false); };
        let now = clock.get_frame_time().map_err(|_| sw_err(ErrorKind::Overflow, "scrolled window: arithmetic overflow"))?;
        let elapsed = anim.last_time.map_or(0, |p| now.saturating_sub(p).max(0));
        anim.last_time = Some(now);
        for i in 0..2 {
            if let Some(mut axis) = anim.axes[i] {
                let active = axis.tick(elapsed as f64 / 1_000_000.0);
                self.set_kinetic_position(i, axis.position)?;
                anim.axes[i] = active.then_some(axis);
            }
        }
        let active = anim.axes.iter().any(Option::is_some);
        self.inner.kinetic.animation.replace(active.then_some(anim));
        if !active { self.inner.kinetic.tick.set(None); }
        Ok(active)
    }
}

#[derive(Default)]
struct Indicator {
    installed: bool,
    shown: bool,
    window_shown: bool,
    over: bool,
    current: f64,
    source: f64,
    target: f64,
    fade_start: Option<i64>,
    tick: Option<WidgetTickId>,
    conceal_timer: Option<RuntimeTimer>,
    over_timer: Option<RuntimeTimer>,
    last_scroll: Option<Instant>,
}

struct IndicatorCapture(WeakScrolledWindow);
impl EventControllerClass for IndicatorCapture {
    fn handle_event(&self, ctrl: &EventController, ev: &GdkEvent) -> Result<bool, ControllerError> {
        if let Some(o) = self.0.upgrade() { o.captured_event(ctrl, ev); }
        Ok(false)
    }
}

impl ScrolledWindow {
    fn update_use_indicators(&self) {
        let use_ind = self.use_overlay_indicators();
        if self.inner.use_indicators.replace(use_ind) == use_ind { return; }
        if self.widget().get_realized() {
            for i in 0..2 { if use_ind { self.setup_indicator(i); } else { self.remove_indicator(i); } }
        }
        let _ = self.widget().queue_resize();
    }

    fn realize_indicators(&self) {
        if let Ok(Some(settings)) = self.widget().bound_settings() {
            let weak = self.downgrade();
            let h = settings.connect_changed(move |n| {
                if n.name == OVERLAY_SCROLLING_SETTING { with_owner(&weak, ScrolledWindow::update_use_indicators); }
            });
            if let Some((s, old)) = self.inner.settings_watch.replace(Some((settings, h))) { s.disconnect(old); }
        }
        self.inner.use_indicators.set(self.use_overlay_indicators());
        let _ = self.widget().queue_resize();
        for i in 0..2 { if self.inner.use_indicators.get() { self.setup_indicator(i); } else { self.remove_indicator(i); } }
    }

    fn unrealize_indicators(&self) {
        if let Some((s, h)) = self.inner.settings_watch.take() { s.disconnect(h); }
        for i in 0..2 {
            let (tick, timers) = {
                let mut ind = self.inner.indicators[i].borrow_mut();
                let res = (ind.tick.take(), (ind.conceal_timer.take(), ind.over_timer.take()));
                *ind = Indicator::default();
                res
            };
            drop(timers);
            if let Some(t) = tick { self.inner.scrollbars[i].widget().remove_tick_callback(t); }
            let _ = self.apply_indicator_visibility(i);
        }
    }

    fn setup_indicator(&self, idx: usize) {
        { let mut ind = self.inner.indicators[idx].borrow_mut(); ind.installed = true; ind.shown = false; ind.current = 0.0; }
        let bar = self.inner.scrollbars[idx].widget();
        if let Some(win) = self.indicator_window(idx) { self.retain(self.reparent_scrollbar(idx, Some(win))); }
        if let Ok(ctx) = bar.get_style_context() { let _ = ctx.add_class("overlay-indicator"); }
        let _ = self.apply_indicator_visibility(idx);
        bar.set_opacity(0.0);
    }

    fn remove_indicator(&self, idx: usize) {
        let (tick, timers) = {
            let mut ind = self.inner.indicators[idx].borrow_mut();
            if !ind.installed { return; }
            ind.installed = false; ind.shown = false; ind.current = 1.0;
            (ind.tick.take(), (ind.conceal_timer.take(), ind.over_timer.take()))
        };
        drop(timers);
        let bar = self.inner.scrollbars[idx].widget();
        if let Some(t) = tick { bar.remove_tick_callback(t); }
        if let Ok(ctx) = bar.get_style_context() { ctx.remove_class("overlay-indicator"); }
        if self.indicator_window(idx).is_some() { self.retain(self.reparent_scrollbar(idx, None)); }
        let _ = self.apply_indicator_visibility(idx);
        bar.set_opacity(1.0);
    }

    fn apply_indicator_visibility(&self, idx: usize) -> Result<(), ToolkitError> {
        let disp = self.inner.scroll_visibility.get();
        let disp = if idx == 0 { disp.horizontal } else { disp.vertical };
        let (surface, win_ch) = {
            let ind = self.inner.indicators[idx].borrow();
            let raised = ind.installed && ind.shown;
            (!ind.installed || ind.shown, (ind.window_shown != raised).then_some(raised))
        };
        if let (Some(raised), Some(win)) = (win_ch, self.indicator_window(idx)) {
            if raised { wait_window(&win, win.show())?; } else { wait_window(&win, win.hide())?; }
            self.inner.indicators[idx].borrow_mut().window_shown = raised;
        }
        let w = self.inner.scrollbars[idx].widget();
        if let Some(ch) = w.commit_child_visible_for_parent(self.inner.owner, disp && surface)? {
            w.emit_child_visible_change(ch);
        }
        Ok(())
    }

    fn timeout(&self, ms: u64, cb: impl FnMut() + 'static) -> Option<RuntimeTimer> {
        self.widget().timer_event_runtime().ok()??.timing_service()?.upgrade()?.timeout(ms, cb).ok()
    }

    fn indicator_set_fade(&self, idx: usize, pos: f64) {
        let (changed, show, hide) = {
            let mut ind = self.inner.indicators[idx].borrow_mut();
            let ch = ind.current != pos;
            ind.current = pos;
            let vis = ind.current != 0.0 || ind.target != 0.0;
            let show = vis && !ind.shown;
            let hide = !vis && ind.shown && ind.conceal_timer.is_some();
            if show || hide { ind.shown = show; }
            (ch, show, hide.then(|| ind.conceal_timer.take()))
        };
        if show {
            let weak = self.downgrade();
            let t = self.timeout(INDICATOR_FADE_OUT_TIME_MS, move || with_owner(&weak, |o| o.maybe_hide_indicator(idx)));
            self.inner.indicators[idx].borrow_mut().conceal_timer = t;
        }
        let hidden = hide.is_some();
        drop(hide);
        if show || hidden { let _ = self.apply_indicator_visibility(idx); }
        if changed {
            let bar = self.inner.scrollbars[idx].widget();
            bar.set_opacity(pos);
            let _ = bar.queue_draw();
        }
    }

    fn indicator_start_fade(&self, idx: usize, target: f64) {
        {
            let mut ind = self.inner.indicators[idx].borrow_mut();
            if !ind.installed || ind.target == target { return; }
            ind.target = target;
        }
        let bar = self.inner.scrollbars[idx].widget();
        if !(target == 0.0 && bar.get_mapped() && bar.setting_boolean(ANIMATION_SETTING, true)) {
            if let Some(t) = self.inner.indicators[idx].borrow_mut().tick.take() { bar.remove_tick_callback(t); }
            self.indicator_set_fade(idx, target);
            return;
        }
        let ticking = {
            let mut ind = self.inner.indicators[idx].borrow_mut();
            ind.source = ind.current;
            ind.fade_start = None;
            ind.tick.is_some()
        };
        if ticking { return; }
        let weak = self.downgrade();
        if let Ok(tick) = bar.add_tick_callback(move |t| {
            let (Some(o), Ok(now)) = (weak.upgrade(), t.clock.get_frame_time()) else { return false };
            o.indicator_fade_tick(idx, now)
        }) {
            self.inner.indicators[idx].borrow_mut().tick = Some(tick);
        }
    }

    fn indicator_fade_tick(&self, idx: usize, now: i64) -> bool {
        let (prog, src, tgt) = {
            let mut ind = self.inner.indicators[idx].borrow_mut();
            let start = *ind.fade_start.get_or_insert(now);
            ((now.saturating_sub(start).max(0) as f64 / INDICATOR_FADE_OUT_DURATION_US).min(1.0), ind.source, ind.target)
        };
        let rem = prog - 1.0;
        self.indicator_set_fade(idx, src + (rem * rem * rem + 1.0) * (tgt - src));
        if prog >= 1.0 { self.inner.indicators[idx].borrow_mut().tick = None; false } else { true }
    }

    fn maybe_hide_indicator(&self, idx: usize) {
        let idle = {
            let ind = self.inner.indicators[idx].borrow();
            !ind.over && ind.last_scroll.is_none_or(|l| l.elapsed() >= INDICATOR_FADE_OUT_DELAY)
        };
        if idle { self.indicator_start_fade(idx, 0.0); }
        if self.inner.indicators[idx].borrow().conceal_timer.is_some() {
            let weak = self.downgrade();
            let t = self.timeout(INDICATOR_FADE_OUT_TIME_MS, move || with_owner(&weak, |o| o.maybe_hide_indicator(idx)));
            let mut ind = self.inner.indicators[idx].borrow_mut();
            if ind.conceal_timer.is_some() { ind.conceal_timer = t; }
        }
    }

    fn indicator_value_changed(&self, idx: usize) {
        self.inner.indicators[idx].borrow_mut().last_scroll = Some(Instant::now());
        self.indicator_start_fade(idx, 1.0);
    }

    fn indicator_set_over(&self, idx: usize, over: bool) {
        let timer = {
            let mut ind = self.inner.indicators[idx].borrow_mut();
            let t = ind.over_timer.take();
            if ind.over == over { return; }
            ind.over = over;
            t
        };
        drop(timer);
        let bar = self.inner.scrollbars[idx].widget();
        if let Ok(ctx) = bar.get_style_context() {
            if over { let _ = ctx.add_class("hovering"); } else { ctx.remove_class("hovering"); }
        }
        let _ = bar.queue_resize();
    }

    fn event_close_to_indicator(&self, idx: usize, x: f64, y: f64) -> bool {
        let Some(rect) = self.state().allocation.and_then(|a| if idx == 0 { a.horizontal_scrollbar } else { a.vertical_scrollbar }) else { return false };
        let dist = if self.inner.indicators[idx].borrow().over { 10.0 } else { 5.0 };
        let (sx, sy) = (rect.x() as f64, rect.y() as f64);
        if idx == 0 { return y >= sy - dist && y < sy + f64::from(rect.height()) + dist; }
        let end = sx + f64::from(rect.width()) + dist;
        if self.widget().direction() == WidgetLayoutDirection::RightToLeft { x >= sx - dist && x < end }
        else { x <= end && x > sx - dist }
    }

    fn check_update_scrollbar_proximity(&self, idx: usize, ev: &GdkEvent, pt: (f64, f64), target: Option<&WidgetState>) -> bool {
        let leave = ev.get_event_type() == GdkEventType::LeaveNotify;
        let close = self.event_close_to_indicator(idx, pt.0, pt.1);
        let bar = |slot: usize| target.is_some_and(|t| t.shares_state_with(&self.inner.scrollbars[slot].widget()));
        let on_bar = bar(idx) && !leave;
        let on_other = !on_bar && !leave && (bar(0) || bar(1));
        drop(self.inner.indicators[idx].borrow_mut().over_timer.take());
        if on_bar { self.indicator_set_over(idx, true); }
        else if close && !on_other {
            let weak = self.downgrade();
            let t = self.timeout(INDICATOR_HOVER_DELAY_MS, move || with_owner(&weak, |o| o.indicator_set_over(idx, true)));
            self.inner.indicators[idx].borrow_mut().over_timer = t;
        } else { self.indicator_set_over(idx, false); }
        close
    }

    fn captured_event(&self, ctrl: &EventController, ev: &GdkEvent) {
        let kind = ev.get_event_type();
        if kind == GdkEventType::Scroll { self.cancel_deceleration(); return; }
        if !self.inner.use_indicators.get() || !matches!(kind, GdkEventType::MotionNotify | GdkEventType::LeaveNotify) { return; }
        let src = ev.get_source_device().map(|d| d.get_source());
        if matches!(src, Some(GdkInputSource::Keyboard | GdkInputSource::Touchscreen)) { return; }
        let target = self.widget().current_event_runtime().ok().flatten().and_then(|rt| rt.get_event_widget(ev));
        let on_bar = (0..2).any(|i| target.as_ref().is_some_and(|t| t.shares_state_with(&self.inner.scrollbars[i].widget())));
        let pt = ctrl.event_point(ev).map_or((f64::NAN, f64::NAN), |p| (p.x, p.y));
        if kind == GdkEventType::MotionNotify {
            let disp = self.inner.scroll_visibility.get();
            if disp.horizontal { self.indicator_start_fade(0, 1.0); }
            if disp.vertical { self.indicator_start_fade(1, 1.0); }
            let btns = GDK_BUTTON1_MASK | GDK_BUTTON2_MASK | GDK_BUTTON3_MASK;
            if !on_bar && ev.get_state().unwrap_or(0) & btns != 0 {
                self.indicator_set_over(0, false); self.indicator_set_over(1, false);
            } else if matches!(src, Some(GdkInputSource::Pen | GdkInputSource::Eraser | GdkInputSource::Trackpoint)) {
                self.indicator_set_over(0, true); self.indicator_set_over(1, true);
            } else if !self.check_update_scrollbar_proximity(1, ev, pt, target.as_ref()) {
                self.check_update_scrollbar_proximity(0, ev, pt, target.as_ref());
            } else {
                self.indicator_set_over(0, false);
            }
        } else if on_bar && matches!(ev.payload(), GdkEventPayload::Crossing { mode, .. } if *mode == GdkCrossingMode::Ungrab as u32) {
            self.check_update_scrollbar_proximity(1, ev, pt, target.as_ref());
            self.check_update_scrollbar_proximity(0, ev, pt, target.as_ref());
        }
    }

    fn indicator_leave(&self, ev: &GdkEvent) {
        let inf = matches!(ev.payload(), GdkEventPayload::Crossing { detail, .. } if *detail == GdkNotifyType::Inferior as u32);
        if self.inner.use_indicators.get() && !inf {
            self.indicator_set_over(0, false); self.indicator_set_over(1, false);
        }
    }

    fn can_scroll_axis(&self, idx: usize) -> bool {
        let n = self.axis(idx).snapshot();
        n.upper - n.lower > n.page_size && self.may_kinetic_scroll(idx)
    }

    fn scroll_unit(&self, idx: usize) -> f64 {
        crate::range_input::scrollbar_unit(self.axis(idx).snapshot())
    }

    fn wheel_delta(&self, idx: usize, dir: GdkScrollDirection) -> f64 {
        let unit = self.scroll_unit(idx);
        let horiz = matches!(dir, GdkScrollDirection::Left | GdkScrollDirection::Right);
        let delta = if matches!(dir, GdkScrollDirection::Left | GdkScrollDirection::Up) { -unit } else { unit };
        if (horiz == (idx == 0)) && self.inner.scrollbars[idx].range().get_inverted() { -delta } else { delta }
    }

    fn scroll_history_push(&self, delta: [f64; 2], time: u32) {
        let mut h = self.inner.kinetic.scroll_history.borrow_mut();
        let floor = time.saturating_sub(SCROLL_CAPTURE_THRESHOLD_MS);
        let stale = h.iter().position(|e| e.time >= floor).unwrap_or(h.len());
        h.drain(..stale);
        h.push(ScrollHistory { delta, time });
    }

    fn scroll_history_finish(&self) -> Option<[f64; 2]> {
        let h = self.inner.kinetic.scroll_history.take();
        let (first, last) = (h.first()?.time, h.last()?.time);
        if first == last { return None; }
        let span = f64::from(last - first);
        let sum = h.iter().fold([0.0; 2], |s, e| [s[0] + e.delta[0], s[1] + e.delta[1]]);
        Some([0, 1].map(|i| sum[i] * 1000.0 * self.scroll_unit(i) / span))
    }

    fn invalidate_overshoot(&self) -> Result<(), ToolkitError> {
        if self.kinetic_overshoot() != [0.0; 2] { self.widget().queue_draw()?; }
        Ok(())
    }

    fn scroll_event_class(&self, ev: &GdkEvent) -> Result<bool, ToolkitError> {
        let shifted = ev.get_state().unwrap_or(0) & crate::accelerator::ACCEL_SHIFT != 0;
        let horizontal_only = !self.can_scroll_axis(1) && self.can_scroll_axis(0);
        self.invalidate_overshoot()?;
        let (mut handled, mut start_dec) = (false, false);
        if let Some(delta) = ev.get_scroll_deltas() {
            let dev = ev.get_source_device();
            if *self.inner.kinetic.scroll_device.borrow() != dev {
                self.inner.kinetic.scroll_device.replace(dev);
                self.inner.kinetic.scroll_history.borrow_mut().clear();
            }
            let horizontal = shifted || (delta.x == 0.0 && horizontal_only);
            let d = if horizontal { [delta.y, delta.x] } else { [delta.x, delta.y] };
            self.scroll_history_push(d, ev.get_time());
            for (i, d) in d.into_iter().enumerate() {
                if d != 0.0 && self.may_kinetic_scroll(i) {
                    let pos = if self.kinetic_overshoot()[i] != 0.0 { self.inner.kinetic.positions.get()[i] } else { self.axis(i).snapshot().value };
                    self.set_kinetic_position(i, pos + d * self.scroll_unit(i))?;
                    handled = true;
                }
            }
            if ev.is_scroll_stop_event() { handled = true; start_dec = true; }
        } else if let Some(dir) = ev.get_scroll_direction() {
            let vertical = matches!(dir, GdkScrollDirection::Up | GdkScrollDirection::Down);
            let idx = usize::from(if shifted { !vertical } else { vertical && !horizontal_only });
            if self.can_scroll_axis(idx) {
                let adj = self.axis(idx);
                let n = adj.snapshot();
                let hi = n.upper - n.page_size;
                let v = (n.value + self.wheel_delta(idx, dir)).min(hi).max(n.lower);
                adj.set_value(v)?;
                let mut pos = self.inner.kinetic.positions.get();
                pos[idx] = adj.snapshot().value;
                self.inner.kinetic.positions.set(pos);
                handled = true;
            }
        }
        if !handled { return Ok(false); }
        self.invalidate_overshoot()?;
        drop(self.inner.kinetic.overshoot_timer.take());
        if let Some(vel) = start_dec.then(|| self.scroll_history_finish()).flatten() {
            let overshot = self.kinetic_overshoot().iter().any(|v| *v != 0.0);
            let vel = [0, 1].map(|i| if self.may_kinetic_scroll(i) { vel[i] } else { 0.0 });
            if vel.iter().any(|v| *v != 0.0) || overshot { self.start_deceleration(vel)?; }
        } else if self.kinetic_overshoot().iter().any(|v| *v != 0.0) {
            let weak = self.downgrade();
            let resume = move || with_owner(&weak, |o| {
                o.inner.kinetic.overshoot_timer.replace(None);
                if o.inner.kinetic.animation.borrow().is_none() { let _ = o.start_deceleration([0.0; 2]); }
            });
            match self.timeout(SCROLL_DECELERATION_DELAY_MS, resume.clone()) {
                Some(t) => { self.inner.kinetic.overshoot_timer.replace(Some(t)); }
                None => resume(),
            }
        }
        Ok(true)
    }

    fn cancel_deceleration(&self) {
        let k = &self.inner.kinetic;
        if k.animation.borrow_mut().take().is_some() {
            if let Some(t) = k.tick.take() { self.widget().remove_tick_callback(t); }
        }
    }
}
