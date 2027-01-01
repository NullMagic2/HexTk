//! Module: hex_toolkit.progress_bar
//! Purpose: Own GTK-derived determinate/activity progress and rendering geometry.

#![deny(unsafe_code)]

mod ripple;

use crate::box_layout::{BOX_PADDING_EDGES, BoxMeasurement, BoxOrientation};
use crate::color::{ProfiledColor, RgbProfile};
use crate::css::CssComputedStyle;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::{GdkRectangle, PixelRect};
use crate::layout::{MAX_PIXEL_COUNT, RequestedSize};
use crate::signal::HandlerId;
use crate::style_context::{StyleCapture, StyleChild, StyleContext};
use crate::surface::RgbaPixel;
use crate::vector_render::VectorClippedFill;
use crate::widget::{LabelRenderServices, LabelWidthMetrics, WidgetClass, WidgetDraw, WidgetState, WidgetTickId};
use crate::widget_layout::{WidgetAxisSize, WidgetLayoutAxis, WidgetLayoutDirection};
use crate::widget_object::{OwnedWidget, WidgetObject};
use crate::widget_paint::{WidgetPaintAlignment, WidgetPaintPalette, WidgetPaintSnapshot, WidgetPaintStyle};
use crate::widget_path::WidgetPathState;
use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::{Rc, Weak};
use std::sync::Arc;

pub const DEFAULT_PROGRESS_BAR_PULSE_STEP: f64 = 0.1;
pub const PROGRESS_BAR_ACTIVITY_BLOCKS: u32 = 5;
pub const PROGRESS_BAR_TRACKER_DURATION_NS: u64 = 1_000_000_000;
pub const PROGRESS_BAR_PULSE_TIMEOUT_INTERVALS: u32 = 3;
pub const PROGRESS_BAR_LEGACY_HORIZONTAL_WIDTH: u32 = 150;
pub const PROGRESS_BAR_LEGACY_HORIZONTAL_HEIGHT: u32 = 6;
pub const PROGRESS_BAR_LEGACY_VERTICAL_WIDTH: u32 = 7;
pub const PROGRESS_BAR_LEGACY_VERTICAL_HEIGHT: u32 = 80;
const PERCENT_MULTIPLIER: f64 = 100.0;
const NS_PER_US: u64 = 1000;
const ELLIPSIS_CHARS: u32 = 3;

