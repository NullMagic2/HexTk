//! Module: hex_toolkit.frame
//! Purpose: Own concrete frame content/label bodies and aspect/alignment policy.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::frame_layout::{
    FrameAllocation, FrameBoxMetrics, FrameChildMeasureSpec, FrameComputedChild, FrameInsets,
    FrameLayout, FrameMeasureContext, FrameMeasureQuery,
};
use crate::geometry::{GdkRectangle, LogicalRect, PixelRect};
use crate::identity::OwnerId;
use crate::signal::{HandlerId, Signal};
use crate::widget::{Label, WidgetChange, WidgetClass, WidgetDraw, WidgetDrawContext, WidgetError, WidgetNativeClassFuture, WidgetState};
use crate::widget_layout::{NO_WIDGET_BASELINE, WidgetAxisSize, WidgetLayoutAxis, WidgetRequestMode};
use crate::widget_object::{OwnedWidget, WidgetObject};
use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::{Rc, Weak};

pub const FRAME_CHILD_SLOTS: usize = 2;
pub const FRAME_CENTER_ALIGNMENT: f32 = 0.5;
pub const MIN_FRAME_ASPECT_RATIO: f64 = 0.0001;
pub const MAX_FRAME_ASPECT_RATIO: f64 = 10_000.0;
pub const DEFAULT_FRAME_ASPECT_RATIO: f32 = 1.0;

const FRAME_BORDER_NODE: &str = "border";
const FRAME_FLAT_CLASS: &str = "flat";
const FRAME_BORDER_EDGES: u32 = 2;

type ComputeChildResult = Result<FrameComputedChild, ToolkitError>;

fn lerr(kind: ErrorKind, msg: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Layout, kind, msg) }
fn lmsg(kind: ErrorKind, msg: String) -> ToolkitError { ToolkitError::message(ErrorDomain::Layout, kind, msg) }
fn provider_err(e: impl fmt::Display) -> ToolkitError { lmsg(ErrorKind::InvalidArgument, format!("frame measure: provider rejected: {:?}", e.to_string())) }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrameSlot { Content, Label }

