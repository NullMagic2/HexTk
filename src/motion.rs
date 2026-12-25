//! Module: hex_toolkit::motion
//! Purpose: Centralized motion settings, deterministic easing curves, live `MotionEngine`,
//! frame-clock driver, CSS animation bridge, and reusable transition controllers (`FX23`–`FX29`).
//! Architecture: Application-agnostic toolkit motion pipeline mirroring `StyleEngine` and
//! `EffectEngine`. Disabling motion (`enabled = false`) or enabling `reduced_motion = true`
//! preserves every configured speed multiplier, duration, mode, and color while snapping active
//! transitions immediately to their target states with zero idle frame-clock wakeups.

#![deny(unsafe_code)]

use crate::css::{CssProvider, CssStylesheet};
use crate::css_animation::CssTiming;
use crate::effects::{EFFECT_PROVIDER_PRIORITY, EffectSettings};
use crate::error::{ToolkitError, ToolkitResult};
use crate::frame_pacing::{GdkFrameClock, GdkFramePhase};
use crate::gdk_desktop::GdkScreen;
use crate::geometry::PixelRect;
use crate::settings::{SettingValue, Settings};
use crate::signal::HandlerId;
use crate::style_context::{
    StyleContext, StyleEnvironment, StyleProviderId, StyleScreenProviderId,
};
use crate::theme::ThemeColor;
use std::cell::{Cell, RefCell};
use std::fmt::Write as _;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{OnceLock, RwLock};

/// Default CSS priority for [`MotionEngine`]'s managed `CssProvider` (above `EFFECT_PROVIDER_PRIORITY`).
pub const MOTION_PROVIDER_PRIORITY: u32 = EFFECT_PROVIDER_PRIORITY + 5;
/// Desktop setting key synchronized with [`MotionEngine`] (`FX23`).
pub const GTK_ENABLE_ANIMATIONS_SETTING: &str = "gtk-enable-animations";
/// Minimum clamped animation speed multiplier (`0.25x` -> `4x` duration).
pub const MIN_MOTION_SPEED_SCALE: f32 = 0.25;
/// Maximum clamped animation speed multiplier (`4.0x` -> `0.25x` duration).
pub const MAX_MOTION_SPEED_SCALE: f32 = 4.0;
/// Maximum clamped base transition duration in milliseconds.
pub const MAX_TRANSITION_DURATION_MS: f32 = 10_000.0;
/// Default critically damped pursuit rate in units/second for rapid wheel selectors (`FX25`).
pub const DEFAULT_SELECTOR_SPRING_RATE: f32 = 52.0;

fn clamp_f32(value: f32, fallback: f32, min: f32, max: f32) -> f32 {
    let raw = if value.is_finite() { value } else { fallback };
    let clamped = raw.clamp(min, max);
    if clamped == 0.0 { 0.0 } else { clamped }
}

fn lerp_f32(from: f32, to: f32, t: f32) -> f32 { from + (to - from) * t }

/// Reusable deterministic easing curve (`FX23`, `FX25`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum EasingCurve {
    Linear,
    #[default]
    EaseOutCubic,
    EaseInOutCubic,
    EaseOutQuint,
    SpringCriticallyDamped,
    CubicBezier(f32, f32, f32, f32),
}

impl EasingCurve {
    pub fn sanitized(self) -> Self {
        match self {
            Self::CubicBezier(x1, y1, x2, y2) => Self::CubicBezier(
                clamp_f32(x1, 0.25, 0.0, 1.0),
                clamp_f32(y1, 0.1, -2.0, 3.0),
                clamp_f32(x2, 0.25, 0.0, 1.0),
                clamp_f32(y2, 1.0, -2.0, 3.0),
            ),
            other => other,
        }
    }

    /// Deterministically evaluate the curve at normalized progress `t` (`0.0..=1.0`).
    pub fn sample(self, t: f32) -> f32 {
        if !t.is_finite() || t >= 1.0 { return 1.0; }
        if t <= 0.0 { return 0.0; }
        match self.sanitized() {
            Self::Linear => t,
            Self::EaseOutCubic => 1.0 - (1.0 - t).powi(3),
            Self::EaseInOutCubic => {
                if t < 0.5 { 4.0 * t * t * t } else { 1.0 - (-2.0 * t + 2.0).powi(3) * 0.5 }
            }
            Self::EaseOutQuint => 1.0 - (1.0 - t).powi(5),
            Self::SpringCriticallyDamped => {
                const OMEGA: f32 = 8.0;
                let raw = |u: f32| 1.0 - (1.0 + OMEGA * u) * (-OMEGA * u).exp();
                (raw(t) / raw(1.0)).clamp(0.0, 1.0)
            }
            Self::CubicBezier(x1, y1, x2, y2) => {
                CssTiming::Bezier([f64::from(x1), f64::from(y1), f64::from(x2), f64::from(y2)])
                    .apply(f64::from(t)) as f32
            }
        }
    }

    pub fn to_css(self) -> String {
        match self.sanitized() {
            Self::Linear => "linear".to_owned(),
            Self::EaseOutCubic => "cubic-bezier(0.215, 0.61, 0.355, 1)".to_owned(),
            Self::EaseInOutCubic => "cubic-bezier(0.645, 0.045, 0.355, 1)".to_owned(),
            Self::EaseOutQuint => "cubic-bezier(0.23, 1, 0.32, 1)".to_owned(),
            Self::SpringCriticallyDamped => "cubic-bezier(0.16, 1, 0.3, 1)".to_owned(),
            Self::CubicBezier(x1, y1, x2, y2) => format!("cubic-bezier({x1:.3}, {y1:.3}, {x2:.3}, {y2:.3})"),
        }
    }
}

/// Menu and popup presentation mode (`FX27`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum PopupTransitionMode {
    Immediate,
    Fade,
    Slide,
    #[default]
    FadeAndSlide,
}

/// First-class toolkit motion configuration (`FX23`–`FX29`).
///
/// Disabling `enabled` or enabling `reduced_motion` forces `effective_motion_enabled()` to `false`
/// and resolves scaled durations to `0.0` while preserving all underlying parameters across toggles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionSettings {
    pub enabled: bool,
    pub reduced_motion: bool,
    pub speed_scale: f32,
    pub button_hover_ms: f32,
    pub button_press_ms: f32,
    pub button_release_ms: f32,
    pub selector_slide_ms: f32,
    pub selector_easing: EasingCurve,
    pub window_open_ms: f32,
    pub window_close_ms: f32,
    pub window_minimize_ms: f32,
    pub popup_mode: PopupTransitionMode,
    pub popup_open_ms: f32,
    pub popup_close_ms: f32,
    pub progress_glint_cycle_ms: f32,
    pub snap_preview_enabled: bool,
    pub snap_preview_ms: f32,
    pub snap_preview_opacity: f32,
}

impl MotionSettings {
    pub fn full() -> Self {
        Self {
            enabled: true,
            reduced_motion: false,
            speed_scale: 1.0,
            button_hover_ms: 120.0,
            button_press_ms: 70.0,
            button_release_ms: 140.0,
            selector_slide_ms: 180.0,
            selector_easing: EasingCurve::EaseInOutCubic,
            window_open_ms: 160.0,
            window_close_ms: 130.0,
            window_minimize_ms: 180.0,
            popup_mode: PopupTransitionMode::FadeAndSlide,
            popup_open_ms: 140.0,
            popup_close_ms: 100.0,
            progress_glint_cycle_ms: 2_400.0,
            snap_preview_enabled: true,
            snap_preview_ms: 110.0,
            snap_preview_opacity: 0.25,
        }
    }

    pub fn reduced() -> Self { Self::full().with_reduced_motion(true) }
    pub fn off() -> Self { Self::full().with_enabled(false) }

    pub fn sanitized(self) -> Self {
        let dur = |v: f32, fb: f32| clamp_f32(v, fb, 0.0, MAX_TRANSITION_DURATION_MS);
        Self {
            enabled: self.enabled,
            reduced_motion: self.reduced_motion,
            speed_scale: clamp_f32(self.speed_scale, 1.0, MIN_MOTION_SPEED_SCALE, MAX_MOTION_SPEED_SCALE),
            button_hover_ms: dur(self.button_hover_ms, 120.0),
            button_press_ms: dur(self.button_press_ms, 70.0),
            button_release_ms: dur(self.button_release_ms, 140.0),
            selector_slide_ms: dur(self.selector_slide_ms, 180.0),
            selector_easing: self.selector_easing.sanitized(),
            window_open_ms: dur(self.window_open_ms, 160.0),
            window_close_ms: dur(self.window_close_ms, 130.0),
            window_minimize_ms: dur(self.window_minimize_ms, 180.0),
            popup_mode: self.popup_mode,
            popup_open_ms: dur(self.popup_open_ms, 140.0),
            popup_close_ms: dur(self.popup_close_ms, 100.0),
            progress_glint_cycle_ms: clamp_f32(self.progress_glint_cycle_ms, 2_400.0, 100.0, MAX_TRANSITION_DURATION_MS),
            snap_preview_enabled: self.snap_preview_enabled,
            snap_preview_ms: dur(self.snap_preview_ms, 110.0),
            snap_preview_opacity: clamp_f32(self.snap_preview_opacity, 0.25, 0.0, 1.0),
        }
    }

    pub const fn effective_motion_enabled(&self) -> bool { self.enabled && !self.reduced_motion }
    pub fn effective_speed_scale(&self) -> f32 { self.sanitized().speed_scale }

    /// Scale `base_ms` inversely (`base_ms / speed_scale`), or `0.0` when motion is disabled.
    pub fn scale_duration_ms(&self, base_ms: f32) -> f32 {
        if !self.effective_motion_enabled() { return 0.0; }
        clamp_f32(base_ms, 0.0, 0.0, MAX_TRANSITION_DURATION_MS) / self.sanitized().speed_scale
    }

    /// Scale `base_seconds` inversely (`base_seconds / speed_scale`), or `0.0` when motion is disabled.
    pub fn scale_duration_seconds(&self, base_seconds: f32) -> f32 {
        if !self.effective_motion_enabled() { return 0.0; }
        let base_ms = clamp_f32(base_seconds, 0.0, 0.0, MAX_TRANSITION_DURATION_MS * 0.001) * 1000.0;
        self.scale_duration_ms(base_ms) * 0.001
    }

    pub fn set_enabled(&mut self, enabled: bool) { self.enabled = enabled; *self = self.sanitized(); }
    pub fn set_reduced_motion(&mut self, reduced: bool) { self.reduced_motion = reduced; *self = self.sanitized(); }
    pub fn set_speed_scale(&mut self, scale: f32) { self.speed_scale = scale; *self = self.sanitized(); }
    pub fn with_enabled(mut self, enabled: bool) -> Self { self.set_enabled(enabled); self }
    pub fn with_reduced_motion(mut self, reduced: bool) -> Self { self.set_reduced_motion(reduced); self }
    pub fn with_speed_scale(mut self, scale: f32) -> Self { self.set_speed_scale(scale); self }

    pub fn with_button_timings(mut self, hover_ms: f32, press_ms: f32, release_ms: f32) -> Self {
        (self.button_hover_ms, self.button_press_ms, self.button_release_ms) = (hover_ms, press_ms, release_ms);
        self.sanitized()
    }

