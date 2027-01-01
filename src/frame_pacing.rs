//! Drift-free frame scheduling and the GDK frame clock.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::signal::{HandlerId, Signal};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const NANOSECONDS_PER_SECOND: u64 = 1_000_000_000;
pub(crate) const GDK_FRAME_HISTORY_LENGTH: usize = 16;
pub(crate) const GDK_DEFAULT_REFRESH_INTERVAL_US: i64 = 16_667;
pub(crate) const GDK_MAX_REFRESH_HISTORY_AGE_US: i64 = 150_000;
pub(crate) const GDK_MAX_LAYOUT_PASSES: usize = 4;
const GDK_FRAME_PHASE_COUNT: usize = 7;

fn err_invalid_time() -> ToolkitError {
    ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "gdk frame clock: invalid time")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub(crate) enum GdkFramePhase {
    FlushEvents, BeforePaint, Update, Layout, Paint, AfterPaint, ResumeEvents,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct GdkFramePhases(u8);

impl GdkFramePhases {
    pub const NONE: Self = Self(0);
    pub const fn phase(phase: GdkFramePhase) -> Self { Self(1 << phase as u8) }
    pub const fn union(self, other: Self) -> Self { Self(self.0 | other.0) }
    pub const fn bits(self) -> u8 { self.0 }
    pub const fn contains(self, phase: GdkFramePhase) -> bool { self.0 & (1 << phase as u8) != 0 }
    pub fn remove(&mut self, phase: GdkFramePhase) { self.0 &= !Self::phase(phase).0; }
}

#[derive(Clone, Copy, Default)]
struct TimingState {
    frame_counter: i64,
    frame_time_us: i64,
    predicted_presentation_time_us: i64,
    presentation_time_us: i64,
    refresh_interval_us: i64,
    complete: bool,
}

#[derive(Clone)]
pub(crate) struct GdkFrameTimings(Rc<Cell<TimingState>>);

impl GdkFrameTimings {
    pub(crate) fn get_frame_counter(&self) -> i64 { self.0.get().frame_counter }
    pub fn get_frame_time(&self) -> i64 { self.0.get().frame_time_us }

    fn update(&self, edit: impl FnOnce(&mut TimingState)) -> Result<(), ToolkitError> {
        let mut s = self.0.get();
        if s.complete {
            return Err(ToolkitError::new(ErrorDomain::Render, ErrorKind::AlreadyAttached, "gdk frame clock: already complete"));
        }
        edit(&mut s);
        self.0.set(s);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct GdkRefreshInfo {
    pub refresh_interval_us: i64,
    pub predicted_presentation_time_us: i64,
}

#[doc(hidden)]
pub struct GdkFrameClockInner {
    output_interval_us: Cell<i64>,
    counter: Cell<i64>,
    #[cfg(feature = "render-diagnostics")]
    schedules: Cell<u64>,
    history: RefCell<VecDeque<GdkFrameTimings>>,
    requested: Cell<GdkFramePhases>,
    updating: Cell<u32>,
    frozen: Cell<u32>,
    awaiting_first_frame: Cell<bool>,
    resume_phase: Cell<Option<GdkFramePhase>>,
    deadline: Cell<Option<i64>>,
    last_frame_us: Cell<Option<i64>>,
    last_observed_us: Cell<i64>,
    frame_time_us: Cell<Option<i64>>,
    driving: Cell<bool>,
    source: Box<dyn Fn() -> i64>,
    phases: [Signal<GdkFrameClock>; GDK_FRAME_PHASE_COUNT],
    scheduling: Signal<Option<i64>>,
}

#[derive(Clone)]
pub struct GdkFrameClock(Rc<GdkFrameClockInner>);

crate::impl_rc_handle!(GdkFrameClock => GdkFrameClockInner);
pub(crate) type WeakGdkFrameClock = crate::handle::WeakHandle<GdkFrameClock>;

impl Default for GdkFrameClock {
    fn default() -> Self { Self::new() }
}

impl GdkFrameClock {
    pub fn new() -> Self {
        let epoch = Instant::now();
        Self::with_source(move || i64::try_from(epoch.elapsed().as_micros()).unwrap_or(i64::MAX))
    }

    pub(crate) fn with_source(source: impl Fn() -> i64 + 'static) -> Self {
        Self(Rc::new(GdkFrameClockInner {
            output_interval_us: Cell::new(GDK_DEFAULT_REFRESH_INTERVAL_US),
            counter: Cell::new(-1),
            #[cfg(feature = "render-diagnostics")]
            schedules: Cell::new(0),
            history: RefCell::new(VecDeque::new()),
            requested: Cell::new(GdkFramePhases::NONE),
            updating: Cell::new(0),
            frozen: Cell::new(0),
            awaiting_first_frame: Cell::new(true),
            resume_phase: Cell::new(None),
            deadline: Cell::new(None),
            last_frame_us: Cell::new(None),
            last_observed_us: Cell::new(0),
            frame_time_us: Cell::new(None),
            driving: Cell::new(false),
            source: Box::new(source),
            phases: std::array::from_fn(|_| Signal::new()),
            scheduling: Signal::new(),
        }))
    }

    pub fn downgrade(&self) -> WeakGdkFrameClock { crate::handle::RcHandle::downgrade(self) }
    pub fn same_object(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) }

    pub(crate) fn observe_monotonic_time(&self) -> Result<i64, ToolkitError> {
        let now = (self.0.source)();
        if now < 0 { return Err(err_invalid_time()); }
        let now = now.max(self.0.last_observed_us.get());
        self.0.last_observed_us.set(now);
        Ok(now)
    }

    pub fn get_frame_time(&self) -> Result<i64, ToolkitError> {
        match self.0.frame_time_us.get() {
            Some(t) => Ok(t),
            None => self.observe_monotonic_time(),
        }
    }

    pub(crate) fn get_frame_counter(&self) -> i64 { self.0.counter.get() }
    pub(crate) fn get_current_timings(&self) -> Option<GdkFrameTimings> {
        self.get_timings(self.get_frame_counter())
    }
    pub(crate) fn get_timings(&self, counter: i64) -> Option<GdkFrameTimings> {
        self.0.history.borrow().iter().find(|t| t.get_frame_counter() == counter).cloned()
    }

    pub(crate) fn set_output_refresh_millihz(&self, rate: i32) -> Result<(), ToolkitError> {
        let rate = i64::from(rate);
        let interval = if rate > 0 { ((1_000_000_000 + rate / 2) / rate).max(1) } else { GDK_DEFAULT_REFRESH_INTERVAL_US };
        if self.0.output_interval_us.replace(interval) != interval {
            self.schedule_unless_driving()?;
        }
        Ok(())
    }

    pub(crate) fn get_refresh_info(&self, base_time_us: i64) -> GdkRefreshInfo {
        let mut refresh = self.0.output_interval_us.get();
        for t in self.0.history.borrow().iter().rev() {
            let t = t.0.get();
            if t.refresh_interval_us != 0 { refresh = t.refresh_interval_us; }
            if t.presentation_time_us == 0 { continue; }
            let (present, base) = (i128::from(t.presentation_time_us), i128::from(base_time_us));
            if present > base - i128::from(GDK_MAX_REFRESH_HISTORY_AGE_US) {
                let step = i128::from(refresh);
                let steps = if present < base { (base - present + step - 1) / step } else { 0 };
                return GdkRefreshInfo {
                    refresh_interval_us: refresh,
                    predicted_presentation_time_us: i64::try_from(present + steps * step).unwrap_or(i64::MAX),
                };
            }
            break;
        }
        GdkRefreshInfo { refresh_interval_us: refresh, predicted_presentation_time_us: 0 }
    }

    fn compute_deadline(&self) -> Result<Option<i64>, ToolkitError> {
        if !self.work_pending() || self.is_frozen() { return Ok(None); }
        let now = self.observe_monotonic_time()?;
        let min = match self.0.last_frame_us.get().filter(|_| self.0.resume_phase.get().is_none()) {
            Some(last) => last.saturating_add(self.get_refresh_info(now).refresh_interval_us),
            None => now,
        };
        let earliest = now.max(min);
        Ok(Some(self.0.deadline.get().map_or(earliest, |e| e.min(earliest))))
    }

    fn schedule(&self) -> Result<(), ToolkitError> {
        let d = self.compute_deadline()?;
        self.set_deadline(d);
        Ok(())
    }

    pub(crate) fn flush_input_frame(&self) -> Result<(), ToolkitError> {
        let p = self.0.requested.get();
        if self.0.driving.get() || self.is_frozen()
            || !(p.contains(GdkFramePhase::Layout) || p.contains(GdkFramePhase::Paint))
        {
            return Ok(());
        }
        if let Some(deadline) = self.0.deadline.get() {
            let now = self.observe_monotonic_time()?;
            if deadline > now { self.set_deadline(Some(now)); }
        }
        Ok(())
    }

    fn set_deadline(&self, deadline: Option<i64>) {
        if self.0.deadline.replace(deadline) != deadline { self.emit_schedule(deadline); }
    }

    #[cfg(feature = "render-diagnostics")]
    pub(crate) fn schedule_count(&self) -> u64 { self.0.schedules.get() }

    fn emit_schedule(&self, deadline: Option<i64>) {
        #[cfg(feature = "render-diagnostics")]
        if deadline.is_some() { self.0.schedules.set(self.0.schedules.get() + 1); }
        let ids = self.0.scheduling.snapshot_ids();
        self.0.scheduling.emit_in(&deadline, &ids, |_, ()| false, || self.0.deadline.get() != deadline);
    }

    fn schedule_unless_driving(&self) -> Result<(), ToolkitError> {
        if self.0.driving.get() { Ok(()) } else { self.schedule() }
    }

    fn work_pending(&self) -> bool {
        self.0.updating.get() != 0 || self.0.requested.get() != GdkFramePhases::NONE || self.0.resume_phase.get().is_some()
    }

    pub(crate) fn dispose(&self) {
        self.0.requested.set(GdkFramePhases::NONE);
        self.0.updating.set(0);
        self.0.resume_phase.set(None);
        if self.0.deadline.replace(None).is_some() { self.0.scheduling.emit(&None); }
    }

    pub(crate) fn is_frozen(&self) -> bool { self.0.frozen.get() != 0 }

    pub(crate) fn freeze(&self) -> Result<(), ToolkitError> {
        self.0.frozen.set(self.0.frozen.get() + 1);
        self.schedule()
    }

    pub(crate) fn thaw(&self) -> Result<(), ToolkitError> {
        let count = self.0.frozen.get().checked_sub(1).ok_or_else(|| {
            ToolkitError::new(ErrorDomain::Render, ErrorKind::Overflow, "gdk frame clock: freeze underflow")
        })?;
        self.0.frozen.set(count);
        if count == 0 { self.0.awaiting_first_frame.set(true); }
        self.schedule_unless_driving()
    }

    pub(crate) fn slept_before_frame(&self) -> bool { !self.0.awaiting_first_frame.get() }

    pub(crate) fn complete_timings(&self, timings: &GdkFrameTimings) {
        let _ = timings.update(|s| s.complete = true);
    }

    pub(crate) fn request_phase(&self, phases: GdkFramePhases) -> Result<(), ToolkitError> {
        self.0.requested.set(self.0.requested.get().union(phases));
        if self.0.deadline.get().is_some() { return Ok(()); }
        self.schedule_unless_driving()
    }

    pub(crate) fn begin_updating(&self) -> Result<(), ToolkitError> {
        self.0.updating.set(self.0.updating.get() + 1);
        self.schedule_unless_driving()
    }

    pub(crate) fn end_updating(&self) -> Result<(), ToolkitError> {
        let count = self.0.updating.get().checked_sub(1).ok_or_else(|| {
            ToolkitError::new(ErrorDomain::Render, ErrorKind::Overflow, "gdk frame clock: update underflow")
        })?;
        self.0.updating.set(count);
        self.schedule_unless_driving()
    }

    pub(crate) fn next_wakeup_us(&self) -> Option<i64> { self.0.deadline.get() }

    fn consume(&self, phase: GdkFramePhase) -> bool {
        let req = self.0.requested.get();
        self.0.requested.set(GdkFramePhases(req.0 & !(1 << phase as u8)));
        req.contains(phase)
    }

    fn emit(&self, phase: GdkFramePhase) { self.0.phases[phase as usize].emit(self); }

    pub fn drive(&self) -> Result<bool, ToolkitError> { self.drive_at(self.observe_monotonic_time()?) }

    pub fn drive_at(&self, now_us: i64) -> Result<bool, ToolkitError> {
        if self.0.driving.get() {
            return Err(ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "gdk frame clock: reentered"));
        }
        if now_us < 0 || now_us < self.0.last_observed_us.get() { return Err(err_invalid_time()); }
        self.0.last_observed_us.set(now_us);
        if self.0.deadline.get().is_none_or(|d| now_us < d) { return Ok(false); }
        self.0.driving.set(true);
        let had_deadline = self.0.deadline.replace(None);
        if !self.is_frozen() && self.consume(GdkFramePhase::FlushEvents) {
            self.emit(GdkFramePhase::FlushEvents);
        }
        let non_frame = GdkFramePhases::phase(GdkFramePhase::FlushEvents).union(GdkFramePhases::phase(GdkFramePhase::ResumeEvents));
        if !self.is_frozen() && (self.0.resume_phase.get().is_some() || self.0.updating.get() != 0 || self.0.requested.get().bits() & !non_frame.bits() != 0) {
            let resume = self.0.resume_phase.take();
            let ft = match (resume, self.0.last_frame_us.get()) {
                (Some(_), Some(last)) => last,
                _ => self.begin_frame(now_us.max(self.0.last_observed_us.get())),
            };
            self.0.frame_time_us.set(Some(ft));
            self.dispatch_frame_from(resume.unwrap_or(GdkFramePhase::BeforePaint));
            self.0.frame_time_us.set(None);
        }
        if self.consume(GdkFramePhase::ResumeEvents) { self.emit(GdkFramePhase::ResumeEvents); }
        self.0.driving.set(false);
        let next = self.compute_deadline()?;
        if next.is_some() { self.set_deadline(next); } else if had_deadline.is_some() { self.emit_schedule(None); }
        Ok(true)
    }

    fn begin_frame(&self, now_us: i64) -> i64 {
        let counter = self.get_frame_counter() + 1;
        let timings = GdkFrameTimings(Rc::new(Cell::new(TimingState {
            frame_counter: counter, frame_time_us: now_us,
            predicted_presentation_time_us: self.get_refresh_info(now_us).predicted_presentation_time_us,
            ..TimingState::default()
        })));
        self.0.counter.set(counter);
        self.0.last_frame_us.set(Some(now_us));
        let mut hist = self.0.history.borrow_mut();
        if hist.len() == GDK_FRAME_HISTORY_LENGTH { hist.pop_front(); }
        hist.push_back(timings);
        now_us
    }

    fn dispatch_frame_from(&self, first: GdkFramePhase) {
        use GdkFramePhase::*;
        for phase in [BeforePaint, Update, Layout, Paint, AfterPaint].into_iter().filter(|p| *p as u8 >= first as u8) {
            if self.is_frozen() { self.0.resume_phase.set(Some(phase)); return; }
            match phase {
                Update => if self.consume(phase) || self.0.updating.get() != 0 { self.emit(phase); },
                Layout => {
                    for _ in 0..GDK_MAX_LAYOUT_PASSES {
                        if self.is_frozen() || !self.consume(phase) { break; }
                        self.emit(phase);
                    }
                    if self.is_frozen() { self.0.resume_phase.set(Some(phase)); return; }
                }
                Paint => if self.consume(phase) { self.emit(phase); },
                _ => { self.consume(phase); self.emit(phase); }
            }
        }
        self.0.resume_phase.set(None);
        self.0.awaiting_first_frame.set(false);
    }

    pub(crate) fn set_prediction(&self, timings: &GdkFrameTimings, predicted_us: i64) -> Result<(), ToolkitError> {
        if predicted_us < 0 { return Err(err_invalid_time()); }
        timings.update(|s| s.predicted_presentation_time_us = predicted_us)
    }

    pub(crate) fn connect_phase(&self, phase: GdkFramePhase, cb: impl Fn(&GdkFrameClock) + 'static) -> HandlerId {
        self.0.phases[phase as usize].connect(cb)
    }
    pub(crate) fn connect_schedule(&self, cb: impl Fn(&Option<i64>) + 'static) -> HandlerId {
        self.0.scheduling.connect(cb)
    }
    pub fn disconnect(&self, handler: HandlerId) -> bool {
        self.0.phases.iter().any(|s| s.disconnect(handler)) || self.0.scheduling.disconnect(handler)
    }
}

pub(crate) struct GdkFrameClockIdle(Rc<FrameClockIdleInner>);

enum ScheduledFrame {
    Source(crate::context::MainLoop, crate::context::MainSourceId),
    Task(crate::context::TaskId),
}

struct FrameClockIdleInner {
    clock: WeakGdkFrameClock,
    context: crate::context::WeakMainContext,
    handler: Cell<Option<HandlerId>>,
    scheduled: RefCell<Option<ScheduledFrame>>,
}

impl GdkFrameClockIdle {
    pub(crate) fn attach(clock: &GdkFrameClock, context: &crate::context::MainContext) -> Self {
        let inner = Rc::new(FrameClockIdleInner {
            clock: clock.downgrade(), context: context.downgrade(),
            handler: Cell::new(None), scheduled: RefCell::new(None),
        });
        let weak = Rc::downgrade(&inner);
        let h = clock.connect_schedule(move |d| { if let Some(i) = weak.upgrade() { i.arm(*d); } });
        inner.handler.set(Some(h));
        inner.arm(clock.next_wakeup_us());
        Self(inner)
    }

    pub(crate) fn drives(&self, clock: &GdkFrameClock) -> bool {
        self.0.clock.upgrade().is_some_and(|own| own.same_object(clock))
    }
}

impl FrameClockIdleInner {
    fn cancel_scheduled(&self, ctx: Option<&crate::context::MainContext>) {
        match self.scheduled.borrow_mut().take() {
            Some(ScheduledFrame::Source(main_loop, id)) => { main_loop.source_remove(id); }
            Some(ScheduledFrame::Task(t)) => if let Some(ctx) = ctx { ctx.cancel(t); }
            None => {}
        }
    }

    fn arm(self: &Rc<Self>, deadline: Option<i64>) {
        let Some(ctx) = self.context.upgrade() else { return; };
        self.cancel_scheduled(Some(&ctx));
        let (Some(deadline), Some(clock)) = (deadline, self.clock.upgrade()) else { return; };
        let wait = clock.observe_monotonic_time().map_or(0, |now| deadline.saturating_sub(now));
        let due = Instant::now().checked_add(Duration::from_micros(u64::try_from(wait).unwrap_or(0))).unwrap_or_else(Instant::now);
        let weak = Rc::downgrade(self);
        // Schedule at DEFAULT_IDLE_PRIORITY on the default MainLoop so overrunning frames
        // never starve input (priority 0) or idle_add UI actions (priority 200).
        if let Some(main_loop) = ctx.default_main_loop() {
            let weak_source = weak.clone();
            if let Ok(id) = main_loop.schedule_at(crate::context::DEFAULT_IDLE_PRIORITY, due, move || {
                let Some(i) = weak_source.upgrade() else { return; };
                i.scheduled.borrow_mut().take();
                if let Some(c) = i.clock.upgrade() {
                    let now = c.observe_monotonic_time().unwrap_or(deadline);
                    let _ = c.drive_at(now.max(deadline));
                }
            }) {
                self.scheduled.replace(Some(ScheduledFrame::Source(main_loop, id)));
                return;
            }
        }
        let timer = ctx.deadline(due);
        let task = ctx.spawn_local(async move {
            timer.await;
            let Some(i) = weak.upgrade() else { return; };
            i.scheduled.borrow_mut().take();
            if let Some(c) = i.clock.upgrade() {
                let now = c.observe_monotonic_time().unwrap_or(deadline);
                let _ = c.drive_at(now.max(deadline));
            }
        });
        self.scheduled.replace(Some(ScheduledFrame::Task(task)));
    }
}

impl Drop for FrameClockIdleInner {
    fn drop(&mut self) {
        if let (Some(h), Some(c)) = (self.handler.take(), self.clock.upgrade()) { c.disconnect(h); }
        let ctx = self.context.upgrade();
        self.cancel_scheduled(ctx.as_ref());
    }
}

#[cfg(test)]
#[path = "../drawing_tests/unit/frame_pacing.rs"]
mod tests;