impl FrameSlot {
    pub(crate) fn index(self) -> usize { match self { Self::Content => 0, Self::Label => 1 } }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameChildId { owner: OwnerId, sequence: u64 }

pub use crate::widget_layout::FrameShadowType;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameLabelAlignment { x: f32, y: f32 }

impl Default for FrameLabelAlignment {
    fn default() -> Self { Self { x: 0.0, y: FRAME_CENTER_ALIGNMENT } }
}

impl FrameLabelAlignment {
    pub fn new(x: f32, y: f32) -> Result<Self, ToolkitError> {
        if !x.is_finite() || !y.is_finite() { return Err(lerr(ErrorKind::InvalidArgument, "frame: nonfinite policy")); }
        Ok(Self { x: x.clamp(0.0, 1.0), y: y.clamp(0.0, 1.0) })
    }
    pub(crate) fn clamped(x: f32, y: f32) -> Self {
        Self { x: crate::widget::clamp_unit_f32(x), y: crate::widget::clamp_unit_f32(y) }
    }
    pub const fn x(self) -> f32 { self.x }
    pub const fn y(self) -> f32 { self.y }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AspectFramePolicy { x: f32, y: f32, ratio: f32, obey_child: bool }

impl Default for AspectFramePolicy {
    fn default() -> Self {
        Self { x: FRAME_CENTER_ALIGNMENT, y: FRAME_CENTER_ALIGNMENT, ratio: DEFAULT_FRAME_ASPECT_RATIO, obey_child: true }
    }
}

impl AspectFramePolicy {
    pub fn new(x: f32, y: f32, ratio: f32, obey_child: bool) -> Result<Self, ToolkitError> {
        if !x.is_finite() || !y.is_finite() || !ratio.is_finite() {
            return Err(lerr(ErrorKind::InvalidArgument, "frame: nonfinite policy"));
        }
        Ok(Self {
            x: x.clamp(0.0, 1.0),
            y: y.clamp(0.0, 1.0),
            ratio: ratio.clamp(MIN_FRAME_ASPECT_RATIO as f32, MAX_FRAME_ASPECT_RATIO as f32),
            obey_child,
        })
    }
    pub(crate) fn clamped(x: f32, y: f32, ratio: f32, obey_child: bool) -> Self {
        let ratio = if ratio.is_nan() {
            DEFAULT_FRAME_ASPECT_RATIO
        } else {
            ratio.clamp(MIN_FRAME_ASPECT_RATIO as f32, MAX_FRAME_ASPECT_RATIO as f32)
        };
        Self { x: crate::widget::clamp_unit_f32(x), y: crate::widget::clamp_unit_f32(y), ratio, obey_child }
    }
    pub const fn x(self) -> f32 { self.x }
    pub const fn y(self) -> f32 { self.y }
    pub const fn ratio(self) -> f32 { self.ratio }
    pub const fn obey_child(self) -> bool { self.obey_child }
}

#[derive(Clone)]
pub struct FrameChildSnapshot {
    pub id: FrameChildId,
    pub slot: FrameSlot,
    pub object: OwnedWidget,
    pub widget: WidgetState,
}

#[derive(Clone)]
pub struct FrameSnapshot {
    pub children: [Option<FrameChildSnapshot>; FRAME_CHILD_SLOTS],
    pub label_alignment: FrameLabelAlignment,
    pub shadow: FrameShadowType,
    pub aspect: Option<AspectFramePolicy>,
    pub allocation: Option<FrameAllocation>,
}

struct State {
    owner: OwnerId,
    next_child: u64,
    snapshot: FrameSnapshot,
    handlers: [Option<HandlerId>; FRAME_CHILD_SLOTS],
}

#[doc(hidden)]
pub struct Inner {
    widget: WidgetState,
    state: RefCell<State>,
    shadow_notify: Signal<FrameShadowType>,
    destroy_handler: Cell<Option<HandlerId>>,
    metrics: Cell<Option<FrameBoxMetrics>>,
    class_error: RefCell<Option<String>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(h) = self.destroy_handler.take() { self.widget.disconnect_changed(h); }
        let s = self.state.get_mut();
        for (child, h) in s.snapshot.children.iter().zip(&mut s.handlers) {
            if let Some(child) = child {
                if let Some(h) = h.take() { child.widget.disconnect_changed(h); }
                child.widget.release_container_parent(s.owner);
            }
        }
    }
}

#[derive(Clone)]
pub struct Frame { inner: Rc<Inner> }

crate::impl_rc_handle!(Frame => Inner, inner);
pub type WeakFrame = crate::handle::WeakHandle<Frame>;

impl Default for Frame { fn default() -> Self { Self::empty(None) } }

impl WidgetObject for Frame {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn add_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        if self.child(FrameSlot::Content).is_some() {
            return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::InvalidArgument, "widget child addition: refused"));
        }
        self.set_content(Some(child.clone())).map_err(ToolkitError::class)
    }
    fn remove_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        let target = child.widget_state();
        let id = [FrameSlot::Content, FrameSlot::Label].into_iter()
            .filter_map(|s| self.child(s))
            .find(|e| e.widget.shares_state_with(&target))
            .map(|e| e.id)
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "widget child removal: not child"))?;
        self.remove(id).map_err(ToolkitError::class)
    }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        Ok(self.inner.state.borrow().snapshot.children.iter().flatten().map(|c| c.object.clone()).collect())
    }
}