    pub fn with_selector_timing(mut self, slide_ms: f32, easing: EasingCurve) -> Self {
        (self.selector_slide_ms, self.selector_easing) = (slide_ms, easing);
        self.sanitized()
    }

    pub fn with_window_timings(mut self, open_ms: f32, close_ms: f32, minimize_ms: f32) -> Self {
        (self.window_open_ms, self.window_close_ms, self.window_minimize_ms) = (open_ms, close_ms, minimize_ms);
        self.sanitized()
    }

    pub fn with_popup_transition(mut self, mode: PopupTransitionMode, open_ms: f32, close_ms: f32) -> Self {
        (self.popup_mode, self.popup_open_ms, self.popup_close_ms) = (mode, open_ms, close_ms);
        self.sanitized()
    }

    pub fn with_progress_glint_cycle_ms(mut self, cycle_ms: f32) -> Self {
        self.progress_glint_cycle_ms = cycle_ms;
        self.sanitized()
    }

    pub fn with_snap_preview(mut self, enabled: bool, duration_ms: f32, opacity: f32) -> Self {
        (self.snap_preview_enabled, self.snap_preview_ms, self.snap_preview_opacity) = (enabled, duration_ms, opacity);
        self.sanitized()
    }

    /// Generate CSS transition override rules mirroring the master motion toggle and speed scale.
    pub fn to_css_overrides(&self) -> String {
        let mut css = String::with_capacity(512);
        if !self.effective_motion_enabled() {
            let _ = writeln!(
                css,
                "* {{ transition-property: none; transition-duration: 0ms; transition-delay: 0ms; animation-duration: 0ms; animation-delay: 0ms; }}"
            );
            return css;
        }
        let hover_ms = self.scale_duration_ms(self.button_hover_ms).round() as i32;
        let press_ms = self.scale_duration_ms(self.button_press_ms).round() as i32;
        let _ = writeln!(
            css,
            "button, combobox button, menuitem, row, switch, switch slider, check, radio, entry {{ transition-property: background-color, border-color, color, opacity, box-shadow; transition-duration: {hover_ms}ms; transition-timing-function: ease-out; }}"
        );
        let _ = writeln!(css, "button:active {{ transition-duration: {press_ms}ms; }}");
        css
    }

    pub fn to_stylesheet(&self, priority: u32) -> ToolkitResult<CssStylesheet> {
        CssStylesheet::parse(&self.to_css_overrides(), priority).map_err(ToolkitError::from)
    }
}

impl Default for MotionSettings { fn default() -> Self { Self::full() } }

/// Opaque subscription handle returned by [`MotionEngine::subscribe`] and [`subscribe_motion`].
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Hash)]
pub struct MotionSubscriptionId(u64);

/// Event payload delivered to live motion subscribers (`FX23`).
#[derive(Clone, Debug, PartialEq)]
pub struct MotionChange {
    pub generation: u64,
    pub previous: MotionSettings,
    pub current: MotionSettings,
}

type MotionSubscriberCallback = Rc<dyn Fn(&MotionChange)>;

struct SettingsBridge {
    settings: Settings,
    syncing: Rc<Cell<bool>>,
}

struct MotionEngineInner {
    settings: RefCell<MotionSettings>,
    generation: Cell<u64>,
    priority: Cell<u32>,
    provider: CssProvider,
    subscribers: RefCell<Vec<(MotionSubscriptionId, MotionSubscriberCallback)>>,
    settings_bridges: RefCell<Vec<SettingsBridge>>,
}

impl MotionEngineInner {
    fn reload_css(&self) {
        let css = self.settings.borrow().to_css_overrides();
        let _ = self.provider.load_from_data(&css, self.priority.get());
    }
}

/// Event-driven UI-thread motion controller owning a live `CssProvider`, generation counter,
/// desktop `gtk-enable-animations` bridge, and mid-transition subscriber notifications (`FX23`).
#[derive(Clone)]
pub struct MotionEngine {
    inner: Rc<MotionEngineInner>,
}

impl Default for MotionEngine { fn default() -> Self { Self::new(MotionSettings::default()) } }

impl MotionEngine {
    pub fn new(settings: MotionSettings) -> Self { Self::with_priority(settings, MOTION_PROVIDER_PRIORITY) }

    pub fn with_priority(settings: MotionSettings, priority: u32) -> Self {
        let sanitized = settings.sanitized();
        let provider = CssProvider::new();
        let _ = provider.load_from_data(&sanitized.to_css_overrides(), priority);
        Self {
            inner: Rc::new(MotionEngineInner {
                settings: RefCell::new(sanitized),
                generation: Cell::new(1),
                priority: Cell::new(priority),
                provider,
                subscribers: RefCell::new(Vec::new()),
                settings_bridges: RefCell::new(Vec::new()),
            }),
        }
    }

    pub fn same_engine(&self, other: &Self) -> bool { Rc::ptr_eq(&self.inner, &other.inner) }
    pub fn settings(&self) -> MotionSettings { *self.inner.settings.borrow() }
    pub fn effective_motion_enabled(&self) -> bool { self.inner.settings.borrow().effective_motion_enabled() }
    pub fn generation(&self) -> u64 { self.inner.generation.get() }
    pub fn priority(&self) -> u32 { self.inner.priority.get() }
    pub fn css_provider(&self) -> &CssProvider { &self.inner.provider }

    pub fn bind_screen(&self, environment: &StyleEnvironment, screen: &GdkScreen) -> StyleScreenProviderId {
        self.bind_screen_with_priority(environment, screen, self.priority())
    }
    pub fn bind_screen_with_priority(&self, environment: &StyleEnvironment, screen: &GdkScreen, priority: u32) -> StyleScreenProviderId {
        environment.add_css_provider_for_screen(screen, &self.inner.provider, priority)
    }
    pub fn unbind_screen(&self, environment: &StyleEnvironment, screen: &GdkScreen) {
        environment.remove_css_provider_for_screen(screen, &self.inner.provider);
    }
    pub fn bind_context(&self, context: &StyleContext) -> StyleProviderId {
        self.bind_context_with_priority(context, self.priority())
    }
    pub fn bind_context_with_priority(&self, context: &StyleContext, priority: u32) -> StyleProviderId {
        context.add_css_provider(&self.inner.provider, priority)
    }
    pub fn unbind_context(&self, context: &StyleContext) { context.remove_css_provider(&self.inner.provider); }

    /// Push `effective_motion_enabled()` into `gtk-enable-animations` on `desktop_settings`.
    pub fn sync_to_settings(&self, desktop_settings: &Settings) {
        let _ = desktop_settings.set_property(
            GTK_ENABLE_ANIMATIONS_SETTING,
            SettingValue::Boolean(self.effective_motion_enabled()),
        );
    }

    /// Bidirectionally bind `desktop_settings`'s `gtk-enable-animations` property with this engine.
    pub fn bind_settings(&self, desktop_settings: &Settings) -> HandlerId {
        let syncing = Rc::new(Cell::new(false));
        if matches!(desktop_settings.get(GTK_ENABLE_ANIMATIONS_SETTING), Ok(SettingValue::Boolean(false))) {
            let _ = self.set_enabled(false);
        } else {
            syncing.set(true);
            self.sync_to_settings(desktop_settings);
            syncing.set(false);
        }
        self.inner.settings_bridges.borrow_mut().push(SettingsBridge {
            settings: desktop_settings.clone(),
            syncing: syncing.clone(),
        });
        let weak_inner: Weak<MotionEngineInner> = Rc::downgrade(&self.inner);
        desktop_settings.connect_changed(move |notification| {
            if notification.name != GTK_ENABLE_ANIMATIONS_SETTING || syncing.get() { return; }
            if let SettingValue::Boolean(enabled) = notification.current.value
                && let Some(inner) = weak_inner.upgrade()
            {
                syncing.set(true);
                let _ = (Self { inner }).set_enabled(enabled);
                syncing.set(false);
            }
        })
    }

    pub fn set_settings(&self, next: MotionSettings) -> bool { self.apply_settings(next, None) }
    pub fn set_enabled(&self, enabled: bool) -> bool { self.set_settings(self.settings().with_enabled(enabled)) }
    pub fn set_reduced_motion(&self, reduced: bool) -> bool { self.set_settings(self.settings().with_reduced_motion(reduced)) }
    pub fn set_speed_scale(&self, scale: f32) -> bool { self.set_settings(self.settings().with_speed_scale(scale)) }
    pub fn update_settings(&self, edit: impl FnOnce(MotionSettings) -> MotionSettings) -> bool { self.set_settings(edit(self.settings())) }

    pub fn subscribe(&self, callback: impl Fn(&MotionChange) + 'static) -> MotionSubscriptionId {
        let id = MotionSubscriptionId(NEXT_MOTION_SUBSCRIPTION_ID.fetch_add(1, Ordering::Relaxed));
        self.inner.subscribers.borrow_mut().push((id, Rc::new(callback)));
        id
    }

    pub fn unsubscribe(&self, id: MotionSubscriptionId) -> bool {
        let mut subs = self.inner.subscribers.borrow_mut();
        subs.iter().position(|(k, _)| *k == id).map(|pos| subs.remove(pos)).is_some()
    }

    fn apply_settings(&self, next: MotionSettings, forced_generation: Option<u64>) -> bool {
        let next = next.sanitized();
        let previous = {
            let current = self.inner.settings.borrow();
            if *current == next && forced_generation.is_none_or(|g| g == self.generation()) { return false; }
            *current
        };
        let generation = forced_generation.unwrap_or_else(|| self.inner.generation.get().saturating_add(1));
        *self.inner.settings.borrow_mut() = next;
        self.inner.generation.set(generation);
        self.inner.reload_css();

        let effective = next.effective_motion_enabled();
        let bridges: Vec<(Settings, Rc<Cell<bool>>)> = self
            .inner
            .settings_bridges
            .borrow()
            .iter()
            .map(|b| (b.settings.clone(), b.syncing.clone()))
            .collect();
        for (bridge_settings, flag) in bridges {
            if !flag.get() {
                flag.set(true);
                let _ = bridge_settings.set_property(GTK_ENABLE_ANIMATIONS_SETTING, SettingValue::Boolean(effective));
                flag.set(false);
            }
        }

        let callbacks: Vec<MotionSubscriberCallback> = self.inner.subscribers.borrow().iter().map(|(_, cb)| cb.clone()).collect();
        let event = MotionChange { generation, previous, current: next };
        for callback in callbacks {
            callback(&event);
        }
        true
    }
}

/// Frame-clock transition runner connecting any motion controller closure to a [`GdkFrameClock`]
/// and [`MotionEngine`]; disabling motion snaps immediately and releases the clock wakeup (`FX23`).
pub struct MotionClockDriver {
    inner: Rc<MotionClockDriverInner>,
}

struct MotionClockDriverInner {
    clock: GdkFrameClock,
    engine: MotionEngine,
    updating: Cell<bool>,
    clock_handler: Cell<Option<HandlerId>>,
    engine_sub: Cell<Option<MotionSubscriptionId>>,
    last_frame_us: Cell<Option<i64>>,
    step_fn: RefCell<Box<dyn FnMut(f32, &MotionSettings) -> bool>>,
}

