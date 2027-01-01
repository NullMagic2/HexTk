//! Ordered page stack container with GTK3 transitions, focus memory, and native bin/view windows.

use crate::accessibility::{Accessible, AccessibleChildChangeKind, AccessibleClass, AccessibleRole};
use crate::color::{ProfiledColor, RgbProfile};
use crate::container::{
    CssBoxExtents, adjust_container_size_allocation, adjust_container_size_request,
    destroy_widget_child_window, draw_container_children, draw_css_box, wait_window,
};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_window::GdkWindow;
use crate::geometry::{GdkRectangle, PixelDimensions, PixelRect};
use crate::identity::OwnerId;
use crate::image::ImagePixels;
use crate::layout::{MAX_PIXEL_COUNT, RequestedSize};
use crate::scaling::ScaleFactor;
use crate::signal::{HandlerId, Signal};
use crate::surface::{CpuSurface, RgbaPixel};
use crate::vector_transform::VectorTransform;
use crate::widget::{
    PropertyChange, WeakWidgetState, WidgetChange, WidgetClass, WidgetDraw, WidgetDrawContext,
    WidgetError, WidgetFocusDirection, WidgetNativeClassFuture, WidgetState, WidgetTickId,
};
use crate::widget_layout::{
    WidgetAlignment, WidgetAxisAllocation, WidgetAxisSize, WidgetLayoutAxis, WidgetLayoutDirection,
    WidgetRequestMode,
};
use crate::widget_object::{OwnedWidget, WidgetObject};
use crate::x11::X11Request;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;

pub const DEFAULT_STACK_DURATION_MS: u32 = 200;
pub const DEFAULT_STACK_CHILD_EXTENT: u32 = 1;
pub const STACK_NANOSECONDS_PER_MILLISECOND: u64 = 1_000_000;
pub const STACK_APPEND_POSITION: i32 = -1;
const STACK_NS_PER_US: u64 = 1000;

fn layout_err(kind: ErrorKind, msg: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Layout, kind, msg) }
fn missing_child() -> ToolkitError { layout_err(ErrorKind::NotFound, "stack: missing child") }
fn overflow_err() -> ToolkitError { layout_err(ErrorKind::Overflow, "stack layout: arithmetic overflow") }
fn constraint_err() -> ToolkitError { layout_err(ErrorKind::InvalidArgument, "stack layout: invalid constraint") }
fn narrow(v: i64) -> Result<i32, ToolkitError> { i32::try_from(v).map_err(|_| overflow_err()) }
fn validate_text(t: &Option<String>) -> Result<(), ToolkitError> {
    if t.as_ref().is_some_and(|s| s.contains('\0')) { Err(layout_err(ErrorKind::InvalidText, "stack: invalid text")) } else { Ok(()) }
}