impl Frame {
    fn empty(aspect: Option<AspectFramePolicy>) -> Self {
        let name = if aspect.is_some() { "GtkAspectFrame" } else { "GtkFrame" };
        let frame = Self {
            inner: Rc::new_cyclic(|weak| Inner {
                widget: WidgetState::with_builtin_class(Rc::new(FrameWidgetClass(weak.clone())), name, "frame"),
                state: RefCell::new(State {
                    owner: OwnerId::new(),
                    next_child: 0,
                    handlers: [None; FRAME_CHILD_SLOTS],
                    snapshot: FrameSnapshot {
                        children: [None, None],
                        label_alignment: FrameLabelAlignment::default(),
                        shadow: FrameShadowType::default(),
                        aspect,
                        allocation: None,
                    },
                }),
                shadow_notify: Signal::new(),
                destroy_handler: Cell::new(None),
                metrics: Cell::new(None),
                class_error: RefCell::new(None),
            }),
        };
        let body = frame.downgrade();
        frame.widget().set_owned_body_capture(move || body.upgrade().map(OwnedWidget::new)).expect("fresh concrete body capture");
        let weak = frame.downgrade();
        let h = frame.inner.widget.connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) { if let Some(f) = weak.upgrade() { f.destroy_children(); } }
        }).expect("new frame state is live");
        frame.inner.destroy_handler.set(Some(h));
        frame
    }

    pub fn new(label: Option<&str>) -> Result<Self, ToolkitError> {
        let frame = Self::default();
        if let Some(l) = label { frame.set_label(Some(l))?; }
        Ok(frame)
    }

    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn downgrade(&self) -> WeakFrame { crate::handle::RcHandle::downgrade(self) }
    pub fn snapshot(&self) -> FrameSnapshot { self.inner.state.borrow().snapshot.clone() }
    pub fn child(&self, slot: FrameSlot) -> Option<FrameChildSnapshot> { self.inner.state.borrow().snapshot.children[slot.index()].clone() }
    pub fn label(&self) -> Option<String> { self.child(FrameSlot::Label)?.object.downcast_ref::<Label>().map(Label::text) }
    pub fn get_label_widget(&self) -> Option<OwnedWidget> { self.child(FrameSlot::Label).map(|c| c.object) }
    pub fn label_alignment(&self) -> FrameLabelAlignment { self.inner.state.borrow().snapshot.label_alignment }
    pub fn shadow_type(&self) -> FrameShadowType { self.inner.state.borrow().snapshot.shadow }
    pub fn aspect_policy(&self) -> Option<AspectFramePolicy> { self.inner.state.borrow().snapshot.aspect }
    pub fn take_class_error(&self) -> Option<String> { self.inner.class_error.borrow_mut().take() }

    fn live(&self) -> Result<(), ToolkitError> {
        if self.inner.widget.is_destroyed() { Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed")) } else { Ok(()) }
    }

    pub fn set_child(&self, slot: FrameSlot, object: Option<OwnedWidget>) -> Result<(), ToolkitError> {
        self.live()?;
        let widget = object.as_ref().map(OwnedWidget::widget_state);
        let old = self.child(slot);
        if match (&old, &widget) {
            (None, None) => true,
            (Some(o), Some(w)) => o.widget.shares_state_with(w),
            _ => false,
        } { return Ok(()); }
        let mut transitions = Vec::with_capacity(FRAME_CHILD_SLOTS);
        if let Some(o) = old.as_ref().filter(|c| !c.widget.is_destroyed()) { transitions.push(o.widget.prepare_parent_transition(None)?); }
        if let Some(w) = &widget { transitions.push(w.prepare_parent_transition(Some(&self.widget()))?); }
        let replacement = match (object, widget) {
            (Some(o), Some(w)) => Some(self.adopt(slot, o, w)?),
            _ => None,
        };
        let resize = old.as_ref().is_some_and(|c| c.widget.is_visible())
            || replacement.as_ref().is_some_and(|(c, _)| c.widget.is_visible());
        let (rep_child, handler) = match replacement { Some((c, h)) => (Some(c), Some(h)), None => (None, None) };
        let old_handler = {
            let mut s = self.inner.state.borrow_mut();
            let idx = slot.index();
            if let Some(o) = &old { o.widget.release_container_parent(s.owner); }
            s.snapshot.children[idx] = rep_child;
            s.snapshot.allocation = None;
            std::mem::replace(&mut s.handlers[idx], handler)
        };
        if let (Some(o), Some(h)) = (&old, old_handler) { o.widget.disconnect_changed(h); }
        self.publish_slot_change(slot, transitions, resize)
    }

    fn adopt(&self, slot: FrameSlot, object: OwnedWidget, widget: WidgetState) -> Result<(FrameChildSnapshot, HandlerId), ToolkitError> {
        let id = {
            let mut s = self.inner.state.borrow_mut();
            s.next_child += 1;
            FrameChildId { owner: s.owner, sequence: s.next_child }
        };
        widget.claim_container_parent(id.owner, &self.inner.widget)?;
        let weak = self.downgrade();
        match widget.connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) { if let Some(f) = weak.upgrade() { let _ = f.remove_inner(id, true); } }
        }) {
            Ok(h) => Ok((FrameChildSnapshot { id, slot, object, widget }, h)),
            Err(e) => { widget.release_container_parent(id.owner); Err(e) }
        }
    }

    pub fn set_content(&self, object: Option<OwnedWidget>) -> Result<(), ToolkitError> { self.set_child(FrameSlot::Content, object) }
    pub fn set_label_widget(&self, object: Option<OwnedWidget>) -> Result<(), ToolkitError> { self.set_child(FrameSlot::Label, object) }

    pub fn set_label(&self, text: Option<&str>) -> Result<(), ToolkitError> {
        self.live()?;
        let obj = match text {
            Some(t) => { let l = Label::new(t); l.widget().set_visible(true)?; Some(OwnedWidget::new(l)) }
            None => None,
        };
        self.set_label_widget(obj)
    }

    pub fn remove(&self, id: FrameChildId) -> Result<(), ToolkitError> { self.remove_inner(id, false) }

    fn remove_inner(&self, id: FrameChildId, destroyed: bool) -> Result<(), ToolkitError> {
        self.live()?;
        let (slot, child, handler) = {
            let s = self.inner.state.borrow();
            if id.owner != s.owner { return Err(lerr(ErrorKind::ForeignChild, "frame: foreign child")); }
            let slot = s.snapshot.children.iter().flatten().find(|c| c.id == id).map(|c| c.slot)
                .ok_or_else(|| lerr(ErrorKind::NotFound, "frame: missing child"))?;
            let idx = slot.index();
            (slot, s.snapshot.children[idx].clone(), s.handlers[idx])
        };
        let child = child.ok_or_else(|| lerr(ErrorKind::NotFound, "frame: missing child"))?;
        let transition = (!destroyed && !child.widget.is_destroyed()).then(|| child.widget.prepare_parent_transition(None)).transpose()?;
        {
            let mut s = self.inner.state.borrow_mut();
            child.widget.release_container_parent(s.owner);
            let idx = slot.index();
            s.handlers[idx] = None;
            s.snapshot.children[idx] = None;
            s.snapshot.allocation = None;
        }
        if let Some(h) = handler { child.widget.disconnect_changed(h); }
        self.publish_slot_change(slot, transition.into_iter().collect(), child.widget.is_visible())
    }

    fn publish_slot_change(&self, slot: FrameSlot, transitions: Vec<crate::widget::WidgetParentTransition>, resize: bool) -> Result<(), ToolkitError> {
        for t in transitions { t.publish_now()?; }
        if resize && self.widget().is_visible() { self.widget().queue_resize()?; }
        if slot == FrameSlot::Label {
            let _f = self.widget().freeze_notify();
            self.widget().notify_property("label-widget");
            self.widget().notify_property("label");
        }
        Ok(())
    }

    fn notify_changed(&self, names: &[(&'static str, bool)]) {
        let _f = self.widget().freeze_notify();
        for &(name, changed) in names { if changed { self.widget().notify_property(name); } }
    }

    fn commit(&self, resize: bool, edit: impl FnOnce(&mut FrameSnapshot)) -> Result<(), ToolkitError> {
        self.live()?;
        edit(&mut self.inner.state.borrow_mut().snapshot);
        if resize { self.widget().queue_resize()?; }
        Ok(())
    }

    pub fn set_label_alignment(&self, x: f32, y: f32) {
        if self.widget().is_destroyed() { return; }
        let align = FrameLabelAlignment::clamped(x, y);
        let prev = self.label_alignment();
        let _ = self.commit(true, |s| if s.label_alignment != align { s.label_alignment = align; s.allocation = None; });
        self.notify_changed(&[("label-xalign", prev.x() != align.x()), ("label-yalign", prev.y() != align.y())]);
    }

    pub fn set_shadow_type(&self, shadow: FrameShadowType) -> Result<(), ToolkitError> {
        self.live()?;
        let prev = {
            let mut s = self.inner.state.borrow_mut();
            if s.snapshot.shadow == shadow { return Ok(()); }
            s.snapshot.allocation = None;
            std::mem::replace(&mut s.snapshot.shadow, shadow)
        };
        if (prev == FrameShadowType::None) != (shadow == FrameShadowType::None) {
            self.widget().queue_resize()?;
            self.widget().queue_draw()?;
        }
        self.widget().notify_property("shadow-type");
        self.inner.shadow_notify.emit(&self.shadow_type());
        Ok(())
    }

    crate::signal_methods! {
        pub connect connect_shadow_notify(&FrameShadowType) => [inner.shadow_notify];
        pub disconnect disconnect_shadow_notify => [inner.shadow_notify];
    }

    fn set_aspect(&self, policy: AspectFramePolicy) -> Result<(), ToolkitError> {
        let cur = self.aspect_policy().ok_or_else(|| lerr(ErrorKind::InvalidArgument, "frame: not aspect frame"))?;
        let changed = cur != policy;
        self.commit(changed, |s| if changed { s.aspect = Some(policy); s.allocation = None; })?;
        self.notify_changed(&[
            ("xalign", cur.x() != policy.x()),
            ("yalign", cur.y() != policy.y()),
            ("ratio", cur.ratio() != policy.ratio()),
            ("obey-child", cur.obey_child() != policy.obey_child()),
        ]);
        Ok(())
    }

    fn destroy_children(&self) {
        let (children, handlers) = {
            let mut s = self.inner.state.borrow_mut();
            let c = std::mem::replace(&mut s.snapshot.children, [None, None]);
            let h = std::mem::replace(&mut s.handlers, [None; FRAME_CHILD_SLOTS]);
            for child in c.iter().flatten() { child.widget.release_container_parent(s.owner); }
            (c, h)
        };
        for (c, h) in children.iter().zip(handlers) {
            if let (Some(c), Some(h)) = (c, h) { c.widget.disconnect_changed(h); }
        }
        for c in children.iter().flatten() { c.widget.destroy(); }
    }

    pub(crate) fn border_style(&self) -> Result<crate::css::CssComputedStyle, ToolkitError> {
        self.live().map_err(|e| lmsg(ErrorKind::InvalidArgument, format!("frame border: frame: {e:?}")))?;
        let ctx = self.widget().get_style_context().map_err(|e| lmsg(ErrorKind::Style, format!("frame border: style: {e:?}")))?;
        let classes: &[&str] = if self.shadow_type() == FrameShadowType::None { &[FRAME_FLAT_CLASS] } else { &[] };
        let style = ctx.capture()
            .and_then(|root| root.child(FRAME_BORDER_NODE, classes, ctx.get_state()))
            .map_err(|e| lmsg(ErrorKind::InvalidText, format!("frame border: context: {e:?}")))?;
        Ok(style.computed())
    }

    fn resolved_box_metrics(&self) -> Result<FrameBoxMetrics, ToolkitError> {
        match self.inner.metrics.get() {
            Some(m) => Ok(m),
            None => frame_css_box_metrics(self.border_style()?),
        }
    }

    pub fn draw_border(&self, context: &WidgetDrawContext, label_ink: Option<PixelRect>) -> Result<(), ToolkitError> {
        let alloc = self.snapshot().allocation.ok_or_else(|| lerr(ErrorKind::NotFound, "frame border: missing allocation"))?;
        let style = self.border_style()?;
        style.check_uniform_border_paint().map_err(|e| lmsg(ErrorKind::Style, format!("frame border: css: {e:?}")))?;
        let bounds = alloc.border_box.pixel_rect()?;
        let w = style.border_width.min(bounds.width() / FRAME_BORDER_EDGES).min(bounds.height() / FRAME_BORDER_EDGES);
        let gap = match (alloc.label, self.child(FrameSlot::Label)) {
            (Some(l), Some(c)) => {
                let lw = u32::try_from(l.width).map_err(|_| lerr(ErrorKind::InvalidArgument, "frame layout: negative extent"))?;
                let lh = u32::try_from(l.height).map_err(|_| lerr(ErrorKind::InvalidArgument, "frame layout: negative extent"))?;
                let h = label_ink.filter(|_| c.object.downcast_ref::<Label>().is_some()).map_or(lh, |ink| ink.height());
                let y = i64::from(l.y) + (i64::from(lh) - i64::from(h)) / 2;
                Some(PixelRect::new(i64::from(l.x), y, lw, h)?)
            }
            _ => None,
        };
        let ih = bounds.height() - w * FRAME_BORDER_EDGES;
        let strips = [
            bounds,
            PixelRect::new(bounds.x(), bounds.y(), bounds.width(), w)?,
            PixelRect::new(bounds.x(), bounds.bottom() - i64::from(w), bounds.width(), w)?,
            PixelRect::new(bounds.x(), bounds.y() + i64::from(w), w, ih)?,
            PixelRect::new(bounds.right() - i64::from(w), bounds.y() + i64::from(w), w, ih)?,
        ];
        let bg_err = |e: ToolkitError| lmsg(ErrorKind::Render, format!("frame border: background image: {:?}", Box::new(e)));
        for (idx, strip) in strips.into_iter().enumerate() {
            let color = if idx == 0 { style.background } else { style.border }
                .convert(crate::color::RgbProfile::Srgb).color.to_pixel();
            for piece in frame_exclude_gap(strip, gap)? {
                context.fill(piece, color).map_err(|e| ToolkitError::from_debug(ErrorDomain::Layout, ErrorKind::InvalidArgument, e))?;
                if idx == 0 && style.background_image.is_some() {
                    let clip = crate::vector_render::VectorClipRect::from_rect(piece).map_err(bg_err)?;
                    let layers = style.background_image_layers(LogicalRect {
                        x: bounds.x() as f64, y: bounds.y() as f64,
                        width: f64::from(bounds.width()), height: f64::from(bounds.height()),
                    }).map_err(bg_err)?;
                    let fills = crate::css_image::css_background_fills(layers, Some(clip)).map_err(bg_err)?;
                    context.paint_vector_paints(&fills).map_err(bg_err)?;
                }
            }
        }
        Ok(())
    }

    pub fn set_box_metrics(&self, metrics: FrameBoxMetrics) -> Result<(), ToolkitError> {
        FrameLayout::new(self.label_alignment(), self.aspect_policy(), metrics, self.widget().direction())?;
        if self.inner.metrics.get() == Some(metrics) { return Ok(()); }
        self.live()?;
        self.inner.metrics.set(Some(metrics));
        self.commit(true, |s| s.allocation = None)
    }

    pub(crate) fn dispatch_compute_child_allocation(&self, _bounds: PixelRect, parent: &mut dyn FnMut() -> ComputeChildResult) -> ComputeChildResult {
        self.live()?;
        parent()
    }

    fn outer_metrics(&self) -> Result<Option<FrameBoxMetrics>, ToolkitError> {
        self.live()?;
        if !self.widget().is_visible() { return Ok(None); }
        let ctx = self.widget().get_style_context().map_err(|e| provider_err(lmsg(ErrorKind::Style, format!("frame border: style: {e:?}"))))?;
        let style = ctx.capture().map_err(|e| provider_err(lmsg(ErrorKind::InvalidText, format!("frame border: context: {e:?}"))))?;
        frame_css_box_metrics(style.computed()).map(Some).map_err(provider_err)
    }

    fn content_bounds(metrics: Option<FrameBoxMetrics>, bounds: PixelRect) -> Result<PixelRect, ToolkitError> {
        let Some(m) = metrics else { return PixelRect::new(0, 0, 0, 0); };
        let shrink = |ext: u32, axis| -> Result<u32, ToolkitError> {
            u32::try_from((i64::from(ext) - axis_extent(&m, axis)).max(0))
                .map_err(|_| lerr(ErrorKind::Overflow, "frame layout: arithmetic overflow"))
        };
        PixelRect::new(
            bounds.x() + i64::from(m.extents.left),
            bounds.y() + i64::from(m.extents.top),
            shrink(bounds.width(), WidgetLayoutAxis::Horizontal)?,
            shrink(bounds.height(), WidgetLayoutAxis::Vertical)?,
        )
    }

    pub fn compute_child_allocation(&self, bounds: PixelRect) -> ComputeChildResult {
        let content = Self::content_bounds(self.outer_metrics()?, bounds)?;
        self.measurement_context()?.compute_child_allocation(content, &mut Self::measure_query)
    }

    fn measurement_context(&self) -> Result<FrameMeasureContext, ToolkitError> {
        let snap = self.snapshot();
        let specs = snap.children.iter().flatten().map(|c| {
            Ok(FrameChildMeasureSpec { id: c.id, mode: c.widget.request_mode().map_err(provider_err)? })
        }).collect::<Result<Vec<_>, ToolkitError>>()?;
        FrameMeasureContext::new(self, &specs, self.resolved_box_metrics().map_err(provider_err)?, self.widget().direction())
    }

    fn measure_query(query: &FrameMeasureQuery) -> Result<crate::layout::RequestedSize, ToolkitError> {
        let child = query.object.upgrade().ok_or_else(|| lerr(ErrorKind::NotFound, "frame measure: unknown child"))?;
        let size = child.widget_state().preferred_axis(query.axis, query.for_size.map_or(-1, |s| s as i32)).map_err(provider_err)?;
        crate::layout::RequestedSize::new(size.minimum as u32, size.natural as u32)
    }

    pub(crate) fn measure_body(&self, axis: WidgetLayoutAxis, for_size: i32) -> Result<WidgetAxisSize, ToolkitError> {
        if for_size < -1 { return Err(lerr(ErrorKind::InvalidArgument, "frame measure: invalid constraint")); }
        let Some(m) = self.outer_metrics()? else { return Ok(WidgetAxisSize { minimum: 0, natural: 0 }); };
        let opp = match axis { WidgetLayoutAxis::Horizontal => WidgetLayoutAxis::Vertical, WidgetLayoutAxis::Vertical => WidgetLayoutAxis::Horizontal };
        let constraint = (for_size >= 0).then(|| (i64::from(for_size) - axis_extent(&m, opp)).max(0) as u32);
        let measured = self.measurement_context()?.measure(axis, constraint, &mut Self::measure_query)?;
        let floor = match axis { WidgetLayoutAxis::Horizontal => m.minimum_width, WidgetLayoutAxis::Vertical => m.minimum_height };
        let adj = |v: u32| i32::try_from(i64::from(v.max(floor)) + axis_extent(&m, axis))
            .map_err(|_| lerr(ErrorKind::Overflow, "frame layout: arithmetic overflow"));
        Ok(WidgetAxisSize { minimum: adj(measured.minimum())?, natural: adj(measured.natural())? })
    }

    pub fn allocate_body(&self, rect: GdkRectangle, _baseline: i32) -> Result<FrameAllocation, ToolkitError> {
        let (Ok(w), Ok(h)) = (u32::try_from(rect.width), u32::try_from(rect.height)) else {
            return Err(lerr(ErrorKind::InvalidArgument, "frame measure: invalid constraint"));
        };
        let bounds = PixelRect::new(i64::from(rect.x), i64::from(rect.y), w, h)
            .map_err(|_| lerr(ErrorKind::InvalidArgument, "frame measure: invalid constraint"))?;
        let content = Self::content_bounds(self.outer_metrics()?, bounds)?;
        let children = self.snapshot().children;
        let alloc = self.measurement_context()?.allocate(content, &mut Self::measure_query)?;
        self.commit(false, |s| s.allocation = Some(alloc.clone()))?;
        for slot in [FrameSlot::Label, FrameSlot::Content] {
            let geom = match slot { FrameSlot::Content => alloc.content, FrameSlot::Label => alloc.label };
            if let (Some(c), Some(g)) = (&children[slot.index()], geom) {
                c.widget.size_allocate_with_baseline(
                    GdkRectangle { x: g.x, y: g.y, width: g.width, height: g.height },
                    NO_WIDGET_BASELINE,
                ).map_err(provider_err)?;
            }
        }
        Ok(alloc)
    }
}

#[derive(Clone)]
pub struct AspectFrame { frame: Frame }

impl crate::handle::RcHandle for AspectFrame {
    type Inner = Inner;
    fn as_rc(&self) -> &Rc<Self::Inner> { &self.frame.inner }
    fn from_rc(inner: Rc<Self::Inner>) -> Self { Self { frame: Frame { inner } } }
}
pub type WeakAspectFrame = crate::handle::WeakHandle<AspectFrame>;

impl Default for AspectFrame {
    fn default() -> Self { Self { frame: Frame::empty(Some(AspectFramePolicy::default())) } }
}

impl WidgetObject for AspectFrame {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn add_child(&self, c: &OwnedWidget) -> Result<(), ToolkitError> { self.frame.add_child(c) }
    fn remove_child(&self, c: &OwnedWidget) -> Result<(), ToolkitError> { self.frame.remove_child(c) }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.frame.show_all_children() }
}