impl MotionClockDriver {
    pub fn new(
        clock: GdkFrameClock,
        engine: MotionEngine,
        step_fn: impl FnMut(f32, &MotionSettings) -> bool + 'static,
    ) -> Self {
        let inner = Rc::new(MotionClockDriverInner {
            clock,
            engine: engine.clone(),
            updating: Cell::new(false),
            clock_handler: Cell::new(None),
            engine_sub: Cell::new(None),
            last_frame_us: Cell::new(None),
            step_fn: RefCell::new(Box::new(step_fn)),
        });
        let weak = Rc::downgrade(&inner);
        let sub = engine.subscribe(move |change| {
            if !change.current.effective_motion_enabled()
                && let Some(state) = weak.upgrade()
            {
                state.snap_and_stop(&change.current);
            }
        });
        inner.engine_sub.set(Some(sub));
        Self { inner }
    }

    pub fn start(&self) {
        let settings = self.inner.engine.settings();
        if !settings.effective_motion_enabled() {
            self.inner.snap_and_stop(&settings);
            return;
        }
        if self.inner.updating.get() || !(self.inner.step_fn.borrow_mut())(0.0, &settings) {
            return;
        }
        let weak = Rc::downgrade(&self.inner);
        let handler = self.inner.clock.connect_phase(GdkFramePhase::Update, move |clock| {
            if let Some(state) = weak.upgrade() { state.on_tick(clock); }
        });
        self.inner.clock_handler.set(Some(handler));
        self.inner.last_frame_us.set(None);
        self.inner.updating.set(true);
        let _ = self.inner.clock.begin_updating();
    }

    pub fn stop(&self) { self.inner.stop_clock(); }
    pub fn is_active(&self) -> bool { self.inner.updating.get() }
}

impl MotionClockDriverInner {
    fn on_tick(&self, clock: &GdkFrameClock) {
        let settings = self.engine.settings();
        if !settings.effective_motion_enabled() {
            self.snap_and_stop(&settings);
            return;
        }
        let now_us = clock.get_frame_time().unwrap_or(0);
        let dt_ms = self.last_frame_us.replace(Some(now_us)).map_or(0.0, |prev| (now_us - prev).max(0) as f32 * 0.001);
        if !(self.step_fn.borrow_mut())(dt_ms, &settings) {
            self.stop_clock();
        }
    }

    fn snap_and_stop(&self, settings: &MotionSettings) {
        let _ = (self.step_fn.borrow_mut())(0.0, settings);
        self.stop_clock();
    }

    fn stop_clock(&self) {
        self.last_frame_us.set(None);
        if let Some(handler) = self.clock_handler.take() { self.clock.disconnect(handler); }
        if self.updating.replace(false) { let _ = self.clock.end_updating(); }
    }
}

impl Drop for MotionClockDriver {
    fn drop(&mut self) {
        self.inner.stop_clock();
        if let Some(sub) = self.inner.engine_sub.take() { self.inner.engine.unsubscribe(sub); }
    }
}

static GLOBAL_MOTION_GENERATION: AtomicU64 = AtomicU64::new(1);
static NEXT_MOTION_SUBSCRIPTION_ID: AtomicU64 = AtomicU64::new(1);
static GLOBAL_EFFECTIVE_MOTION_ENABLED: AtomicBool = AtomicBool::new(true);
static GLOBAL_EFFECTIVE_SPEED_SCALE_BITS: AtomicU32 = AtomicU32::new(1.0_f32.to_bits());

fn global_motion_store() -> &'static RwLock<MotionSettings> {
    static STORE: OnceLock<RwLock<MotionSettings>> = OnceLock::new();
    STORE.get_or_init(|| RwLock::new(MotionSettings::default()))
}

pub(crate) fn build_island_motion_engine() -> MotionEngine {
    let engine = MotionEngine::new(current_motion_settings());
    engine.inner.generation.set(motion_generation());
    engine
}

pub(crate) fn sync_current_island_motion() {
    let engine = crate::island::default_motion_engine();
    let global_gen = motion_generation();
    if engine.generation() != global_gen {
        let _ = engine.apply_settings(current_motion_settings(), Some(global_gen));
    }
}

pub fn default_motion_engine() -> MotionEngine {
    let engine = crate::island::default_motion_engine();
    let global_gen = motion_generation();
    if engine.generation() != global_gen {
        let _ = engine.apply_settings(current_motion_settings(), Some(global_gen));
    }
    engine
}

pub fn current_motion_settings() -> MotionSettings { *global_motion_store().read().unwrap_or_else(|e| e.into_inner()) }
pub fn effective_motion_enabled() -> bool { GLOBAL_EFFECTIVE_MOTION_ENABLED.load(Ordering::Acquire) }
pub fn effective_speed_scale() -> f32 { f32::from_bits(GLOBAL_EFFECTIVE_SPEED_SCALE_BITS.load(Ordering::Acquire)) }
pub fn motion_generation() -> u64 { GLOBAL_MOTION_GENERATION.load(Ordering::Acquire) }

pub fn set_motion_settings(next: MotionSettings) -> bool {
    let next = next.sanitized();
    let generation = {
        let mut guard = global_motion_store().write().unwrap_or_else(|e| e.into_inner());
        if *guard == next { return false; }
        *guard = next;
        GLOBAL_EFFECTIVE_MOTION_ENABLED.store(next.effective_motion_enabled(), Ordering::Release);
        GLOBAL_EFFECTIVE_SPEED_SCALE_BITS.store(next.speed_scale.to_bits(), Ordering::Release);
        GLOBAL_MOTION_GENERATION.fetch_add(1, Ordering::AcqRel) + 1
    };
    let origin = crate::island::current_island_id_if_bound();
    if origin.is_some() {
        let engine = crate::island::default_motion_engine();
        let _ = engine.apply_settings(next, Some(generation));
    }
    crate::island::broadcast_motion_settings_changed(origin);
    true
}

pub fn set_motion_enabled(enabled: bool) -> bool { set_motion_settings(current_motion_settings().with_enabled(enabled)) }
pub fn set_reduced_motion(reduced: bool) -> bool { set_motion_settings(current_motion_settings().with_reduced_motion(reduced)) }
pub fn set_motion_speed_scale(scale: f32) -> bool { set_motion_settings(current_motion_settings().with_speed_scale(scale)) }
pub fn update_motion_settings(edit: impl FnOnce(MotionSettings) -> MotionSettings) -> bool { set_motion_settings(edit(current_motion_settings())) }
pub fn subscribe_motion(callback: impl Fn(&MotionChange) + 'static) -> MotionSubscriptionId { default_motion_engine().subscribe(callback) }
pub fn unsubscribe_motion(id: MotionSubscriptionId) -> bool { default_motion_engine().unsubscribe(id) }

// ============================================================================
// Internal Allocation-Free Retargetable Scalar Channel
// ============================================================================

#[derive(Clone, Copy, Debug, PartialEq)]
struct ScalarChannel {
    current: f32,
    from: f32,
    target: f32,
    elapsed_ms: f32,
    duration_ms: f32,
    easing: EasingCurve,
    active: bool,
}

impl ScalarChannel {
    const fn settled(value: f32) -> Self {
        Self { current: value, from: value, target: value, elapsed_ms: 0.0, duration_ms: 0.0, easing: EasingCurve::EaseOutCubic, active: false }
    }

    fn snap(&mut self, value: f32) {
        (self.current, self.from, self.target, self.elapsed_ms, self.duration_ms, self.active) = (value, value, value, 0.0, 0.0, false);
    }

    fn snap_to_target(&mut self) { self.snap(self.target); }

    fn retarget(&mut self, next_target: f32, duration_ms: f32, easing: EasingCurve) {
        let duration_ms = clamp_f32(duration_ms, 0.0, 0.0, MAX_TRANSITION_DURATION_MS);
        if duration_ms <= 0.0 || (self.current - next_target).abs() <= 1e-5 {
            self.snap(next_target);
            return;
        }
        if self.active && (self.target - next_target).abs() <= 1e-5 { return; }
        (self.from, self.target, self.elapsed_ms, self.duration_ms, self.easing, self.active) =
            (self.current, next_target, 0.0, duration_ms, easing.sanitized(), true);
    }

    fn step(&mut self, dt_ms: f32) -> f32 {
        if !self.active { return self.current; }
        self.elapsed_ms += clamp_f32(dt_ms, 0.0, 0.0, MAX_TRANSITION_DURATION_MS);
        if self.duration_ms <= 0.0 || self.elapsed_ms >= self.duration_ms {
            self.snap_to_target();
        } else {
            self.current = lerp_f32(self.from, self.target, self.easing.sample(self.elapsed_ms / self.duration_ms));
        }
        self.current
    }
}

// ============================================================================
// FX24 — Button Transitions (`ButtonTransitionController`)
// ============================================================================

/// Sampled button visual state with independent crisp focus-ring visibility (`FX24`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ButtonVisualPose {
    pub hover_factor: f32,
    pub press_factor: f32,
    pub focus_ring_visible: bool,
    pub sensitive: bool,
}

impl ButtonVisualPose {
    pub fn resolve_fill(self, normal: ThemeColor, hover: ThemeColor, active: ThemeColor) -> ThemeColor {
        normal.mix(hover, f64::from(self.hover_factor)).mix(active, f64::from(self.press_factor))
    }
}

/// Shared timing and retargetable hover/press/release state interpolator for buttons (`FX24`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ButtonTransitionController {
    hovered: bool,
    pressed: bool,
    focused: bool,
    sensitive: bool,
    hover: ScalarChannel,
    press: ScalarChannel,
    easing: EasingCurve,
}

impl Default for ButtonTransitionController { fn default() -> Self { Self::new() } }

impl ButtonTransitionController {
    pub const fn new() -> Self {
        Self {
            hovered: false, pressed: false, focused: false, sensitive: true,
            hover: ScalarChannel::settled(0.0), press: ScalarChannel::settled(0.0),
            easing: EasingCurve::EaseOutCubic,
        }
    }

    pub fn with_easing(mut self, easing: EasingCurve) -> Self { self.easing = easing.sanitized(); self }
    pub fn set_easing(&mut self, easing: EasingCurve) { self.easing = easing.sanitized(); }
    pub const fn is_hovered(&self) -> bool { self.hovered }
    pub const fn is_pressed(&self) -> bool { self.pressed }
    pub const fn is_focused(&self) -> bool { self.focused }
    pub const fn is_sensitive(&self) -> bool { self.sensitive }
    pub const fn focus_ring_visible(&self) -> bool { self.focused && self.sensitive }
    pub fn set_focused(&mut self, focused: bool) { self.focused = focused && self.sensitive; }

    pub fn set_sensitive(&mut self, sensitive: bool, settings: &MotionSettings) {
        self.sensitive = sensitive;
        if !sensitive {
            (self.hovered, self.pressed, self.focused) = (false, false, false);
            self.hover.snap(0.0);
            self.press.snap(0.0);
        } else {
            self.sync_motion(settings);
        }
    }

    pub fn set_hovered(&mut self, hovered: bool, settings: &MotionSettings) {
        if !self.sensitive { return; }
        self.hovered = hovered;
        self.hover.retarget(if hovered { 1.0 } else { 0.0 }, settings.scale_duration_ms(settings.button_hover_ms), self.easing);
        let press_target = if self.pressed && self.hovered { 1.0 } else { 0.0 };
        let press_ms = if press_target > self.press.current {
            settings.scale_duration_ms(settings.button_press_ms)
        } else {
            settings.scale_duration_ms(settings.button_release_ms)
        };
        self.press.retarget(press_target, press_ms, self.easing);
    }