#[inline]
fn overflow_err() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::Overflow, "progress bar: arithmetic overflow") }
#[inline]
fn cap_err() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::Overflow, "progress bar class: capacity") }
fn stage_err(stage: &'static str, error: impl fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("progress bar class: stage (stage={stage:?}, message={:?})", format!("{error:?}")))
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ProgressBarEllipsize { #[default] None, Start, Middle, End }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProgressBarActivityDirection { Forward, Backward }

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProgressBarActivity {
    pub position: f64,
    pub direction: ProgressBarActivityDirection,
    pub previous_pulse_ns: u64,
    pub latest_pulse_ns: u64,
    pub last_frame_ns: Option<u64>,
    pub iteration: f64,
    pub last_iteration: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProgressBarStyleFlags {
    pub pulse: bool, pub empty: bool, pub full: bool,
    pub touches_left: bool, pub touches_right: bool, pub touches_top: bool, pub touches_bottom: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProgressBarLayoutMetrics {
    pub trough: BoxMeasurement,
    pub text: BoxMeasurement,
    pub progress_minimum_width: u32,
    pub progress_minimum_height: u32,
}

impl ProgressBarLayoutMetrics {
    pub fn legacy(orientation: BoxOrientation) -> Self {
        let (w, h, pw, ph) = match orientation {
            BoxOrientation::Horizontal => (PROGRESS_BAR_LEGACY_HORIZONTAL_WIDTH, PROGRESS_BAR_LEGACY_HORIZONTAL_HEIGHT, 0, PROGRESS_BAR_LEGACY_HORIZONTAL_HEIGHT),
            BoxOrientation::Vertical => (PROGRESS_BAR_LEGACY_VERTICAL_WIDTH, PROGRESS_BAR_LEGACY_VERTICAL_HEIGHT, PROGRESS_BAR_LEGACY_VERTICAL_WIDTH, 0),
        };
        let zero = RequestedSize::new(0, 0).expect("zero");
        Self {
            trough: BoxMeasurement { horizontal: RequestedSize::new(w, w).expect("w"), vertical: RequestedSize::new(h, h).expect("h") },
            text: BoxMeasurement { horizontal: zero, vertical: zero },
            progress_minimum_width: pw, progress_minimum_height: ph,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ProgressBarGeometry {
    pub bounds: PixelRect,
    pub trough: PixelRect,
    pub progress: PixelRect,
    pub text: Option<PixelRect>,
    pub flags: ProgressBarStyleFlags,
    pub ellipsize: ProgressBarEllipsize,
}

crate::define_property_enum! {
    pub enum ProgressBarProperty {
        Fraction => "fraction",
        PulseStep => "pulse-step",
        Text => "text",
        ShowText => "show-text",
        Ellipsize => "ellipsize",
        Orientation => "orientation",
        Inverted => "inverted",
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProgressBarSnapshot {
    pub text: Option<String>,
    pub show_text: bool,
    pub fraction: f64,
    pub pulse_step: f64,
    pub orientation: BoxOrientation,
    pub inverted: bool,
    pub direction: WidgetLayoutDirection,
    pub ellipsize: ProgressBarEllipsize,
    pub activity: Option<ProgressBarActivity>,
}

impl ProgressBarSnapshot {
    pub fn effective_inverted(&self) -> bool {
        self.inverted ^ (self.orientation == BoxOrientation::Horizontal && self.direction == WidgetLayoutDirection::RightToLeft)
    }
    pub fn display_text(&self) -> Option<String> {
        self.show_text.then(|| self.text.clone().unwrap_or_else(|| format!("{:.0}\u{200a}%", self.fraction * PERCENT_MULTIPLIER)))
    }
    pub fn style_flags(&self) -> ProgressBarStyleFlags {
        let mut f = ProgressBarStyleFlags { pulse: self.activity.is_some(), empty: false, full: false, touches_left: false, touches_right: false, touches_top: false, touches_bottom: false };
        let (start, end) = if let Some(a) = self.activity { (a.position <= 0.0, a.position >= 1.0) } else {
            f.empty = self.fraction <= 0.0;
            f.full = self.fraction >= 1.0;
            (!self.effective_inverted() || f.full, self.effective_inverted() || f.full)
        };
        match self.orientation {
            BoxOrientation::Horizontal => { f.touches_left = start; f.touches_right = end; }
            BoxOrientation::Vertical => { f.touches_top = start; f.touches_bottom = end; }
        }
        f
    }

    pub fn measure(&self, m: ProgressBarLayoutMetrics) -> Result<BoxMeasurement, ToolkitError> {
        let zero = RequestedSize::new(0, 0)?;
        let t = if self.show_text { m.text } else { BoxMeasurement { horizontal: zero, vertical: zero } };
        Ok(BoxMeasurement {
            horizontal: combine_requests(m.trough.horizontal, t.horizontal, self.orientation == BoxOrientation::Vertical)?,
            vertical: combine_requests(m.trough.vertical, t.vertical, self.orientation == BoxOrientation::Horizontal)?,
        })
    }

    pub fn geometry(&self, bounds: PixelRect, m: ProgressBarLayoutMetrics) -> Result<ProgressBarGeometry, ToolkitError> {
        for s in [bounds.width(), bounds.height(), m.progress_minimum_width, m.progress_minimum_height] {
            if s > MAX_PIXEL_COUNT { return Err(overflow_err()); }
        }
        let measured = self.measure(m)?;
        if bounds.width() < measured.horizontal.minimum() || bounds.height() < measured.vertical.minimum() {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "progress bar: below minimum"));
        }
        let horiz = self.orientation == BoxOrientation::Horizontal;
        let (bw, bh) = if horiz { (bounds.width(), m.trough.vertical.minimum()) } else { (m.trough.horizontal.minimum(), bounds.height()) };
        let trough = offset_rect(bounds, i64::from(bounds.width()) - i64::from(bw), i64::from(bounds.height()) - i64::from(bh), bw, bh)?;
        let (pw_min, ph_min, tw, th, edges) = (i64::from(m.progress_minimum_width), i64::from(m.progress_minimum_height), i64::from(trough.width()), i64::from(trough.height()), i64::from(BOX_PADDING_EDGES));
        let (min_m, avail_m) = if horiz { (pw_min, tw) } else { (ph_min, th) };
        let (extent, main_off) = if self.activity.is_some() {
            (min_m + (avail_m - min_m) / i64::from(PROGRESS_BAR_ACTIVITY_BLOCKS), 0)
        } else {
            let ext = truncated_i64(min_m as f64 + (avail_m - min_m) as f64 * self.fraction)?;
            (ext, if self.effective_inverted() { avail_m - ext } else { 0 })
        };
        let (x, y, pw, ph) = if horiz { (main_off, (th - ph_min) / edges, extent, ph_min) } else { ((tw - pw_min) / edges, main_off, pw_min, extent) };
        let mut px = trough.x().checked_add(x).ok_or_else(overflow_err)?;
        let mut py = trough.y().checked_add(y).ok_or_else(overflow_err)?;
        if let Some(a) = self.activity {
            if horiz { px = activity_coord(trough.x(), a.position, tw - pw)?; }
            else { py = activity_coord(trough.y(), a.position, th - ph)?; }
        }
        let progress = PixelRect::new(px, py, narrow_ext(pw)?, narrow_ext(ph)?)?;
        let text = if self.show_text {
            let t_w = m.text.horizontal.natural().clamp(m.text.horizontal.minimum(), bounds.width());
            let t_h = m.text.vertical.minimum();
            let fw = i64::from(bounds.width()) - i64::from(t_w);
            let (tx, ty) = if horiz { (fw / edges, 0) } else { (fw, (i64::from(bounds.height()) - i64::from(t_h)) / edges) };
            Some(offset_rect(bounds, tx, ty, t_w, t_h)?)
        } else { None };
        Ok(ProgressBarGeometry { bounds, trough, progress, text, flags: self.style_flags(), ellipsize: self.ellipsize })
    }
}

struct ProgressTextStyle {
    child: StyleChild,
    handler: HandlerId,
    signature: RefCell<Option<(Option<crate::text_attributes::TextFontDescription>, f64)>>,
}
impl Drop for ProgressTextStyle {
    fn drop(&mut self) { self.child.disconnect_changed(self.handler); self.child.detach(); }
}

#[doc(hidden)]
pub struct Inner {
    widget: WidgetState,
    state: RefCell<ProgressBarSnapshot>,
    tick: Cell<Option<WidgetTickId>>,
    ripple: ripple::Ripple,
    class_error: RefCell<Option<ToolkitError>>,
    style_context: StyleContext,
    text_style: RefCell<Option<ProgressTextStyle>>,
}

#[derive(Clone)]
pub struct ProgressBar { inner: Rc<Inner> }

crate::impl_rc_handle!(ProgressBar => Inner, inner);
pub type WeakProgressBar = crate::handle::WeakHandle<ProgressBar>;

impl Default for ProgressBar { fn default() -> Self { Self::new() } }
impl WidgetObject for ProgressBar { fn widget_state(&self) -> WidgetState { self.widget() } }

impl ProgressBar {
    pub fn new() -> Self {
        let pb = Self {
            inner: Rc::new_cyclic(|weak| {
                let widget = WidgetState::with_builtin_class(Rc::new(ProgressBarWidgetClass(weak.clone())), "GtkProgressBar", "progressbar");
                let style_context = widget.get_style_context().expect("fresh progress context");
                Inner {
                    widget,
                    state: RefCell::new(ProgressBarSnapshot {
                        text: None, show_text: false, fraction: 0.0, pulse_step: DEFAULT_PROGRESS_BAR_PULSE_STEP,
                        orientation: BoxOrientation::Horizontal, inverted: false,
                        direction: WidgetLayoutDirection::LeftToRight, ellipsize: ProgressBarEllipsize::None, activity: None,
                    }),
                    tick: Cell::new(None), ripple: ripple::Ripple::default(), class_error: RefCell::new(None), style_context, text_style: RefCell::new(None),
                }
            }),
        };
        let weak = pb.downgrade();
        pb.widget().set_owned_body_capture(move || weak.upgrade().map(OwnedWidget::new)).expect("fresh progress body capture");
        pb.inner.style_context.add_class("horizontal").expect("fresh progress orientation class");
        pb
    }

    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn downgrade(&self) -> WeakProgressBar { crate::handle::RcHandle::downgrade(self) }
    pub fn snapshot(&self) -> ProgressBarSnapshot { let mut s = self.inner.state.borrow().clone(); s.direction = self.widget().direction(); s }
    pub fn fraction(&self) -> f64 { self.inner.state.borrow().fraction }
    pub fn pulse_step(&self) -> f64 { self.inner.state.borrow().pulse_step }
    pub fn inverted(&self) -> bool { self.inner.state.borrow().inverted }
    pub fn show_text(&self) -> bool { self.inner.state.borrow().show_text }
    pub fn ellipsize(&self) -> ProgressBarEllipsize { self.inner.state.borrow().ellipsize }
    pub fn text(&self) -> Option<String> { self.inner.state.borrow().text.clone() }
    pub fn orientation(&self) -> BoxOrientation { self.inner.state.borrow().orientation }
    pub fn is_activity_mode(&self) -> bool { !self.inner.widget.is_destroyed() && self.inner.state.borrow().activity.is_some() }
    pub fn take_class_error(&self) -> Option<ToolkitError> { self.inner.class_error.borrow_mut().take() }
    fn notify(&self, p: ProgressBarProperty) { self.widget().notify_property(p.name()); }

    /// Changing a visible Classic bar animates the fill for one slow ripple
    /// cycle after the last change. Empty, complete and static meters are idle.
    pub fn set_fraction(&self, fraction: f64) {
        if self.widget().is_destroyed() { return; }
        let value = crate::widget::clamp_unit_f64(fraction);
        let leaving = {
            let mut s = self.inner.state.borrow_mut();
            if s.fraction == value && s.activity.is_none() { return; }
            s.fraction = value;
            s.activity.take().is_some()
        };
        let moving = value > 0.0 && value < 1.0;
        if leaving || !moving {
            if let Some(t) = self.inner.tick.take() { self.widget().remove_tick_callback(t); }
        }
        self.inner.ripple.pending.set(moving && self.widget().is_drawable());
        // The fill is computed during paint. Only a changing label or mode
        // can change the widget's size request.
        if leaving || (self.show_text() && self.text().is_none()) {
            let _ = self.widget().queue_resize();
        }
        let _ = self.widget().queue_draw();
        self.notify(ProgressBarProperty::Fraction);
    }

    pub fn set_pulse_step(&self, step: f64) {
        if self.widget().is_destroyed() { return; }
        self.inner.state.borrow_mut().pulse_step = crate::widget::clamp_unit_f64(step);
        self.notify(ProgressBarProperty::PulseStep);
    }

    pub fn set_text(&self, text: Option<&str>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.inner.state.borrow().text.as_deref() == text { return Ok(()); }
        if text.is_some_and(|t| t.contains('\0')) {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "progress bar: embedded nul"));
        }
        self.inner.state.borrow_mut().text = text.map(str::to_owned);
        if self.show_text() { self.widget().queue_resize_and_draw()?; }
        self.notify(ProgressBarProperty::Text);
        Ok(())
    }

    pub fn set_show_text(&self, show: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.inner.state.borrow().show_text == show { return Ok(()); }
        self.inner.state.borrow_mut().show_text = show;
        let style = if show {
            self.new_text_style().map_err(|e| { self.inner.class_error.replace(Some(stage_err("text style", e))); }).ok()
        } else { None };
        drop(self.inner.text_style.replace(style));
        self.widget().queue_resize_and_draw()?;
        self.notify(ProgressBarProperty::ShowText);
        Ok(())
    }

    fn new_text_style(&self) -> Result<ProgressTextStyle, ToolkitError> {
        let flags = WidgetPathState::from_bits(self.widget().get_state_flags().bits())?;
        let child = self.inner.style_context.named_child("text", &[], flags)?;
        let weak = self.downgrade();
        let handler = child.connect_changed(move |_| { if let Some(o) = weak.upgrade() { o.text_style_changed(); } });
        let sig = self.text_sig(&child).ok();
        Ok(ProgressTextStyle { child, handler, signature: RefCell::new(sig) })
    }

    fn text_sig(&self, child: &StyleChild) -> Result<(Option<crate::text_attributes::TextFontDescription>, f64), ToolkitError> {
        let flags = WidgetPathState::from_bits(self.widget().get_state_flags().bits())?;
        Ok((self.inner.style_context.get_font_for_render(flags)?, child.capture()?.computed().font_size))
    }

    fn text_style_changed(&self) {
        let resize = {
            let styles = self.inner.text_style.borrow();
            let Some(st) = styles.as_ref() else { return; };
            let sig = self.text_sig(&st.child).ok();
            let prev = st.signature.replace(sig.clone());
            sig.is_none() || prev != sig
        };
        if resize { let _ = self.widget().queue_resize(); }
        let _ = self.widget().queue_draw();
    }

    pub fn set_ellipsize(&self, e: ProgressBarEllipsize) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.ellipsize() == e { return Ok(()); }
        self.inner.state.borrow_mut().ellipsize = e;
        self.notify(ProgressBarProperty::Ellipsize);
        self.widget().queue_resize_and_draw()
    }

    pub fn set_orientation(&self, o: BoxOrientation) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.orientation() == o { return Ok(()); }
        self.inner.state.borrow_mut().orientation = o;
        let (old, new) = match o { BoxOrientation::Horizontal => ("vertical", "horizontal"), BoxOrientation::Vertical => ("horizontal", "vertical") };
        self.inner.style_context.remove_class(old);
        if let Err(e) = self.inner.style_context.add_class(new) {
            self.inner.class_error.replace(Some(stage_err("orientation class", e)));
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget: hierarchy unavailable"));
        }
        self.widget().queue_resize_and_draw()?;
        self.notify(ProgressBarProperty::Orientation);
        Ok(())
    }

    pub fn set_inverted(&self, v: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.inverted() == v { return Ok(()); }
        self.inner.state.borrow_mut().inverted = v;
        self.widget().queue_draw()?;
        self.notify(ProgressBarProperty::Inverted);
        Ok(())
    }

    pub fn set_direction(&self, d: WidgetLayoutDirection) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.widget().direction() == d { return Ok(()); }
        self.widget().set_direction(Some(d))?;
        self.widget().queue_allocate()?;
        self.widget().queue_draw()
    }

    pub fn pulse(&self, now_ns: u64) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.inner.state.borrow().activity.is_none() {
            self.inner.ripple.pending.set(false);
            if let Some(t) = self.inner.tick.take() { self.widget().remove_tick_callback(t); }
            let inv = self.snapshot().effective_inverted();
            self.inner.state.borrow_mut().activity = Some(ProgressBarActivity {
                position: if inv { 1.0 } else { 0.0 },
                direction: if inv { ProgressBarActivityDirection::Backward } else { ProgressBarActivityDirection::Forward },
                previous_pulse_ns: 0, latest_pulse_ns: 0, last_frame_ns: None, iteration: 0.0, last_iteration: 0.0,
            });
            self.widget().queue_resize_and_draw()?;
        }
        let mut st = self.inner.state.borrow_mut();
        let Some(a) = st.activity.as_mut() else { return Ok(()); };
        if now_ns < a.latest_pulse_ns {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "progress bar: time went backwards"));
        }
        // The first pulse shows the block. The next one establishes its speed.
        if a.last_frame_ns.is_none() {
            a.previous_pulse_ns = now_ns;
            a.latest_pulse_ns = now_ns;
            a.last_frame_ns = Some(now_ns);
            return Ok(());
        }
        if a.latest_pulse_ns == now_ns { return Ok(()); }
        a.previous_pulse_ns = a.latest_pulse_ns;
        a.latest_pulse_ns = now_ns;
        drop(st);
        self.start_activity_tick()
    }

    pub fn pulse_now(&self) -> Result<(), ToolkitError> {
        let clk = self.widget().attached_frame_clock()
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget: hierarchy unavailable"))?;
        let t = clk.observe_monotonic_time().map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("progress bar: clock: {e:?}")))?;
        self.pulse(us_to_ns(t)?)
    }

    pub fn advance_frame(&self, now_ns: u64) -> Result<(), ToolkitError> {
        let mut st = self.inner.state.borrow().clone();
        let step = st.pulse_step;
        let Some(a) = st.activity.as_mut() else { return Ok(()); };

        let Some(prev) = a.last_frame_ns else { return Ok(()); };
        let interval = a.latest_pulse_ns - a.previous_pulse_ns;
        if interval == 0 || now_ns <= prev { return Ok(()); }
        let elapsed = now_ns.saturating_sub(a.previous_pulse_ns);
        let expired = elapsed > interval.saturating_mul(u64::from(PROGRESS_BAR_PULSE_TIMEOUT_INTERVALS));
        if expired {
            a.last_frame_ns = None;
            if let Some(id) = self.inner.tick.take() { self.widget().remove_tick_callback(id); }
        } else {
            let delta = now_ns - prev;
            a.last_frame_ns = Some(now_ns);
            a.iteration += delta as f64 / PROGRESS_BAR_TRACKER_DURATION_NS as f64;
            a.last_iteration = a.iteration;
            let disp = step * delta as f64 / interval.max(elapsed) as f64;
            if !disp.is_finite() { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "progress bar: non finite activity")); }
            match a.direction {
                ProgressBarActivityDirection::Forward => { a.position += disp; if a.position > 1.0 { a.position = 1.0; a.direction = ProgressBarActivityDirection::Backward; } }
                ProgressBarActivityDirection::Backward => { a.position -= disp; if a.position <= 0.0 { a.position = 0.0; a.direction = ProgressBarActivityDirection::Forward; } }
            }
            if !a.position.is_finite() { return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "progress bar: non finite activity")); }
        }
        *self.inner.state.borrow_mut() = st;
        if !expired { self.widget().queue_draw()?; }
        Ok(())
    }

    fn start_activity_tick(&self) -> Result<(), ToolkitError> {
        if self.inner.tick.get().is_some() { return Ok(()); }
        let weak = self.downgrade();
        let reg = Rc::new(Cell::new(None));
        let own = reg.clone();
        let tick = self.widget().add_tick_callback(move |ev| {
            let Some(pb) = weak.upgrade() else { return false; };
            let Some(ot) = own.get() else { return true; };
            if pb.inner.tick.get() != Some(ot) { return false; }
            if !pb.is_activity_mode() { pb.inner.tick.set(None); return false; }
            if let Ok(t) = ev.clock.get_frame_time() { let _ = us_to_ns(t).and_then(|ns| pb.advance_frame(ns)); }
            pb.inner.tick.get() == Some(ot) && pb.is_activity_mode()
        })?;
        reg.set(Some(tick));
        self.inner.tick.set(Some(tick));
        Ok(())
    }
}

