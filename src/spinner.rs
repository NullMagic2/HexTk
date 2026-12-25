//! Activity spinner widget with clock-driven tick animation and faded spoke vector primitives.

use crate::box_layout::BoxMeasurement;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::{GdkRectangle, PixelRect};
use crate::identity::OwnerId;
use crate::layout::{MAX_PIXEL_COUNT, RequestedSize};
use crate::signal::HandlerId;
use crate::vector_path::{FlattenOptions, FlattenedPath, PathBuilder, PathCommand, PathPoint};
use crate::vector_stroke::{StrokeGeometry, StrokeOptions};
use crate::widget::{WidgetChange, WidgetClass, WidgetState};
use crate::widget_layout::{WidgetAxisSize, WidgetLayoutAxis, WidgetRequestMode};
use crate::widget_object::WidgetObject;
use std::cell::Cell;
use std::f64::consts::TAU;
use std::rc::{Rc, Weak};
use std::sync::Arc;

pub const DEFAULT_SPINNER_ICON_SIZE: u32 = 16;
pub const DEFAULT_SPINNER_PERIOD_NS: u64 = 1_000_000_000;
pub const SPINNER_SPOKE_COUNT: usize = 12;
pub const SPINNER_SPOKE_WIDTH: f64 = 2.0;
pub const SPINNER_INSET_FRACTION: f64 = 0.7;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SpinnerAnimationId { owner: OwnerId, sequence: u64 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SpinnerSnapshot {
    pub running: bool,
    pub animations_enabled: bool,
    pub period_ns: u64,
    pub animation_id: Option<SpinnerAnimationId>,
    pub phase_ns: u64,
    pub last_observed_time_ns: Option<u64>,
}
impl SpinnerSnapshot {
    pub const fn node_name(self) -> &'static str { "spinner" }
    pub const fn checked(self) -> bool { self.running }
}

fn render_err(e: impl std::fmt::Display) -> ToolkitError { ToolkitError::from_display(ErrorDomain::Widget, ErrorKind::Render, e) }

#[doc(hidden)]
pub struct Inner {
    owner: OwnerId,
    widget: WidgetState,
    snapshot: Cell<SpinnerSnapshot>,
    tick: Cell<Option<crate::widget::WidgetTickId>>,
    next_animation: Cell<u64>,
    anchor_ns: Cell<Option<u64>>,
    base_handler: Cell<Option<HandlerId>>,
}
impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(t) = self.tick.take() { self.widget.remove_tick_callback(t); }
        if let Some(h) = self.base_handler.take() { self.widget.disconnect_changed(h); }
    }
}

#[derive(Clone)]
pub struct Spinner { inner: Rc<Inner> }
crate::impl_rc_handle!(Spinner => Inner, inner);
pub type WeakSpinner = crate::handle::WeakHandle<Spinner>;
impl Default for Spinner { fn default() -> Self { Self::new() } }
impl WidgetObject for Spinner { fn widget_state(&self) -> WidgetState { self.widget() } }

struct SpinnerWidgetClass(Weak<Inner>);
impl SpinnerWidgetClass {
    fn spinner(&self) -> Option<Spinner> { self.0.upgrade().map(|inner| Spinner { inner }) }
    fn measure(&self, axis: WidgetLayoutAxis) -> WidgetAxisSize {
        let Some(s) = self.spinner() else { return WidgetAxisSize { minimum: 0, natural: 0 }; };
        match s.styled_metrics() {
            Ok((_, m)) => {
                let sz = match axis { WidgetLayoutAxis::Horizontal => m.requests.horizontal, WidgetLayoutAxis::Vertical => m.requests.vertical };
                WidgetAxisSize { minimum: sz.minimum() as i32, natural: sz.natural() as i32 }
            }
            Err(_) => WidgetAxisSize { minimum: -1, natural: -1 },
        }
    }
}
impl WidgetClass for SpinnerWidgetClass {
    fn get_request_mode(&self, _: &WidgetState) -> WidgetRequestMode { WidgetRequestMode::ConstantSize }
    fn get_preferred_width(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Horizontal) }
    fn get_preferred_height(&self, _: &WidgetState) -> WidgetAxisSize { self.measure(WidgetLayoutAxis::Vertical) }
    fn size_allocate(&self, w: &WidgetState, a: GdkRectangle, _: i32) -> Result<(), ToolkitError> { w.set_allocation(a)?; w.set_clip(a) }
    fn draw(&self, d: &crate::widget::WidgetDraw) -> bool { if let Some(s) = self.spinner() { let _ = s.draw_styled(&d.context); } false }
}