macro_rules! define_stack_transitions {
    ($($variant:ident => $name:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
        pub enum StackTransitionType { #[default] $($variant,)+ }
        impl StackTransitionType {
            pub const fn name(self) -> &'static str { match self { $(Self::$variant => $name,)+ } }
        }
        pub const STACK_TRANSITION_TYPES: &[StackTransitionType] = &[$(StackTransitionType::$variant,)+];
    };
}

define_stack_transitions! {
    None => "none", Crossfade => "crossfade", SlideRight => "slide-right", SlideLeft => "slide-left",
    SlideUp => "slide-up", SlideDown => "slide-down", SlideLeftRight => "slide-left-right",
    SlideUpDown => "slide-up-down", OverUp => "over-up", OverDown => "over-down",
    OverLeft => "over-left", OverRight => "over-right", UnderUp => "under-up", UnderDown => "under-down",
    UnderLeft => "under-left", UnderRight => "under-right", OverUpDown => "over-up-down",
    OverDownUp => "over-down-up", OverLeftRight => "over-left-right", OverRightLeft => "over-right-left",
}

impl StackTransitionType {
    fn resolve(self, earlier: Option<bool>, direction: WidgetLayoutDirection) -> Self {
        let pick = |b, a| match earlier { Some(true) => b, Some(false) => a, None => Self::None };
        let simple = match self {
            Self::SlideLeftRight => pick(Self::SlideRight, Self::SlideLeft),
            Self::SlideUpDown => pick(Self::SlideDown, Self::SlideUp),
            Self::OverUpDown => pick(Self::UnderDown, Self::OverUp),
            Self::OverDownUp => pick(Self::UnderUp, Self::OverDown),
            Self::OverLeftRight => pick(Self::UnderRight, Self::OverLeft),
            Self::OverRightLeft => pick(Self::UnderLeft, Self::OverRight),
            other => other,
        };
        if direction != WidgetLayoutDirection::RightToLeft { return simple; }
        match simple {
            Self::SlideLeft => Self::SlideRight, Self::SlideRight => Self::SlideLeft,
            Self::OverLeft => Self::OverRight, Self::OverRight => Self::OverLeft,
            Self::UnderLeft => Self::UnderRight, Self::UnderRight => Self::UnderLeft,
            other => other,
        }
    }
}

crate::define_property_enum! {
    pub enum StackProperty {
        Homogeneous => "homogeneous", HorizontalHomogeneous => "hhomogeneous", VerticalHomogeneous => "vhomogeneous",
        VisibleChild => "visible-child", VisibleChildName => "visible-child-name",
        TransitionDuration => "transition-duration", TransitionType => "transition-type",
        TransitionRunning => "transition-running", InterpolateSize => "interpolate-size",
    }
}

crate::define_property_enum! {
    pub enum StackChildProperty {
        Name => "name", Title => "title", IconName => "icon-name",
        Position => "position", NeedsAttention => "needs-attention",
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StackChildPropertyValue { Text(Option<String>), Position(i32), Boolean(bool) }
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StackPropertyNotification { pub property: StackProperty }
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StackChildPropertyNotification {
    pub child: StackChildId,
    pub property: StackChildProperty,
    pub previous: StackChildPropertyValue,
    pub current: StackChildPropertyValue,
}
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct StackChildId { owner: OwnerId, sequence: u64 }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StackChildSize { pub width: u32, pub height: u32 }
impl Default for StackChildSize {
    fn default() -> Self { Self { width: DEFAULT_STACK_CHILD_EXTENT, height: DEFAULT_STACK_CHILD_EXTENT } }
}

#[derive(Clone)]
pub struct StackChildSnapshot {
    pub id: StackChildId,
    pub object: OwnedWidget,
    pub widget: WidgetState,
    pub name: Option<String>,
    pub title: Option<String>,
    pub icon_name: Option<String>,
    pub needs_attention: bool,
    pub public_visible: bool,
    pub child_visible: bool,
    pub allocated_size: StackChildSize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StackAnimationSnapshot {
    pub transition: StackTransitionType,
    pub duration_ns: u64,
    pub first_frame_skipped: bool,
    pub last_frame_ns: Option<u64>,
    pub iteration: f64,
}
impl StackAnimationSnapshot {
    fn eased_progress(self) -> f64 { let t = self.iteration.clamp(0.0, 1.0) - 1.0; t * t * t + 1.0 }
}

#[derive(Clone)]
pub struct StackSnapshot {
    pub children: Vec<StackChildSnapshot>,
    pub visible_child: Option<StackChildId>,
    pub outgoing_child: Option<StackChildId>,
    pub outgoing_size: Option<StackChildSize>,
    pub horizontal_homogeneous: bool,
    pub vertical_homogeneous: bool,
    pub interpolate_size: bool,
    pub transition: StackTransitionType,
    pub duration_ms: u32,
    pub direction: WidgetLayoutDirection,
    pub mapped: bool,
    pub animations_enabled: bool,
    pub animation: Option<StackAnimationSnapshot>,
}

impl StackSnapshot {
    pub fn selected(&self) -> Option<&StackChildSnapshot> { self.child(self.visible_child?) }
    fn child(&self, id: StackChildId) -> Option<&StackChildSnapshot> { self.children.iter().find(|c| c.id == id) }
    pub fn child_by_name(&self, name: &str) -> Option<&StackChildSnapshot> { self.children.iter().find(|c| c.name.as_deref() == Some(name)) }

    pub fn child_property(&self, id: StackChildId, prop: StackChildProperty) -> Result<StackChildPropertyValue, ToolkitError> {
        let i = self.children.iter().position(|c| c.id == id).ok_or_else(missing_child)?;
        let c = &self.children[i];
        Ok(match prop {
            StackChildProperty::Name => StackChildPropertyValue::Text(c.name.clone()),
            StackChildProperty::Title => StackChildPropertyValue::Text(c.title.clone()),
            StackChildProperty::IconName => StackChildPropertyValue::Text(c.icon_name.clone()),
            StackChildProperty::Position => StackChildPropertyValue::Position(i as i32),
            StackChildProperty::NeedsAttention => StackChildPropertyValue::Boolean(c.needs_attention),
        })
    }

    fn same_values(&self, o: &Self) -> bool {
        self.visible_child == o.visible_child && self.outgoing_child == o.outgoing_child
            && self.outgoing_size == o.outgoing_size && self.horizontal_homogeneous == o.horizontal_homogeneous
            && self.vertical_homogeneous == o.vertical_homogeneous && self.interpolate_size == o.interpolate_size
            && self.transition == o.transition && self.duration_ms == o.duration_ms && self.direction == o.direction
            && self.mapped == o.mapped && self.animations_enabled == o.animations_enabled && self.animation == o.animation
            && self.children.len() == o.children.len()
            && self.children.iter().zip(&o.children).all(|(a, b)| {
                a.id == b.id && a.name == b.name && a.title == b.title && a.icon_name == b.icon_name
                    && a.needs_attention == b.needs_attention && a.public_visible == b.public_visible
                    && a.child_visible == b.child_visible && a.allocated_size == b.allocated_size
            })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StackChangeKind { Children, ChildMetadata, Selection, ChildVisibility, Policy, Progress, Allocation, Destroyed }
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct StackTranslation { pub x: i32, pub y: i32 }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StackPageRole { Outgoing, Incoming }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StackSurfaceOrigin { CapturedAllocation, ContentOrigin }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum StackComposition { IncomingOnly, OutgoingThenIncoming, IncomingThenOutgoing, AdditiveCrossfade }

#[derive(Clone, Debug, PartialEq)]
struct StackTransitionGeometry {
    bin_translation: StackTranslation,
    outgoing_translation: StackTranslation,
    outgoing_origin: StackSurfaceOrigin,
    incoming_clip: Option<PixelRect>,
    incoming_opacity: f64,
    outgoing_opacity: f64,
    composition: StackComposition,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct StackPageAllocation {
    child: StackChildId, role: StackPageRole, dispatch: PixelRect, parent_bounds: PixelRect,
    clip: Option<PixelRect>, drawable: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct StackGeometry {
    content: PixelRect, bin: PixelRect, pages: Vec<StackPageAllocation>,
    transition: StackTransitionGeometry, drawable: bool,
}

#[derive(Clone)]
struct PageRaster { child: StackChildId, image: Arc<ImagePixels>, captured_x: i64, captured_y: i64, scale: ScaleFactor }

struct StackNativeWindows { view: GdkWindow, bin: GdkWindow }
impl Drop for StackNativeWindows {
    fn drop(&mut self) { let _ = self.bin.destroy_queued(); let _ = self.view.destroy_queued(); }
}

struct State {
    owner: OwnerId, next_child: u64, last_observed_ns: Option<u64>,
    snapshot: StackSnapshot, handlers: BTreeMap<StackChildId, HandlerId>,
}

#[doc(hidden)]
pub struct Inner {
    tick: Cell<Option<WidgetTickId>>,
    widget: WidgetState,
    state: RefCell<State>,
    changed: Signal<StackChangeKind>,
    property_notified: Signal<StackPropertyNotification>,
    child_property_notified: Signal<StackChildPropertyNotification>,
    base_handler: Cell<Option<HandlerId>>,
    focus_history: RefCell<BTreeMap<StackChildId, WeakWidgetState>>,
    outgoing_raster: RefCell<Option<PageRaster>>,
    frozen_children: RefCell<Vec<(StackChildId, Vec<StackChildPropertyNotification>)>>,
    embedded: bool,
    native: RefCell<Option<StackNativeWindows>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(t) = self.tick.take() { self.widget.remove_tick_callback(t); }
        if let Some(h) = self.base_handler.take() { self.widget.disconnect_changed(h); }
        let st = self.state.get_mut();
        for c in st.snapshot.children.drain(..) {
            if let Some(h) = st.handlers.remove(&c.id) { c.widget.disconnect_changed(h); }
            c.widget.release_container_parent(st.owner);
        }
    }
}

#[derive(Clone)]
pub struct Stack { inner: Rc<Inner> }
crate::impl_rc_handle!(Stack => Inner, inner);
pub type WeakStack = crate::handle::WeakHandle<Stack>;
impl Default for Stack { fn default() -> Self { Self::new() } }

impl WidgetObject for Stack {
    fn add_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> { self.add(child.clone()).map(|_| ()).map_err(ToolkitError::class) }
    fn remove_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        let id = self.snapshot().children.iter().find(|p| p.widget.shares_state_with(&child.widget_state())).map(|p| p.id)
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "widget child removal: not child"))?;
        self.remove(id).map_err(ToolkitError::class)
    }
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        Ok(self.inner.state.borrow().snapshot.children.iter().map(|c| c.object.clone()).collect())
    }
}

#[derive(Default)]
struct Intents {
    resize: bool, allocate: bool, draw: bool, homogeneous_notify: bool,
    child_notification: Option<(StackChildId, StackChildProperty)>,
    transition: Option<(StackTransitionType, u32)>,
}

struct Delivery {
    kind: StackChangeKind, changed: bool, before: StackSnapshot, after: StackSnapshot,
    visibility: Vec<(WidgetState, PropertyChange<bool>)>,
    deferred: Option<(WidgetState, OwnerId, bool)>,
    intents: Intents,
    notifications: Vec<StackPropertyNotification>,
    child_notifications: Vec<StackChildPropertyNotification>,
    focus: Option<WidgetState>,
}

fn capture_flags(s: &mut StackSnapshot) {
    for c in &mut s.children {
        c.public_visible = c.widget.is_visible() && !c.widget.is_destroyed();
        c.child_visible = c.widget.is_child_visible();
    }
}
fn set_flag(s: &mut StackSnapshot, id: Option<StackChildId>, vis: bool) {
    if let Some(c) = s.children.iter_mut().find(|c| Some(c.id) == id) { c.child_visible = vis; }
}
fn finish_transition(s: &mut StackSnapshot) {
    let out = s.outgoing_child.take();
    set_flag(s, out, false);
    s.outgoing_size = None;
    s.animation = None;
}

fn switch_page(s: &mut StackSnapshot, req: Option<StackChildId>, tr: StackTransitionType, owner_vis: bool) -> Intents {
    let next = req.or_else(|| s.children.iter().find(|c| c.public_visible).map(|c| c.id));
    if next == s.visible_child { return Intents::default(); }
    finish_transition(s);
    let prev = s.selected().map(|c| (c.id, c.allocated_size));
    let animate = owner_vis && prev.is_some() && s.mapped && s.animations_enabled
        && tr != StackTransitionType::None && s.duration_ms != 0;
    if animate {
        s.outgoing_child = prev.map(|(id, _)| id);
        s.outgoing_size = prev.map(|(_, sz)| sz);
    } else {
        set_flag(s, s.visible_child, false);
    }
    s.visible_child = next;
    set_flag(s, next, true);
    let pos = |id: Option<StackChildId>| id.and_then(|id| s.children.iter().position(|c| c.id == id));
    let earlier = pos(next).zip(pos(s.outgoing_child)).map(|(n, o)| n < o);
    let h = s.horizontal_homogeneous && s.vertical_homogeneous;
    Intents { resize: !h, allocate: h, draw: true, transition: animate.then(|| (tr.resolve(earlier, s.direction), s.duration_ms)), ..Intents::default() }
}

fn start_transition(s: &mut StackSnapshot, tr: StackTransitionType, dur_ms: u32, anim: bool) -> Intents {
    if s.mapped && s.animations_enabled && anim && tr != StackTransitionType::None && dur_ms != 0 && s.outgoing_child.is_some() {
        s.animation = Some(StackAnimationSnapshot {
            transition: tr, duration_ns: u64::from(s.duration_ms) * STACK_NANOSECONDS_PER_MILLISECOND,
            first_frame_skipped: false, last_frame_ns: None, iteration: 0.0,
        });
    } else {
        finish_transition(s);
    }
    Intents { draw: true, resize: !s.horizontal_homogeneous || !s.vertical_homogeneous, ..Intents::default() }
}

fn collect_notifications(before: &StackSnapshot, after: &StackSnapshot, kind: StackChangeKind, intents: &Intents) -> Result<(Vec<StackPropertyNotification>, Vec<StackChildPropertyNotification>), ToolkitError> {
    let (mut props, mut cprops) = (Vec::new(), Vec::new());
    if kind == StackChangeKind::Destroyed { return Ok((props, cprops)); }
    if let Some((child, property)) = intents.child_notification {
        cprops.push(StackChildPropertyNotification {
            child, property,
            previous: before.child_property(child, property).or_else(|_| after.child_property(child, property))?,
            current: after.child_property(child, property)?,
        });
    }
    let mut push = |property| props.push(StackPropertyNotification { property });
    if intents.homogeneous_notify { push(StackProperty::Homogeneous); }
    if before.vertical_homogeneous != after.vertical_homogeneous { push(StackProperty::VerticalHomogeneous); }
    if before.horizontal_homogeneous != after.horizontal_homogeneous { push(StackProperty::HorizontalHomogeneous); }
    if before.visible_child != after.visible_child {
        push(StackProperty::VisibleChild);
        push(StackProperty::VisibleChildName);
    } else if intents.child_notification.is_some_and(|(c, p)| p == StackChildProperty::Name && Some(c) == after.visible_child) {
        push(StackProperty::VisibleChildName);
    }
    if before.duration_ms != after.duration_ms { push(StackProperty::TransitionDuration); }
    if before.transition != after.transition { push(StackProperty::TransitionType); }
    if before.interpolate_size != after.interpolate_size { push(StackProperty::InterpolateSize); }
    if before.animation.is_some() != after.animation.is_some() { push(StackProperty::TransitionRunning); }
    Ok((props, cprops))
}

impl Stack {
    pub fn new() -> Self { Self::build(false) }

    // Fixed, instant page switches can share the parent surface. No view or
    // moving bin window is needed, and page coordinates stay parent-relative.
    pub(crate) fn embedded() -> Self { Self::build(true) }

    fn build(embedded: bool) -> Self {
        let stack = Self {
            inner: Rc::new_cyclic(|weak| Inner {
                embedded, tick: Cell::new(None),
                widget: WidgetState::with_class(Rc::new(StackWidgetClass(weak.clone()))),
                state: RefCell::new(State {
                    owner: OwnerId::new(), next_child: 0, last_observed_ns: None, handlers: BTreeMap::new(),
                    snapshot: StackSnapshot {
                        children: Vec::new(), visible_child: None, outgoing_child: None, outgoing_size: None,
                        horizontal_homogeneous: true, vertical_homogeneous: true, interpolate_size: false,
                        transition: StackTransitionType::None, duration_ms: DEFAULT_STACK_DURATION_MS,
                        direction: WidgetLayoutDirection::LeftToRight, mapped: false, animations_enabled: true, animation: None,
                    },
                }),
                changed: Signal::new(), property_notified: Signal::new(), child_property_notified: Signal::new(),
                base_handler: Cell::new(None), focus_history: RefCell::new(BTreeMap::new()),
                outgoing_raster: RefCell::new(None), frozen_children: RefCell::new(Vec::new()), native: RefCell::new(None),
            }),
        };
        let w = stack.widget();
        w.set_constructed_type("GtkStack", "stack");
        let meta = w.style_class();
        let src = stack.downgrade();
        let a11y = meta.accessible_type().derive(move || Ok(Accessible::with_class(Rc::new(StackAccessibleClass(src.clone())))));
        meta.set_accessible_type(&a11y).expect("fresh Stack accessible class");
        meta.set_accessible_role(AccessibleRole::PANEL);
        w.set_has_window(false).expect("fresh windowless Stack");
        let bsrc = stack.downgrade();
        w.set_owned_body_capture(move || bsrc.upgrade().map(OwnedWidget::new)).expect("fresh body capture");
        let weak = stack.downgrade();
        let h = w.connect_changed(move |c| if let Some(s) = weak.upgrade() {
            match c {
                WidgetChange::Destroyed => s.destroy_children(),
                WidgetChange::Visible(v) if !v.current => { let _ = s.set_mapped(false); }
                _ => {}
            }
        }).expect("new stack live");
        stack.inner.base_handler.set(Some(h));
        stack
    }

    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn downgrade(&self) -> WeakStack { crate::handle::RcHandle::downgrade(self) }
    fn read<T>(&self, f: impl FnOnce(&StackSnapshot) -> T) -> T { f(&self.inner.state.borrow().snapshot) }
    pub fn snapshot(&self) -> StackSnapshot { let mut s = self.inner.state.borrow().snapshot.clone(); capture_flags(&mut s); s }
    pub fn homogeneous(&self) -> bool { self.read(|s| s.horizontal_homogeneous && s.vertical_homogeneous) }
    pub fn transition_type(&self) -> StackTransitionType { self.read(|s| s.transition) }
    pub fn transition_duration(&self) -> u32 { self.read(|s| s.duration_ms) }
    fn transition_running(&self) -> bool { self.read(|s| s.animation.is_some()) }
    pub fn visible_child(&self) -> Option<StackChildSnapshot> { self.snapshot().selected().cloned() }
    pub(crate) fn visible_child_id(&self) -> Option<StackChildId> { self.inner.state.borrow().snapshot.visible_child }
    pub fn visible_child_name(&self) -> Option<String> { self.inner.state.borrow().snapshot.selected()?.name.clone() }
    pub fn child_by_name(&self, name: &str) -> Option<StackChildSnapshot> { self.snapshot().child_by_name(name).cloned() }

    pub fn child_property(&self, id: StackChildId, property: StackChildProperty) -> Result<StackChildPropertyValue, ToolkitError> {
        self.live()?;
        self.read(|s| s.child_property(id, property))
    }

    pub fn set_child_property(&self, id: StackChildId, property: StackChildProperty, value: StackChildPropertyValue) -> Result<(), ToolkitError> {
        use StackChildProperty as P;
        use StackChildPropertyValue as V;
        self.live()?;
        match (property, value) {
            (P::Name, V::Text(v)) => self.set_child_name(id, v),
            (P::Title, V::Text(v)) => self.set_child_title(id, v),
            (P::IconName, V::Text(v)) => { validate_text(&v)?; self.edit_child(id, P::IconName, move |c| c.icon_name = v) }
            (P::Position, V::Position(v)) if v >= STACK_APPEND_POSITION => {
                let before = self.child_property(id, P::Position)?;
                self.set_child_position(id, v)?;
                let after = self.child_property(id, P::Position)?;
                if after == before {
                    self.emit_child_notification(StackChildPropertyNotification { child: id, property: P::Position, previous: before, current: after });
                }
                Ok(())
            }
            (P::Position, V::Position(_)) => Err(layout_err(ErrorKind::InvalidGeometry, "stack: invalid child position")),
            (P::NeedsAttention, V::Boolean(v)) => self.edit_child(id, P::NeedsAttention, move |c| c.needs_attention = v),
            _ => Err(ToolkitError::message(ErrorDomain::Layout, ErrorKind::InvalidProperty, format!("stack: child property type mismatch: {property:?}"))),
        }
    }

    fn live(&self) -> Result<(), ToolkitError> {
        if self.inner.widget.is_destroyed() { Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed")) } else { Ok(()) }
    }
    fn owner_visible(&self) -> bool { self.inner.widget.is_effectively_visible() }
    fn ensure_child(&self, id: StackChildId) -> Result<(), ToolkitError> { self.read(|s| s.child(id).map(|_| ())).ok_or_else(missing_child) }
    fn focused_widget(&self) -> Option<WidgetState> {
        self.widget().containing_window().ok().flatten()?.get_focus_binding()?.target().map(|t| t.widget_state())
    }

    fn finish_locked(state: &mut State, before: StackSnapshot, after: StackSnapshot, kind: StackChangeKind, intents: Intents, focus: Option<WidgetState>, defer: Option<StackChildId>) -> Result<Delivery, ToolkitError> {
        let changed = kind == StackChangeKind::Destroyed || !before.same_values(&after);
        let (notifications, child_notifications) = collect_notifications(&before, &after, kind, &intents)?;
        let (mut visibility, mut deferred) = (Vec::new(), None);
        if changed {
            for c in &after.children {
                if c.widget.is_destroyed() { continue; }
                if defer == Some(c.id) { deferred = Some((c.widget.clone(), state.owner, c.child_visible)); continue; }
                if let Some(ch) = c.widget.commit_child_visible_for_parent(state.owner, c.child_visible)? { visibility.push((c.widget.clone(), ch)); }
            }
            state.snapshot = after.clone();
        }
        Ok(Delivery { kind, changed, before, after, visibility, deferred, intents, notifications, child_notifications, focus })
    }

    fn deliver(&self, d: Delivery) {
        let (early, rest): (Vec<_>, Vec<_>) = d.child_notifications.into_iter().partition(|_| d.kind == StackChangeKind::Children);
        for n in early { self.emit_child_notification(n); }
        let mut visibility = d.visibility;
        if let Some((w, owner, vis)) = d.deferred && let Ok(Some(ch)) = w.commit_child_visible_for_parent(owner, vis) {
            visibility.push((w, ch));
        }
        let mut focus_page = None;
        if d.changed {
            if d.before.visible_child != d.after.visible_child || d.after.outgoing_child.is_none() { self.inner.outgoing_raster.borrow_mut().take(); }
            focus_page = self.remember_focus(d.kind, &d.before, &d.after, d.focus);
        }
        let incoming = d.after.selected().map(|c| c.widget.clone());
        let (in_f, out_f): (Vec<_>, Vec<_>) = visibility.into_iter().partition(|(w, _)| incoming.as_ref().is_some_and(|i| i.shares_state_with(w)));
        for (w, ch) in out_f { w.emit_child_visible_change(ch); }
        if d.kind != StackChangeKind::Destroyed && d.before.visible_child != d.after.visible_child {
            self.update_accessible_child(&d.before, &d.after);
        }
        for (w, ch) in in_f { w.emit_child_visible_change(ch); }
        if let Some((id, page)) = focus_page { self.restore_focus(id, &page); }
        if !self.widget().is_destroyed() {
            let w = self.widget();
            let layout = d.intents.resize || d.intents.allocate;
            if layout { let _ = w.queue_layout_request(d.intents.resize); }
            if d.intents.draw || (layout && w.get_realized()) { let _ = w.queue_draw(); }
            let _ = self.synchronize_frame_tick();
            if d.kind == StackChangeKind::Progress { let _ = self.move_native_bin(); }
        }
        for n in rest { self.emit_child_notification(n); }
        for n in d.notifications {
            self.widget().notify_property(n.property.name());
            self.inner.property_notified.emit(&n);
        }
        if d.changed { self.inner.changed.emit(&d.kind); }
        if let Some((tr, dur)) = d.intents.transition && !self.widget().is_destroyed() {
            let anim = self.widget().setting_boolean("gtk-enable-animations", true);
            let _ = self.commit(StackChangeKind::Progress, |s| Ok(start_transition(s, tr, dur, anim)));
        }
    }

    fn emit_child_notification(&self, n: StackChildPropertyNotification) {
        if let Some(page) = self.read(|s| s.child(n.child).map(|c| c.widget.clone())) { let _ = page.child_notify(n.property.name()); }
        let mut frozen = self.inner.frozen_children.borrow_mut();
        if let Some((_, q)) = frozen.iter_mut().find(|(id, _)| *id == n.child) {
            if !q.iter().any(|q| q.property == n.property) { q.push(n); }
            return;
        }
        drop(frozen);
        self.inner.child_property_notified.emit(&n);
    }

    fn thaw_child_notify(&self, id: StackChildId) {
        let queue = {
            let mut f = self.inner.frozen_children.borrow_mut();
            let Some(i) = f.iter().position(|(c, _)| *c == id) else { return };
            f.remove(i).1
        };
        for mut n in queue {
            if let Ok(cur) = self.read(|s| s.child_property(id, n.property)) {
                n.current = cur;
                self.inner.child_property_notified.emit(&n);
            }
        }
    }

    fn update_accessible_child(&self, before: &StackSnapshot, after: &StackSnapshot) {
        let Some(stack) = self.widget().peek_accessible() else { return };
        for (w, kind) in [
            (before.selected().filter(|c| after.child(c.id).is_some()).map(|c| &c.widget), AccessibleChildChangeKind::Removed),
            (after.selected().map(|c| &c.widget), AccessibleChildChangeKind::Added),
        ] {
            if let Some(a) = w.and_then(|w| w.get_accessible().ok()) { stack.emit_child_change(&a, 0, kind); }
        }
    }

    fn remember_focus(&self, kind: StackChangeKind, before: &StackSnapshot, after: &StackSnapshot, focus: Option<WidgetState>) -> Option<(StackChildId, WidgetState)> {
        let mut hist = self.inner.focus_history.borrow_mut();
        hist.retain(|id, _| after.child(*id).is_some());
        if kind == StackChangeKind::Destroyed || before.visible_child == after.visible_child { return None; }
        let (prev, focus) = (before.selected()?, focus?);
        if !focus.is_ancestor(&prev.widget).unwrap_or(false) { return None; }
        if after.child(prev.id).is_some() { hist.insert(prev.id, focus.downgrade()); }
        after.selected().map(|p| (p.id, p.widget.clone()))
    }

    fn restore_focus(&self, id: StackChildId, page: &WidgetState) {
        let _ = match self.inner.focus_history.borrow().get(&id).and_then(WeakWidgetState::upgrade) {
            Some(t) if t.is_ancestor(page).unwrap_or(false) => t.grab_focus(),
            _ => page.child_focus(WidgetFocusDirection::TabForward),
        };
    }

    fn commit(&self, kind: StackChangeKind, edit: impl FnOnce(&mut StackSnapshot) -> Result<Intents, ToolkitError>) -> Result<(), ToolkitError> {
        self.live()?;
        let focus = self.focused_widget();
        let d = {
            let mut st = self.inner.state.borrow_mut();
            let before = st.snapshot.clone();
            let mut after = before.clone();
            capture_flags(&mut after);
            let intents = edit(&mut after)?;
            Self::finish_locked(&mut st, before, after, kind, intents, focus, None)?
        };
        self.deliver(d);
        Ok(())
    }

    pub fn add(&self, object: OwnedWidget) -> Result<StackChildId, ToolkitError> { self.add_page(object, false) }
    pub fn add_named(&self, object: OwnedWidget, name: String) -> Result<StackChildId, ToolkitError> { self.add_with_properties(object, name, None) }
    pub fn add_titled(&self, object: OwnedWidget, name: String, title: String) -> Result<StackChildId, ToolkitError> { self.add_with_properties(object, name, Some(title)) }

    fn add_with_properties(&self, object: OwnedWidget, name: String, title: Option<String>) -> Result<StackChildId, ToolkitError> {
        let name = Some(name);
        validate_text(&name)?;
        validate_text(&title)?;
        let page = object.widget_state();
        page.freeze_child_notify();
        let id = match self.add_page(object, true) {
            Ok(id) => id,
            Err(e) => { let _ = page.thaw_child_notify(); return Err(e); }
        };
        let mut res = self.set_child_name(id, name);
        if let (Ok(()), Some(t)) = (&res, title) { res = self.set_child_title(id, Some(t)); }
        self.thaw_child_notify(id);
        let _ = page.thaw_child_notify();
        res.map(|()| id)
    }

    fn add_page(&self, object: OwnedWidget, frozen: bool) -> Result<StackChildId, ToolkitError> {
        self.live()?;
        let (focus, widget) = (self.focused_widget(), object.widget_state());
        let tr = widget.prepare_parent_transition(Some(&self.inner.widget))?;
        if let Some(bin) = self.bin_window() {
            widget.set_parent_window(Some(bin)).map_err(|_| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget: hierarchy unavailable"))?;
        }
        let owner_vis = self.owner_visible();
        let (id, delivery) = {
            let mut st = self.inner.state.borrow_mut();
            let id = StackChildId { owner: st.owner, sequence: st.next_child + 1 };
            widget.claim_container_parent(st.owner, &self.inner.widget)?;
            if let Err(e) = widget.commit_child_visible_for_parent(st.owner, false) {
                widget.release_container_parent(st.owner);
                return Err(e);
            }
            let weak = self.downgrade();
            let handler = match widget.connect_changed(move |c| if let Some(s) = weak.upgrade() {
                let _ = match c {
                    WidgetChange::Destroyed => s.remove(id),
                    WidgetChange::Visible(_) => s.child_visibility_changed(id, true),
                    WidgetChange::ChildVisible(_) => s.child_visibility_changed(id, false),
                    _ => Ok(()),
                };
            }) {
                Ok(h) => h,
                Err(e) => { widget.release_container_parent(st.owner); return Err(e); }
            };
            let before = st.snapshot.clone();
            let mut after = before.clone();
            capture_flags(&mut after);
            after.children.push(StackChildSnapshot {
                id, object, widget: widget.clone(), name: None, title: None, icon_name: None,
                needs_attention: false, public_visible: widget.is_visible(), child_visible: false,
                allocated_size: StackChildSize::default(),
            });
            let any_h = after.horizontal_homogeneous || after.vertical_homogeneous;
            let mut intents = Intents { resize: any_h, ..Intents::default() };
            if after.visible_child.is_none() && widget.is_visible() {
                let t = after.transition;
                intents = switch_page(&mut after, Some(id), t, owner_vis);
                intents.resize |= any_h;
            }
            intents.child_notification = Some((id, StackChildProperty::Position));
            let d = Self::finish_locked(&mut st, before, after, StackChangeKind::Children, intents, focus, Some(id))?;
            if frozen { self.inner.frozen_children.borrow_mut().push((id, Vec::new())); }
            st.next_child = id.sequence;
            st.handlers.insert(id, handler);
            (id, d)
        };
        let published = tr.publish_now();
        self.deliver(delivery);
        published.map_err(ToolkitError::into_widget_error)?;
        Ok(id)
    }

    pub fn remove(&self, id: StackChildId) -> Result<(), ToolkitError> {
        self.live()?;
        let (focus, owner_vis) = (self.focused_widget(), self.owner_visible());
        let tr = self.read(|s| s.child(id).map(|c| c.widget.clone()))
            .filter(|w| !w.is_destroyed()).map(|w| w.prepare_parent_transition(None)).transpose()?;
        let (delivery, detached, handler) = {
            let mut st = self.inner.state.borrow_mut();
            let idx = st.snapshot.children.iter().position(|c| c.id == id).ok_or_else(missing_child)?;
            let before = st.snapshot.clone();
            let mut after = before.clone();
            capture_flags(&mut after);
            let detached = after.children.remove(idx);
            let mut intents = Intents { resize: (after.horizontal_homogeneous || after.vertical_homogeneous) && detached.public_visible, ..Intents::default() };
            if after.outgoing_child == Some(id) { after.outgoing_child = None; after.outgoing_size = None; }
            if after.visible_child == Some(id) {
                let t = after.transition;
                let sel = switch_page(&mut after, None, t, owner_vis);
                intents.resize |= sel.resize; intents.allocate = sel.allocate; intents.draw = sel.draw; intents.transition = sel.transition;
            }
            detached.widget.release_container_parent(st.owner);
            let h = st.handlers.remove(&id);
            (Self::finish_locked(&mut st, before, after, StackChangeKind::Children, intents, focus, None)?, detached, h)
        };
        if let Some(h) = handler { detached.widget.disconnect_changed(h); }
        let _ = self.release_bin_parent(&detached.widget, self.bin_window().as_ref());
        let published = tr.map(crate::widget::WidgetParentTransition::publish_now);
        drop(detached);
        self.deliver(delivery);
        published.transpose().map_err(ToolkitError::into_widget_error)?;
        Ok(())
    }

    fn child_visibility_changed(&self, id: StackChildId, public: bool) -> Result<(), ToolkitError> {
        let owner_vis = self.owner_visible();
        self.ensure_child(id)?;
        self.commit(StackChangeKind::ChildVisibility, |s| {
            let vis = s.child(id).ok_or_else(missing_child)?.public_visible;
            let mut intents = Intents::default();
            if public && ((s.visible_child.is_none() && vis) || (s.visible_child == Some(id) && !vis)) {
                let t = s.transition;
                intents = switch_page(s, vis.then_some(id), t, owner_vis);
            }
            if public && s.outgoing_child == Some(id) {
                set_flag(s, Some(id), false); s.outgoing_child = None; s.outgoing_size = None;
            }
            Ok(intents)
        })
    }

    pub fn set_visible_child(&self, id: StackChildId) -> Result<(), ToolkitError> { self.select(id, self.transition_type()) }
    fn select(&self, id: StackChildId, tr: StackTransitionType) -> Result<(), ToolkitError> {
        self.ensure_child(id)?;
        let owner_vis = self.owner_visible();
        self.commit(StackChangeKind::Selection, |s| {
            if !s.child(id).is_some_and(|c| c.public_visible) { return Ok(Intents::default()); }
            Ok(switch_page(s, Some(id), tr, owner_vis))
        })
    }
    pub fn set_visible_child_name(&self, name: &str) -> Result<(), ToolkitError> {
        let id = self.child_by_name(name).ok_or_else(missing_child)?.id;
        self.select(id, self.transition_type())
    }
    pub fn set_child_name(&self, id: StackChildId, name: Option<String>) -> Result<(), ToolkitError> {
        validate_text(&name)?; self.edit_child(id, StackChildProperty::Name, move |c| c.name = name)
    }
    pub fn set_child_title(&self, id: StackChildId, title: Option<String>) -> Result<(), ToolkitError> {
        validate_text(&title)?; self.edit_child(id, StackChildProperty::Title, move |c| c.title = title)
    }
    fn edit_child(&self, id: StackChildId, prop: StackChildProperty, edit: impl FnOnce(&mut StackChildSnapshot)) -> Result<(), ToolkitError> {
        self.ensure_child(id)?;
        self.commit(StackChangeKind::ChildMetadata, |s| {
            edit(s.children.iter_mut().find(|c| c.id == id).ok_or_else(missing_child)?);
            Ok(Intents { child_notification: Some((id, prop)), ..Intents::default() })
        })
    }

    pub fn set_child_position(&self, id: StackChildId, position: i32) -> Result<(), ToolkitError> {
        self.ensure_child(id)?;
        self.commit(StackChangeKind::ChildMetadata, |s| {
            let old = s.children.iter().position(|c| c.id == id).ok_or_else(missing_child)?;
            let target = usize::try_from(position).ok().filter(|i| *i < s.children.len());
            if target == Some(old) || (target.is_none() && old + 1 == s.children.len()) { return Ok(Intents::default()); }
            let page = s.children.remove(old);
            let idx = target.map(|i| if i > old { i - 1 } else { i }).unwrap_or(s.children.len());
            s.children.insert(idx, page);
            Ok(Intents { child_notification: Some((id, StackChildProperty::Position)), ..Intents::default() })
        })
    }

    pub fn set_homogeneous(&self, h: bool) -> Result<(), ToolkitError> {
        let vis = self.inner.widget.is_visible();
        self.commit(StackChangeKind::Policy, |s| {
            if (s.horizontal_homogeneous && s.vertical_homogeneous) == h { return Ok(Intents::default()); }
            s.horizontal_homogeneous = h; s.vertical_homogeneous = h;
            Ok(Intents { resize: vis, homogeneous_notify: true, ..Intents::default() })
        })
    }

    pub fn set_axis_homogeneous(&self, axis: WidgetLayoutAxis, h: bool) -> Result<(), ToolkitError> {
        let vis = self.inner.widget.is_visible();
        self.commit(StackChangeKind::Policy, |s| {
            let slot = if axis == WidgetLayoutAxis::Horizontal { &mut s.horizontal_homogeneous } else { &mut s.vertical_homogeneous };
            let ch = std::mem::replace(slot, h) != h;
            Ok(Intents { resize: ch && vis, ..Intents::default() })
        })
    }

    fn set_policy(&self, edit: impl FnOnce(&mut StackSnapshot)) -> Result<(), ToolkitError> {
        self.commit(StackChangeKind::Policy, |s| { edit(s); Ok(Intents::default()) })
    }
    pub fn set_interpolate_size(&self, v: bool) -> Result<(), ToolkitError> { self.set_policy(|s| s.interpolate_size = v) }
    pub fn set_transition_type(&self, v: StackTransitionType) -> Result<(), ToolkitError> { self.set_policy(|s| s.transition = v) }
    pub fn set_transition_duration(&self, ms: u32) { let _ = self.set_policy(|s| s.duration_ms = ms); }
    pub fn set_direction(&self, d: WidgetLayoutDirection) -> Result<(), ToolkitError> { self.set_policy(|s| s.direction = d) }

    pub fn set_mapped(&self, mapped: bool) -> Result<(), ToolkitError> {
        self.live()?;
        if mapped && !self.inner.widget.is_effectively_visible() {
            return Err(layout_err(ErrorKind::InvalidArgument, "stack: cannot map hidden"));
        }
        self.set_policy(|s| { s.mapped = mapped; if !mapped { finish_transition(s); } })
    }

    fn advance_frame(&self, now_ns: u64) -> Result<(), ToolkitError> {
        self.live()?;
        if self.inner.state.borrow().last_observed_ns.is_some_and(|p| now_ns < p) {
            return Err(layout_err(ErrorKind::InvalidArgument, "stack: time went backwards"));
        }
        let anim_en = self.widget().setting_boolean("gtk-enable-animations", true);
        self.commit(StackChangeKind::Progress, |after| {
            let running = after.animation.is_some();
            if let Some(a) = after.animation.as_mut() {
                if !a.first_frame_skipped { a.first_frame_skipped = true; }
                else {
                    if let Some(prev) = a.last_frame_ns { a.iteration += (now_ns - prev) as f64 / a.duration_ns as f64; }
                    a.last_frame_ns = Some(now_ns);
                }
                if !after.mapped || !anim_en || a.iteration > 1.0 { finish_transition(after); }
            }
            Ok(Intents { draw: running, resize: running && (!after.horizontal_homogeneous || !after.vertical_homogeneous), ..Intents::default() })
        })?;
        self.inner.state.borrow_mut().last_observed_ns = Some(now_ns);
        Ok(())
    }

    crate::signal_methods! {
        pub connect connect_changed(&StackChangeKind) => [inner.changed];
        pub disconnect disconnect_changed => [inner.changed];
        pub connect connect_property_notified(&StackPropertyNotification) => [inner.property_notified];
        pub disconnect disconnect_property_notified => [inner.property_notified];
        pub connect connect_child_property_notified(&StackChildPropertyNotification) => [inner.child_property_notified];
        pub disconnect disconnect_child_property_notified => [inner.child_property_notified];
    }

    fn destroy_children(&self) {
        let (delivery, handlers) = {
            let mut st = self.inner.state.borrow_mut();
            let before = st.snapshot.clone();
            let mut after = before.clone();
            after.children.clear();
            after.visible_child = None; after.outgoing_child = None; after.outgoing_size = None;
            after.animation = None; after.mapped = false;
            for c in &before.children { c.widget.release_container_parent(st.owner); }
            let h = std::mem::take(&mut st.handlers);
            (Self::finish_locked(&mut st, before, after, StackChangeKind::Destroyed, Intents::default(), None, None).expect("empty stack"), h)
        };
        for c in &delivery.before.children {
            if let Some(&h) = handlers.get(&c.id) { c.widget.disconnect_changed(h); }
            c.widget.destroy();
        }
        self.deliver(delivery);
    }

    fn native_windows(&self) -> Option<(GdkWindow, GdkWindow)> { self.inner.native.borrow().as_ref().map(|w| (w.view.clone(), w.bin.clone())) }
    fn bin_window(&self) -> Option<GdkWindow> { self.inner.native.borrow().as_ref().map(|w| w.bin.clone()) }

    fn content_box(&self, alloc: GdkRectangle) -> Result<PixelRect, ToolkitError> {
        let b = CssBoxExtents::of(&self.widget())?.content_box(alloc);
        Ok(PixelRect::new(i64::from(b.x), i64::from(b.y), u32::try_from(b.width).map_err(|_| constraint_err())?, u32::try_from(b.height).map_err(|_| constraint_err())?)?)
    }

    fn measure(&self, axis: WidgetLayoutAxis, for_size: Option<u32>) -> Result<RequestedSize, ToolkitError> {
        let ext = CssBoxExtents::of(&self.widget())?;
        let (extra, opp, min_css) = match axis {
            WidgetLayoutAxis::Horizontal => ((ext.left + ext.right).max(0) as u32, (ext.top + ext.bottom).max(0) as u32, ext.min_width.max(0) as u32),
            WidgetLayoutAxis::Vertical => ((ext.top + ext.bottom).max(0) as u32, (ext.left + ext.right).max(0) as u32, ext.min_height.max(0) as u32),
        };
        let s = self.snapshot();
        let homogeneous = if axis == WidgetLayoutAxis::Horizontal { s.horizontal_homogeneous } else { s.vertical_homogeneous };
        let fs = for_size.map(|v| v.saturating_sub(opp));
        let (mut min, mut nat) = (0u32, 0u32);
        for c in &s.children {
            if !c.public_visible || (!homogeneous && Some(c.id) != s.visible_child) { continue; }
            let req = widget_request(&c.widget, axis, fs)?;
            min = min.max(req.minimum()); nat = nat.max(req.natural());
        }
        if !homogeneous && s.outgoing_child.is_some() {
            let sz = s.outgoing_size.ok_or_else(|| layout_err(ErrorKind::NotFound, "stack: missing allocation"))?;
            let prev = f64::from(if axis == WidgetLayoutAxis::Horizontal { sz.width } else { sz.height });
            let prog = match s.animation { Some(a) if s.interpolate_size => a.eased_progress(), _ => 1.0 };
            let blend = |v: u32| (f64::from(v) + (prev - f64::from(v)) * (1.0 - prog)) as u32;
            min = blend(min); nat = blend(nat);
        }
        let fin = |v: u32| v.max(min_css).checked_add(extra).filter(|v| *v <= MAX_PIXEL_COUNT).ok_or_else(overflow_err);
        RequestedSize::new(fin(min)?, fin(nat)?)
    }

    fn plan_geometry(&self, s: &StackSnapshot, content: PixelRect) -> Result<StackGeometry, ToolkitError> {
        let tr = transition_geometry(s, content)?;
        let bin = content.translated(i64::from(tr.bin_translation.x), i64::from(tr.bin_translation.y))?;
        let drawable = s.mapped && self.widget().is_effectively_visible();
        let mk = |c: &StackChildSnapshot, role, dispatch: PixelRect, vp: Option<PixelRect>| -> Result<StackPageAllocation, ToolkitError> {
            let pb = dispatch.translated(bin.x(), bin.y())?;
            Ok(StackPageAllocation { child: c.id, role, dispatch, parent_bounds: pb, clip: vp.and_then(|v| pb.intersection(v)), drawable: drawable && c.public_visible && c.child_visible })
        };
        let mut pages = Vec::new();
        if let Some(c) = s.outgoing_child.and_then(|id| s.child(id)) {
            let w = widget_request(&c.widget, WidgetLayoutAxis::Horizontal, None)?.minimum().max(content.width());
            let h = widget_request(&c.widget, WidgetLayoutAxis::Vertical, Some(w))?.minimum().max(content.height());
            pages.push(mk(c, StackPageRole::Outgoing, PixelRect::new(0, 0, w, h)?, Some(content))?);
        }
        if let Some(c) = s.selected() {
            let req = widget_request(&c.widget, WidgetLayoutAxis::Vertical, Some(content.width()))?;
            let h = if s.interpolate_size { req.natural().max(content.height()) } else { content.height() };
            let excess = i64::from(h) - i64::from(content.height());
            let y = match c.widget.vertical_alignment_with_baseline() { WidgetAlignment::End => -excess, WidgetAlignment::Center => -excess / 2, _ => 0 };
            pages.push(mk(c, StackPageRole::Incoming, PixelRect::new(0, y, content.width(), h)?, tr.incoming_clip.and_then(|cl| cl.intersection(content)))?);
        }
        Ok(StackGeometry { content, bin, pages, transition: tr, drawable })
    }

    fn allocate_widgets(&self, rect: GdkRectangle) -> Result<(), ToolkitError> {
        let (content, snap) = (self.content_box(rect)?, self.snapshot());
        let g = self.plan_geometry(&snap, content)?;
        let mut sizes = Vec::new();
        for p in &g.pages {
            let c = snap.child(p.child).ok_or_else(missing_child)?;
            let b = if self.inner.embedded { p.parent_bounds } else { p.dispatch };
            c.widget.size_allocate(GdkRectangle { x: narrow(b.x())?, y: narrow(b.y())?, width: b.width() as i32, height: b.height() as i32 })?;
            let a = c.widget.allocation();
            sizes.push((c.id, StackChildSize { width: (a.width.max(0) as u32).min(MAX_PIXEL_COUNT), height: (a.height.max(0) as u32).min(MAX_PIXEL_COUNT) }));
        }
        self.commit(StackChangeKind::Allocation, |s| {
            for (id, sz) in &sizes { if let Some(c) = s.children.iter_mut().find(|c| c.id == *id) { c.allocated_size = *sz; } }
            Ok(Intents::default())
        })?;
        self.configure_native()
    }

    fn capture_page_raster(&self, c: &StackChildSnapshot, draw: &WidgetDraw) -> Result<PageRaster, ToolkitError> {
        let a = c.widget.allocation();
        let logical = PixelRect::new(0, 0, u32::try_from(a.width).map_err(|_| constraint_err())?, u32::try_from(a.height).map_err(|_| constraint_err())?)?;
        let scale = draw.context.device_scale();
        let phys = scale.snap_rect(logical).map_err(|_| overflow_err())?;
        let dims = PixelDimensions::new(phys.width(), phys.height())?;
        let target = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::TRANSPARENT)?));
        let xf = VectorTransform::translation(-f64::from(a.x), -f64::from(a.y)).and_then(|t| t.then(VectorTransform::from_scale(scale))).map_err(|_| overflow_err())?;
        let ctx = WidgetDrawContext::from_device_transform(target.clone(), dims.bounds(), xf, scale, draw.context.output_profile(), None).map_err(|_| overflow_err())?.with_widget_renderer(&self.widget());
        let res = c.widget.draw_checked(&ctx);
        drop(ctx);
        res?;
        let surf = Rc::try_unwrap(target).map_err(|_| constraint_err())?.into_inner();
        Ok(PageRaster { child: c.id, image: Arc::new(ImagePixels::new(surf, draw.context.output_profile())), captured_x: i64::from(a.x), captured_y: i64::from(a.y), scale })
    }

    fn draw_transition(&self, draw: &WidgetDraw, g: &StackGeometry) -> Result<(), ToolkitError> {
        if g.content.is_empty() || !g.drawable { return Ok(()); }
        let snap = self.snapshot();
        let mut rasters = Vec::new();
        for p in g.pages.iter().filter(|p| p.drawable) {
            let out = p.role == StackPageRole::Outgoing;
            let r = match self.inner.outgoing_raster.borrow().clone().filter(|r| out && r.child == p.child) {
                Some(r) => r,
                None => {
                    let r = self.capture_page_raster(snap.child(p.child).ok_or_else(missing_child)?, draw)?;
                    if out { self.inner.outgoing_raster.replace(Some(r.clone())); }
                    r
                }
            };
            rasters.push(r);
        }
        let (x, y) = (g.content.x(), g.content.y());
        let mut local = g.clone();
        local.content = local.content.translated(-x, -y)?;
        local.bin = local.bin.translated(-x, -y)?;
        local.transition.incoming_clip = local.transition.incoming_clip.map(|c| c.translated(-x, -y)).transpose()?;
        for p in &mut local.pages {
            p.parent_bounds = p.parent_bounds.translated(-x, -y)?;
            p.clip = p.clip.map(|c| c.translated(-x, -y)).transpose()?;
        }
        let scale = draw.context.device_scale();
        let phys = scale.snap_rect(local.content).map_err(|_| overflow_err())?;
        let mut target = CpuSurface::new(PixelDimensions::new(phys.width(), phys.height())?, RgbaPixel::TRANSPARENT)?;
        local.compose(&rasters, &mut target, draw.context.output_profile(), scale)?;
        draw.context.paint_scaled_pixels(&ImagePixels::new(target, draw.context.output_profile()), g.content, g.content).map(|_| ())
    }

    fn synchronize_frame_tick(&self) -> Result<(), WidgetError> {
        if self.widget().is_destroyed() || !self.transition_running() {
            if let Some(t) = self.inner.tick.take() { self.widget().remove_tick_callback(t); }
            return Ok(());
        }
        if self.inner.tick.get().is_some() { return Ok(()); }
        let weak = self.downgrade();
        let tick = self.widget().add_tick_callback(move |ev| {
            let Some(s) = weak.upgrade() else { return false };
            if !s.transition_running() { s.inner.tick.set(None); return false; }
            if let Some(t) = ev.clock.get_frame_time().ok().and_then(|t| u64::try_from(t).ok()?.checked_mul(STACK_NS_PER_US)) {
                let _ = s.advance_frame(t);
            }
            s.transition_running()
        })?;
        self.inner.tick.set(Some(tick));
        Ok(())
    }

    fn native_geometry(&self) -> Result<(GdkRectangle, GdkRectangle), ToolkitError> {
        let c = self.content_box(self.widget().allocation())?;
        let tr = transition_geometry(&self.snapshot(), c)?.bin_translation;
        let (w, h) = (narrow(i64::from(c.width()))?, narrow(i64::from(c.height()))?);
        Ok((GdkRectangle { x: narrow(c.x())?, y: narrow(c.y())?, width: w, height: h }, GdkRectangle { x: tr.x, y: tr.y, width: w, height: h }))
    }

    fn configure_native(&self) -> Result<(), ToolkitError> {
        let Some((vw, bw)) = self.native_windows() else { return Ok(()) };
        let (vg, bg) = self.native_geometry()?;
        wait_window(&vw, async {
            for (win, g) in [(&vw, vg), (&bw, bg)] {
                win.move_resize(f64::from(g.x), f64::from(g.y), f64::from(g.width.max(1)), f64::from(g.height.max(1))).await?;
            }
            Ok(())
        })
    }

    fn move_native_bin(&self) -> Result<(), ToolkitError> {
        let Some((_, bw)) = self.native_windows() else { return Ok(()) };
        let (_, bg) = self.native_geometry()?;
        let (x, y) = (f64::from(bg.x), f64::from(bg.y));
        wait_window(&bw, async { if bw.get_position().await? != (x, y) { bw.move_window(x, y).await?; } Ok(()) })
    }

    fn realize_native(&self) -> Result<(), ToolkitError> {
        let w = self.widget();
        w.ensure_live()?;
        if w.get_realized() || self.inner.native.borrow().is_some() {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::AlreadyAttached, "widget native: already realized"));
        }
        let parent = w.get_parent_window()?.ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window"))?;
        let (events, (vg, mut bg)) = (w.get_events(), self.native_geometry()?);
        for c in &self.snapshot().children {
            bg.width = bg.width.max(c.widget.get_preferred_width()?.minimum);
            bg.height = bg.height.max(c.widget.get_preferred_height()?.minimum);
        }
        let backend = parent.native_display();
        let windows = wait_window(&parent, async {
            if w.get_visual().await? != parent.get_visual().await? {
                return Err(ToolkitError::new(ErrorDomain::Window, ErrorKind::Unsupported, "gdk window: unsupported visual"));
            }
            let view = backend.create_child_logical(&parent, vg, events, false).await?.window;
            let bin = backend.create_child_logical(&view, bg, events, false).await?.window;
            Ok(StackNativeWindows { view, bin })
        })?;
        let all = [windows.view.clone(), windows.bin.clone()];
        self.inner.native.replace(Some(windows));
        let res = (|| -> Result<(), ToolkitError> {
            w.realize_default()?;
            for win in &all { w.register_window(win.clone())?; }
            for c in &self.snapshot().children {
                if !c.widget.get_realized() { c.widget.set_parent_window(Some(all[1].clone()))?; }
            }
            wait_window(&all[1], async { all[1].show().await.map(|_| ()).map_err(ToolkitError::from) })
        })();
        if res.is_err() {
            for win in &all { if w.owns_registered_window(win) { let _ = w.unregister_window(win); } }
            drop(self.inner.native.take());
            let _ = w.set_window(None); let _ = w.set_realized(false);
        }
        res
    }

    async fn unrealize_native(&self) -> Result<Option<X11Request>, ToolkitError> {
        let w = self.widget();
        if w.get_mapped() { return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::AlreadyAttached, "widget native: already mapped")); }
        let (mut first, bin) = (None, self.bin_window());
        for c in &self.snapshot().children {
            first = first.or(c.widget.unrealize().await?);
            self.release_bin_parent(&c.widget, bin.as_ref())?;
        }
        if let Some((view, bin)) = self.native_windows() {
            for win in [bin, view] { first = first.or(destroy_widget_child_window(&w, &win).await?); }
        }
        drop(self.inner.native.take());
        Ok(first.or(w.unrealize_default().await?))
    }

    fn release_bin_parent(&self, page: &WidgetState, bin: Option<&GdkWindow>) -> Result<(), ToolkitError> {
        if let (Some(cur), Some(bin)) = (page.get_parent_window()?, bin)
            && cur.shares_object_with(bin) && !page.get_realized()
        {
            page.set_parent_window(None)?;
        }
        Ok(())
    }
}