fn us_to_ns(t: i64) -> Result<u64, ToolkitError> { u64::try_from(t).ok().and_then(|v| v.checked_mul(NS_PER_US)).ok_or_else(overflow_err) }
fn combine_requests(a: RequestedSize, b: RequestedSize, sum: bool) -> Result<RequestedSize, ToolkitError> {
    let (mn, nt) = if sum { (a.minimum().checked_add(b.minimum()), a.natural().checked_add(b.natural())) }
                   else { (Some(a.minimum().max(b.minimum())), Some(a.natural().max(b.natural()))) };
    RequestedSize::new(mn.ok_or_else(overflow_err)?, nt.ok_or_else(overflow_err)?)
}
fn narrow_ext(v: i64) -> Result<u32, ToolkitError> {
    let v = u32::try_from(v).map_err(|_| overflow_err())?;
    if v > MAX_PIXEL_COUNT { Err(overflow_err()) } else { Ok(v) }
}
fn truncated_i64(v: f64) -> Result<i64, ToolkitError> {
    if !v.is_finite() || v < i64::MIN as f64 || v >= i64::MAX as f64 { Err(overflow_err()) } else { Ok(v.trunc() as i64) }
}
fn activity_coord(origin: i64, pos: f64, ext: i64) -> Result<i64, ToolkitError> {
    let off = pos * ext as f64;
    let c = origin.checked_add(truncated_i64(off)?).ok_or_else(overflow_err)?;
    let adj = if c < 0 && off.fract() > 0.0 { 1 } else if c > 0 && off.fract() < 0.0 { -1 } else { 0 };
    c.checked_add(adj).ok_or_else(overflow_err)
}
fn offset_rect(p: PixelRect, x: i64, y: i64, w: u32, h: u32) -> Result<PixelRect, ToolkitError> {
    PixelRect::new(p.x().checked_add(x).ok_or_else(overflow_err)?, p.y().checked_add(y).ok_or_else(overflow_err)?, w, h)
}