    pub fn set_pressed(&mut self, pressed: bool, settings: &MotionSettings) {
        if !self.sensitive { return; }
        self.pressed = pressed;
        let active = pressed && self.hovered;
        let ms = if active { settings.scale_duration_ms(settings.button_press_ms) } else { settings.scale_duration_ms(settings.button_release_ms) };
        self.press.retarget(if active { 1.0 } else { 0.0 }, ms, self.easing);
    }

    pub fn release(&mut self, settings: &MotionSettings) -> bool {
        let activated = self.sensitive && self.pressed && self.hovered;
        self.set_pressed(false, settings);
        activated
    }

    pub fn cancel_pointer(&mut self, settings: &MotionSettings) {
        self.pressed = false;
        self.set_hovered(false, settings);
    }

    pub fn sync_motion(&mut self, settings: &MotionSettings) {
        if !settings.effective_motion_enabled() {
            self.hover.snap_to_target();
            self.press.snap_to_target();
        }
    }

    pub fn step(&mut self, dt_ms: f32, settings: &MotionSettings) -> ButtonVisualPose {
        if !settings.effective_motion_enabled() {
            self.sync_motion(settings);
        } else {
            self.hover.step(dt_ms);
            self.press.step(dt_ms);
        }
        self.pose()
    }

    pub const fn needs_frame(&self) -> bool { self.hover.active || self.press.active }

    pub const fn pose(&self) -> ButtonVisualPose {
        ButtonVisualPose {
            hover_factor: self.hover.current,
            press_factor: self.press.current,
            focus_ring_visible: self.focus_ring_visible(),
            sensitive: self.sensitive,
        }
    }
}

// ============================================================================
// FX25 — Retargetable Sliding Selectors (`SlidingSelectorController`)
// ============================================================================

/// Critically damped 1D pursuit step in normalized item units, dropping momentum on reversal (`FX25`).
pub fn critically_damped_follow(position: f32, target: f32, velocity: f32, dt_seconds: f32, rate: f32) -> (f32, f32) {
    if !position.is_finite() || !target.is_finite() {
        return (if target.is_finite() { target } else { 0.0 }, 0.0);
    }
    let rate = clamp_f32(rate, DEFAULT_SELECTOR_SPRING_RATE, 1.0, 400.0);
    let dt = clamp_f32(dt_seconds, 0.0, 0.0, 1.0 / 60.0);
    let distance = (target - position).clamp(-1.0, 1.0);
    if distance.abs() <= 1e-6 { return (target, 0.0); }
    let speed = (velocity * distance.signum()).clamp(0.0, rate * distance.abs());
    let decay = (-rate * dt).exp();
    let change = (rate * distance.abs() - speed) * dt;
    let remaining = (distance.abs() + change) * decay;
    if remaining < 0.002 { return (target, 0.0); }
    (
        position + distance.signum() * (distance.abs() - remaining),
        distance.signum() * (speed + rate * change) * decay,
    )
}

/// Logical 2D pill/indicator bounds interpolated by [`SlidingSelectorController`] (`FX25`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SelectorRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl SelectorRect {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x: clamp_f32(x, 0.0, -1e6, 1e6),
            y: clamp_f32(y, 0.0, -1e6, 1e6),
            width: clamp_f32(width, 0.0, 0.0, 1e6),
            height: clamp_f32(height, 0.0, 0.0, 1e6),
        }
    }

    pub fn from_horizontal_slot(index: usize, cell_width: f32, height: f32) -> Self {
        let w = clamp_f32(cell_width, 0.0, 0.0, 1e6);
        Self::new(index as f32 * w, 0.0, w, height)
    }

    pub fn lerp(self, other: Self, t: f32) -> Self {
        Self {
            x: lerp_f32(self.x, other.x, t),
            y: lerp_f32(self.y, other.y, t),
            width: lerp_f32(self.width, other.width, t),
            height: lerp_f32(self.height, other.height, t),
        }
    }

    pub fn quantized(self, step: f32) -> Self {
        if !step.is_finite() || step <= 0.0 { return self; }
        let q = |v: f32| (v / step).round() * step;
        Self { x: q(self.x), y: q(self.y), width: q(self.width), height: q(self.height) }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SelectorMotionKind { Settled, Timed, WheelSpring, Dragging }

/// Generic retargetable 1D/2D sliding indicator controller (`FX25`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlidingSelectorController {
    target_index: usize,
    committed_index: usize,
    position: f32,
    from_position: f32,
    target_position: f32,
    velocity: f32,
    rect: SelectorRect,
    from_rect: SelectorRect,
    target_rect: SelectorRect,
    elapsed_ms: f32,
    active_duration_ms: f32,
    configured_duration_ms: Option<f32>,
    configured_easing: Option<EasingCurve>,
    spring_rate: f32,
    commit_threshold: f32,
    quantization_step: Option<f32>,
    instant: bool,
    mode: SelectorMotionKind,
}

impl SlidingSelectorController {
    pub fn new(initial_index: usize, initial_rect: SelectorRect) -> Self {
        let pos = initial_index as f32;
        Self {
            target_index: initial_index, committed_index: initial_index,
            position: pos, from_position: pos, target_position: pos, velocity: 0.0,
            rect: initial_rect, from_rect: initial_rect, target_rect: initial_rect,
            elapsed_ms: 0.0, active_duration_ms: 0.0,
            configured_duration_ms: None, configured_easing: None,
            spring_rate: DEFAULT_SELECTOR_SPRING_RATE, commit_threshold: 0.1,
            quantization_step: None, instant: false, mode: SelectorMotionKind::Settled,
        }
    }

    pub fn new_1d(initial_index: usize, cell_span: f32) -> Self {
        Self::new(initial_index, SelectorRect::from_horizontal_slot(initial_index, cell_span, 1.0))
    }

    pub fn set_duration_ms(&mut self, duration_ms: f32) {
        self.configured_duration_ms = Some(clamp_f32(duration_ms, 180.0, 0.0, MAX_TRANSITION_DURATION_MS));
    }
    pub fn with_duration_ms(mut self, duration_ms: f32) -> Self { self.set_duration_ms(duration_ms); self }
    pub fn set_easing(&mut self, easing: EasingCurve) { self.configured_easing = Some(easing.sanitized()); }
    pub fn with_easing(mut self, easing: EasingCurve) -> Self { self.set_easing(easing); self }
    pub fn set_quantization_step(&mut self, step: Option<f32>) {
        self.quantization_step = step.and_then(|s| (s.is_finite() && s > 0.0).then_some(s));
    }
    pub fn with_quantization_step(mut self, step: Option<f32>) -> Self { self.set_quantization_step(step); self }
    pub fn set_instant(&mut self, instant: bool) { self.instant = instant; if instant { self.snap_to_target(); } }
    pub fn with_instant(mut self, instant: bool) -> Self { self.set_instant(instant); self }
    pub fn with_spring_rate(mut self, rate: f32) -> Self {
        self.spring_rate = clamp_f32(rate, DEFAULT_SELECTOR_SPRING_RATE, 1.0, 400.0);
        self
    }

    pub const fn target_index(&self) -> usize { self.target_index }
    pub const fn committed_index(&self) -> usize { self.committed_index }
    pub const fn position(&self) -> f32 { self.position }
    pub const fn target_position(&self) -> f32 { self.target_position }
    pub const fn velocity(&self) -> f32 { self.velocity }
    pub const fn rect(&self) -> SelectorRect { self.rect }
    pub const fn target_rect(&self) -> SelectorRect { self.target_rect }
    pub const fn needs_frame(&self) -> bool {
        !matches!(self.mode, SelectorMotionKind::Settled | SelectorMotionKind::Dragging)
    }

    pub fn quantized_position(&self) -> f32 {
        if !self.needs_frame() { return self.position; }
        self.quantization_step.map_or(self.position, |s| (self.position / s).round() * s)
    }

    pub fn quantized_rect(&self) -> SelectorRect {
        if !self.needs_frame() { return self.rect; }
        self.quantization_step.map_or(self.rect, |s| self.rect.quantized(s))
    }

    fn effective_duration_ms(&self, settings: &MotionSettings, distance: f32) -> f32 {
        if self.instant || !settings.effective_motion_enabled() { return 0.0; }
        let base = self.configured_duration_ms.unwrap_or_else(|| {
            settings.selector_slide_ms * (0.65 + 0.35 * distance.abs().sqrt().min(2.5))
        });
        settings.scale_duration_ms(base)
    }

    fn effective_easing(&self, settings: &MotionSettings) -> EasingCurve {
        self.configured_easing.unwrap_or(settings.selector_easing).sanitized()
    }

    fn snap_to_target(&mut self) {
        self.committed_index = self.target_index;
        (self.position, self.from_position, self.velocity) = (self.target_position, self.target_position, 0.0);
        (self.rect, self.from_rect) = (self.target_rect, self.target_rect);
        (self.elapsed_ms, self.active_duration_ms, self.mode) = (0.0, 0.0, SelectorMotionKind::Settled);
    }

    pub fn select(&mut self, index: usize, target_rect: SelectorRect, settings: &MotionSettings) {
        let next_pos = index as f32;
        (self.target_index, self.committed_index, self.target_position, self.target_rect, self.velocity) =
            (index, index, next_pos, target_rect, 0.0);
        let dist = (next_pos - self.position).abs();
        let rect_same = (self.rect.x - target_rect.x).abs() <= 1e-4
            && (self.rect.y - target_rect.y).abs() <= 1e-4
            && (self.rect.width - target_rect.width).abs() <= 1e-4
            && (self.rect.height - target_rect.height).abs() <= 1e-4;
        let duration_ms = self.effective_duration_ms(settings, dist.max(1.0));
        if duration_ms <= 0.0 || (dist <= 1e-5 && rect_same) {
            self.snap_to_target();
            return;
        }
        (self.from_position, self.from_rect, self.elapsed_ms, self.active_duration_ms, self.mode) =
            (self.position, self.rect, 0.0, duration_ms, SelectorMotionKind::Timed);
    }

    pub fn select_1d(&mut self, index: usize, cell_span: f32, settings: &MotionSettings) {
        self.select(index, SelectorRect::from_horizontal_slot(index, cell_span, self.target_rect.height.max(1.0)), settings);
    }

    pub fn retarget_wheel(&mut self, index: usize, target_rect: SelectorRect, settings: &MotionSettings) {
        let next_pos = index as f32;
        (self.target_index, self.target_position, self.target_rect) = (index, next_pos, target_rect);
        if self.instant || !settings.effective_motion_enabled() || (self.position - next_pos).abs() <= 1e-5 {
            self.snap_to_target();
            return;
        }
        (self.from_position, self.from_rect, self.mode) = (self.position, self.rect, SelectorMotionKind::WheelSpring);
    }

    pub fn retarget_wheel_1d(&mut self, index: usize, cell_span: f32, settings: &MotionSettings) {
        self.retarget_wheel(index, SelectorRect::from_horizontal_slot(index, cell_span, self.target_rect.height.max(1.0)), settings);
    }

