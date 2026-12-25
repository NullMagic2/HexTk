//! Finite bounded numeric Adjustment with GTK3 signal sequencing and frame-clock animation.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::frame_pacing::{GdkFrameClock, GdkFramePhase};
use crate::signal::{HandlerId, Signal};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AdjustmentSnapshot {
    pub value: f64,
    pub lower: f64,
    pub upper: f64,
    pub step_increment: f64,
    pub page_increment: f64,
    pub page_size: f64,
}
impl AdjustmentSnapshot {
    fn validate(self) -> Result<(), ToolkitError> {
        if [self.value, self.lower, self.upper, self.step_increment, self.page_increment, self.page_size].iter().any(|v| !v.is_finite()) {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "adjustment: non finite"));
        }
        Ok(())
    }
    pub(crate) fn clamped_value(self, value: f64) -> f64 { value.min(self.upper - self.page_size).max(self.lower) }
}

#[derive(Clone, Copy)]
struct AnimationTiming { source: f64, target: f64, start_us: i64, end_us: i64 }

struct AnimationRun { clock: GdkFrameClock, timing: Cell<AnimationTiming>, handler: Cell<Option<HandlerId>>, updating: Cell<bool> }
impl AnimationRun {
    fn finish(&self) {
        if let Some(h) = self.handler.take() { self.clock.disconnect(h); }
        if self.updating.replace(false) { let _ = self.clock.end_updating(); }
    }
}
impl Drop for AnimationRun { fn drop(&mut self) { self.finish(); } }

#[derive(Default)]
struct AnimationState { clock: Option<GdkFrameClock>, duration_ms: u32, running: Option<Rc<AnimationRun>> }