fn widget_request(w: &WidgetState, axis: WidgetLayoutAxis, for_size: Option<u32>) -> Result<RequestedSize, ToolkitError> {
    let req = match (axis, for_size) {
        (WidgetLayoutAxis::Horizontal, None) => w.get_preferred_width(),
        (WidgetLayoutAxis::Vertical, None) => w.get_preferred_height(),
        (WidgetLayoutAxis::Horizontal, Some(h)) => w.get_preferred_width_for_height(h as i32),
        (WidgetLayoutAxis::Vertical, Some(wd)) => w.get_preferred_height_for_width(wd as i32),
    }?;
    RequestedSize::new(u32::try_from(req.minimum).map_err(|_| constraint_err())?, u32::try_from(req.natural).map_err(|_| constraint_err())?)
}

fn transition_geometry(s: &StackSnapshot, c: PixelRect) -> Result<StackTransitionGeometry, ToolkitError> {
    let anim = s.animation;
    let (tr, prog, eased) = (anim.map_or(StackTransitionType::None, |a| a.transition), anim.map_or(1.0, |a| a.iteration.clamp(0.0, 1.0)), anim.map_or(1.0, StackAnimationSnapshot::eased_progress));
    let (rem, w, h) = (1.0 - eased, i64::from(c.width()), i64::from(c.height()));
    let (mut bx, mut by, mut ox, mut oy) = (0i64, 0i64, 0i64, 0i64);
    let (mut reveal, mut origin) = (c, StackSurfaceOrigin::CapturedAllocation);
    let (mut in_op, mut out_op, mut comp) = (1.0, 1.0, StackComposition::OutgoingThenIncoming);
    use StackTransitionType as T;
    match tr {
        T::Crossfade => { comp = StackComposition::AdditiveCrossfade; in_op = prog; out_op = 1.0 - prog; }
        T::SlideLeft | T::OverLeft => { bx = (w as f64 * rem) as i64; if tr == T::SlideLeft { ox = bx - w; } }
        T::SlideRight | T::OverRight => { bx = (-w as f64 * rem) as i64; if tr == T::SlideRight { ox = bx + w; } }
        T::SlideUp | T::OverUp => { by = (h as f64 * rem) as i64; if tr == T::SlideUp { oy = by - h; } }
        T::SlideDown | T::OverDown => { by = (-h as f64 * rem) as i64; if tr == T::SlideDown { oy = by + h; } }
        T::UnderDown => { let e = (h as f64 * eased) as u32; reveal = PixelRect::new(c.x(), c.y(), c.width(), e)?; oy = i64::from(e); origin = StackSurfaceOrigin::ContentOrigin; comp = StackComposition::IncomingThenOutgoing; }
        T::UnderUp => { let o = (h as f64 * rem) as i64; reveal = PixelRect::new(c.x(), c.y() + o, c.width(), (h - o) as u32)?; oy = o - h; origin = StackSurfaceOrigin::ContentOrigin; comp = StackComposition::IncomingThenOutgoing; }
        T::UnderLeft => { let o = (w as f64 * rem) as i64; reveal = PixelRect::new(c.x() + o, c.y(), (w - o) as u32, c.height())?; ox = o - w; origin = StackSurfaceOrigin::ContentOrigin; comp = StackComposition::IncomingThenOutgoing; }
        T::UnderRight => { let e = (w as f64 * eased) as u32; reveal = PixelRect::new(c.x(), c.y(), e, c.height())?; ox = i64::from(e); origin = StackSurfaceOrigin::ContentOrigin; comp = StackComposition::IncomingThenOutgoing; }
        _ => { comp = StackComposition::IncomingOnly; out_op = 0.0; }
    }
    if comp == StackComposition::OutgoingThenIncoming && let (Some(id), Some(sz)) = (s.outgoing_child, s.outgoing_size) {
        let diff = i64::from(sz.height) - h;
        match s.child(id).ok_or_else(missing_child)?.widget.vertical_alignment_with_baseline() {
            WidgetAlignment::End if diff > 0 => oy -= diff,
            WidgetAlignment::Center => oy -= diff / 2,
            _ => {}
        }
    }
    Ok(StackTransitionGeometry {
        bin_translation: StackTranslation { x: narrow(bx)?, y: narrow(by)? },
        outgoing_translation: StackTranslation { x: narrow(ox)?, y: narrow(oy)? },
        outgoing_origin: origin, incoming_clip: (!reveal.is_empty()).then_some(reveal),
        incoming_opacity: in_op, outgoing_opacity: out_op, composition: comp,
    })
}