    pub fn set_drag_position(&mut self, position: f32, rect: SelectorRect) {
        let pos = clamp_f32(position, self.position, 0.0, 1e5);
        (self.position, self.from_position, self.rect, self.from_rect, self.velocity, self.mode) =
            (pos, pos, rect, rect, 0.0, SelectorMotionKind::Dragging);
    }

    pub fn commit_pending(&mut self) -> usize { self.committed_index = self.target_index; self.committed_index }

    pub fn sync_motion(&mut self, settings: &MotionSettings) {
        if self.instant || !settings.effective_motion_enabled() { self.snap_to_target(); }
    }

    pub fn step(&mut self, dt_ms: f32, settings: &MotionSettings) -> bool {
        if self.instant || !settings.effective_motion_enabled() {
            self.snap_to_target();
            return false;
        }
        let dt_ms = clamp_f32(dt_ms, 0.0, 0.0, MAX_TRANSITION_DURATION_MS);
        match self.mode {
            SelectorMotionKind::Settled | SelectorMotionKind::Dragging => false,
            SelectorMotionKind::Timed => {
                self.elapsed_ms += dt_ms;
                if self.active_duration_ms <= 0.0 || self.elapsed_ms >= self.active_duration_ms {
                    self.snap_to_target();
                    false
                } else {
                    let t = self.effective_easing(settings).sample(self.elapsed_ms / self.active_duration_ms);
                    self.position = lerp_f32(self.from_position, self.target_position, t);
                    self.rect = self.from_rect.lerp(self.target_rect, t);
                    true
                }
            }
            SelectorMotionKind::WheelSpring => {
                let rate = self.spring_rate * settings.effective_speed_scale();
                let (next_pos, next_vel) = critically_damped_follow(self.position, self.target_position, self.velocity, dt_ms * 0.001, rate);
                (self.position, self.velocity) = (next_pos, next_vel);
                let span = self.target_position - self.from_position;
                let t = if span.abs() <= 1e-5 { 1.0 } else { ((next_pos - self.from_position) / span).clamp(0.0, 1.0) };
                self.rect = self.from_rect.lerp(self.target_rect, t);
                if (self.target_position - self.position).abs() < self.commit_threshold {
                    self.committed_index = self.target_index;
                }
                if (self.target_position - self.position).abs() <= 1e-5 && self.velocity == 0.0 {
                    self.snap_to_target();
                    false
                } else {
                    true
                }
            }
        }
    }
}

// ============================================================================
// FX26 — Window Lifecycle Transitions (`WindowTransitionController`)
// ============================================================================

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum WindowLifecycleAction { Open, Close, Minimize, Restore }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum WindowLogicalState {
    #[default]
    Closed,
    Open,
    Minimized,
}

impl WindowLogicalState {
    pub const fn show_in_taskbar(self) -> bool { matches!(self, Self::Open | Self::Minimized) }
    pub const fn is_open(self) -> bool { matches!(self, Self::Open) }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowPresentationPose {
    pub opacity: f32,
    pub scale: f32,
    pub translation_y: f32,
    pub render_surface: bool,
}

impl WindowPresentationPose {
    pub const OPEN: Self = Self { opacity: 1.0, scale: 1.0, translation_y: 0.0, render_surface: true };
    pub const HIDDEN: Self = Self { opacity: 0.0, scale: 1.0, translation_y: 0.0, render_surface: false };
}

/// Decoupled window presentation transition controller (`FX26`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowTransitionController {
    pub enabled: bool,
    logical: WindowLogicalState,
    focused: bool,
    active_action: Option<WindowLifecycleAction>,
    opacity: ScalarChannel,
    scale: ScalarChannel,
    translation_y: ScalarChannel,
    easing: EasingCurve,
}

impl Default for WindowTransitionController { fn default() -> Self { Self::new() } }

impl WindowTransitionController {
    pub const fn new() -> Self {
        Self {
            enabled: true, logical: WindowLogicalState::Closed, focused: false, active_action: None,
            opacity: ScalarChannel::settled(0.0), scale: ScalarChannel::settled(0.95),
            translation_y: ScalarChannel::settled(8.0), easing: EasingCurve::EaseOutCubic,
        }
    }

    pub fn with_enabled(mut self, enabled: bool) -> Self { self.enabled = enabled; self }
    pub fn set_enabled(&mut self, enabled: bool, settings: &MotionSettings) {
        self.enabled = enabled;
        if !self.effective_animate(settings) { self.snap_presentation(); }
    }

    pub const fn logical_state(&self) -> WindowLogicalState { self.logical }
    pub const fn is_focused(&self) -> bool { self.focused }
    pub const fn show_in_taskbar(&self) -> bool { self.logical.show_in_taskbar() }
    pub fn set_focused(&mut self, focused: bool) { self.focused = focused && self.logical.is_open(); }
    pub const fn active_action(&self) -> Option<WindowLifecycleAction> { self.active_action }
    pub const fn needs_frame(&self) -> bool { self.opacity.active || self.scale.active || self.translation_y.active }

    fn effective_animate(&self, settings: &MotionSettings) -> bool { self.enabled && settings.effective_motion_enabled() }

    fn snap_presentation(&mut self) {
        self.opacity.snap_to_target();
        self.scale.snap_to_target();
        self.translation_y.snap_to_target();
        self.active_action = None;
    }

    pub fn begin(&mut self, action: WindowLifecycleAction, settings: &MotionSettings) -> WindowPresentationPose {
        let was_visible = self.pose().render_surface;
        match action {
            WindowLifecycleAction::Open => {
                let from_closed = matches!(self.logical, WindowLogicalState::Closed) && !was_visible;
                (self.logical, self.focused) = (WindowLogicalState::Open, true);
                if !self.effective_animate(settings) {
                    (self.opacity.snap(1.0), self.scale.snap(1.0), self.translation_y.snap(0.0));
                    self.active_action = None;
                    return self.pose();
                }
                if from_closed {
                    (self.opacity.snap(0.0), self.scale.snap(0.95), self.translation_y.snap(10.0));
                }
                let ms = settings.scale_duration_ms(settings.window_open_ms);
                self.active_action = Some(action);
                self.opacity.retarget(1.0, ms, self.easing);
                self.scale.retarget(1.0, ms, self.easing);
                self.translation_y.retarget(0.0, ms, self.easing);
            }
            WindowLifecycleAction::Restore => {
                (self.logical, self.focused) = (WindowLogicalState::Open, true);
                if !self.effective_animate(settings) {
                    (self.opacity.snap(1.0), self.scale.snap(1.0), self.translation_y.snap(0.0));
                    self.active_action = None;
                    return self.pose();
                }
                if !was_visible {
                    (self.opacity.snap(0.0), self.scale.snap(0.88), self.translation_y.snap(24.0));
                }
                let ms = settings.scale_duration_ms(settings.window_minimize_ms);
                self.active_action = Some(action);
                self.opacity.retarget(1.0, ms, self.easing);
                self.scale.retarget(1.0, ms, self.easing);
                self.translation_y.retarget(0.0, ms, self.easing);
            }
            WindowLifecycleAction::Minimize => {
                (self.logical, self.focused) = (WindowLogicalState::Minimized, false);
                if !self.effective_animate(settings) || !was_visible {
                    (self.opacity.snap(0.0), self.scale.snap(0.88), self.translation_y.snap(24.0));
                    self.active_action = None;
                    return self.pose();
                }
                let ms = settings.scale_duration_ms(settings.window_minimize_ms);
                self.active_action = Some(action);
                self.opacity.retarget(0.0, ms, EasingCurve::EaseInOutCubic);
                self.scale.retarget(0.88, ms, EasingCurve::EaseInOutCubic);
                self.translation_y.retarget(24.0, ms, EasingCurve::EaseInOutCubic);
            }
            WindowLifecycleAction::Close => {
                (self.logical, self.focused) = (WindowLogicalState::Closed, false);
                if !self.effective_animate(settings) || !was_visible {
                    (self.opacity.snap(0.0), self.scale.snap(0.95), self.translation_y.snap(8.0));
                    self.active_action = None;
                    return self.pose();
                }
                let ms = settings.scale_duration_ms(settings.window_close_ms);
                self.active_action = Some(action);
                self.opacity.retarget(0.0, ms, self.easing);
                self.scale.retarget(0.95, ms, self.easing);
                self.translation_y.retarget(8.0, ms, self.easing);
            }
        }
        if !self.needs_frame() { self.active_action = None; }
        self.pose()
    }

    pub fn sync_motion(&mut self, settings: &MotionSettings) {
        if !self.effective_animate(settings) { self.snap_presentation(); }
    }

    pub fn step(&mut self, dt_ms: f32, settings: &MotionSettings) -> WindowPresentationPose {
        if !self.effective_animate(settings) {
            self.snap_presentation();
            return self.pose();
        }
        self.opacity.step(dt_ms);
        self.scale.step(dt_ms);
        self.translation_y.step(dt_ms);
        if !self.needs_frame() { self.active_action = None; }
        self.pose()
    }

    pub const fn pose(&self) -> WindowPresentationPose {
        if !(matches!(self.logical, WindowLogicalState::Open) || self.needs_frame()) {
            return WindowPresentationPose::HIDDEN;
        }
        WindowPresentationPose {
            opacity: self.opacity.current,
            scale: self.scale.current,
            translation_y: self.translation_y.current,
            render_surface: true,
        }
    }
}

// ============================================================================
// FX27 — Menu & Popup Transitions (`PopupTransitionController`)
// ============================================================================

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum PopupAnchorSide {
    Top,
    #[default]
    Bottom,
    Left,
    Right,
    Center,
}