impl Spinner {
    pub fn new() -> Self {
        let s = Self {
            inner: Rc::new_cyclic(|weak| Inner {
                owner: OwnerId::new(),
                widget: WidgetState::with_builtin_class(Rc::new(SpinnerWidgetClass(weak.clone())), "GtkSpinner", "spinner"),
                snapshot: Cell::new(SpinnerSnapshot { running: false, animations_enabled: true, period_ns: DEFAULT_SPINNER_PERIOD_NS, animation_id: None, phase_ns: 0, last_observed_time_ns: None }),
                tick: Cell::new(None), next_animation: Cell::new(0), anchor_ns: Cell::new(None), base_handler: Cell::new(None),
            }),
        };
        s.widget().set_has_window(false).expect("fresh windowless Spinner");
        let body = s.downgrade();
        s.widget().set_owned_body_capture(move || body.upgrade().map(crate::widget_object::OwnedWidget::new)).expect("fresh Spinner body");
        let weak = s.downgrade();
        let h = s.widget().connect_changed(move |c| { if let (WidgetChange::Destroyed, Some(sp)) = (c, weak.upgrade()) { sp.destroyed(); } }).expect("new spinner base is live");
        s.inner.base_handler.set(Some(h));
        s
    }

    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn downgrade(&self) -> WeakSpinner { crate::handle::RcHandle::downgrade(self) }
    pub fn snapshot(&self) -> SpinnerSnapshot { self.inner.snapshot.get() }
    pub fn is_running(&self) -> bool { self.snapshot().running }
    pub fn animation_id(&self) -> Option<SpinnerAnimationId> { self.snapshot().animation_id }
    pub fn needs_frame(&self) -> bool {
        let snap = self.snapshot();
        !self.widget().is_destroyed() && snap.running && snap.animations_enabled
            && self.widget().setting_boolean("gtk-enable-animations", true) && self.widget().is_effectively_visible()
    }
    fn live(&self) -> Result<(), ToolkitError> {
        if self.widget().is_destroyed() { Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed")) } else { Ok(()) }
    }
    fn next_identity(&self) -> SpinnerAnimationId {
        let seq = self.inner.next_animation.get() + 1;
        self.inner.next_animation.set(seq);
        SpinnerAnimationId { owner: self.inner.owner, sequence: seq }
    }
    fn publish(&self, redraw: bool) {
        if redraw && !self.widget().is_destroyed() { let _ = self.widget().queue_draw(); }
        let _ = self.synchronize_tick();
    }

    pub fn start(&self) -> Result<(), ToolkitError> { self.set_running(true) }
    pub fn stop(&self) -> Result<(), ToolkitError> { self.set_running(false) }

    pub fn set_running(&self, running: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let before = self.snapshot();
        if before.running == running { return Ok(()); }
        let animation_id = (running && !self.widget().is_destroyed()).then(|| self.next_identity());
        self.inner.anchor_ns.set(None);
        self.inner.snapshot.set(SpinnerSnapshot { running, animation_id, phase_ns: 0, ..before });
        self.widget().notify_property("active");
        let f = crate::widget::WidgetStateFlags::CHECKED;
        let _ = if running { self.widget().set_state_flags(f, false) } else { self.widget().unset_state_flags(f) };
        self.publish(true);
        Ok(())
    }

    pub fn set_period_ns(&self, period_ns: u64) -> Result<(), ToolkitError> {
        if period_ns == 0 { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "spinner: invalid clock")); }
        self.set_animation_policy(period_ns, self.snapshot().animations_enabled)
    }
    pub fn set_animations_enabled(&self, enabled: bool) -> Result<(), ToolkitError> { self.set_animation_policy(self.snapshot().period_ns, enabled) }
    fn set_animation_policy(&self, period_ns: u64, enabled: bool) -> Result<(), ToolkitError> {
        self.live()?;
        let before = self.snapshot();
        if before.period_ns == period_ns && before.animations_enabled == enabled { return Ok(()); }
        self.inner.anchor_ns.set(None);
        self.inner.snapshot.set(SpinnerSnapshot { period_ns, animations_enabled: enabled, animation_id: before.running.then(|| self.next_identity()), phase_ns: 0, ..before });
        self.publish(true);
        Ok(())
    }

    pub fn advance_frame(&self, identity: SpinnerAnimationId, now_ns: u64) -> Result<(), ToolkitError> {
        self.live()?;
        let before = self.snapshot();
        if !before.running { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "spinner: not running")); }
        if before.animation_id != Some(identity) { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "spinner: stale animation")); }
        if !before.animations_enabled { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Io, "spinner: animations disabled")); }
        if before.last_observed_time_ns.is_some_and(|p| now_ns < p) { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "spinner: non monotonic time")); }
        let anchor = self.inner.anchor_ns.get();
        if before.last_observed_time_ns == Some(now_ns) && anchor.is_some() { return Ok(()); }
        let anchor = anchor.unwrap_or(now_ns);
        let phase_ns = (now_ns - anchor) % before.period_ns;
        self.inner.anchor_ns.set(Some(anchor));
        self.inner.snapshot.set(SpinnerSnapshot { phase_ns, last_observed_time_ns: Some(now_ns), ..before });
        self.publish(before.phase_ns != phase_ns);
        Ok(())
    }

    pub fn reset_clock(&self) -> Result<(), ToolkitError> {
        self.live()?;
        let before = self.snapshot();
        if before.running { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::AlreadyAttached, "spinner: already running")); }
        if before.last_observed_time_ns.is_none() { return Ok(()); }
        self.inner.anchor_ns.set(None);
        self.inner.snapshot.set(SpinnerSnapshot { last_observed_time_ns: None, ..before });
        self.publish(false);
        Ok(())
    }

    fn destroyed(&self) {
        self.inner.anchor_ns.set(None);
        self.inner.snapshot.set(SpinnerSnapshot { animation_id: None, phase_ns: 0, ..self.snapshot() });
        self.publish(false);
    }

    fn styled_metrics(&self) -> Result<(crate::css::CssComputedStyle, SpinnerLayoutMetrics), ToolkitError> {
        let style = self.widget().get_style_context().map_err(render_err)?.capture().map_err(render_err)?.computed();
        let lim = || ToolkitError::new(ErrorDomain::Widget, ErrorKind::Overflow, "spinner: extent limit");
        let axis_sz = |min: u32, extras: [i64; 6]| -> Result<RequestedSize, ToolkitError> {
            let content = if min == 0 { DEFAULT_SPINNER_ICON_SIZE } else { min };
            let sz = u32::try_from(extras.into_iter().fold(i64::from(content), |a, b| a + b).max(0)).ok().filter(|s| *s <= MAX_PIXEL_COUNT).ok_or_else(lim)?;
            RequestedSize::new(sz, sz)
        };
        let (b, p, m) = (i64::from(style.border_width), style.padding, style.margin);
        let horiz = axis_sz(style.minimum_width, [b, b, i64::from(p.left), i64::from(p.right), i64::from(m.left), i64::from(m.right)])?;
        let vert = axis_sz(style.minimum_height, [b, b, i64::from(p.top), i64::from(p.bottom), i64::from(m.top), i64::from(m.bottom)])?;
        let ins = |pad: u32, mar: i32| u32::try_from((b + i64::from(pad) + i64::from(mar)).max(0)).map_err(|_| lim());
        Ok((style, SpinnerLayoutMetrics {
            requests: BoxMeasurement { horizontal: horiz, vertical: vert },
            insets: SpinnerInsets { left: ins(p.left, m.left)?, right: ins(p.right, m.right)?, top: ins(p.top, m.top)?, bottom: ins(p.bottom, m.bottom)? },
        }))
    }

    pub fn draw_styled(&self, ctx: &crate::widget::WidgetDrawContext) -> Result<(), ToolkitError> {
        use crate::vector_render::{VectorClipRect, VectorClippedPaintFill, VectorPaint, VectorPaintFill};
        let (style, metrics) = self.styled_metrics()?;
        let a = self.widget().allocation();
        let lim = || ToolkitError::new(ErrorDomain::Widget, ErrorKind::Overflow, "spinner: extent limit");
        let (w, h) = (u32::try_from(a.width).map_err(|_| lim())?, u32::try_from(a.height).map_err(|_| lim())?);
        if w == 0 || h == 0 { return Ok(()); }
        let bounds = PixelRect::new(i64::from(a.x), i64::from(a.y), w, h)?;
        if bounds.intersection(ctx.clip).is_none() { return Ok(()); }
        let geom = self.allocate(bounds, metrics)?;
        style.check_uniform_border_paint()?;
        let fills = geom.vector_fills(style.color, FlattenOptions::default()).map_err(render_err)?;
        if !style.border_radii.is_right_angled() || style.icon_effect != crate::css::CssIconEffect::None {
            return Err(ToolkitError::new(ErrorDomain::Style, ErrorKind::Unsupported, "Spinner rounded borders and icon effects are not implemented"));
        }
        let m = style.margin;
        let nofit = || ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "spinner: insets do not fit");
        let bg = PixelRect::new(bounds.x() + i64::from(m.left), bounds.y() + i64::from(m.top), u32::try_from(i64::from(w) - m.horizontal()).map_err(|_| nofit())?, u32::try_from(i64::from(h) - m.vertical()).map_err(|_| nofit())?)?;
        let clip = VectorClipRect::from_rect(bounds).map_err(render_err)?;
        let mut paints = style.background_fills(bg, Some(clip)).map_err(render_err)?;
        let border = style.border_width.min(bg.width() / 2).min(bg.height() / 2);
        if border != 0 {
            let (x, y, bw, bh, edge) = (bg.x(), bg.y(), bg.width(), bg.height(), i64::from(border));
            let side = bh - border * 2;
            for (rx, ry, rw, rh) in [(x, y, bw, border), (x, bg.bottom() - edge, bw, border), (x, y + edge, border, side), (bg.right() - edge, y + edge, border, side)] {
                if rw > 0 && rh > 0 {
                    let mut f = VectorPaintFill::from(crate::widget_paint::rectangle_fill(PixelRect::new(rx, ry, rw, rh)?, style.background, FlattenOptions::default()).map_err(render_err)?);
                    f.paint = VectorPaint::Solid(style.border);
                    paints.push(f.with_clip(clip));
                }
            }
        }
        paints.extend(fills.into_iter().map(|f| VectorClippedPaintFill { fill: f.fill.into(), clip: f.clip }));
        ctx.paint_vector_paints(&paints).map_err(render_err)
    }

    pub fn allocate(&self, bounds: PixelRect, metrics: SpinnerLayoutMetrics) -> Result<SpinnerGeometry, ToolkitError> {
        self.live()?;
        if bounds.width() > MAX_PIXEL_COUNT || bounds.height() > MAX_PIXEL_COUNT {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Overflow, "spinner: extent limit"));
        }
        let ins = metrics.insets;
        let nofit = || ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "spinner: insets do not fit");
        let w = bounds.width().checked_sub(ins.left.saturating_add(ins.right)).ok_or_else(nofit)?;
        let h = bounds.height().checked_sub(ins.top.saturating_add(ins.bottom)).ok_or_else(nofit)?;
        let snapshot = self.snapshot();
        Ok(SpinnerGeometry {
            snapshot, bounds,
            icon: PixelRect::new(bounds.x() + i64::from(ins.left), bounds.y() + i64::from(ins.top), w, h)?,
            drawable: snapshot.running && self.widget().is_effectively_visible(),
        })
    }

    fn synchronize_tick(&self) -> Result<(), ToolkitError> {
        if !self.is_running() || self.widget().is_destroyed() {
            if let Some(id) = self.inner.tick.take() { self.widget().remove_tick_callback(id); }
            return Ok(());
        }
        if self.inner.tick.get().is_some() { return Ok(()); }
        let weak = self.downgrade();
        let id = self.widget().add_tick_callback(move |ev| {
            let Some(s) = weak.upgrade() else { return false; };
            if s.needs_frame() {
                if let (Some(anim), Some(t)) = (s.animation_id(), ev.clock.get_frame_time().ok().and_then(|t| u64::try_from(t).ok()?.checked_mul(1000))) {
                    let _ = s.advance_frame(anim, t);
                }
            }
            let running = s.is_running() && !s.widget().is_destroyed();
            if !running { s.inner.tick.set(None); }
            running
        })?;
        self.inner.tick.set(Some(id));
        Ok(())
    }

    pub fn active_property(&self) -> bool { self.is_running() }
    pub fn set_active_property(&self, active: bool) -> Result<(), ToolkitError> { let _f = self.widget().freeze_property_notify(); self.set_running(active) }
    pub fn connect_active_notify(&self, cb: impl Fn(&bool) + 'static) -> HandlerId {
        let weak = self.downgrade();
        self.widget().connect_notify(Some("active"), move |_| { if let Some(s) = weak.upgrade() { cb(&s.is_running()); } })
    }
    pub fn disconnect_active_notify(&self, id: HandlerId) -> bool { self.widget().disconnect_notify(id) }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SpinnerInsets { pub left: u32, pub right: u32, pub top: u32, pub bottom: u32 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SpinnerLayoutMetrics { pub requests: BoxMeasurement, pub insets: SpinnerInsets }
impl SpinnerLayoutMetrics {
    pub fn unstyled() -> Self {
        let sz = RequestedSize::new(DEFAULT_SPINNER_ICON_SIZE, DEFAULT_SPINNER_ICON_SIZE).expect("spinner default");
        Self { requests: BoxMeasurement { horizontal: sz, vertical: sz }, insets: SpinnerInsets::default() }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SpinnerGeometry { pub snapshot: SpinnerSnapshot, pub bounds: PixelRect, pub icon: PixelRect, pub drawable: bool }

#[derive(Clone)]
pub struct SpinnerPrimitive { pub path: Arc<FlattenedPath>, pub opacity: f64 }

impl SpinnerGeometry {
    pub(crate) fn vector_fills(self, fg: crate::color::ProfiledColor, flatten: FlattenOptions) -> Result<Vec<crate::vector_render::VectorClippedFill>, ToolkitError> {
        let clip = crate::vector_render::VectorClipRect::from_rect(self.bounds)?;
        self.primitives(flatten)?.into_iter().map(|p| {
            let color = crate::color::ProfiledColor::new(fg.channels(), fg.alpha() * p.opacity, fg.profile())?;
            Ok(crate::vector_render::VectorClippedFill { fill: crate::vector_render::VectorFill { path: p.path, color, rule: crate::vector_path::PathFillRule::NonZero }, clip: Some(clip) })
        }).collect()
    }

    pub fn primitives(self, flatten: FlattenOptions) -> Result<Vec<SpinnerPrimitive>, ToolkitError> {
        if !self.drawable || !self.snapshot.running || self.icon.is_empty() { return Ok(Vec::new()); }
        if self.snapshot.period_ns == 0 || self.snapshot.phase_ns >= self.snapshot.period_ns {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "spinner: invalid clock"));
        }
        flatten.validate()?;
        let r = f64::from(self.icon.width().min(self.icon.height())) / 2.0;
        let inset = (SPINNER_INSET_FRACTION * r).trunc();
        let (cx, cy) = (self.icon.x() as f64 + f64::from(self.icon.width()) / 2.0, self.icon.y() as f64 + f64::from(self.icon.height()) / 2.0);
        let rot = if self.snapshot.animations_enabled { TAU * (self.snapshot.phase_ns as f64 / self.snapshot.period_ns as f64) } else { 0.0 };
        let opts = StrokeOptions { width: SPINNER_SPOKE_WIDTH, ..StrokeOptions::default() };
        (0..SPINNER_SPOKE_COUNT).map(|i| {
            let a = rot - TAU * i as f64 / SPINNER_SPOKE_COUNT as f64;
            let (xs, ys) = (a.sin(), -a.cos());
            let mut b = PathBuilder::new();
            b.push(PathCommand::Move(PathPoint::new(cx + (r - inset) * xs, cy + (r - inset) * ys)?))?;
            b.push(PathCommand::Line(PathPoint::new(cx + r * xs, cy + r * ys)?))?;
            let line = b.snapshot().flatten(flatten)?;
            Ok(SpinnerPrimitive { path: Arc::new(StrokeGeometry::prepare(&line, &opts)?.into_flattened()), opacity: 1.0 - i as f64 / SPINNER_SPOKE_COUNT as f64 })
        }).collect()
    }
}