struct ProgressText { services: Arc<LabelRenderServices>, font: Arc<crate::font::Font>, size: f64, direction: crate::text_run::TextShapeDirection }
struct ProgressBarWidgetClass(Weak<Inner>);

impl ProgressBarWidgetClass {
    fn run<T>(&self, op: impl FnOnce(&Capture) -> Result<T, ToolkitError>) -> Option<T> {
        let owner = ProgressBar { inner: self.0.upgrade()? };
        Capture::new(owner.clone()).and_then(|c| op(&c)).map_err(|e| { owner.inner.class_error.replace(Some(e)); }).ok()
    }
    fn measure(&self, axis: WidgetLayoutAxis) -> WidgetAxisSize {
        self.run(|c| c.measure(axis)).unwrap_or(WidgetAxisSize { minimum: -1, natural: -1 })
    }
}

impl WidgetClass for ProgressBarWidgetClass {
    fn preferred_size(&self, _: &WidgetState, axis: WidgetLayoutAxis, _: i32) -> WidgetAxisSize { self.measure(axis) }
    fn size_allocate(&self, w: &WidgetState, r: GdkRectangle, _: i32) -> Result<(), ToolkitError> {
        self.run(|c| c.geometry(r)).ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget class: invalid request"))?;
        w.set_allocation(r)
    }
    fn draw(&self, d: &WidgetDraw) -> Result<bool, ToolkitError> { self.run(|c| c.draw(d)); Ok(false) }
}