impl AspectFrame {
    pub fn new(label: Option<&str>, policy: AspectFramePolicy) -> Result<Self, ToolkitError> {
        let a = Self { frame: Frame::empty(Some(policy)) };
        if let Some(l) = label { a.frame.set_label(Some(l))?; }
        Ok(a)
    }
    pub fn frame(&self) -> Frame { self.frame.clone() }
    pub fn downgrade(&self) -> WeakAspectFrame { crate::handle::RcHandle::downgrade(self) }
    pub fn widget(&self) -> WidgetState { self.frame.widget() }
    pub fn policy(&self) -> AspectFramePolicy { self.frame.aspect_policy().expect("aspect frame retains policy") }
    pub fn set(&self, x: f32, y: f32, ratio: f32, obey_child: bool) {
        if !self.widget().is_destroyed() {
            let _ = self.frame.set_aspect(AspectFramePolicy::clamped(x, y, ratio, obey_child));
        }
    }
}

fn frame_exclude_gap(r: PixelRect, gap: Option<PixelRect>) -> Result<Vec<PixelRect>, ToolkitError> {
    let Some(g) = gap.and_then(|g| r.intersection(g)) else { return Ok(vec![r]); };
    [
        (r.x(), r.y(), r.width(), (g.y() - r.y()) as u32),
        (r.x(), g.bottom(), r.width(), (r.bottom() - g.bottom()) as u32),
        (r.x(), g.y(), (g.x() - r.x()) as u32, g.height()),
        (g.right(), g.y(), (r.right() - g.right()) as u32, g.height()),
    ].into_iter()
        .filter(|&(_, _, w, h)| w != 0 && h != 0)
        .map(|(x, y, w, h)| PixelRect::new(x, y, w, h))
        .collect()
}