impl PopupAnchorSide {
    const fn slide_unit_vector(self) -> (f32, f32) {
        match self {
            Self::Top => (0.0, -1.0),
            Self::Bottom => (0.0, 1.0),
            Self::Left => (-1.0, 0.0),
            Self::Right => (1.0, 0.0),
            Self::Center => (0.0, 0.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopupPose {
    pub visible: bool,
    pub holds_input_grab: bool,
    pub opacity: f32,
    pub offset_x: f32,
    pub offset_y: f32,
}

impl PopupPose {
    pub fn clamped_bounds(self, target_bounds: PixelRect, workarea: PixelRect) -> PixelRect {
        let max_x = (workarea.right() - i64::from(target_bounds.width())).max(workarea.x());
        let max_y = (workarea.bottom() - i64::from(target_bounds.height())).max(workarea.y());
        let x = (target_bounds.x() + self.offset_x.round() as i64).clamp(workarea.x(), max_x);
        let y = (target_bounds.y() + self.offset_y.round() as i64).clamp(workarea.y(), max_y);
        PixelRect::new(x, y, target_bounds.width(), target_bounds.height()).unwrap_or(target_bounds)
    }
}

/// Menu and panel-sheet transition controller with instant Escape/grab cancellation (`FX27`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopupTransitionController {
    mode: Option<PopupTransitionMode>,
    anchor: PopupAnchorSide,
    open_duration_ms: Option<f32>,
    close_duration_ms: Option<f32>,
    slide_distance_px: f32,
    logical_open: bool,
    holds_grab: bool,
    progress: ScalarChannel,
}

impl Default for PopupTransitionController { fn default() -> Self { Self::new(PopupAnchorSide::Bottom) } }

impl PopupTransitionController {
    pub const fn new(anchor: PopupAnchorSide) -> Self {
        Self {
            mode: None, anchor, open_duration_ms: None, close_duration_ms: None,
            slide_distance_px: 12.0, logical_open: false, holds_grab: false,
            progress: ScalarChannel::settled(0.0),
        }
    }

    pub fn with_mode(mut self, mode: PopupTransitionMode) -> Self { self.mode = Some(mode); self }
    pub fn set_mode(&mut self, mode: Option<PopupTransitionMode>) { self.mode = mode; }
    pub fn set_anchor(&mut self, anchor: PopupAnchorSide) { self.anchor = anchor; }
    pub fn with_durations_ms(mut self, open_ms: f32, close_ms: f32) -> Self { self.set_durations_ms(open_ms, close_ms); self }
    pub fn set_durations_ms(&mut self, open_ms: f32, close_ms: f32) {
        self.open_duration_ms = Some(clamp_f32(open_ms, 140.0, 0.0, MAX_TRANSITION_DURATION_MS));
        self.close_duration_ms = Some(clamp_f32(close_ms, 100.0, 0.0, MAX_TRANSITION_DURATION_MS));
    }
    pub fn with_slide_distance_px(mut self, distance_px: f32) -> Self {
        self.slide_distance_px = clamp_f32(distance_px, 12.0, 0.0, 128.0);
        self
    }

    fn effective_mode(&self, settings: &MotionSettings) -> PopupTransitionMode {
        if !settings.effective_motion_enabled() { PopupTransitionMode::Immediate } else { self.mode.unwrap_or(settings.popup_mode) }
    }

    pub fn open(&mut self, acquire_grab: bool, settings: &MotionSettings) -> PopupPose {
        (self.logical_open, self.holds_grab) = (true, acquire_grab);
        if self.effective_mode(settings) == PopupTransitionMode::Immediate {
            self.progress.snap(1.0);
            return self.pose(settings);
        }
        let ms = settings.scale_duration_ms(self.open_duration_ms.unwrap_or(settings.popup_open_ms));
        self.progress.retarget(1.0, ms, EasingCurve::EaseOutCubic);
        self.pose(settings)
    }

    pub fn dismiss(&mut self, settings: &MotionSettings) -> PopupPose {
        (self.logical_open, self.holds_grab) = (false, false);
        if self.effective_mode(settings) == PopupTransitionMode::Immediate {
            self.progress.snap(0.0);
            return self.pose(settings);
        }
        let ms = settings.scale_duration_ms(self.close_duration_ms.unwrap_or(settings.popup_close_ms));
        self.progress.retarget(0.0, ms, EasingCurve::EaseInOutCubic);
        self.pose(settings)
    }

    /// Immediate cancellation (e.g. `Escape` on frame 0/1): releases grab and hides synchronously.
    pub fn cancel(&mut self) -> PopupPose {
        (self.logical_open, self.holds_grab) = (false, false);
        self.progress.snap(0.0);
        PopupPose { visible: false, holds_input_grab: false, opacity: 0.0, offset_x: 0.0, offset_y: 0.0 }
    }

    pub fn sync_motion(&mut self, settings: &MotionSettings) {
        if self.effective_mode(settings) == PopupTransitionMode::Immediate {
            self.progress.snap(if self.logical_open { 1.0 } else { 0.0 });
        }
    }

    pub fn step(&mut self, dt_ms: f32, settings: &MotionSettings) -> PopupPose {
        if self.effective_mode(settings) == PopupTransitionMode::Immediate {
            self.sync_motion(settings);
        } else {
            self.progress.step(dt_ms);
        }
        self.pose(settings)
    }

    pub const fn is_open(&self) -> bool { self.logical_open }
    pub const fn holds_input_grab(&self) -> bool { self.holds_grab }
    pub const fn is_visible(&self) -> bool { self.logical_open || self.progress.active }
    pub const fn needs_frame(&self) -> bool { self.progress.active }

    pub fn pose(&self, settings: &MotionSettings) -> PopupPose {
        if !self.is_visible() {
            return PopupPose { visible: false, holds_input_grab: false, opacity: 0.0, offset_x: 0.0, offset_y: 0.0 };
        }
        let mode = self.effective_mode(settings);
        let p = self.progress.current.clamp(0.0, 1.0);
        let opacity = match mode {
            PopupTransitionMode::Immediate | PopupTransitionMode::Slide => 1.0,
            PopupTransitionMode::Fade | PopupTransitionMode::FadeAndSlide => p,
        };
        let slide_factor = match mode {
            PopupTransitionMode::Immediate | PopupTransitionMode::Fade => 0.0,
            PopupTransitionMode::Slide | PopupTransitionMode::FadeAndSlide => 1.0 - p,
        };
        let (ux, uy) = self.anchor.slide_unit_vector();
        PopupPose {
            visible: true,
            holds_input_grab: self.holds_grab,
            opacity,
            offset_x: ux * self.slide_distance_px * slide_factor,
            offset_y: uy * self.slide_distance_px * slide_factor,
        }
    }
}

// ============================================================================
// FX28 — Transfer Progress Glint (`ProgressGlintController`)
// ============================================================================

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum TransferJobState {
    #[default]
    Running,
    Paused,
    Conflict,
    Completed,
    Cancelled,
}

/// Transfer progress controller decoupling multi-file byte progress from specular glint (`FX28`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProgressGlintController {
    job_id: u64,
    completed_files: u32,
    total_files: u32,
    completed_bytes: u64,
    total_bytes: u64,
    explicit_fraction: Option<f32>,
    state: TransferJobState,
    phase: f32,
    glint_intensity: f32,
    glint_active: bool,
}

impl Default for ProgressGlintController { fn default() -> Self { Self::new(1, 1, 0) } }

impl ProgressGlintController {
    pub const fn new(job_id: u64, total_files: u32, total_bytes: u64) -> Self {
        Self {
            job_id, completed_files: 0, total_files: if total_files == 0 { 1 } else { total_files },
            completed_bytes: 0, total_bytes, explicit_fraction: None,
            state: TransferJobState::Running, phase: 0.0, glint_intensity: 0.0, glint_active: false,
        }
    }

    pub fn should_animate_glint(state: TransferJobState, motion: &MotionSettings, effects: &EffectSettings) -> bool {
        state == TransferJobState::Running
            && motion.effective_motion_enabled()
            && effects.effective_reflections().needs_reflection_pass()
    }

    pub const fn job_id(&self) -> u64 { self.job_id }
    pub const fn completed_files(&self) -> u32 { self.completed_files }
    pub const fn total_files(&self) -> u32 { self.total_files }
    pub const fn completed_bytes(&self) -> u64 { self.completed_bytes }
    pub const fn total_bytes(&self) -> u64 { self.total_bytes }
    pub const fn state(&self) -> TransferJobState { self.state }
    pub const fn phase(&self) -> f32 { self.phase }
    pub const fn glint_intensity(&self) -> f32 { self.glint_intensity }
    pub const fn is_glint_active(&self) -> bool { self.glint_active }
    pub const fn needs_frame(&self) -> bool { self.glint_active }
    pub fn glint_position_percent(&self) -> f32 { -60.0 + 220.0 * self.phase.clamp(0.0, 1.0) }

    pub fn fraction(&self) -> f32 {
        if let Some(explicit) = self.explicit_fraction { return explicit; }
        if self.state == TransferJobState::Completed { return 1.0; }
        if self.total_bytes > 0 {
            ((self.completed_bytes as f64) / (self.total_bytes as f64)).clamp(0.0, 1.0) as f32
        } else {
            (f64::from(self.completed_files) / f64::from(self.total_files.max(1))).clamp(0.0, 1.0) as f32
        }
    }

    pub fn set_byte_progress(&mut self, completed_bytes: u64, total_bytes: u64) {
        self.explicit_fraction = None;
        self.total_bytes = total_bytes;
        self.completed_bytes = if total_bytes > 0 { completed_bytes.min(total_bytes) } else { completed_bytes };
    }

    pub fn advance_bytes(&mut self, delta_bytes: u64, newly_finished_files: u32) {
        self.explicit_fraction = None;
        self.completed_bytes = self.completed_bytes.saturating_add(delta_bytes);
        if self.total_bytes > 0 { self.completed_bytes = self.completed_bytes.min(self.total_bytes); }
        self.completed_files = self.completed_files.saturating_add(newly_finished_files).min(self.total_files);
    }

    pub fn set_file_progress(&mut self, completed_files: u32, total_files: u32) {
        self.total_files = total_files.max(1);
        self.completed_files = completed_files.min(self.total_files);
    }

    pub fn set_fraction(&mut self, fraction: f32) {
        self.explicit_fraction = Some(clamp_f32(fraction, 0.0, 0.0, 1.0));
    }

    pub fn set_state(&mut self, state: TransferJobState, motion: &MotionSettings, effects: &EffectSettings) {
        self.state = state;
        if state == TransferJobState::Completed {
            if self.total_bytes > 0 { self.completed_bytes = self.total_bytes; }
            self.completed_files = self.total_files;
        }
        self.sync(motion, effects);
    }

    pub fn sync(&mut self, motion: &MotionSettings, effects: &EffectSettings) {
        if Self::should_animate_glint(self.state, motion, effects) {
            let rf = effects.effective_reflections();
            self.glint_intensity = (rf.effective_strength() * rf.effective_brightness()).clamp(0.0, 1.0);
            self.glint_active = self.glint_intensity > 0.0;
        } else {
            (self.glint_intensity, self.glint_active) = (0.0, false);
        }
    }

    pub fn step(&mut self, dt_ms: f32, motion: &MotionSettings, effects: &EffectSettings) -> bool {
        self.sync(motion, effects);
        if !self.glint_active { return false; }
        let cycle_ms = motion.scale_duration_ms(motion.progress_glint_cycle_ms).max(1.0);
        self.phase = (self.phase + clamp_f32(dt_ms, 0.0, 0.0, MAX_TRANSITION_DURATION_MS) / cycle_ms).rem_euclid(1.0);
        true
    }
}

// ============================================================================
// FX29 — Snap Preview Controller (`SnapPreviewController`)
// ============================================================================

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum SnapInputSource {
    #[default]
    PointerDrag,
    KeyboardShortcut,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SnapTarget {
    pub zone_id: u32,
    pub output_id: u32,
    pub bounds: PixelRect,
    pub source: SnapInputSource,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapPreviewPose {
    pub visible: bool,
    pub click_through: bool,
    pub color: ThemeColor,
    pub opacity: f32,
    pub bounds: Option<PixelRect>,
}

/// Tunable window-snap preview controller separating logical snap placement from visuals (`FX29`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SnapPreviewController {
    pub enabled: bool,
    pub color: ThemeColor,
    pub opacity: f32,
    pub duration_ms: Option<f32>,
    target: Option<SnapTarget>,
    x: ScalarChannel,
    y: ScalarChannel,
    width: ScalarChannel,
    height: ScalarChannel,
    alpha: ScalarChannel,
    has_geometry: bool,
}

impl Default for SnapPreviewController { fn default() -> Self { Self::new(ThemeColor::from_hex(0x0066cc)) } }

impl SnapPreviewController {
    pub fn new(color: ThemeColor) -> Self {
        Self {
            enabled: true, color: color.with_alpha(u8::MAX), opacity: 0.25, duration_ms: None, target: None,
            x: ScalarChannel::settled(0.0), y: ScalarChannel::settled(0.0),
            width: ScalarChannel::settled(0.0), height: ScalarChannel::settled(0.0),
            alpha: ScalarChannel::settled(0.0), has_geometry: false,
        }
    }

    pub fn set_enabled(&mut self, enabled: bool, settings: &MotionSettings) {
        self.enabled = enabled;
        if !self.visual_enabled(settings) {
            self.clear_visual_only();
        } else if let Some(target) = self.target {
            self.set_target(Some(target), settings);
        }
    }

    pub fn with_enabled(mut self, enabled: bool) -> Self { self.enabled = enabled; self }
    pub fn set_color(&mut self, color: ThemeColor) { self.color = color.with_alpha(u8::MAX); }
    pub fn with_color(mut self, color: ThemeColor) -> Self { self.set_color(color); self }
    pub fn set_opacity(&mut self, opacity: f32) { self.opacity = clamp_f32(opacity, 0.25, 0.0, 1.0); }
    pub fn with_opacity(mut self, opacity: f32) -> Self { self.set_opacity(opacity); self }
    pub fn set_duration_ms(&mut self, duration_ms: f32) {
        self.duration_ms = Some(clamp_f32(duration_ms, 110.0, 0.0, MAX_TRANSITION_DURATION_MS));
    }
    pub fn with_duration_ms(mut self, duration_ms: f32) -> Self { self.set_duration_ms(duration_ms); self }
    pub const fn visual_enabled(&self, settings: &MotionSettings) -> bool { self.enabled && settings.snap_preview_enabled }
    pub fn saved_opacity(&self) -> f32 { clamp_f32(self.opacity, 0.25, 0.0, 1.0) }
    pub const fn active_target(&self) -> Option<SnapTarget> { self.target }

    fn clear_visual_only(&mut self) {
        self.alpha.snap(0.0);
        self.x.snap_to_target();
        self.y.snap_to_target();
        self.width.snap_to_target();
        self.height.snap_to_target();
        self.has_geometry = false;
    }

    pub fn set_target(&mut self, next: Option<SnapTarget>, settings: &MotionSettings) -> SnapPreviewPose {
        let prev_output = self.target.map(|t| t.output_id);
        self.target = next;
        if !self.visual_enabled(settings) {
            self.clear_visual_only();
            return self.pose(settings);
        }
        let ms = settings.scale_duration_ms(self.duration_ms.unwrap_or(settings.snap_preview_ms));
        let target_opacity = clamp_f32(self.opacity, settings.snap_preview_opacity, 0.0, 1.0);
        match next {
            Some(t) => {
                let (bx, by, bw, bh) = (t.bounds.x() as f32, t.bounds.y() as f32, t.bounds.width() as f32, t.bounds.height() as f32);
                let cross_monitor = prev_output.is_some_and(|old| old != t.output_id);
                if !self.has_geometry || cross_monitor || ms <= 0.0 {
                    (self.x.snap(bx), self.y.snap(by), self.width.snap(bw), self.height.snap(bh));
                    self.has_geometry = true;
                    if ms <= 0.0 { self.alpha.snap(target_opacity); } else { self.alpha.retarget(target_opacity, ms, EasingCurve::EaseOutCubic); }
                } else {
                    self.x.retarget(bx, ms, EasingCurve::EaseOutCubic);
                    self.y.retarget(by, ms, EasingCurve::EaseOutCubic);
                    self.width.retarget(bw, ms, EasingCurve::EaseOutCubic);
                    self.height.retarget(bh, ms, EasingCurve::EaseOutCubic);
                    self.alpha.retarget(target_opacity, ms, EasingCurve::EaseOutCubic);
                }
            }
            None => self.clear_visual_only(),
        }
        self.pose(settings)
    }

    pub fn cancel(&mut self) -> SnapPreviewPose {
        self.target = None;
        self.clear_visual_only();
        SnapPreviewPose { visible: false, click_through: true, color: self.color, opacity: 0.0, bounds: None }
    }

    pub fn commit_placement(&mut self) -> Option<PixelRect> {
        let resolved = self.target.take().map(|t| t.bounds);
        self.clear_visual_only();
        resolved
    }

    pub fn sync_motion(&mut self, settings: &MotionSettings) {
        if !self.visual_enabled(settings) {
            self.clear_visual_only();
        } else if !settings.effective_motion_enabled() {
            self.x.snap_to_target();
            self.y.snap_to_target();
            self.width.snap_to_target();
            self.height.snap_to_target();
            self.alpha.snap_to_target();
        }
    }

    pub fn step(&mut self, dt_ms: f32, settings: &MotionSettings) -> SnapPreviewPose {
        if !self.visual_enabled(settings) || !settings.effective_motion_enabled() {
            self.sync_motion(settings);
        } else {
            self.x.step(dt_ms);
            self.y.step(dt_ms);
            self.width.step(dt_ms);
            self.height.step(dt_ms);
            self.alpha.step(dt_ms);
        }
        self.pose(settings)
    }

    pub const fn needs_frame(&self) -> bool {
        self.x.active || self.y.active || self.width.active || self.height.active || self.alpha.active
    }

    pub fn pose(&self, settings: &MotionSettings) -> SnapPreviewPose {
        if !self.visual_enabled(settings) || !self.has_geometry || self.alpha.current <= 1e-4 {
            return SnapPreviewPose { visible: false, click_through: true, color: self.color, opacity: 0.0, bounds: None };
        }
        let rect = PixelRect::new(
            self.x.current.round() as i64,
            self.y.current.round() as i64,
            self.width.current.round().max(1.0) as u32,
            self.height.current.round().max(1.0) as u32,
        )
        .ok();
        SnapPreviewPose {
            visible: rect.is_some(),
            click_through: true,
            color: self.color,
            opacity: self.alpha.current.clamp(0.0, 1.0),
            bounds: rect,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::CssState;
    use crate::effects::ReflectionEffect;
    use crate::gdk_desktop::GdkDisplay;
    use crate::settings::SettingsRegistry;
    use crate::widget::WidgetState;
    use std::sync::Mutex;

    static GLOBAL_MOTION_TEST_LOCK: Mutex<()> = Mutex::new(());

    struct ResetGlobalMotion;
    impl Drop for ResetGlobalMotion {
        fn drop(&mut self) { let _ = set_motion_settings(MotionSettings::default()); }
    }

    #[test]
    fn fx23_master_controls_preserve_saved_values_and_disable_mid_transition_with_zero_wakeups() {
        let _lock = GLOBAL_MOTION_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _reset = ResetGlobalMotion;

        for curve in [
            EasingCurve::Linear, EasingCurve::EaseOutCubic, EasingCurve::EaseInOutCubic,
            EasingCurve::EaseOutQuint, EasingCurve::SpringCriticallyDamped,
            EasingCurve::CubicBezier(0.2, 0.8, 0.2, 1.0),
        ] {
            assert_eq!((curve.sample(0.0), curve.sample(1.0)), (0.0, 1.0));
            assert!((0.0..=1.05).contains(&curve.sample(0.5)));
        }

        let tuned = MotionSettings::full()
            .with_speed_scale(2.0)
            .with_button_timings(180.0, 90.0, 200.0)
            .with_popup_transition(PopupTransitionMode::Slide, 220.0, 150.0);
        assert!(tuned.effective_motion_enabled());
        assert!((tuned.scale_duration_ms(180.0) - 90.0).abs() < 1e-4);

        let toggled_off = tuned.with_enabled(false);
        assert!(!toggled_off.effective_motion_enabled());
        assert_eq!(toggled_off.scale_duration_ms(180.0), 0.0);
        assert_eq!(toggled_off.with_enabled(true), tuned);

        let reduced = tuned.with_reduced_motion(true);
        assert!(!reduced.effective_motion_enabled());
        assert_eq!(reduced.scale_duration_ms(180.0), 0.0);
        assert_eq!(reduced.with_reduced_motion(false), tuned);

        assert_eq!(MotionSettings::full().with_speed_scale(99.0).speed_scale, MAX_MOTION_SPEED_SCALE);
        assert_eq!(MotionSettings::full().with_speed_scale(0.01).speed_scale, MIN_MOTION_SPEED_SCALE);
        assert_eq!(MotionSettings::full().with_speed_scale(f32::NAN).speed_scale, 1.0);

        let display = GdkDisplay::new(":97").unwrap();
        let screen = GdkScreen::new(&display, 0, ":97.0").unwrap();
        let desktop_settings = SettingsRegistry::new().get_for_screen(&screen).unwrap();
        let engine = MotionEngine::new(tuned);
        let _bridge = engine.bind_settings(&desktop_settings);
        assert_eq!(desktop_settings.get(GTK_ENABLE_ANIMATIONS_SETTING).unwrap(), SettingValue::Boolean(true));

        let now_us = Rc::new(Cell::new(0_i64));
        let src_now = now_us.clone();
        let clock = GdkFrameClock::with_source(move || src_now.get());

        let button_ctrl = Rc::new(RefCell::new(ButtonTransitionController::new()));
        button_ctrl.borrow_mut().set_hovered(true, &engine.settings());
        let ctrl_ref = button_ctrl.clone();
        let driver = MotionClockDriver::new(clock.clone(), engine.clone(), move |dt_ms, s| {
            ctrl_ref.borrow_mut().step(dt_ms, s);
            ctrl_ref.borrow().needs_frame()
        });
        driver.start();

        let widget = WidgetState::new();
        let ctx = StyleContext::new(&widget, "button", None, &[], CssState::default()).unwrap();
        ctx.set_frame_clock(Some(&clock));
        ctx.add_provider(std::sync::Arc::new(
            CssStylesheet::parse(
                "button { opacity: 0.2; transition: opacity 200ms linear; } button:hover { opacity: 1.0; }",
                0,
            )
            .unwrap(),
        ));
        let _ = set_motion_settings(tuned);
        let _ = ctx.capture().unwrap();
        ctx.set_state(CssState { hover: true, ..CssState::default() });
        let start_css = ctx.capture().unwrap().computed().opacity;
        assert!((start_css - 0.2).abs() < 1e-4);

        let _ = clock.drive_at(0).unwrap();
        now_us.set(45_000);
        let _ = clock.drive_at(45_000).unwrap();
        assert!(button_ctrl.borrow().pose().hover_factor > 0.2 && button_ctrl.borrow().pose().hover_factor < 0.99);
        let mid_css = ctx.capture().unwrap().computed().opacity;
        assert!((mid_css - 0.56).abs() < 0.05);
        assert!(clock.next_wakeup_us().is_some());

        // Disable motion halfway through: reaches target immediately, stays interactive, stops frame wakeups.
        assert!(engine.set_enabled(false));
        assert!(set_motion_enabled(false));
        assert_eq!(desktop_settings.get(GTK_ENABLE_ANIMATIONS_SETTING).unwrap(), SettingValue::Boolean(false));
        assert_eq!(button_ctrl.borrow().pose().hover_factor, 1.0);
        assert!(!button_ctrl.borrow().needs_frame());
        assert!(!driver.is_active());

        now_us.set(62_000);
        let _ = clock.drive_at(62_000).unwrap();
        assert_eq!(ctx.capture().unwrap().computed().opacity, 1.0);
        assert_eq!(clock.next_wakeup_us(), None);

        button_ctrl.borrow_mut().set_pressed(true, &engine.settings());
        assert_eq!(button_ctrl.borrow().pose().press_factor, 1.0);
        assert!(button_ctrl.borrow_mut().release(&engine.settings()));
        assert_eq!(button_ctrl.borrow().pose().press_factor, 0.0);
        assert_eq!(clock.next_wakeup_us(), None);
    }

    #[test]
    fn fx24_button_rapid_neighbor_reversals_press_drag_away_and_focus_ring() {
        let settings = MotionSettings::full();
        let (normal, hover_c, active_c) = (
            ThemeColor::from_hex(0xf4f4f8),
            ThemeColor::from_hex(0xdce8fa),
            ThemeColor::from_hex(0x0066cc),
        );
        let (mut btn_a, mut btn_b) = (ButtonTransitionController::new(), ButtonTransitionController::new());

        btn_a.set_focused(true);
        assert!(btn_a.pose().focus_ring_visible);

        btn_a.set_hovered(true, &settings);
        btn_a.step(50.0, &settings);
        let a_hover_mid = btn_a.pose().hover_factor;
        btn_a.set_pressed(true, &settings);
        btn_a.step(35.0, &settings);
        let a_press_mid = btn_a.pose().press_factor;
        assert!(a_hover_mid > 0.2 && a_press_mid > 0.2 && a_press_mid < 0.99);

        btn_a.set_hovered(false, &settings);
        btn_b.set_hovered(true, &settings);
        assert!((btn_a.pose().press_factor - a_press_mid).abs() < 1e-5);
        assert!(!btn_a.release(&settings));

        btn_a.step(40.0, &settings);
        btn_b.step(40.0, &settings);
        assert!(btn_a.pose().press_factor < a_press_mid && btn_a.pose().hover_factor < a_hover_mid);
        assert!(btn_b.pose().hover_factor > 0.3);

        btn_a.step(200.0, &settings);
        btn_b.step(200.0, &settings);
        assert_eq!((btn_a.pose().hover_factor, btn_a.pose().press_factor), (0.0, 0.0));
        assert!(!btn_a.needs_frame() && btn_a.pose().focus_ring_visible);
        assert_eq!(btn_b.pose().hover_factor, 1.0);
        assert!(!btn_b.needs_frame());

        let instant = MotionSettings::off();
        btn_b.set_focused(true);
        btn_b.set_pressed(true, &instant);
        assert_eq!(btn_b.pose().resolve_fill(normal, hover_c, active_c), active_c);
        assert!(btn_b.pose().focus_ring_visible && !btn_b.needs_frame());
    }

    #[test]
    fn fx25_sliding_selector_wheel_burst_reversal_keyboard_and_quantization() {
        let settings = MotionSettings::full();
        let mut slider = SlidingSelectorController::new_1d(0, 100.0).with_quantization_step(Some(0.25));

        for idx in 1..=4 {
            slider.retarget_wheel_1d(idx, 100.0, &settings);
            assert!(slider.step(16.0, &settings));
        }
        let pos_before_reverse = slider.position();
        assert!(pos_before_reverse > 0.5 && pos_before_reverse < 4.0 && slider.velocity() > 0.0);
        assert!(((slider.quantized_position() * 4.0).round() - slider.quantized_position() * 4.0).abs() < 1e-5);

        slider.retarget_wheel_1d(1, 100.0, &settings);
        slider.step(16.0, &settings);
        if pos_before_reverse > 1.0 {
            assert!(slider.position() <= pos_before_reverse + 1e-4);
        }

        slider.select_1d(5, 100.0, &settings);
        assert_eq!((slider.committed_index(), slider.target_index()), (5, 5));
        let mut frames = 0;
        while slider.step(16.0, &settings) {
            frames += 1;
            assert!(frames < 60);
        }
        assert_eq!((slider.committed_index(), slider.position(), slider.rect().x, slider.velocity()), (5, 5.0, 500.0, 0.0));
        assert!(!slider.needs_frame() && !slider.step(16.0, &settings));
    }

    #[test]
    fn fx26_window_minimize_restore_interruption_close_override_and_motion_off() {
        let settings = MotionSettings::full();
        let mut win = WindowTransitionController::new();

        let open_pose = win.begin(WindowLifecycleAction::Open, &settings);
        assert_eq!((win.logical_state(), win.is_focused(), win.show_in_taskbar()), (WindowLogicalState::Open, true, true));
        assert!(open_pose.render_surface);
        win.step(200.0, &settings);
        assert_eq!(win.pose(), WindowPresentationPose::OPEN);

        win.begin(WindowLifecycleAction::Minimize, &settings);
        assert_eq!((win.logical_state(), win.is_focused(), win.show_in_taskbar()), (WindowLogicalState::Minimized, false, true));
        win.step(90.0, &settings);
        let mid_min = win.pose();
        assert!(mid_min.opacity > 0.1 && mid_min.opacity < 0.9 && mid_min.render_surface);

        let restore_start = win.begin(WindowLifecycleAction::Restore, &settings);
        assert_eq!((win.logical_state(), win.is_focused()), (WindowLogicalState::Open, true));
        assert!((restore_start.opacity - mid_min.opacity).abs() < 1e-5);
        win.step(50.0, &settings);
        assert!(win.pose().opacity > mid_min.opacity);

        win.begin(WindowLifecycleAction::Close, &settings);
        assert_eq!((win.logical_state(), win.is_focused(), win.show_in_taskbar()), (WindowLogicalState::Closed, false, false));
        win.step(200.0, &settings);
        assert!(!win.pose().render_surface && !win.needs_frame());

        let off = MotionSettings::off();
        assert_eq!(win.begin(WindowLifecycleAction::Open, &off), WindowPresentationPose::OPEN);
        assert!(!win.needs_frame());
        assert_eq!(win.begin(WindowLifecycleAction::Close, &off), WindowPresentationPose::HIDDEN);
        assert!(!win.needs_frame());
    }

    #[test]
    fn fx27_popup_modes_edge_clamping_and_escape_frame_one_cancel() {
        let settings = MotionSettings::full();
        let workarea = PixelRect::new(0, 0, 1920, 1080).unwrap();
        let near_edge = PixelRect::new(1500, 1000, 420, 80).unwrap();
        let mut popup = PopupTransitionController::new(PopupAnchorSide::Bottom)
            .with_mode(PopupTransitionMode::FadeAndSlide)
            .with_slide_distance_px(16.0);

        let pose0 = popup.open(true, &settings);
        assert!(pose0.visible && pose0.holds_input_grab && pose0.opacity == 0.0);
        let clamped = pose0.clamped_bounds(near_edge, workarea);
        assert!(clamped.right() <= workarea.right() && clamped.bottom() <= workarea.bottom());

        let pose1 = popup.step(16.0, &settings);
        assert!(pose1.opacity > 0.0 && pose1.holds_input_grab);
        let cancelled = popup.cancel();
        assert!(!cancelled.holds_input_grab && !cancelled.visible && !popup.is_visible() && !popup.needs_frame());

        popup.open(true, &settings);
        popup.step(200.0, &settings);
        let closing = popup.dismiss(&settings);
        assert!(!closing.holds_input_grab && closing.visible);
        popup.step(200.0, &settings);
        assert!(!popup.is_visible() && !popup.needs_frame());
    }

    #[test]
    fn fx28_thirty_file_transfer_job_glint_stops_on_pause_conflict_reflection_or_motion_off() {
        let (motion_on, effects_on) = (MotionSettings::full(), EffectSettings::full());
        let mut job = ProgressGlintController::new(42, 30, 30_000);

        assert_eq!((job.job_id(), job.total_files()), (42, 30));
        assert!(job.step(120.0, &motion_on, &effects_on) && job.is_glint_active() && job.phase() > 0.0);
        job.advance_bytes(5_000, 5);
        assert_eq!((job.job_id(), job.completed_files(), job.completed_bytes()), (42, 5, 5_000));

        job.set_state(TransferJobState::Paused, &motion_on, &effects_on);
        assert!(!job.needs_frame() && job.glint_intensity() == 0.0 && !job.step(100.0, &motion_on, &effects_on));
        job.set_state(TransferJobState::Conflict, &motion_on, &effects_on);
        assert!(!job.needs_frame());

        job.set_state(TransferJobState::Running, &motion_on, &effects_on);
        assert!(job.step(100.0, &motion_on, &effects_on));
        let phase_frozen = job.phase();

        let no_reflections = effects_on.with_reflections(ReflectionEffect::new(false, 0.85, 1.0));
        assert!(!job.step(100.0, &motion_on, &no_reflections) && !job.needs_frame() && job.phase() == phase_frozen);
        assert!(!job.step(100.0, &MotionSettings::off(), &effects_on) && !job.needs_frame());

        job.advance_bytes(10_000, 10);
        assert_eq!((job.job_id(), job.completed_files(), job.completed_bytes()), (42, 15, 15_000));
        assert!((job.fraction() - 0.5).abs() < 1e-5);

        job.set_state(TransferJobState::Completed, &motion_on, &effects_on);
        assert!(!job.needs_frame() && job.fraction() == 1.0 && job.completed_files() == 30);
    }

    #[test]
    fn fx29_snap_preview_tuning_visual_off_preserves_snapping_and_boundary_cancel() {
        let motion = MotionSettings::full();
        let (left_half, right_half) = (PixelRect::new(0, 0, 960, 1080).unwrap(), PixelRect::new(960, 0, 960, 1080).unwrap());
        let custom_color = ThemeColor::from_hex(0x0e7c86);
        let mut snap = SnapPreviewController::new(custom_color).with_opacity(0.35).with_duration_ms(100.0);

        let p0 = snap.set_target(
            Some(SnapTarget { zone_id: 1, output_id: 0, bounds: left_half, source: SnapInputSource::PointerDrag }),
            &motion,
        );
        assert!(p0.click_through);
        let p_mid = snap.step(50.0, &motion);
        assert!(p_mid.visible && p_mid.opacity > 0.05 && p_mid.opacity < 0.35 && p_mid.color == custom_color);
        let p_end = snap.step(100.0, &motion);
        assert!((p_end.opacity - 0.35).abs() < 1e-4 && p_end.bounds == Some(left_half) && !snap.needs_frame());

        let cancelled = snap.cancel();
        assert!(!cancelled.visible && cancelled.opacity == 0.0 && cancelled.bounds.is_none());
        assert_eq!(snap.commit_placement(), None);

        snap.set_enabled(false, &motion);
        assert_eq!(snap.saved_opacity(), 0.35);
        for (source, rect) in [(SnapInputSource::PointerDrag, left_half), (SnapInputSource::KeyboardShortcut, right_half)] {
            let pose = snap.set_target(Some(SnapTarget { zone_id: 2, output_id: 0, bounds: rect, source }), &motion);
            assert!(!pose.visible && pose.opacity == 0.0 && pose.bounds.is_none() && !snap.needs_frame());
            assert_eq!(snap.active_target().map(|t| t.bounds), Some(rect));
            assert_eq!(snap.commit_placement(), Some(rect));
        }
    }
}
