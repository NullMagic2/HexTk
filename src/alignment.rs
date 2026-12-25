//! Deprecated GtkAlignment bin widget with padding, alignment, and fill scaling.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::GdkRectangle;
use crate::identity::OwnerId;
use crate::signal::{HandlerId, Signal};
use crate::widget::{WidgetChange, WidgetClass, WidgetError, WidgetState};
use crate::widget_layout::{WidgetAxisSize, WidgetBaselines, WidgetLayoutAxis, WidgetLayoutDirection, WidgetRequestMode};
use crate::widget_object::{OwnedWidget, WidgetObject};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

const ALIGN_PROPS: [&str; 4] = ["xalign", "yalign", "xscale", "yscale"];
const PAD_PROPS: [&str; 4] = ["top-padding", "bottom-padding", "left-padding", "right-padding"];
const NO_BASELINE: WidgetBaselines = WidgetBaselines { minimum: -1, natural: -1 };

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AlignmentValue { Fraction(f32), Padding(u32) }

struct Child { object: OwnedWidget, handler: HandlerId }
struct State { values: [f32; 4], padding: [u32; 4], border: u16, child: Option<Child> }

struct Inner {
    widget: WidgetState,
    owner: OwnerId,
    state: RefCell<State>,
    destroyed: Cell<Option<HandlerId>>,
    changed: Signal<&'static str>,
    error: RefCell<Option<ToolkitError>>,
}
impl Inner {
    fn release(&self, c: Child, destroy: bool) {
        let w = c.object.widget_state();
        w.disconnect_changed(c.handler);
        w.release_container_parent(self.owner);
        if destroy { w.destroy(); }
    }
}
impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(id) = self.destroyed.take() { self.widget.disconnect_changed(id); }
        if let Some(c) = self.state.get_mut().child.take() { self.release(c, true); }
        self.widget.destroy();
    }
}

struct AlignmentClass(Weak<Inner>);
impl AlignmentClass {
    fn run<T>(&self, fallback: T, step: impl FnOnce(&Alignment) -> Result<T, ToolkitError>) -> T {
        let Some(a) = self.0.upgrade().map(Alignment) else { return fallback; };
        step(&a).unwrap_or_else(|e| { a.0.error.replace(Some(e)); fallback })
    }
    fn measure(&self, axis: WidgetLayoutAxis, fs: i32) -> WidgetAxisSize {
        self.run(WidgetAxisSize { minimum: -1, natural: -1 }, |a| a.measure(axis, fs))
    }
}
impl WidgetClass for AlignmentClass {
    fn can_draw_directly(&self) -> bool { true }
    fn map<'a>(&'a self, w: &'a WidgetState) -> crate::widget::WidgetNativeClassFuture<'a> { Box::pin(w.map_container_default()) }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> crate::widget::WidgetNativeClassFuture<'a> { Box::pin(w.unmap_container_default()) }
    fn get_request_mode(&self, _: &WidgetState) -> WidgetRequestMode { self.run(WidgetRequestMode::ConstantSize, Alignment::request_mode) }
    fn get_preferred_width(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Horizontal, -1) }
    fn get_preferred_height(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Vertical, -1) }
    fn get_preferred_width_for_height(&self, _: &WidgetState, h: i32) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Horizontal, h) }
    fn get_preferred_height_for_width(&self, _: &WidgetState, w: i32) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Vertical, w) }
    fn has_baseline_support(&self, _: &WidgetState) -> bool { true }
    fn get_preferred_height_and_baseline_for_width(&self, _: &WidgetState, w: i32) -> (WidgetAxisSize, WidgetBaselines) {
        self.run((WidgetAxisSize { minimum: -1, natural: -1 }, NO_BASELINE), |a| a.measure_with_baseline(WidgetLayoutAxis::Vertical, w))
    }
    fn draw(&self, d: &crate::widget::WidgetDraw) -> bool {
        self.run(false, |a| { if let Some(c) = a.child() { if c.widget_state().is_drawable() { c.widget_state().draw(&d.context)?; } } Ok(false) })
    }
    fn size_allocate(&self, w: &WidgetState, r: GdkRectangle, b: i32) -> Result<(), ToolkitError> {
        let a = Alignment(self.0.upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation"))?);
        w.set_allocation(r)?;
        a.allocate(r, b).map_err(|e| { a.0.error.replace(Some(e)); ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request") })
    }
}

#[derive(Clone)]
pub struct Alignment(Rc<Inner>);

impl WidgetObject for Alignment {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn remove_child(&self, child: &OwnedWidget) -> Result<(), ToolkitError> {
        if !self.child().is_some_and(|e| e.widget_state().shares_state_with(&child.widget_state())) {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::ForeignChild, "widget child removal: not child"));
        }
        self.set_child(None).map_err(ToolkitError::class)
    }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { Ok(self.child().into_iter().collect()) }
}