fn frame_css_box_metrics(s: crate::css::CssComputedStyle) -> Result<FrameBoxMetrics, ToolkitError> {
    let ext = |p: u32, m: i32| i32::try_from(i64::from(s.border_width) + i64::from(p) + i64::from(m))
        .map_err(|_| lerr(ErrorKind::Overflow, "frame layout: arithmetic overflow"));
    Ok(FrameBoxMetrics {
        extents: FrameInsets {
            left: ext(s.padding.left, s.margin.left)?, right: ext(s.padding.right, s.margin.right)?,
            top: ext(s.padding.top, s.margin.top)?, bottom: ext(s.padding.bottom, s.margin.bottom)?,
        },
        minimum_width: s.minimum_width,
        minimum_height: s.minimum_height,
    })
}

fn axis_extent(m: &FrameBoxMetrics, axis: WidgetLayoutAxis) -> i64 {
    match axis {
        WidgetLayoutAxis::Horizontal => i64::from(m.extents.left) + i64::from(m.extents.right),
        WidgetLayoutAxis::Vertical => i64::from(m.extents.top) + i64::from(m.extents.bottom),
    }
}

struct FrameWidgetClass(Weak<Inner>);

impl FrameWidgetClass {
    fn measure(&self, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize {
        let Some(inner) = self.0.upgrade() else { return WidgetAxisSize { minimum: 0, natural: 0 }; };
        let frame = Frame { inner };
        frame.measure_body(axis, for_size).unwrap_or_else(|e| {
            frame.inner.class_error.replace(Some(e.to_string()));
            WidgetAxisSize { minimum: -1, natural: -1 }
        })
    }
}

impl WidgetClass for FrameWidgetClass {
    fn can_draw_directly(&self) -> bool { true }
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(w.map_container_default()) }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(w.unmap_container_default()) }
    fn draw_checked(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        self.draw(draw);
        crate::container::draw_container_children(draw)
    }
    fn draw(&self, draw: &WidgetDraw) -> bool {
        if let Some(inner) = self.0.upgrade() {
            let frame = Frame { inner };
            if let Err(e) = frame.draw_border(&draw.context, None) { frame.inner.class_error.replace(Some(e.to_string())); }
        }
        false
    }
    fn get_request_mode(&self, _: &WidgetState) -> WidgetRequestMode { WidgetRequestMode::HeightForWidth }
    fn get_preferred_width(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Horizontal, -1) }
    fn get_preferred_height(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Vertical, -1) }
    fn get_preferred_width_for_height(&self, _: &WidgetState, h: i32) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Horizontal, h) }
    fn get_preferred_height_for_width(&self, _: &WidgetState, w: i32) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Vertical, w) }
    fn size_allocate(&self, w: &WidgetState, rect: GdkRectangle, baseline: i32) -> Result<(), ToolkitError> {
        let inner = self.0.upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation"))?;
        let frame = Frame { inner };
        w.set_allocation(rect)?;
        if !w.is_visible() { return w.set_clip(GdkRectangle { x: 0, y: 0, width: 0, height: 0 }); }
        frame.allocate_body(rect, baseline).map(drop).map_err(|e| {
            frame.inner.class_error.replace(Some(e.to_string()));
            ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request")
        })
    }
}