impl StackGeometry {
    fn compose(&self, rasters: &[PageRaster], target: &mut CpuSurface, profile: RgbProfile, out_scale: ScaleFactor) -> Result<(), ToolkitError> {
        if !self.drawable { return Ok(()); }
        let find = |role| self.pages.iter().find(|p| p.role == role);
        let (incoming, outgoing) = (find(StackPageRole::Incoming), find(StackPageRole::Outgoing));
        let transparent = ProfiledColor::from_pixel(RgbaPixel::TRANSPARENT, profile);
        let sample = |page: Option<&StackPageAllocation>, lx: f64, ly: f64| -> Result<ProfiledColor, ToolkitError> {
            let Some(p) = page.filter(|p| p.drawable) else { return Ok(transparent) };
            let r = rasters.iter().find(|r| r.child == p.child).ok_or_else(|| layout_err(ErrorKind::NotFound, "stack composition: missing surface"))?;
            let (ox, oy, clip) = if p.role == StackPageRole::Incoming { (p.parent_bounds.x(), p.parent_bounds.y(), p.clip) } else {
                let (bx, by) = match self.transition.outgoing_origin {
                    StackSurfaceOrigin::CapturedAllocation => (r.captured_x, r.captured_y),
                    StackSurfaceOrigin::ContentOrigin => (self.content.x(), self.content.y()),
                };
                let off = self.transition.outgoing_translation;
                (bx + i64::from(off.x), by + i64::from(off.y), Some(self.content))
            };
            if clip.is_none_or(|c| lx < c.x() as f64 || lx >= c.right() as f64 || ly < c.y() as f64 || ly >= c.bottom() as f64) { return Ok(transparent); }
            let f = f64::from(r.scale.numerator()) / f64::from(r.scale.denominator());
            let (sx, sy) = ((lx - ox as f64) * f, (ly - oy as f64) * f);
            let d = r.image.dimensions();
            if sx < 0.0 || sy < 0.0 || sx >= f64::from(d.width()) || sy >= f64::from(d.height()) { return Ok(transparent); }
            let smp = r.image.sample_linear(sx, sy, profile)?;
            let ch = smp.premultiplied.map(|c| if smp.alpha == 0.0 { 0.0 } else { c / smp.alpha });
            Ok(ProfiledColor::encode_output(ch, smp.alpha, profile).color)
        };
        let phys = out_scale.snap_rect(self.content).map_err(|_| layout_err(ErrorKind::InvalidGeometry, "stack composition: invalid dimensions"))?;
        let Some(clip) = phys.intersection(target.dimensions().bounds()) else { return Ok(()) };
        let inv = f64::from(out_scale.denominator()) / f64::from(out_scale.numerator());
        for y in clip.y()..clip.bottom() {
            for x in clip.x()..clip.right() {
                let (lx, ly) = ((x as f64 + 0.5) * inv, (y as f64 + 0.5) * inv);
                let (new, old) = (sample(incoming, lx, ly)?, sample(outgoing, lx, ly)?);
                let bg = ProfiledColor::from_pixel(target.pixel(x as u32, y as u32).unwrap(), profile);
                let group = match self.transition.composition {
                    StackComposition::IncomingOnly => new.convert(profile),
                    StackComposition::OutgoingThenIncoming => new.source_over(old, profile),
                    StackComposition::IncomingThenOutgoing => old.source_over(new, profile),
                    StackComposition::AdditiveCrossfade => {
                        let (nw, ow) = (new.alpha() * self.transition.incoming_opacity, old.alpha() * self.transition.outgoing_opacity);
                        let (a, nl, ol) = (nw + ow, new.linear_in(profile), old.linear_in(profile));
                        ProfiledColor::encode_output(std::array::from_fn(|i| if a == 0.0 { 0.0 } else { (nl[i] * nw + ol[i] * ow) / a }), a.clamp(0.0, 1.0), profile)
                    }
                };
                target.set_pixel(x as u32, y as u32, group.color.source_over(bg, profile).color.to_pixel())?;
            }
        }
        Ok(())
    }
}