struct Capture {
    owner: ProgressBar, source: ProgressBarSnapshot, root: StyleCapture, trough: StyleCapture,
    progress: StyleCapture, text_style: Option<StyleCapture>, text: Option<ProgressText>,
    metrics: ProgressBarLayoutMetrics, insets: [u32; 4],
}

impl Capture {
    fn new(owner: ProgressBar) -> Result<Self, ToolkitError> {
        let source = owner.snapshot();
        let w = owner.widget();
        w.ensure_computed_style().map_err(|e| stage_err("style admission", e))?;
        let ctx = &owner.inner.style_context;
        let nf = source.style_flags();
        let cls = |list: &[(bool, &'static str)]| -> Vec<&'static str> { list.iter().filter_map(|(b, c)| b.then_some(*c)).collect() };
        let tc = cls(&[(nf.empty, "empty"), (nf.full, "full")]);
        let pc = cls(&[(nf.pulse, "pulse"), (nf.touches_left, "left"), (nf.touches_right, "right"), (nf.touches_top, "top"), (nf.touches_bottom, "bottom")]);
        let root = ctx.capture().map_err(|e| stage_err("root style", e))?;
        let flags = ctx.get_state();
        let trough = root.clone().child("trough", &tc, flags).map_err(|e| stage_err("trough style", e))?;
        let progress = trough.clone().child("progress", &pc, flags).map_err(|e| stage_err("progress style", e))?;
        let text_style = if source.show_text {
            let styles = owner.inner.text_style.borrow();
            let c = styles.as_ref().ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unsupported, "missing text style node"))?;
            Some(c.child.capture().map_err(|e| stage_err("text style", e))?)
        } else { None };
        let root_css = root.computed();
        let insets = progress_insets(root_css.clone())?;
        // Track borders are painted inside the track.
        let track = trough.computed();
        if track.padding != Default::default() || track.margin != Default::default() {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unsupported, "trough spacing"));
        }
        for s in [&progress].into_iter().chain(text_style.iter()) {
            if progress_insets(s.computed())? != [0; 4] {
                return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unsupported, "child gadget insets"));
            }
        }
        let mut metrics = ProgressBarLayoutMetrics::legacy(source.orientation);
        let (t_css, p_css) = (trough.computed(), progress.computed());
        let pos = |v: u32, fb: u32| if v > 0 { v } else { fb };
        let tw = pos(t_css.minimum_width, metrics.trough.horizontal.minimum());
        let th = pos(t_css.minimum_height, metrics.trough.vertical.minimum());
        metrics.trough = progress_measurement(tw, tw, th)?;
        metrics.progress_minimum_width = pos(p_css.minimum_width, metrics.progress_minimum_width);
        metrics.progress_minimum_height = pos(p_css.minimum_height, metrics.progress_minimum_height);
        let text = match text_style.as_ref() {
            Some(st) => { let (t, m) = measure_text(&w, ctx, &source, st, root_css.font_size)?; metrics.text = m; Some(t) }
            None => None,
        };
        Ok(Self { owner, source, root, trough, progress, text_style, text, metrics, insets })
    }

    fn measure(&self, axis: WidgetLayoutAxis) -> Result<WidgetAxisSize, ToolkitError> {
        let measured = self.source.measure(self.metrics).map_err(|e| stage_err("request", e))?;
        let css = self.root.computed();
        let (req, a, b, min) = match axis {
            WidgetLayoutAxis::Horizontal => (measured.horizontal, self.insets[0], self.insets[2], css.minimum_width),
            WidgetLayoutAxis::Vertical => (measured.vertical, self.insets[1], self.insets[3], css.minimum_height),
        };
        let ext = |v: u32| v.max(min).checked_add(a).and_then(|v| v.checked_add(b)).and_then(|v| i32::try_from(v).ok()).ok_or_else(cap_err);
        Ok(WidgetAxisSize { minimum: ext(req.minimum())?, natural: ext(req.natural())? })
    }

    fn geometry(&self, alloc: GdkRectangle) -> Result<ProgressBarGeometry, ToolkitError> {
        let ab = alloc_bounds(alloc)?;
        let w = ab.width().checked_sub(self.insets[0]).and_then(|v| v.checked_sub(self.insets[2])).ok_or_else(cap_err)?;
        let h = ab.height().checked_sub(self.insets[1]).and_then(|v| v.checked_sub(self.insets[3])).ok_or_else(cap_err)?;
        let bounds = PixelRect::new(ab.x() + i64::from(self.insets[0]), ab.y() + i64::from(self.insets[1]), w, h).map_err(|e| stage_err("inset bounds", e))?;
        self.source.geometry(bounds, self.metrics).map_err(|e| stage_err("geometry", e))
    }

    fn draw(&self, draw: &WidgetDraw) -> Result<(), ToolkitError> {
        let alloc = self.owner.widget().allocation();
        let geom = self.geometry(alloc)?;
        let bounds = alloc_bounds(alloc)?;
        let Some(clip) = draw.context.clip.intersection(bounds) else { return Ok(()); };
        if !self.owner.widget().is_effectively_visible() { return Ok(()); }
        for s in [&self.root, &self.trough, &self.progress].into_iter().chain(self.text_style.iter()) {
            s.computed().check_uniform_border_paint().map_err(|e| stage_err("gadget border colors", e))?;
        }
        let mut ctx = draw.context.clone();
        ctx.clip = clip;
        let root = self.root.computed();
        let rb = root.margin.inner_box(bounds).map_err(|_| cap_err())?;
        let tc = self.trough.computed();
        let pc = self.progress.computed();
        let paint = crate::css_paint::paint_css_box;
        paint(&root, &ctx, rb)?;
        paint(&tc, &ctx, geom.trough)?;
        let fill = geom.progress.intersection(geom.trough).filter(|r| !r.is_empty());
        let effects = crate::effects::current_effect_settings();
        let ripple = &self.owner.inner.ripple;
        let height = f64::from(geom.trough.width().min(geom.trough.height()));
        let color = pc.background.to_pixel();
        let sapphire = color == crate::theme::Theme::PROGRESS_SAPPHIRE.pixel();
        let water = (sapphire || color == crate::theme::AccentColor::BLUE.base().pixel())
            && pc.background_image.is_none() && pc.border_width == 0
            && pc.border_radii.top_left.x.resolve(height) >= height / 2.0
            && effects.effective_gradients().needs_gradient_pass() && effects.effective_rounded_corners()
            && effects.effective_reflections().needs_reflection_pass();
        ripple.record(alloc, fill.filter(|_| water));
        if ripple.pending.take() && water && fill.is_some() { ripple.advance(&self.owner)?; }
        if let Some(rect) = fill {
            if water {
                ripple.paint(&ctx, rect, self.source.orientation == BoxOrientation::Vertical, self.source.effective_inverted(), sapphire)?;
            } else {
                paint(&pc, &ctx, rect)?;
            }
        }
        let Some((text, ts)) = self.text.as_ref().zip(self.text_style.as_ref()) else { return Ok(()); };
        if !geom.text.is_some_and(|r| r.intersection(clip).is_some()) { return Ok(()); }
        let mut fills = Vec::new();
        let normal = WidgetPaintPalette {
            background: ProfiledColor::from_pixel(RgbaPixel::TRANSPARENT, RgbProfile::Srgb),
            border: tc.border, text: ts.computed().color,
        };
        let style = WidgetPaintStyle {
            normal, disabled: normal, active: normal, active_disabled: normal, border_width: 0, padding: Default::default(),
            font_size: text.size, horizontal: WidgetPaintAlignment::Start, vertical: WidgetPaintAlignment::Start,
            missing_glyphs: text.services.missing_glyphs, kerning: crate::text_run::TextKerningPolicy::Disabled,
        };
        let paint = WidgetPaintSnapshot::capture_progress_bar(&self.owner, geom.bounds, self.metrics)
            .map_err(|e| stage_err("paint capture", e))?
            .paint_shaped(text.font.clone(), style, text.services.flatten, text.direction, &text.services.shaping)
            .map_err(|e| stage_err("text paint", e))?;
        for (i, f) in paint.fills().iter().enumerate() {
            fills.push(VectorClippedFill { fill: f.clone(), clip: paint.clips().and_then(|c| c.get(i)).copied().flatten() }.into());
        }
        ctx.paint_vector_paints(&fills).map_err(|e| stage_err("vector paint", e))
    }
}