#[derive(Clone, Default)]
pub struct AdjustmentDomain(Rc<Cell<u64>>);
impl AdjustmentDomain {
    pub fn new() -> Self { Self::default() }
    pub fn same_object(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }
    fn stamp(&self) -> u64 { self.0.get() }
    fn advance(&self) { self.0.set(self.0.get().wrapping_add(1)); }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdjustmentProperty { Value, Lower, Upper, StepIncrement, PageIncrement, PageSize }
impl AdjustmentProperty {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Value => "value", Self::Lower => "lower", Self::Upper => "upper",
            Self::StepIncrement => "step-increment", Self::PageIncrement => "page-increment", Self::PageSize => "page-size",
        }
    }
    pub fn get(self, s: AdjustmentSnapshot) -> f64 {
        match self {
            Self::Value => s.value, Self::Lower => s.lower, Self::Upper => s.upper,
            Self::StepIncrement => s.step_increment, Self::PageIncrement => s.page_increment, Self::PageSize => s.page_size,
        }
    }
    fn field(self, s: &mut AdjustmentSnapshot) -> &mut f64 {
        match self {
            Self::Value => &mut s.value, Self::Lower => &mut s.lower, Self::Upper => &mut s.upper,
            Self::StepIncrement => &mut s.step_increment, Self::PageIncrement => &mut s.page_increment, Self::PageSize => &mut s.page_size,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AdjustmentNotification { pub property: AdjustmentProperty, pub value: f64 }

#[doc(hidden)]
pub struct Inner {
    domain: AdjustmentDomain,
    state: RefCell<AdjustmentSnapshot>,
    changed: Signal<AdjustmentSnapshot>,
    value_changed: Signal<AdjustmentSnapshot>,
    property_notify: Signal<AdjustmentNotification>,
    freeze_depth: Cell<usize>,
    pending: RefCell<Vec<AdjustmentProperty>>,
    emitting: [Cell<bool>; 2],
    restart: [Cell<bool>; 2],
    animation: RefCell<AnimationState>,
}
impl Drop for Inner {
    fn drop(&mut self) { if let Some(run) = self.animation.get_mut().running.take() { run.finish(); } }
}

#[derive(Clone)]
pub struct Adjustment { inner: Rc<Inner> }
crate::impl_rc_handle!(Adjustment => Inner, inner);
pub type WeakAdjustment = crate::handle::WeakHandle<Adjustment>;

pub struct AdjustmentNotificationFreeze(Adjustment);
impl AdjustmentNotificationFreeze { pub fn finish(self) {} }
impl Drop for AdjustmentNotificationFreeze { fn drop(&mut self) { self.0.thaw_notify(); } }

impl Adjustment {
    pub fn new(value: f64, lower: f64, upper: f64, step: f64, page: f64, page_size: f64) -> Result<Self, ToolkitError> {
        Self::with_domain(&AdjustmentDomain::new(), value, lower, upper, step, page, page_size)
    }

    pub fn with_domain(domain: &AdjustmentDomain, value: f64, lower: f64, upper: f64, step_increment: f64, page_increment: f64, page_size: f64) -> Result<Self, ToolkitError> {
        let mut state = AdjustmentSnapshot { value, lower, upper, step_increment, page_increment, page_size };
        state.validate()?;
        state.value = state.clamped_value(value);
        if state.value == 0.0 { state.value = 0.0; }
        Ok(Self {
            inner: Rc::new(Inner {
                domain: domain.clone(), state: RefCell::new(state),
                changed: Signal::new(), value_changed: Signal::new(), property_notify: Signal::new(),
                freeze_depth: Cell::new(0), pending: RefCell::new(Vec::new()),
                emitting: Default::default(), restart: Default::default(), animation: RefCell::new(AnimationState::default()),
            }),
        })
    }

    pub fn snapshot(&self) -> AdjustmentSnapshot { *self.inner.state.borrow() }
    pub fn domain(&self) -> AdjustmentDomain { self.inner.domain.clone() }
    pub fn downgrade(&self) -> WeakAdjustment { crate::handle::RcHandle::downgrade(self) }
    pub fn same_owner(&self, other: &Self) -> bool { Rc::ptr_eq(&self.inner, &other.inner) }

    crate::signal_methods! {
        pub connect connect_changed(&AdjustmentSnapshot) => [inner.changed];
        pub disconnect disconnect_changed => [inner.changed];
        pub connect connect_value_changed(&AdjustmentSnapshot) => [inner.value_changed];
        pub disconnect disconnect_value_changed => [inner.value_changed];
        pub connect connect_property_notify(&AdjustmentNotification) => [inner.property_notify];
        pub disconnect disconnect_property_notify => [inner.property_notify];
    }

    pub fn get_value(&self) -> f64 { self.snapshot().value }
    pub fn get_lower(&self) -> f64 { self.snapshot().lower }
    pub fn get_upper(&self) -> f64 { self.snapshot().upper }
    pub fn get_step_increment(&self) -> f64 { self.snapshot().step_increment }
    pub fn get_page_increment(&self) -> f64 { self.snapshot().page_increment }
    pub fn get_page_size(&self) -> f64 { self.snapshot().page_size }

    pub fn get_minimum_increment(&self) -> f64 {
        let s = self.snapshot();
        if s.step_increment == 0.0 && s.page_increment == 0.0 { 0.0 }
        else if s.step_increment == 0.0 { s.page_increment }
        else if s.page_increment == 0.0 || s.step_increment.abs() < s.page_increment.abs() { s.step_increment }
        else { s.page_increment }
    }

    pub fn set_value(&self, value: f64) -> Result<(), ToolkitError> {
        if !value.is_finite() { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "adjustment: non finite")); }
        self.cancel_running();
        let next = self.snapshot().clamped_value(value);
        self.store_value(next);
        Ok(())
    }

    fn store_value(&self, value: f64) {
        if std::mem::replace(&mut self.inner.state.borrow_mut().value, value) != value { self.value_changed(); }
    }

    fn set_property(&self, prop: AdjustmentProperty, value: f64) -> Result<(), ToolkitError> {
        let old = self.snapshot();
        let mut next = old;
        *prop.field(&mut next) = value;
        next.validate()?;
        if next == old { return Ok(()); }
        *self.inner.state.borrow_mut() = next;
        let queued = self.inner.freeze_depth.get() != 0;
        self.notify_property(prop);
        if !queued { self.inner.domain.advance(); self.changed(); }
        Ok(())
    }

    pub fn set_lower(&self, v: f64) -> Result<(), ToolkitError> { self.set_property(AdjustmentProperty::Lower, v) }
    pub fn set_upper(&self, v: f64) -> Result<(), ToolkitError> { self.set_property(AdjustmentProperty::Upper, v) }
    pub fn set_step_increment(&self, v: f64) -> Result<(), ToolkitError> { self.set_property(AdjustmentProperty::StepIncrement, v) }
    pub fn set_page_increment(&self, v: f64) -> Result<(), ToolkitError> { self.set_property(AdjustmentProperty::PageIncrement, v) }
    pub fn set_page_size(&self, v: f64) -> Result<(), ToolkitError> { self.set_property(AdjustmentProperty::PageSize, v) }

    pub fn configure(&self, value: f64, lower: f64, upper: f64, step_increment: f64, page_increment: f64, page_size: f64) -> Result<(), ToolkitError> {
        let old_stamp = self.inner.domain.stamp();
        let mut next = AdjustmentSnapshot { value, lower, upper, step_increment, page_increment, page_size };
        next.validate()?;
        next.value = next.clamped_value(value);
        let value_changed = {
            let mut s = self.inner.state.borrow_mut();
            let vc = s.value != next.value;
            if !vc { next.value = s.value; }
            *s = next;
            vc
        };
        self.freeze_notify();
        for p in [AdjustmentProperty::Lower, AdjustmentProperty::Upper, AdjustmentProperty::StepIncrement, AdjustmentProperty::PageIncrement, AdjustmentProperty::PageSize] {
            self.notify_property(p);
        }
        self.thaw_notify();
        if old_stamp == self.inner.domain.stamp() { self.changed(); }
        if value_changed { self.value_changed(); }
        Ok(())
    }

    pub fn clamp_page(&self, lower: f64, upper: f64) -> Result<(), ToolkitError> {
        if !lower.is_finite() || !upper.is_finite() { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "adjustment: non finite")); }
        if lower > upper { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "adjustment: inverted page")); }
        let emit = {
            let mut s = self.inner.state.borrow_mut();
            let (l, u) = (lower.min(s.upper).max(s.lower), upper.min(s.upper).max(s.lower));
            let mut ch = false;
            if s.value + s.page_size < u { s.value = u - s.page_size; ch = true; }
            if s.value > l { s.value = l; ch = true; }
            ch
        };
        if emit { self.value_changed(); }
        Ok(())
    }

    pub fn property(&self, prop: AdjustmentProperty) -> f64 { prop.get(self.snapshot()) }
    pub fn set_numeric_property(&self, prop: AdjustmentProperty, value: f64) -> Result<(), ToolkitError> {
        let _f = self.freeze_notifications();
        match prop { AdjustmentProperty::Value => self.set_value(value), _ => self.set_property(prop, value) }?;
        self.notify_property(prop);
        Ok(())
    }

    pub fn freeze_notify(&self) { self.inner.freeze_depth.set(self.inner.freeze_depth.get() + 1); }
    pub fn freeze_notifications(&self) -> AdjustmentNotificationFreeze { self.freeze_notify(); AdjustmentNotificationFreeze(self.clone()) }

    pub fn thaw_notify(&self) {
        let d = self.inner.freeze_depth.get();
        if d == 0 { return; }
        self.inner.freeze_depth.set(d - 1);
        if d != 1 { return; }
        let props = self.inner.pending.take();
        let ch = props.iter().any(|p| *p != AdjustmentProperty::Value);
        for p in props.into_iter().rev() { self.emit_property(p); }
        if ch { self.inner.domain.advance(); self.changed(); }
    }

    fn notify_property(&self, prop: AdjustmentProperty) {
        if self.inner.freeze_depth.get() == 0 { self.emit_property(prop); return; }
        let mut p = self.inner.pending.borrow_mut();
        if !p.contains(&prop) { p.push(prop); }
    }
    fn emit_property(&self, property: AdjustmentProperty) {
        self.inner.property_notify.emit(&AdjustmentNotification { property, value: self.property(property) });
    }

    fn emit_numeric(&self, is_value: bool) {
        let slot = usize::from(is_value);
        if self.inner.emitting[slot].replace(true) { self.inner.restart[slot].set(true); return; }
        loop {
            self.inner.restart[slot].set(false);
            let snap = self.snapshot();
            if is_value { self.inner.value_changed.emit(&snap); } else { self.inner.changed.emit(&snap); }
            if !self.inner.restart[slot].get() { break; }
        }
        self.inner.emitting[slot].set(false);
    }

    pub fn changed(&self) { self.emit_numeric(false); }
    pub fn value_changed(&self) { self.emit_numeric(true); self.notify_property(AdjustmentProperty::Value); }

    fn cancel_running(&self) { drop(self.inner.animation.borrow_mut().running.take()); }
    fn running(&self) -> Option<Rc<AnimationRun>> { self.inner.animation.borrow().running.clone() }
    pub fn get_target_value(&self) -> f64 { self.running().map_or_else(|| self.get_value(), |r| r.timing.get().target) }
    pub fn get_animation_duration(&self) -> u32 { self.inner.animation.borrow().duration_ms }

    pub fn enable_animation(&self, clock: Option<&GdkFrameClock>, duration_ms: u32) {
        let same = match (self.inner.animation.borrow().clock.as_ref(), clock) {
            (Some(a), Some(b)) => a.same_object(b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            if let Some(run) = self.running() { self.store_value(run.timing.get().target); self.finish_if_current(&run); }
            drop(std::mem::replace(&mut self.inner.animation.borrow_mut().clock, clock.cloned()));
        }
        self.inner.animation.borrow_mut().duration_ms = duration_ms;
    }

    pub fn animate_to_value(&self, value: f64) -> Result<(), ToolkitError> {
        if !value.is_finite() { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "adjustment: non finite")); }
        let snap = self.snapshot();
        let target = snap.clamped_value(value);
        let (clock, dur) = { let s = self.inner.animation.borrow(); (s.clock.clone(), s.duration_ms) };
        let Some(clock) = clock.filter(|_| dur != 0) else { return self.set_value(value); };
        let running = self.running();
        if running.as_ref().is_some_and(|r| r.timing.get().target == target) { return Ok(()); }
        let start_us = clock.get_frame_time()?;
        let end_us = start_us.checked_add(i64::from(dur) * 1000)
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Io, ErrorKind::Overflow, "adjustment animation: time overflow"))?;
        let timing = AnimationTiming { source: snap.value, target, start_us, end_us };
        if let Some(run) = running { run.timing.set(timing); return Ok(()); }
        let run = Rc::new(AnimationRun { clock: clock.clone(), timing: Cell::new(timing), handler: Cell::new(None), updating: Cell::new(false) });
        let (wa, wr) = (self.downgrade(), Rc::downgrade(&run));
        let h = clock.connect_phase(GdkFramePhase::Update, move |_| {
            if let (Some(a), Some(r)) = (wa.upgrade(), wr.upgrade()) { a.update_animation(&r); }
        });
        run.handler.set(Some(h));
        self.inner.animation.borrow_mut().running = Some(run.clone());
        run.updating.set(true);
        if let Err(e) = clock.begin_updating() { self.finish_if_current(&run); return Err(e.into()); }
        Ok(())
    }

    fn finish_if_current(&self, run: &Rc<AnimationRun>) {
        let ret = {
            let mut s = self.inner.animation.borrow_mut();
            s.running.as_ref().is_some_and(|c| Rc::ptr_eq(c, run)).then(|| s.running.take()).flatten()
        };
        if ret.is_some() { run.finish(); }
    }

    fn update_animation(&self, run: &Rc<AnimationRun>) {
        let Ok(now) = run.clock.get_frame_time() else { self.finish_if_current(run); return; };
        let t = run.timing.get();
        let done = now >= t.end_us;
        let mut val = t.target;
        if !done {
            let sh = (now - t.start_us) as f64 / (t.end_us - t.start_us) as f64 - 1.0;
            let eased = t.source + (sh * sh * sh + 1.0) * (t.target - t.source);
            if eased.is_finite() { val = eased; }
        }
        self.store_value(val);
        if done { self.finish_if_current(run); }
    }
}