struct StackAccessibleClass(WeakStack);
impl AccessibleClass for StackAccessibleClass {
    fn n_children(&self, _: &Accessible) -> Result<usize, ToolkitError> {
        Ok(usize::from(self.0.upgrade().is_some_and(|s| s.read(|st| st.visible_child.is_some()))))
    }
    fn ref_child(&self, _: &Accessible, idx: i32) -> Result<Option<Accessible>, ToolkitError> {
        self.0.upgrade().filter(|_| idx == 0).and_then(|s| s.read(|st| st.selected().map(|p| p.widget.clone()))).map(|p| p.get_accessible()).transpose()
    }
}

struct StackWidgetClass(Weak<Inner>);
impl StackWidgetClass {
    fn owner(&self) -> Result<Stack, ToolkitError> {
        self.0.upgrade().map(|inner| Stack { inner }).ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation"))
    }
    fn measure(&self, axis: WidgetLayoutAxis, c: i32) -> WidgetAxisSize {
        self.owner().ok().and_then(|o| o.measure(axis, u32::try_from(c).ok()).ok())
            .map_or(WidgetAxisSize { minimum: -1, natural: -1 }, |sz| WidgetAxisSize { minimum: sz.minimum() as i32, natural: sz.natural() as i32 })
    }
}

impl WidgetClass for StackWidgetClass {
    // The bin places pages in content-local coordinates. Use the same origin
    // for child damage and input translation as for offscreen drawing.
    fn raster_child_window_origin(&self, w: &WidgetState, _: &WidgetState) -> Option<crate::widget::WidgetWindowOrigin> {
        if self.0.upgrade()?.embedded { return Some(Default::default()); }
        let content = CssBoxExtents::of(w).ok()?.content_box(w.allocation());
        Some(crate::widget::WidgetWindowOrigin { x: content.x, y: content.y })
    }