fn measure_text(w: &WidgetState, ctx: &StyleContext, src: &ProgressBarSnapshot, st: &StyleCapture, root_fs: f64) -> Result<(ProgressText, BoxMeasurement), ToolkitError> {
    let services = w.effective_label_render_services()?.ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "progress bar class: missing services"))?;
    let map = w.effective_font_map()?.ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::NotFound, "progress bar class: missing font map"))?;
    let desc = ctx.get_font_for_render(ctx.get_state()).map_err(|e| stage_err("font description", e))?
        .ok_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::NotFound, "progress bar class: missing font"))?;
    let font = map.resolve(&desc).map_err(|e| stage_err("font catalog", e))?.font();
    let root_sz = f64::from(desc.size) / f64::from(crate::text_attributes::TEXT_FONT_SCALE);
    let css = st.computed();
    let size = if css.font_size != root_fs { css.font_size } else { root_sz };
    if !desc.absolute_size || !size.is_finite() || size <= 0.0 {
        return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unsupported, "unresolved logical font size"));
    }
    let label = src.display_text().unwrap_or_default();
    let direction = progress_text_direction(&label, src.direction)?;
    let origin = crate::vector_path::PathPoint::new(0.0, 0.0).map_err(|e| stage_err("text origin", e))?;
    let mut opts = crate::text_layout::ShapedTextLayoutOptions::new(origin, f64::from(MAX_PIXEL_COUNT), size, direction);
    opts.missing_glyphs = services.missing_glyphs;
    let layout = crate::text_layout::ShapedTextLayout::from_text(font.clone(), &label, opts, &services.shaping).map_err(|e| stage_err("text measurement", e))?;
    let nat = progress_pixels(layout.lines().iter().map(|l| l.width()).fold(0.0, f64::max))?;
    let h = progress_pixels(layout.height())?;
    let min = if src.ellipsize == ProgressBarEllipsize::None { nat } else {
        let m = match services.width_metrics.as_ref().filter(|wm| Arc::ptr_eq(&wm.font, &font) && wm.font_size == size) {
            Some(wm) => wm.metrics,
            None => LabelWidthMetrics::from_font(font.clone(), size, &services.shaping, services.missing_glyphs).map_err(|e| stage_err("font width metrics", e))?,
        };
        if !m.approximate_character_width.is_finite() || m.approximate_character_width < 0.0 { return Err(cap_err()); }
        progress_pixels(m.approximate_character_width.round())?.checked_mul(ELLIPSIS_CHARS).ok_or_else(cap_err)?
    };
    let meas = progress_measurement(min.max(css.minimum_width), nat.max(min).max(css.minimum_width), h.max(css.minimum_height))?;
    Ok((ProgressText { services, font, size, direction }, meas))
}