impl Alignment {
    pub fn new(xalign: f32, yalign: f32, xscale: f32, yscale: f32) -> Result<Self, ToolkitError> {
        let vals = [xalign, yalign, xscale, yscale];
        if vals.iter().any(|v| !v.is_finite()) { return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidArgument, "alignment: invalid policy")); }
        let values = vals.map(|v| v.clamp(0.0, 1.0));
        let al = Self(Rc::new_cyclic(|weak| Inner {
            widget: WidgetState::with_builtin_class(Rc::new(AlignmentClass(weak.clone())), "GtkAlignment", "widget"),
            owner: OwnerId::new(), state: RefCell::new(State { values, padding: [0; 4], border: 0, child: None }),
            destroyed: Cell::new(None), changed: Signal::new(), error: RefCell::new(None),
        }));
        let body = Rc::downgrade(&al.0);
        al.widget().set_owned_body_capture(move || body.upgrade().map(|i| OwnedWidget::new(Alignment(i)))).expect("fresh alignment body capture");
        let weak = Rc::downgrade(&al.0);
        let h = al.widget().connect_changed(move |ev| {
            if let (WidgetChange::Destroyed, Some(inner)) = (ev, weak.upgrade()) {
                if let Some(c) = inner.state.borrow_mut().child.take() { inner.release(c, true); }
            }
        })?;
        al.0.destroyed.set(Some(h));
        Ok(al)
    }

    pub fn widget(&self) -> WidgetState { self.0.widget.clone() }
    pub fn child(&self) -> Option<OwnedWidget> {
        self.0.state.borrow().child.as_ref().filter(|c| !c.object.widget_state().is_destroyed()).map(|c| c.object.clone())
    }

    pub fn set_child(&self, object: Option<OwnedWidget>) -> Result<(), ToolkitError> {
        let same = match (self.child(), &object) { (None, None) => true, (Some(a), Some(b)) => a.widget_state().shares_state_with(&b.widget_state()), _ => false };
        if same { return Ok(()); }
        let prev = self.child();
        if let Some(c) = &object { if c.widget_state().has_container_parent() { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::AlreadyAttached, "widget: already parented")); } }
        let rem_tr = prev.as_ref().map(|c| c.widget_state().prepare_parent_transition(None)).transpose()?;
        let add_tr = object.as_ref().map(|c| c.widget_state().prepare_parent_transition(Some(&self.widget()))).transpose()?;
        let repl = object.as_ref().map(|o| self.adopt(o)).transpose()?;
        if let Some(c) = std::mem::replace(&mut self.0.state.borrow_mut().child, repl) { self.0.release(c, false); }
        if let Some(t) = rem_tr { t.publish_now()?; }
        drop(prev);
        if let Some(t) = add_tr { t.publish_now()?; }
        self.widget().queue_resize()?;
        self.widget().queue_draw()?;
        Ok(())
    }

    fn adopt(&self, obj: &OwnedWidget) -> Result<Child, ToolkitError> {
        let w = obj.widget_state();
        w.claim_container_parent(self.0.owner, &self.widget())?;
        let (weak, obs) = (Rc::downgrade(&self.0), w.downgrade());
        match w.connect_changed(move |ev| {
            if !matches!(ev, WidgetChange::Destroyed) { return; }
            let (Some(inner), Some(w)) = (weak.upgrade(), obs.upgrade()) else { return; };
            let ret = {
                let mut s = inner.state.borrow_mut();
                s.child.as_ref().is_some_and(|c| c.object.widget_state().shares_state_with(&w)).then(|| s.child.take()).flatten()
            };
            if let Some(c) = ret { inner.release(c, false); }
        }) {
            Ok(handler) => Ok(Child { object: obj.clone(), handler }),
            Err(e) => { w.release_container_parent(self.0.owner); Err(e.into()) }
        }
    }

    pub fn set(&self, xalign: f32, yalign: f32, xscale: f32, yscale: f32) {
        if self.widget().is_destroyed() { return; }
        let values = [xalign, yalign, xscale, yscale].map(crate::widget::clamp_unit_f32);
        let prev = std::mem::replace(&mut self.0.state.borrow_mut().values, values);
        if prev == values { return; }
        self.notify_changed(&ALIGN_PROPS, |i| prev[i] != values[i]);
        let _ = self.invalidate_policy();
    }

    pub fn get_padding(&self) -> [u32; 4] { self.0.state.borrow().padding }
    pub fn set_padding(&self, top: u32, bottom: u32, left: u32, right: u32) {
        if self.widget().is_destroyed() { return; }
        let pad = [top, bottom, left, right];
        let prev = std::mem::replace(&mut self.0.state.borrow_mut().padding, pad);
        self.notify_changed(&PAD_PROPS, |i| prev[i] != pad[i]);
        let _ = self.invalidate_policy();
    }

    fn notify_changed(&self, names: &[&'static str; 4], changed: impl Fn(usize) -> bool) {
        let _f = self.widget().freeze_notify();
        for (i, n) in names.iter().enumerate() { if changed(i) { self.widget().notify_property(n); self.0.changed.emit(n); } }
    }
    fn invalidate_policy(&self) -> Result<(), ToolkitError> {
        if let Some(c) = self.child() { c.widget_state().queue_resize()?; }
        self.widget().queue_draw()?;
        Ok(())
    }

    pub fn border_width(&self) -> u16 { self.0.state.borrow().border }
    pub fn set_border_width(&self, border: u16) {
        if self.widget().is_destroyed() || std::mem::replace(&mut self.0.state.borrow_mut().border, border) == border { return; }
        self.widget().notify_property("border-width");
        let _ = self.widget().queue_resize();
        let _ = self.widget().queue_draw();
    }

    pub fn get_property(&self, name: &str) -> Result<AlignmentValue, ToolkitError> {
        let s = self.0.state.borrow();
        if let Some(i) = ALIGN_PROPS.iter().position(|p| *p == name) { return Ok(AlignmentValue::Fraction(s.values[i])); }
        if let Some(i) = PAD_PROPS.iter().position(|p| *p == name) { return Ok(AlignmentValue::Padding(s.padding[i])); }
        Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidProperty, "alignment: invalid property"))
    }

    pub fn set_property(&self, name: &str, value: AlignmentValue) -> Result<(), ToolkitError> {
        if self.widget().is_destroyed() { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed")); }
        let _f = self.widget().freeze_notify();
        let inv = || ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidProperty, "alignment: invalid property");
        match value {
            AlignmentValue::Fraction(v) => {
                let i = ALIGN_PROPS.iter().position(|p| *p == name).ok_or_else(inv)?;
                let mut vals = self.0.state.borrow().values; vals[i] = v;
                self.set(vals[0], vals[1], vals[2], vals[3]);
            }
            AlignmentValue::Padding(v) => {
                let i = PAD_PROPS.iter().position(|p| *p == name).ok_or_else(inv)?;
                let mut p = self.get_padding(); p[i] = v;
                self.set_padding(p[0], p[1], p[2], p[3]);
            }
        }
        if let Some(n) = ALIGN_PROPS.iter().chain(PAD_PROPS.iter()).find(|p| **p == name) { self.widget().notify_property(n); }
        Ok(())
    }

    fn request_mode(&self) -> Result<WidgetRequestMode, ToolkitError> {
        Ok(match self.child() { Some(c) => c.widget_state().request_mode()?, None => WidgetRequestMode::ConstantSize })
    }
    fn layout_state(&self) -> ([f32; 4], [i64; 4], i64, Option<OwnedWidget>) {
        let s = self.0.state.borrow();
        let (v, p, b) = (s.values, s.padding.map(i64::from), i64::from(s.border));
        drop(s);
        (v, p, b, self.child().filter(|c| c.widget_state().is_visible()))
    }

    pub fn measure(&self, axis: WidgetLayoutAxis, fs: i32) -> Result<WidgetAxisSize, ToolkitError> {
        self.measure_with_baseline(axis, fs).map(|(s, _)| s)
    }

    fn measure_with_baseline(&self, axis: WidgetLayoutAxis, for_size: i32) -> Result<(WidgetAxisSize, WidgetBaselines), ToolkitError> {
        if for_size < -1 { return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidArgument, "alignment: invalid policy")); }
        let (values, pad, border, child) = self.layout_state();
        let Some(child) = child else { let b = to_i32(2 * border)?; return Ok((WidgetAxisSize { minimum: b, natural: b }, NO_BASELINE)); };
        let w = child.widget_state();
        let (near, far, onear, ofar, scale, opp) = match axis {
            WidgetLayoutAxis::Horizontal => (pad[2], pad[3], pad[0], pad[1], values[3], WidgetLayoutAxis::Vertical),
            WidgetLayoutAxis::Vertical => (pad[0], pad[1], pad[2], pad[3], values[2], WidgetLayoutAxis::Horizontal),
        };
        let constraint = if for_size == -1 { -1 } else {
            let min = w.preferred_axis(opp, -1)?.minimum;
            let avail = i64::from(for_size) - onear - ofar;
            let c = if avail > i64::from(min) { (f64::from(min) * (1.0 - f64::from(scale)) + avail as f64 * f64::from(scale)) as i64 } else { avail };
            if c < -1 { return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidArgument, "alignment: invalid policy")); }
            to_i32(c)?
        };
        let (size, bl) = if axis == WidgetLayoutAxis::Vertical { w.preferred_height_and_baseline_for_width(constraint)? } else { (w.preferred_axis(axis, constraint)?, NO_BASELINE) };
        let (extra, off) = (near + far + 2 * border, pad[0] + border);
        let adj = |b: i32| if b < 0 { Ok(-1) } else { to_i32(i64::from(b) + off) };
        Ok((WidgetAxisSize { minimum: to_i32(i64::from(size.minimum) + extra)?, natural: to_i32(i64::from(size.natural) + extra)? }, WidgetBaselines { minimum: adj(bl.minimum)?, natural: adj(bl.natural)? }))
    }

    pub fn allocate(&self, rect: GdkRectangle, baseline: i32) -> Result<(), ToolkitError> {
        if rect.width < 0 || rect.height < 0 || baseline < -1 {
            return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidArgument, "alignment: invalid policy"));
        }
        let (values, pad, border, child) = self.layout_state();
        let Some(child) = child else { return Ok(()); };
        let w = child.widget_state();
        let width = to_i32((i64::from(rect.width) - pad[2] - pad[3] - 2 * border).max(1))?;
        let height = to_i32((i64::from(rect.height) - pad[0] - pad[1] - 2 * border).max(1))?;
        let (nw, nh) = if w.request_mode()? == WidgetRequestMode::HeightForWidth {
            let cw = width.min(w.preferred_axis(WidgetLayoutAxis::Horizontal, -1)?.natural);
            (cw, height.min(w.preferred_axis(WidgetLayoutAxis::Vertical, cw)?.natural))
        } else {
            let ch = height.min(w.preferred_axis(WidgetLayoutAxis::Vertical, -1)?.natural);
            (width.min(w.preferred_axis(WidgetLayoutAxis::Horizontal, ch)?.natural), ch)
        };
        let baseline = if baseline == -1 { -1 } else { to_i32(i64::from(baseline) - border - pad[0])? };
        let (ys, ya) = if baseline != -1 { (1.0, 0.0) } else { (f64::from(values[3]), f64::from(values[1])) };
        let cw = (f64::from(nw) * (1.0 - f64::from(values[2])) + f64::from(width) * f64::from(values[2])) as i32;
        let ch = (f64::from(nh) * (1.0 - ys) + f64::from(height) * ys) as i32;
        let rtl = self.widget().direction() == WidgetLayoutDirection::RightToLeft;
        let xa = if rtl { 1.0 - f64::from(values[0]) } else { f64::from(values[0]) };
        let x = (f64::from(rect.x) + border as f64 + pad[if rtl { 3 } else { 2 }] as f64 + xa * f64::from(width - cw)) as i64;
        let y = (f64::from(rect.y) + border as f64 + pad[0] as f64 + ya * f64::from(height - ch)) as i64;
        w.size_allocate_with_baseline(GdkRectangle { x: to_i32(x)?, y: to_i32(y)?, width: cw, height: ch }, baseline)?;
        Ok(())
    }

    pub fn connect_changed(&self, cb: impl Fn(&&'static str) + 'static) -> HandlerId { self.0.changed.connect(cb) }
    pub fn disconnect(&self, h: HandlerId) -> bool { self.0.changed.disconnect(h) }
}

fn to_i32(v: i64) -> Result<i32, ToolkitError> {
    i32::try_from(v).map_err(|_| ToolkitError::new(ErrorDomain::Layout, ErrorKind::Overflow, "alignment: overflow"))
}