    fn get_request_mode(&self, _: &WidgetState) -> WidgetRequestMode {
        let Ok(owner) = self.owner() else { return WidgetRequestMode::ConstantSize };
        let (mut hfw, mut wfh) = (0usize, 0usize);
        for c in &owner.snapshot().children {
            match c.widget.request_mode() {
                Ok(WidgetRequestMode::HeightForWidth) => hfw += 1,
                Ok(WidgetRequestMode::WidthForHeight) => wfh += 1,
                Ok(WidgetRequestMode::ConstantSize) => {}
                Err(_) => return WidgetRequestMode::ConstantSize,
            }
        }
        if hfw == 0 && wfh == 0 { WidgetRequestMode::ConstantSize } else if wfh > hfw { WidgetRequestMode::WidthForHeight } else { WidgetRequestMode::HeightForWidth }
    }
    fn preferred_size(&self, _: &WidgetState, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize { self.measure(axis, for_size) }
    fn adjust_size_request(&self, w: &WidgetState, axis: WidgetLayoutAxis, req: WidgetAxisSize) -> Result<WidgetAxisSize, ToolkitError> { adjust_container_size_request(w, axis, req) }
    fn adjust_size_allocation(&self, w: &WidgetState, axis: WidgetLayoutAxis, alloc: WidgetAxisAllocation) -> Result<WidgetAxisAllocation, ToolkitError> { adjust_container_size_allocation(w, axis, alloc) }
    fn size_allocate(&self, w: &WidgetState, rect: GdkRectangle, _: i32) -> Result<(), ToolkitError> {
        let o = self.owner()?; w.set_allocation(rect)?; o.allocate_widgets(rect)
    }
    fn realize(&self, w: &WidgetState) -> Result<(), ToolkitError> {
        let stack = self.owner()?;
        if stack.inner.embedded { w.realize_default() } else { stack.realize_native() }
    }
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let req = w.map_container_default().await?;
            let o = self.owner()?;
            if let Some((view, _)) = o.native_windows() { view.show().await?; }
            o.set_mapped(true)?;
            w.queue_allocate()?;
            Ok(req)
        })
    }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let o = self.owner()?;
            let first = if let Some((view, _)) = o.native_windows() { Some(view.hide().await?) } else { None };
            o.set_mapped(false)?;
            Ok(first.or(w.unmap_container_default().await?))
        })
    }
    fn unrealize<'a>(&'a self, _: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(async move { self.owner()?.unrealize_native().await }) }
    fn direction_changed(&self, w: &WidgetState, _: WidgetLayoutDirection) {
        if let Ok(o) = self.owner() { let _ = o.set_direction(w.direction()); }
        let _ = w.queue_resize();
    }
    fn draw(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        let o = self.owner()?;
        let alloc = o.widget().allocation();
        draw_css_box(&o.widget(), &draw.context, alloc)?;
        let content = o.content_box(alloc)?;
        if o.transition_running() {
            let g = o.plan_geometry(&o.snapshot(), content)?;
            o.draw_transition(draw, &g)?;
            return Ok(false);
        }
        let Some(clip) = draw.context.clip.intersection(content) else { return Ok(false) };
        let mut clipped = draw.clone();
        clipped.context.clip = clip;
        // Page allocations are relative to the bin. Native propagation includes
        // its offset, while an offscreen surface has no bin window.
        if !o.inner.embedded && o.native_windows().is_none() {
            clipped.context = clipped.context.translated(content.x(), content.y())?;
        }
        draw_container_children(&clipped)
    }
}