fn alloc_bounds(a: GdkRectangle) -> Result<PixelRect, ToolkitError> {
    PixelRect::new(i64::from(a.x), i64::from(a.y), u32::try_from(a.width).map_err(|_| cap_err())?, u32::try_from(a.height).map_err(|_| cap_err())?)
        .map_err(|e| stage_err("allocation bounds", e))
}
fn progress_pixels(v: f64) -> Result<u32, ToolkitError> {
    if !v.is_finite() || v < 0.0 || v > f64::from(MAX_PIXEL_COUNT) { Err(cap_err()) } else { Ok(v.ceil() as u32) }
}
fn progress_measurement(min: u32, nat: u32, h: u32) -> Result<BoxMeasurement, ToolkitError> {
    Ok(BoxMeasurement {
        horizontal: RequestedSize::new(min, nat).map_err(|e| stage_err("horizontal metrics", e))?,
        vertical: RequestedSize::new(h, h).map_err(|e| stage_err("vertical metrics", e))?,
    })
}
fn progress_insets(css: CssComputedStyle) -> Result<[u32; 4], ToolkitError> {
    let mut out = [0; 4];
    for (o, (p, m)) in out.iter_mut().zip([(css.padding.left, css.margin.left), (css.padding.top, css.margin.top), (css.padding.right, css.margin.right), (css.padding.bottom, css.margin.bottom)]) {
        *o = u32::try_from((i64::from(p) + i64::from(m) + i64::from(css.border_width)).max(0)).map_err(|_| cap_err())?;
    }
    Ok(out)
}
fn progress_text_direction(text: &str, fb: WidgetLayoutDirection) -> Result<crate::text_run::TextShapeDirection, ToolkitError> {
    use crate::text_bidi::{TextBidiDirection, TextBidiParagraph, bidi_class};
    if text.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')) {
        return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unsupported, "progress paragraph controls"));
    }
    let fb = match fb { WidgetLayoutDirection::LeftToRight => TextBidiDirection::LeftToRight, WidgetLayoutDirection::RightToLeft => TextBidiDirection::RightToLeft };
    let dir = text.chars().find_map(|c| bidi_class(c).strong_direction()).unwrap_or(fb);
    let para = TextBidiParagraph::resolve(text, Some(dir)).map_err(|e| stage_err("text direction", e))?;
    let expected = match dir { TextBidiDirection::LeftToRight => 0, TextBidiDirection::RightToLeft => 1 };
    if para.shaping_levels().iter().any(|&l| l != expected) {
        return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unsupported, "mixed visual progress text"));
    }
    Ok(match dir { TextBidiDirection::LeftToRight => crate::text_run::TextShapeDirection::LeftToRight, TextBidiDirection::RightToLeft => crate::text_run::TextShapeDirection::RightToLeft })
}
