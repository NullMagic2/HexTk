//! Module: hex_toolkit::effects
//! Purpose: Centralized, zero-cost-Off visual effect toggles, parameter sanitization,
//! surface/cache resolution, CSS overrides, and live `EffectEngine` notifications (`FX12`–`FX22`).
//! Architecture: Application-agnostic toolkit pipeline mirroring `hex_toolkit::theme::StyleEngine`.
//! Every individual toggle and the master `EffectSettings::enabled` switch preserve all configured
//! strengths, radii, and options across `Off -> On` transitions while short-circuiting disabled
//! passes to zero runtime cost and collapsing disabled parameters into a canonical `EffectCacheKey`.

#![deny(unsafe_code)]

use crate::color::ProfiledColor;
use crate::css::{CssProvider, CssStylesheet};
use crate::error::{ToolkitError, ToolkitResult};
use crate::gdk_desktop::GdkScreen;
use crate::geometry::PixelRect;
use crate::gpu::{GpuBackendKind, GpuPreference, gpu_preference};
use crate::scaling::ScaleFactor;
use crate::style_context::{
    StyleContext, StyleEnvironment, StyleProviderId, StyleScreenProviderId,
};
use crate::theme::{THEME_PROVIDER_PRIORITY, Theme, ThemeColor};
use crate::vector_render::{VectorGradientStop, VectorPaint};
use std::cell::{Cell, RefCell};
use std::fmt::Write as _;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{OnceLock, RwLock};

/// Default CSS priority for [`EffectEngine`]'s managed `CssProvider` (layered right above
/// [`THEME_PROVIDER_PRIORITY`] = `620` and below user overrides at `800`).
pub const EFFECT_PROVIDER_PRIORITY: u32 = THEME_PROVIDER_PRIORITY + 5;
/// Maximum clamped background blur radius in logical pixels (`FX13`).
pub const MAX_BLUR_RADIUS_PX: f32 = 128.0;
/// Maximum clamped drop-shadow blur radius in logical pixels (`FX16`).
pub const MAX_SHADOW_RADIUS_PX: f32 = 128.0;
/// Maximum absolute shadow X/Y offset in logical pixels (`FX16`).
pub const MAX_SHADOW_OFFSET_PX: f32 = 128.0;
/// Maximum custom corner-radius override in logical pixels (`FX18`).
pub const MAX_CORNER_RADIUS_OVERRIDE_PX: f32 = 64.0;
/// Maximum decorative rim-highlight thickness in logical pixels (`FX19`).
pub const MAX_RIM_THICKNESS_PX: f32 = 8.0;
/// Maximum glow spread radius in logical pixels (`FX20`).
pub const MAX_GLOW_SPREAD_PX: f32 = 96.0;

fn clamp_f32(value: f32, fallback: f32, min: f32, max: f32) -> f32 {
    let raw = if value.is_finite() { value } else { fallback };
    let clamped = raw.clamp(min, max);
    if clamped == 0.0 { 0.0 } else { clamped }
}

fn normalize_degrees(deg: f32, fallback: f32) -> f32 {
    let raw = if deg.is_finite() { deg } else { fallback };
    let wrapped = raw.rem_euclid(360.0);
    if wrapped == 0.0 { 0.0 } else { wrapped }
}

fn scale_f64(scale: ScaleFactor) -> f64 {
    f64::from(scale.numerator()) / f64::from(scale.denominator())
}

fn scale_f32(scale: ScaleFactor) -> f32 {
    scale_f64(scale) as f32
}

fn quantize_unit_u16(value: f32) -> u16 {
    (clamp_f32(value, 0.0, 0.0, 1.0) * 1000.0).round() as u16
}

fn quantize_px_u16(value: f32, max: f32) -> u16 {
    (clamp_f32(value, 0.0, 0.0, max) * 16.0).round() as u16
}

fn quantize_signed_px_i16(value: f32, max_abs: f32) -> i16 {
    (clamp_f32(value, 0.0, -max_abs, max_abs) * 16.0)
        .round()
        .clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16
}

// ============================================================================
// FX12 — Transparency (`TransparencyEffect`)
// ============================================================================

/// Translucent surface opacity control for panels, sheets, and popups (`FX12`).
///
/// Foreground text always resolves to `1.0` opaque for legibility. Disabling transparency
/// resolves surfaces to opaque `1.0` fills and skips backdrop sampling while retaining
/// the saved partial `opacity` for subsequent re-enable.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TransparencyEffect {
    pub enabled: bool,
    pub opacity: f32,
}

impl TransparencyEffect {
    pub fn new(enabled: bool, opacity: f32) -> Self {
        Self { enabled, opacity }.sanitized()
    }

    pub fn sanitized(self) -> Self {
        Self {
            enabled: self.enabled,
            opacity: clamp_f32(self.opacity, 0.78, 0.0, 1.0),
        }
    }

    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self.sanitized()
    }

    pub fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self.sanitized()
    }

    /// Saved partial opacity clamped to `0.0..=1.0`, preserved even while `enabled == false`.
    pub fn saved_opacity(self) -> f32 {
        self.sanitized().opacity
    }

    /// Effective surface opacity (`1.0` whenever `enabled == false`).
    pub fn effective_opacity(self) -> f32 {
        if self.enabled {
            self.sanitized().opacity
        } else {
            1.0
        }
    }

    /// Foreground text always stays `1.0` opaque regardless of surface translucency (`FX12`).
    pub const fn effective_text_opacity(self) -> f32 {
        1.0
    }

    /// True when no backdrop sampling or alpha blending is needed.
    pub fn is_effectively_opaque(self) -> bool {
        !self.enabled || self.effective_opacity() >= 1.0
    }

    /// Returns `true` only when transparency is active and `effective_opacity() < 1.0`.
    pub fn should_sample_backdrop(self) -> bool {
        self.enabled && self.sanitized().opacity < 1.0
    }

    /// Resolve a surface fill color: opaque `255` alpha when Off, scaled alpha when translucent.
    pub fn resolve_surface_color(self, surface: ThemeColor) -> ThemeColor {
        if !self.should_sample_backdrop() {
            surface.with_alpha(u8::MAX)
        } else {
            let alpha = (255.0 * self.effective_opacity()).round().clamp(0.0, 255.0) as u8;
            surface.with_alpha(alpha)
        }
    }

    /// Resolve a text color: always preserves full `255` (`1.0`) opacity (`FX12`).
    pub const fn resolve_text_color(self, text: ThemeColor) -> ThemeColor {
        text.with_alpha(u8::MAX)
    }
}

impl Default for TransparencyEffect {
    fn default() -> Self {
        Self {
            enabled: true,
            opacity: 0.78,
        }
    }
}

// ============================================================================
// FX13 — Background Blur (`BlurEffect`)
// ============================================================================

/// Multi-pass filter budget for background blur (`FX13`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum BlurQuality {
    Low,
    #[default]
    Medium,
    High,
}

impl BlurQuality {
    pub const fn pass_count(self) -> u8 {
        match self {
            Self::Low => 1,
            Self::Medium => 2,
            Self::High => 3,
        }
    }

    pub const fn downsample_divisor(self) -> u32 {
        match self {
            Self::Low => 4,
            Self::Medium => 2,
            Self::High => 1,
        }
    }

    pub const fn code(self) -> u8 {
        match self {
            Self::Low => 1,
            Self::Medium => 2,
            Self::High => 3,
        }
    }
}

/// Source surface sampled behind translucent blurred panels or popups (`FX13`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum BlurBackdropSource {
    #[default]
    SampledWallpaper,
    LiveBackdrop,
}

impl BlurBackdropSource {
    pub const fn code(self) -> u8 {
        match self {
            Self::SampledWallpaper => 1,
            Self::LiveBackdrop => 2,
        }
    }
}

/// Background blur toggle and kernel parameters (`FX13`).
///
/// Orthogonal to [`TransparencyEffect`]: turning blur Off sets `effective_radius_px() == 0.0`
/// and `effective_passes() == 0` (zero blur cost) while leaving translucent surface opacity intact.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlurEffect {
    pub enabled: bool,
    pub radius_px: f32,
    pub quality: BlurQuality,
    pub source: BlurBackdropSource,
}

impl BlurEffect {
    pub fn new(
        enabled: bool,
        radius_px: f32,
        quality: BlurQuality,
        source: BlurBackdropSource,
    ) -> Self {
        Self {
            enabled,
            radius_px,
            quality,
            source,
        }
        .sanitized()
    }

    pub fn sanitized(self) -> Self {
        Self {
            enabled: self.enabled,
            radius_px: clamp_f32(self.radius_px, 28.0, 0.0, MAX_BLUR_RADIUS_PX),
            quality: self.quality,
            source: self.source,
        }
    }

    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self.sanitized()
    }

    pub fn with_radius_px(mut self, radius_px: f32) -> Self {
        self.radius_px = radius_px;
        self.sanitized()
    }

    pub fn with_quality(mut self, quality: BlurQuality) -> Self {
        self.quality = quality;
        self.sanitized()
    }

    pub fn with_source(mut self, source: BlurBackdropSource) -> Self {
        self.source = source;
        self.sanitized()
    }

    pub fn effective_radius_px(self) -> f32 {
        if self.enabled {
            self.sanitized().radius_px
        } else {
            0.0
        }
    }

    pub fn effective_device_radius_px(self, scale: ScaleFactor) -> f32 {
        self.effective_radius_px() * scale_f32(scale)
    }

    pub fn effective_passes(self) -> u8 {
        if self.enabled && self.sanitized().radius_px > 0.0 {
            self.quality.pass_count()
        } else {
            0
        }
    }

    pub fn needs_blur_pass(self) -> bool {
        self.effective_passes() > 0
    }
}

impl Default for BlurEffect {
    fn default() -> Self {
        Self {
            enabled: true,
            radius_px: 28.0,
            quality: BlurQuality::High,
            source: BlurBackdropSource::SampledWallpaper,
        }
    }
}

// ============================================================================
// FX14 — Frosted Glass (`FrostEffect`)
// ============================================================================

/// Frosted-glass tint and micro-diffusion mix separated from blur, opacity, and reflections (`FX14`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrostEffect {
    pub enabled: bool,
    pub tint_strength: f32,
    pub intensity: f32,
}

impl FrostEffect {
    pub fn new(enabled: bool, tint_strength: f32, intensity: f32) -> Self {
        Self {
            enabled,
            tint_strength,
            intensity,
        }
        .sanitized()
    }

    pub fn sanitized(self) -> Self {
        Self {
            enabled: self.enabled,
            tint_strength: clamp_f32(self.tint_strength, 0.65, 0.0, 1.0),
            intensity: clamp_f32(self.intensity, 0.35, 0.0, 1.0),
        }
    }

    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self.sanitized()
    }

    pub fn with_tint_strength(mut self, tint_strength: f32) -> Self {
        self.tint_strength = tint_strength;
        self.sanitized()
    }

    pub fn with_intensity(mut self, intensity: f32) -> Self {
        self.intensity = intensity;
        self.sanitized()
    }

    pub fn effective_tint_strength(self) -> f32 {
        if self.enabled {
            self.sanitized().tint_strength
        } else {
            0.0
        }
    }

    pub fn effective_intensity(self) -> f32 {
        if self.enabled {
            self.sanitized().intensity
        } else {
            0.0
        }
    }

    pub fn needs_frost_pass(self) -> bool {
        let s = self.sanitized();
        self.enabled && (s.tint_strength > 0.0 || s.intensity > 0.0)
    }

    /// Resolve a surface fill color: returns flat `base_color` when Off, or blends frost tint
    /// and diffusion veil while preserving `base_color`'s alpha channel (`FX14`).
    pub fn resolve_surface_fill(self, base_color: ThemeColor, tint_color: ThemeColor) -> ThemeColor {
        if !self.needs_frost_pass() {
            return base_color;
        }
        let alpha = base_color.0.alpha;
        let tinted = base_color.mix(tint_color, f64::from(self.effective_tint_strength()));
        let veil = f64::from(self.effective_intensity()) * 0.18;
        tinted.mix(ThemeColor::WHITE, veil).with_alpha(alpha)
    }

    /// Deterministic integer spatial hash in `[-1.0, 1.0]` for subtle frost grain when enabled.
    /// Short-circuits to `0.0` when `!needs_frost_pass()`.
    pub fn sample_diffusion_grain(self, x: u32, y: u32) -> f32 {
        let intensity = self.effective_intensity();
        if intensity <= 0.0 {
            return 0.0;
        }
        let mut h = x.wrapping_mul(0x9e37_79b9) ^ y.wrapping_mul(0x85eb_ca6b);
        h ^= h >> 16;
        h = h.wrapping_mul(0xc2b2_ae35);
        h ^= h >> 16;
        let unit = (f32::from((h & 0xffff) as u16) / 32_767.5) - 1.0;
        unit * intensity * 0.04
    }
}

impl Default for FrostEffect {
    fn default() -> Self {
        Self {
            enabled: true,
            tint_strength: 0.65,
            intensity: 0.35,
        }
    }
}

// ============================================================================
// FX15 — Glass Reflections (`ReflectionEffect`)
// ============================================================================

/// Specular gloss, edge reflection, and highlight glint independent of motion and glow (`FX15`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReflectionEffect {
    pub enabled: bool,
    pub brightness: f32,
    pub strength: f32,
}

impl ReflectionEffect {
    pub fn new(enabled: bool, brightness: f32, strength: f32) -> Self {
        Self {
            enabled,
            brightness,
            strength,
        }
        .sanitized()
    }

    pub fn sanitized(self) -> Self {
        Self {
            enabled: self.enabled,
            brightness: clamp_f32(self.brightness, 0.85, 0.0, 1.0),
            strength: clamp_f32(self.strength, 1.0, 0.0, 1.0),
        }
    }

    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self.sanitized()
    }

    pub fn with_brightness(mut self, brightness: f32) -> Self {
        self.brightness = brightness;
        self.sanitized()
    }

    pub fn with_strength(mut self, strength: f32) -> Self {
        self.strength = strength;
        self.sanitized()
    }

    pub fn effective_brightness(self) -> f32 {
        if self.enabled {
            self.sanitized().brightness
        } else {
            0.0
        }
    }

    pub fn effective_strength(self) -> f32 {
        if self.enabled {
            self.sanitized().strength
        } else {
            0.0
        }
    }

    pub fn needs_reflection_pass(self) -> bool {
        let s = self.sanitized();
        self.enabled && s.strength > 0.0 && s.brightness > 0.0
    }

    /// Apply specular reflection weight in `[0.0, 1.0]` to `base_color`, preserving shape/alpha
    /// and returning `base_color` untouched when Off.
    pub fn apply_specular(self, base_color: ThemeColor, raw_reflection: f32) -> ThemeColor {
        if !self.needs_reflection_pass() {
            return base_color;
        }
        let factor = clamp_f32(raw_reflection, 0.0, 0.0, 1.0)
            * self.effective_strength()
            * self.effective_brightness();
        base_color
            .mix(ThemeColor::WHITE, f64::from(factor.clamp(0.0, 1.0)))
            .with_alpha(base_color.0.alpha)
    }
}

impl Default for ReflectionEffect {
    fn default() -> Self {
        Self {
            enabled: true,
            brightness: 0.85,
            strength: 1.0,
        }
    }
}

// ============================================================================
// FX16 — Shadows (`ShadowEffect`)
// ============================================================================

/// Surface category participating in unified shadow ownership negotiation (`FX16`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum ShadowSurfaceRole {
    #[default]
    WindowFrame,
    Panel,
    Popup,
}

/// Host display/compositor shadow capability used to prevent double-drawn shadows (`FX16`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum CompositorShadowSupport {
    /// Compositor draws no shadows; client owns frame/panel/popup shadow rendering when enabled.
    #[default]
    ClientSideOnly,
    /// Compositor decorates and shadows top-level window frames, while custom panels/popups remain client-owned.
    ServerSideFramesOnly,
    /// Compositor owns all window, panel, and popup shadows; client must never draw a duplicate shadow.
    ServerSideAll,
    /// Neither compositor nor translucent client shadow surfaces are available.
    Unsupported,
}

/// Negotiated single owner of a shadow pass (`FX16`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum ShadowOwnership {
    /// Shadow is disabled or unsupported: zero shadow work on both client and server.
    #[default]
    None,
    /// Toolkit/client renders the shadow; compositor does not.
    ClientSide,
    /// Compositor renders the shadow; toolkit/client skips its shadow pass.
    ServerSide,
}

/// Unified frame, panel, and popup shadow control with compositor ownership negotiation (`FX16`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowEffect {
    pub enabled: bool,
    pub radius_px: f32,
    pub offset_x: f32,
    pub offset_y: f32,
    pub strength: f32,
}

impl ShadowEffect {
    pub fn new(
        enabled: bool,
        radius_px: f32,
        offset_x: f32,
        offset_y: f32,
        strength: f32,
    ) -> Self {
        Self {
            enabled,
            radius_px,
            offset_x,
            offset_y,
            strength,
        }
        .sanitized()
    }

    pub fn sanitized(self) -> Self {
        Self {
            enabled: self.enabled,
            radius_px: clamp_f32(self.radius_px, 18.0, 0.0, MAX_SHADOW_RADIUS_PX),
            offset_x: clamp_f32(self.offset_x, 0.0, -MAX_SHADOW_OFFSET_PX, MAX_SHADOW_OFFSET_PX),
            offset_y: clamp_f32(self.offset_y, 3.0, -MAX_SHADOW_OFFSET_PX, MAX_SHADOW_OFFSET_PX),
            strength: clamp_f32(self.strength, 0.50, 0.0, 1.0),
        }
    }

    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self.sanitized()
    }

    pub fn with_radius_px(mut self, radius_px: f32) -> Self {
        self.radius_px = radius_px;
        self.sanitized()
    }

    pub fn with_offset(mut self, offset_x: f32, offset_y: f32) -> Self {
        self.offset_x = offset_x;
        self.offset_y = offset_y;
        self.sanitized()
    }

    pub fn with_strength(mut self, strength: f32) -> Self {
        self.strength = strength;
        self.sanitized()
    }

    pub fn effective_radius_px(self) -> f32 {
        if self.enabled {
            self.sanitized().radius_px
        } else {
            0.0
        }
    }

    pub fn effective_offset(self) -> (f32, f32) {
        if self.enabled {
            let s = self.sanitized();
            (s.offset_x, s.offset_y)
        } else {
            (0.0, 0.0)
        }
    }

    pub fn effective_strength(self) -> f32 {
        if self.enabled {
            self.sanitized().strength
        } else {
            0.0
        }
    }

    pub fn needs_shadow_pass(self) -> bool {
        let s = self.sanitized();
        self.enabled
            && s.strength > 0.0
            && (s.radius_px > 0.0 || s.offset_x != 0.0 || s.offset_y != 0.0)
    }

    /// Negotiate single shadow ownership for `role` against `compositor` so shadows are never
    /// double-drawn and `Off` skips the shadow pass everywhere.
    pub fn negotiate_role_ownership(
        self,
        role: ShadowSurfaceRole,
        compositor: CompositorShadowSupport,
    ) -> ShadowOwnership {
        if !self.needs_shadow_pass() {
            return ShadowOwnership::None;
        }
        match (compositor, role) {
            (CompositorShadowSupport::Unsupported, _) => ShadowOwnership::None,
            (CompositorShadowSupport::ServerSideAll, _) => ShadowOwnership::ServerSide,
            (CompositorShadowSupport::ServerSideFramesOnly, ShadowSurfaceRole::WindowFrame) => {
                ShadowOwnership::ServerSide
            }
            (
                CompositorShadowSupport::ServerSideFramesOnly,
                ShadowSurfaceRole::Panel | ShadowSurfaceRole::Popup,
            ) => ShadowOwnership::ClientSide,
            (CompositorShadowSupport::ClientSideOnly, _) => ShadowOwnership::ClientSide,
        }
    }

    /// Negotiate ownership for a top-level window frame (`ShadowSurfaceRole::WindowFrame`).
    pub fn negotiate_ownership(self, compositor: CompositorShadowSupport) -> ShadowOwnership {
        self.negotiate_role_ownership(ShadowSurfaceRole::WindowFrame, compositor)
    }

    pub fn should_draw_client_shadow(
        self,
        role: ShadowSurfaceRole,
        compositor: CompositorShadowSupport,
    ) -> bool {
        self.negotiate_role_ownership(role, compositor) == ShadowOwnership::ClientSide
    }

    pub fn should_request_server_shadow(
        self,
        role: ShadowSurfaceRole,
        compositor: CompositorShadowSupport,
    ) -> bool {
        self.negotiate_role_ownership(role, compositor) == ShadowOwnership::ServerSide
    }
}

impl Default for ShadowEffect {
    fn default() -> Self {
        Self {
            enabled: true,
            radius_px: 18.0,
            offset_x: 0.0,
            offset_y: 3.0,
            strength: 0.50,
        }
    }
}

// ============================================================================
// FX17 — Gradients (`GradientEffect`)
// ============================================================================

/// Color stop in normalized `[0.0, 1.0]` gradient space (`FX17`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradientStop {
    pub offset: f32,
    pub color: ThemeColor,
}

impl GradientStop {
    pub fn new(offset: f32, color: ThemeColor) -> Self {
        Self {
            offset: clamp_f32(offset, 0.0, 0.0, 1.0),
            color,
        }
    }
}

/// Decorative UI gradient toggle with automatic zero-interpolation solid fallback (`FX17`).
///
/// Image content and wallpapers (`VectorPaint::Image`) are always left untouched.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradientEffect {
    pub enabled: bool,
    pub strength: f32,
    pub direction_deg: f32,
}

impl GradientEffect {
    pub fn new(enabled: bool, strength: f32, direction_deg: f32) -> Self {
        Self {
            enabled,
            strength,
            direction_deg,
        }
        .sanitized()
    }

    pub fn sanitized(self) -> Self {
        Self {
            enabled: self.enabled,
            strength: clamp_f32(self.strength, 1.0, 0.0, 1.0),
            direction_deg: normalize_degrees(self.direction_deg, 180.0),
        }
    }

    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self.sanitized()
    }

    pub fn with_strength(mut self, strength: f32) -> Self {
        self.strength = strength;
        self.sanitized()
    }

    pub fn with_direction_deg(mut self, direction_deg: f32) -> Self {
        self.direction_deg = direction_deg;
        self.sanitized()
    }

    pub fn effective_strength(self) -> f32 {
        if self.enabled {
            self.sanitized().strength
        } else {
            0.0
        }
    }

    pub fn effective_direction_deg(self) -> f32 {
        self.sanitized().direction_deg
    }

    pub fn needs_gradient_pass(self) -> bool {
        self.enabled && self.sanitized().strength > 0.0
    }

    /// Compute the midpoint solid color (`offset = 0.5`) used when gradients collapse to flat fill.
    pub fn resolve_solid_fallback(self, stops: &[GradientStop]) -> ThemeColor {
        if stops.is_empty() {
            return ThemeColor::TRANSPARENT;
        }
        if stops.len() == 1 {
            return stops[0].color;
        }
        let mut sorted: Vec<GradientStop> = stops
            .iter()
            .copied()
            .map(|s| GradientStop::new(s.offset, s.color))
            .collect();
        sorted.sort_by(|a, b| a.offset.total_cmp(&b.offset));
        if 0.5 <= sorted[0].offset {
            return sorted[0].color;
        }
        let last = sorted[sorted.len() - 1];
        if 0.5 >= last.offset {
            return last.color;
        }
        for pair in sorted.windows(2) {
            if (pair[0].offset..=pair[1].offset).contains(&0.5) {
                let span = pair[1].offset - pair[0].offset;
                if span <= f32::EPSILON {
                    return pair[0].color.mix(pair[1].color, 0.5);
                }
                let t = (0.5 - pair[0].offset) / span;
                return pair[0].color.mix(pair[1].color, f64::from(t));
            }
        }
        sorted[sorted.len() / 2].color
    }

    /// Resolve gradient stops: when Off (or `strength == 0.0`), collapses to a single solid
    /// midpoint entry so UI painters issue one flat fill with zero gradient interpolation cost.
    pub fn resolve_gradient_stops(self, stops: &[GradientStop]) -> Vec<GradientStop> {
        if stops.is_empty() {
            return Vec::new();
        }
        let midpoint = self.resolve_solid_fallback(stops);
        if !self.needs_gradient_pass() || stops.len() == 1 {
            return vec![GradientStop::new(0.5, midpoint)];
        }
        let strength = f64::from(self.effective_strength());
        stops
            .iter()
            .map(|stop| {
                let s = GradientStop::new(stop.offset, stop.color);
                GradientStop {
                    offset: s.offset,
                    color: midpoint.mix(s.color, strength),
                }
            })
            .collect()
    }

    /// Sample a gradient at normalized position `t` (`0.0..=1.0`), short-circuiting to the flat
    /// midpoint color in O(1) when gradients are Off.
    pub fn sample_gradient(self, stops: &[GradientStop], t: f32) -> ThemeColor {
        let resolved = self.resolve_gradient_stops(stops);
        match resolved.as_slice() {
            [] => ThemeColor::TRANSPARENT,
            [single] => single.color,
            many => {
                let mut sorted = many.to_vec();
                sorted.sort_by(|a, b| a.offset.total_cmp(&b.offset));
                let pos = clamp_f32(t, 0.5, 0.0, 1.0);
                if pos <= sorted[0].offset {
                    return sorted[0].color;
                }
                let last = sorted[sorted.len() - 1];
                if pos >= last.offset {
                    return last.color;
                }
                for pair in sorted.windows(2) {
                    if (pair[0].offset..=pair[1].offset).contains(&pos) {
                        let span = pair[1].offset - pair[0].offset;
                        if span <= f32::EPSILON {
                            return pair[0].color;
                        }
                        let local = (pos - pair[0].offset) / span;
                        return pair[0].color.mix(pair[1].color, f64::from(local));
                    }
                }
                last.color
            }
        }
    }

    /// Collapse `LinearGradient` and `RadialGradient` vector paints to `VectorPaint::Solid`
    /// when Off while leaving `VectorPaint::Image` (icons, images, wallpapers) untouched (`FX17`).
    pub fn resolve_vector_paint(self, paint: &VectorPaint) -> VectorPaint {
        if self.needs_gradient_pass() {
            return paint.clone();
        }
        match paint {
            VectorPaint::Solid(c) => VectorPaint::Solid(*c),
            VectorPaint::Image(image) => VectorPaint::Image(image.clone()),
            VectorPaint::LinearGradient(grad) => {
                VectorPaint::Solid(midpoint_profiled_stop(grad.stops()))
            }
            VectorPaint::RadialGradient(grad) => {
                VectorPaint::Solid(midpoint_profiled_stop(grad.stops()))
            }
        }
    }
}

fn midpoint_profiled_stop(stops: &[VectorGradientStop]) -> ProfiledColor {
    if stops.is_empty() {
        return ThemeColor::TRANSPARENT.profiled();
    }
    let profile = stops[0].color.profile();
    let mapped: Vec<GradientStop> = stops
        .iter()
        .map(|s| GradientStop::new(s.offset as f32, ThemeColor::from(s.color)))
        .collect();
    GradientEffect::default()
        .with_enabled(false)
        .resolve_solid_fallback(&mapped)
        .profiled_in(profile)
}

impl Default for GradientEffect {
    fn default() -> Self {
        Self {
            enabled: true,
            strength: 1.0,
            direction_deg: 180.0,
        }
    }
}

// ============================================================================
// FX18 — Rounded Corners (`CornerEffect`)
// ============================================================================

/// Rounded-corner toggle and optional logical radius override (`FX18`).
///
/// When Off, `resolve_radius_px` returns `0` (square corners) and device-pixel helpers snap
/// bounds and hit masks cleanly at `100%`, `125%`, and `200%` display scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CornerEffect {
    pub enabled: bool,
    pub custom_radius_px: Option<f32>,
}

impl CornerEffect {
    pub fn new(enabled: bool, custom_radius_px: Option<f32>) -> Self {
        Self {
            enabled,
            custom_radius_px,
        }
        .sanitized()
    }

    pub fn sanitized(self) -> Self {
        Self {
            enabled: self.enabled,
            custom_radius_px: self
                .custom_radius_px
                .map(|r| clamp_f32(r, 8.0, 0.0, MAX_CORNER_RADIUS_OVERRIDE_PX)),
        }
    }

    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self.sanitized()
    }

    pub fn with_custom_radius_px(mut self, custom_radius_px: Option<f32>) -> Self {
        self.custom_radius_px = custom_radius_px;
        self.sanitized()
    }

    /// Resolve logical corner radius (`0.0` whenever `enabled == false`).
    pub fn resolve_logical_radius(self, theme_radius: f32) -> f32 {
        if !self.enabled {
            return 0.0;
        }
        self.sanitized()
            .custom_radius_px
            .unwrap_or_else(|| clamp_f32(theme_radius, 0.0, 0.0, MAX_CORNER_RADIUS_OVERRIDE_PX))
    }

    /// Resolve integer physical device-pixel corner radius (`0` when Off for crisp square corners).
    pub fn resolve_radius_px(self, theme_radius: f32, scale: ScaleFactor) -> u32 {
        if !self.enabled {
            return 0;
        }
        let logical = f64::from(self.resolve_logical_radius(theme_radius));
        (logical * scale_f64(scale)).round().max(0.0) as u32
    }

    /// Resolve physical device-pixel corner radius as `f32` (`0.0` when Off).
    pub fn resolve_device_radius_f32(self, theme_radius: f32, scale: ScaleFactor) -> f32 {
        if !self.enabled {
            0.0
        } else {
            self.resolve_logical_radius(theme_radius) * scale_f32(scale)
        }
    }

    /// Snap logical bounds to physical device pixels without gaps or overlaps across adjacent edges.
    pub fn snap_device_bounds(
        self,
        logical_bounds: PixelRect,
        scale: ScaleFactor,
    ) -> ToolkitResult<PixelRect> {
        scale.snap_rect(logical_bounds)
    }

    /// Build pixel-aligned physical scanline rectangles for masks, outlines, and input hit regions
    /// at any exact rational [`ScaleFactor`] (`100%`, `125%`, `150%`, `200%`).
    pub fn resolve_hit_region_scanlines(
        self,
        logical_bounds: PixelRect,
        theme_radius: f32,
        scale: ScaleFactor,
    ) -> ToolkitResult<Vec<PixelRect>> {
        let physical = scale.snap_rect(logical_bounds)?;
        if physical.is_empty() {
            return Ok(Vec::new());
        }
        let (w, h) = (physical.width(), physical.height());
        let r = self
            .resolve_radius_px(theme_radius, scale)
            .min(w / 2)
            .min(h / 2);
        if r == 0 {
            return Ok(vec![physical]);
        }
        let mut region = Vec::with_capacity((r as usize) * 2 + 1);
        let rf = r as f32;
        for row in 0..r {
            let dy = rf - (row as f32 + 0.5);
            let cut = (rf - (rf * rf - dy * dy).max(0.0).sqrt()).round() as u32;
            let span = w.saturating_sub(2 * cut);
            if span > 0 {
                region.push(
                    PixelRect::new(
                        physical.x() + i64::from(cut),
                        physical.y() + i64::from(row),
                        span,
                        1,
                    )
                    .map_err(ToolkitError::from)?,
                );
            }
        }
        let middle = h.saturating_sub(2 * r);
        if middle > 0 {
            region.push(
                PixelRect::new(physical.x(), physical.y() + i64::from(r), w, middle)
                    .map_err(ToolkitError::from)?,
            );
        }
        for idx in (0..r).rev() {
            let dy = rf - (idx as f32 + 0.5);
            let cut = (rf - (rf * rf - dy * dy).max(0.0).sqrt()).round() as u32;
            let span = w.saturating_sub(2 * cut);
            if span > 0 {
                let y = physical.y() + i64::from(h - 1 - idx);
                region.push(
                    PixelRect::new(physical.x() + i64::from(cut), y, span, 1)
                        .map_err(ToolkitError::from)?,
                );
            }
        }
        Ok(region)
    }
}

impl Default for CornerEffect {
    fn default() -> Self {
        Self {
            enabled: true,
            custom_radius_px: None,
        }
    }
}

// ============================================================================
// FX19 — Border Highlights (`BorderHighlightEffect`)
// ============================================================================

/// Optional decorative rim highlights strictly separated from functional keyboard focus rings (`FX19`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BorderHighlightEffect {
    pub enabled: bool,
    pub thickness_px: f32,
    pub brightness: f32,
}

/// Functional keyboard focus ring parameters guaranteed to remain visible when decorative
/// rim highlights (or all visual effects) are disabled (`FX19`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FunctionalFocusOutline {
    pub color: ThemeColor,
    pub width_px: f64,
    pub offset_px: f64,
}

impl BorderHighlightEffect {
    pub fn new(enabled: bool, thickness_px: f32, brightness: f32) -> Self {
        Self {
            enabled,
            thickness_px,
            brightness,
        }
        .sanitized()
    }

    pub fn sanitized(self) -> Self {
        Self {
            enabled: self.enabled,
            thickness_px: clamp_f32(self.thickness_px, 1.0, 0.0, MAX_RIM_THICKNESS_PX),
            brightness: clamp_f32(self.brightness, 0.73, 0.0, 1.0),
        }
    }

    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self.sanitized()
    }

    pub fn with_thickness_px(mut self, thickness_px: f32) -> Self {
        self.thickness_px = thickness_px;
        self.sanitized()
    }

    pub fn with_brightness(mut self, brightness: f32) -> Self {
        self.brightness = brightness;
        self.sanitized()
    }

    pub fn effective_rim_thickness(self) -> f32 {
        if self.enabled {
            self.sanitized().thickness_px
        } else {
            0.0
        }
    }

    pub fn effective_device_rim_thickness(self, scale: ScaleFactor) -> f32 {
        self.effective_rim_thickness() * scale_f32(scale)
    }

    pub fn effective_brightness(self) -> f32 {
        if self.enabled {
            self.sanitized().brightness
        } else {
            0.0
        }
    }

    pub fn needs_rim_pass(self) -> bool {
        let s = self.sanitized();
        self.enabled && s.thickness_px > 0.0 && s.brightness > 0.0
    }

    /// Decorative rim highlights never suppress functional keyboard focus outlines (`FX19`).
    pub const fn preserve_focus_outline(self) -> bool {
        true
    }

    /// Resolve decorative rim color (`None` when decorative border highlights are Off).
    pub fn resolve_rim_color(self, surface_color: ThemeColor) -> Option<ThemeColor> {
        if !self.needs_rim_pass() {
            None
        } else {
            Some(
                surface_color
                    .mix(ThemeColor::WHITE, f64::from(self.effective_brightness()))
                    .with_alpha(surface_color.0.alpha),
            )
        }
    }

    /// Resolve functional keyboard focus outline from `Theme`, always preserved when `focused`.
    pub fn resolve_focus_outline(
        self,
        theme: &Theme,
        focused: bool,
    ) -> Option<FunctionalFocusOutline> {
        if !focused || !self.preserve_focus_outline() {
            return None;
        }
        let metrics = theme.metrics.sanitized();
        Some(FunctionalFocusOutline {
            color: theme.palette.borders.focus_ring,
            width_px: metrics.focus_ring_width,
            offset_px: metrics.focus_ring_offset,
        })
    }
}

impl Default for BorderHighlightEffect {
    fn default() -> Self {
        Self {
            enabled: true,
            thickness_px: 1.0,
            brightness: 0.73,
        }
    }
}

// ============================================================================
// FX20 — Glow (`GlowEffect`)
// ============================================================================

/// Accent/indicator glow effect independent of reflection gloss and selection color (`FX20`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlowEffect {
    pub enabled: bool,
    pub intensity: f32,
    pub spread_px: f32,
}

impl GlowEffect {
    pub fn new(enabled: bool, intensity: f32, spread_px: f32) -> Self {
        Self {
            enabled,
            intensity,
            spread_px,
        }
        .sanitized()
    }

    pub fn sanitized(self) -> Self {
        Self {
            enabled: self.enabled,
            intensity: clamp_f32(self.intensity, 1.0, 0.0, 1.0),
            spread_px: clamp_f32(self.spread_px, 24.0, 0.0, MAX_GLOW_SPREAD_PX),
        }
    }

    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self.sanitized()
    }

    pub fn with_intensity(mut self, intensity: f32) -> Self {
        self.intensity = intensity;
        self.sanitized()
    }

    pub fn with_spread_px(mut self, spread_px: f32) -> Self {
        self.spread_px = spread_px;
        self.sanitized()
    }

    pub fn effective_intensity(self) -> f32 {
        if self.enabled {
            self.sanitized().intensity
        } else {
            0.0
        }
    }

    pub fn effective_spread_px(self) -> f32 {
        if self.enabled {
            self.sanitized().spread_px
        } else {
            0.0
        }
    }

    pub fn effective_device_spread_px(self, scale: ScaleFactor) -> f32 {
        self.effective_spread_px() * scale_f32(scale)
    }

    pub fn needs_glow_pass(self) -> bool {
        let s = self.sanitized();
        self.enabled && s.intensity > 0.0 && s.spread_px > 0.0
    }

    /// Apply glow halo/pool contribution (`falloff` in `[0.0, 1.0]`) without altering selection
    /// base color when Off.
    pub fn apply_glow(
        self,
        base_color: ThemeColor,
        glow_color: ThemeColor,
        falloff: f32,
    ) -> ThemeColor {
        if !self.needs_glow_pass() {
            return base_color;
        }
        let weight = (clamp_f32(falloff, 0.0, 0.0, 1.0) * self.effective_intensity()).clamp(0.0, 1.0);
        base_color
            .mix(glow_color, f64::from(weight))
            .with_alpha(base_color.0.alpha)
    }
}

impl Default for GlowEffect {
    fn default() -> Self {
        Self {
            enabled: true,
            intensity: 1.0,
            spread_px: 24.0,
        }
    }
}

// ============================================================================
// FX21 — Hover Treatment (`HoverEffect`)
// ============================================================================

/// Instantaneous pointer/keyboard interaction flags for a control (`FX21`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub struct ControlInteractionState {
    pub hovered: bool,
    pub focused: bool,
    pub active: bool,
    pub disabled: bool,
}

/// Resolved visual colors and focus outline flag for an interactive control (`FX21`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResolvedControlState {
    pub fill: ThemeColor,
    pub border: ThemeColor,
    pub foreground: ThemeColor,
    pub show_focus_ring: bool,
    pub focus_ring_color: ThemeColor,
    pub hover_applied: bool,
}

/// Hover shading control strictly separated from animation timing (`FX21`).
///
/// State transitions resolve instantaneously without animation timers; disabling hover shading
/// leaves keyboard focus outlines and pressed/active states intact, while disabled controls
/// never highlight even if pointer-hovered.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HoverEffect {
    pub enabled: bool,
    pub strength: f32,
    pub use_accent_tint: bool,
}

impl HoverEffect {
    pub fn new(enabled: bool, strength: f32, use_accent_tint: bool) -> Self {
        Self {
            enabled,
            strength,
            use_accent_tint,
        }
        .sanitized()
    }

    pub fn sanitized(self) -> Self {
        Self {
            enabled: self.enabled,
            strength: clamp_f32(self.strength, 1.0, 0.0, 1.0),
            use_accent_tint: self.use_accent_tint,
        }
    }

    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self.sanitized()
    }

    pub fn with_strength(mut self, strength: f32) -> Self {
        self.strength = strength;
        self.sanitized()
    }

    pub fn with_use_accent_tint(mut self, use_accent_tint: bool) -> Self {
        self.use_accent_tint = use_accent_tint;
        self.sanitized()
    }

    pub fn effective_strength(self) -> f32 {
        if self.enabled {
            self.sanitized().strength
        } else {
            0.0
        }
    }

    pub fn needs_hover_pass(self) -> bool {
        self.enabled && self.sanitized().strength > 0.0
    }

    pub fn resolve_hover_fill(self, theme: &Theme, normal_fill: ThemeColor) -> ThemeColor {
        if !self.needs_hover_pass() {
            return normal_fill;
        }
        let target = if self.use_accent_tint {
            theme.resolved_accent.soft_hover
        } else {
            let pole = if theme.variant.is_dark() {
                ThemeColor::WHITE
            } else {
                ThemeColor::BLACK
            };
            normal_fill.mix(pole, 0.08)
        };
        normal_fill.mix(target, f64::from(self.effective_strength()))
    }

    /// Resolve control colors synchronously (zero animation dependency).
    pub fn resolve_control_state(
        self,
        theme: &Theme,
        state: ControlInteractionState,
    ) -> ResolvedControlState {
        let focus_ring_color = theme.palette.borders.focus_ring;
        if state.disabled {
            return ResolvedControlState {
                fill: theme.palette.surfaces.window,
                border: theme.palette.borders.subtle,
                foreground: theme.palette.text.disabled,
                show_focus_ring: false,
                focus_ring_color,
                hover_applied: false,
            };
        }
        if state.active {
            return ResolvedControlState {
                fill: theme.resolved_accent.soft,
                border: if state.focused {
                    focus_ring_color
                } else {
                    theme.resolved_accent.active
                },
                foreground: theme.resolved_accent.on_soft,
                show_focus_ring: state.focused,
                focus_ring_color,
                hover_applied: false,
            };
        }
        let mut fill = theme.palette.surfaces.elevated;
        let mut border = theme.palette.borders.default;
        let foreground = theme.palette.text.primary;
        let mut hover_applied = false;
        if state.hovered && self.needs_hover_pass() {
            fill = self.resolve_hover_fill(theme, fill);
            let hover_border = if self.use_accent_tint {
                theme.resolved_accent.hover
            } else {
                theme.palette.borders.strong
            };
            border = border.mix(hover_border, f64::from(self.effective_strength()));
            hover_applied = true;
        }
        if state.focused {
            border = focus_ring_color;
        }
        ResolvedControlState {
            fill,
            border,
            foreground,
            show_focus_ring: state.focused,
            focus_ring_color,
            hover_applied,
        }
    }
}

impl Default for HoverEffect {
    fn default() -> Self {
        Self {
            enabled: true,
            strength: 1.0,
            use_accent_tint: true,
        }
    }
}

// ============================================================================
// FX22 — Inactive Windows (`InactiveWindowEffect`)
// ============================================================================

/// Presentation backend capabilities for non-destructive inactive-window treatment (`FX22`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub struct BackendColorCapability {
    pub supports_dimming: bool,
    pub supports_saturation: bool,
}

impl BackendColorCapability {
    pub const NONE: Self = Self {
        supports_dimming: false,
        supports_saturation: false,
    };
    pub const DIMMING_ONLY: Self = Self {
        supports_dimming: true,
        supports_saturation: false,
    };
    pub const FULL_SHADER: Self = Self {
        supports_dimming: true,
        supports_saturation: true,
    };

    pub const fn for_gpu_backend(backend: GpuBackendKind, composited: bool) -> Self {
        match backend {
            GpuBackendKind::Vulkan | GpuBackendKind::OpenGl => Self::FULL_SHADER,
            GpuBackendKind::Cpu => Self {
                supports_dimming: composited,
                supports_saturation: false,
            },
        }
    }
}

/// Non-destructive presentation multipliers for a window (`FX22`).
///
/// Foreground windows always resolve to `opacity = 1.0`, `dim_factor = 0.0`, `saturation = 1.0`.
/// Application pixel buffers and ICC profiles are never mutated; unsupported saturation or
/// dimming adjustments report honestly via `saturation_unsupported` / `dimming_unsupported`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedWindowTreatment {
    pub opacity: f32,
    pub dim_factor: f32,
    pub saturation: f32,
    pub dimming_applied: bool,
    pub saturation_applied: bool,
    pub dimming_unsupported: bool,
    pub saturation_unsupported: bool,
    pub preserves_client_buffer_and_icc: bool,
}

/// Inactive-window dimming and desaturation control (`FX22`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InactiveWindowEffect {
    pub enabled: bool,
    pub dim_strength: f32,
    pub saturation: f32,
}

impl InactiveWindowEffect {
    pub fn new(enabled: bool, dim_strength: f32, saturation: f32) -> Self {
        Self {
            enabled,
            dim_strength,
            saturation,
        }
        .sanitized()
    }

    pub fn sanitized(self) -> Self {
        Self {
            enabled: self.enabled,
            dim_strength: clamp_f32(self.dim_strength, 0.12, 0.0, 1.0),
            saturation: clamp_f32(self.saturation, 0.88, 0.0, 1.0),
        }
    }

    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self.sanitized()
    }

    pub fn with_dim_strength(mut self, dim_strength: f32) -> Self {
        self.dim_strength = dim_strength;
        self.sanitized()
    }

    pub fn with_inactive_opacity(mut self, inactive_opacity: f32) -> Self {
        let clamped = clamp_f32(inactive_opacity, 0.88, 0.0, 1.0);
        self.dim_strength = 1.0 - clamped;
        self.sanitized()
    }

    pub fn with_saturation(mut self, saturation: f32) -> Self {
        self.saturation = saturation;
        self.sanitized()
    }

    /// Saved inactive window opacity (`1.0 - saved_dim_strength`), preserved while Off.
    pub fn saved_inactive_opacity(self) -> f32 {
        1.0 - self.sanitized().dim_strength
    }

    pub fn effective_dim_strength(self) -> f32 {
        if self.enabled {
            self.sanitized().dim_strength
        } else {
            0.0
        }
    }

    pub fn effective_inactive_opacity(self) -> f32 {
        1.0 - self.effective_dim_strength()
    }

    pub fn effective_saturation(self) -> f32 {
        if self.enabled {
            self.sanitized().saturation
        } else {
            1.0
        }
    }

    pub fn needs_inactive_pass(self) -> bool {
        let s = self.sanitized();
        self.enabled && (s.dim_strength > 0.0 || s.saturation < 1.0)
    }

    /// Resolve non-destructive presentation multipliers for a foreground or background window.
    pub fn resolve_window(
        self,
        is_foreground: bool,
        capability: BackendColorCapability,
    ) -> ResolvedWindowTreatment {
        if is_foreground || !self.enabled {
            return ResolvedWindowTreatment {
                opacity: 1.0,
                dim_factor: 0.0,
                saturation: 1.0,
                dimming_applied: false,
                saturation_applied: false,
                dimming_unsupported: false,
                saturation_unsupported: false,
                preserves_client_buffer_and_icc: true,
            };
        }
        let s = self.sanitized();
        let wants_dim = s.dim_strength > 0.0;
        let wants_desat = s.saturation < 1.0;
        let (dim_factor, opacity, dimming_applied, dimming_unsupported) = if !wants_dim {
            (0.0, 1.0, false, false)
        } else if capability.supports_dimming {
            (s.dim_strength, 1.0 - s.dim_strength, true, false)
        } else {
            (0.0, 1.0, false, true)
        };
        let (saturation, saturation_applied, saturation_unsupported) = if !wants_desat {
            (1.0, false, false)
        } else if capability.supports_saturation {
            (s.saturation, true, false)
        } else {
            (1.0, false, true)
        };
        ResolvedWindowTreatment {
            opacity,
            dim_factor,
            saturation,
            dimming_applied,
            saturation_applied,
            dimming_unsupported,
            saturation_unsupported,
            preserves_client_buffer_and_icc: true,
        }
    }
}

impl Default for InactiveWindowEffect {
    fn default() -> Self {
        Self {
            enabled: true,
            dim_strength: 0.12,
            saturation: 0.88,
        }
    }
}

// ============================================================================
// Master `EffectSettings`, Presets, and `EffectCacheKey`
// ============================================================================

/// Renderer execution mode encoded into [`EffectCacheKey`] so surface caches invalidate across
/// CPU/GPU renderer transitions (`M3`/`M5`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum EffectRendererMode {
    #[default]
    Cpu,
    OpenGl,
    Vulkan,
}

impl EffectRendererMode {
    pub fn from_preference(pref: GpuPreference) -> Self {
        match pref {
            GpuPreference::Auto | GpuPreference::Vulkan => Self::Vulkan,
            GpuPreference::OpenGl => Self::OpenGl,
            GpuPreference::Cpu => Self::Cpu,
        }
    }

    pub fn current() -> Self {
        Self::from_preference(gpu_preference())
    }
}

impl From<GpuBackendKind> for EffectRendererMode {
    fn from(kind: GpuBackendKind) -> Self {
        match kind {
            GpuBackendKind::Vulkan => Self::Vulkan,
            GpuBackendKind::OpenGl => Self::OpenGl,
            GpuBackendKind::Cpu => Self::Cpu,
        }
    }
}

/// Compact, allocation-free cache key encoding quantized effective visual-effect parameters,
/// exact rational [`ScaleFactor`], and [`EffectRendererMode`].
///
/// Any effect that is disabled (either individually, via zero strength/radius, or via master
/// `EffectSettings::enabled == false`) collapses to canonical zeroed fields so all equivalent
/// Off states share a single cache entry.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct EffectCacheKey {
    scale_num: u32,
    scale_den: u32,
    renderer: EffectRendererMode,
    active_mask: u16,
    opacity_q: u16,
    blur_radius_q: u16,
    blur_passes: u8,
    blur_source: u8,
    frost_tint_q: u16,
    frost_intensity_q: u16,
    reflection_brightness_q: u16,
    reflection_strength_q: u16,
    shadow_radius_q: u16,
    shadow_ox_q: i16,
    shadow_oy_q: i16,
    shadow_strength_q: u16,
    gradient_strength_q: u16,
    gradient_dir_q: u16,
    corner_custom_q: u16,
    rim_thickness_q: u16,
    rim_brightness_q: u16,
    glow_intensity_q: u16,
    glow_spread_q: u16,
    hover_strength_q: u16,
    hover_accent: bool,
    inactive_dim_q: u16,
    inactive_sat_q: u16,
}

impl EffectCacheKey {
    pub fn new(
        settings: &EffectSettings,
        scale: ScaleFactor,
        renderer: EffectRendererMode,
    ) -> Self {
        let mut active_mask: u16 = 0;

        let tr = settings.effective_transparency();
        let opacity_q = if tr.should_sample_backdrop() {
            let q = quantize_unit_u16(tr.effective_opacity());
            if q < 1000 {
                active_mask |= 1 << 0;
                q
            } else {
                1000
            }
        } else {
            1000
        };

        let bl = settings.effective_blur();
        let (blur_radius_q, blur_passes, blur_source) = if bl.needs_blur_pass() {
            let rq = quantize_px_u16(bl.effective_radius_px(), MAX_BLUR_RADIUS_PX);
            if rq > 0 {
                active_mask |= 1 << 1;
                (rq, bl.effective_passes(), bl.source.code())
            } else {
                (0, 0, 0)
            }
        } else {
            (0, 0, 0)
        };

        let fr = settings.effective_frost();
        let (frost_tint_q, frost_intensity_q) = if fr.needs_frost_pass() {
            let tq = quantize_unit_u16(fr.effective_tint_strength());
            let iq = quantize_unit_u16(fr.effective_intensity());
            if tq > 0 || iq > 0 {
                active_mask |= 1 << 2;
                (tq, iq)
            } else {
                (0, 0)
            }
        } else {
            (0, 0)
        };

        let rf = settings.effective_reflections();
        let (reflection_brightness_q, reflection_strength_q) = if rf.needs_reflection_pass() {
            let bq = quantize_unit_u16(rf.effective_brightness());
            let sq = quantize_unit_u16(rf.effective_strength());
            if bq > 0 && sq > 0 {
                active_mask |= 1 << 3;
                (bq, sq)
            } else {
                (0, 0)
            }
        } else {
            (0, 0)
        };

        let sh = settings.effective_shadows();
        let (shadow_radius_q, shadow_ox_q, shadow_oy_q, shadow_strength_q) =
            if sh.needs_shadow_pass() {
                let rq = quantize_px_u16(sh.effective_radius_px(), MAX_SHADOW_RADIUS_PX);
                let (ox, oy) = sh.effective_offset();
                let oxq = quantize_signed_px_i16(ox, MAX_SHADOW_OFFSET_PX);
                let oyq = quantize_signed_px_i16(oy, MAX_SHADOW_OFFSET_PX);
                let sq = quantize_unit_u16(sh.effective_strength());
                if sq > 0 && (rq > 0 || oxq != 0 || oyq != 0) {
                    active_mask |= 1 << 4;
                    (rq, oxq, oyq, sq)
                } else {
                    (0, 0, 0, 0)
                }
            } else {
                (0, 0, 0, 0)
            };

        let gr = settings.effective_gradients();
        let (gradient_strength_q, gradient_dir_q) = if gr.needs_gradient_pass() {
            let sq = quantize_unit_u16(gr.effective_strength());
            if sq > 0 {
                active_mask |= 1 << 5;
                let dq = (gr.effective_direction_deg() * 10.0).round() as u16 % 3600;
                (sq, dq)
            } else {
                (0, 0)
            }
        } else {
            (0, 0)
        };

        let co = settings.effective_corners();
        let corner_custom_q = if co.enabled {
            match co.custom_radius_px {
                None => {
                    active_mask |= 1 << 6;
                    u16::MAX
                }
                Some(r) => {
                    let rq = quantize_px_u16(r, MAX_CORNER_RADIUS_OVERRIDE_PX);
                    if rq > 0 {
                        active_mask |= 1 << 6;
                        rq
                    } else {
                        0
                    }
                }
            }
        } else {
            0
        };

        let bh = settings.effective_border_highlights();
        let (rim_thickness_q, rim_brightness_q) = if bh.needs_rim_pass() {
            let tq = quantize_px_u16(bh.effective_rim_thickness(), MAX_RIM_THICKNESS_PX);
            let bq = quantize_unit_u16(bh.effective_brightness());
            if tq > 0 && bq > 0 {
                active_mask |= 1 << 7;
                (tq, bq)
            } else {
                (0, 0)
            }
        } else {
            (0, 0)
        };

        let gl = settings.effective_glow();
        let (glow_intensity_q, glow_spread_q) = if gl.needs_glow_pass() {
            let iq = quantize_unit_u16(gl.effective_intensity());
            let sq = quantize_px_u16(gl.effective_spread_px(), MAX_GLOW_SPREAD_PX);
            if iq > 0 && sq > 0 {
                active_mask |= 1 << 8;
                (iq, sq)
            } else {
                (0, 0)
            }
        } else {
            (0, 0)
        };

        let hv = settings.effective_hover();
        let (hover_strength_q, hover_accent) = if hv.needs_hover_pass() {
            let sq = quantize_unit_u16(hv.effective_strength());
            if sq > 0 {
                active_mask |= 1 << 9;
                (sq, hv.use_accent_tint)
            } else {
                (0, false)
            }
        } else {
            (0, false)
        };

        let iw = settings.effective_inactive_windows();
        let (inactive_dim_q, inactive_sat_q) = if iw.needs_inactive_pass() {
            let dq = quantize_unit_u16(iw.effective_dim_strength());
            let sq = quantize_unit_u16(iw.effective_saturation());
            if dq > 0 || sq < 1000 {
                active_mask |= 1 << 10;
                (dq, sq)
            } else {
                (0, 1000)
            }
        } else {
            (0, 1000)
        };

        Self {
            scale_num: scale.numerator(),
            scale_den: scale.denominator(),
            renderer,
            active_mask,
            opacity_q,
            blur_radius_q,
            blur_passes,
            blur_source,
            frost_tint_q,
            frost_intensity_q,
            reflection_brightness_q,
            reflection_strength_q,
            shadow_radius_q,
            shadow_ox_q,
            shadow_oy_q,
            shadow_strength_q,
            gradient_strength_q,
            gradient_dir_q,
            corner_custom_q,
            rim_thickness_q,
            rim_brightness_q,
            glow_intensity_q,
            glow_spread_q,
            hover_strength_q,
            hover_accent,
            inactive_dim_q,
            inactive_sat_q,
        }
    }

    /// Bitmask of active effect passes (`0` when all effects are effectively Off).
    pub const fn active_mask(self) -> u16 {
        self.active_mask
    }

    pub const fn is_all_off(self) -> bool {
        self.active_mask == 0
    }

    pub const fn renderer_mode(self) -> EffectRendererMode {
        self.renderer
    }
}

/// First-class toolkit surface-effects configuration (`FX12`–`FX22`) with master `enabled` override.
///
/// Setting `enabled = false` forces all 11 effective resolvers to their zero-cost Off path without
/// mutating any individual toggle or configured parameter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectSettings {
    pub enabled: bool,
    pub transparency: TransparencyEffect,
    pub blur: BlurEffect,
    pub frost: FrostEffect,
    pub reflections: ReflectionEffect,
    pub shadows: ShadowEffect,
    pub gradients: GradientEffect,
    pub corners: CornerEffect,
    pub border_highlights: BorderHighlightEffect,
    pub glow: GlowEffect,
    pub hover: HoverEffect,
    pub inactive_windows: InactiveWindowEffect,
}

impl EffectSettings {
    /// Full visual polish preset with all 11 surface effects enabled.
    pub fn full() -> Self {
        Self {
            enabled: true,
            transparency: TransparencyEffect::default(),
            blur: BlurEffect::default(),
            frost: FrostEffect::default(),
            reflections: ReflectionEffect::default(),
            shadows: ShadowEffect::default(),
            gradients: GradientEffect::default(),
            corners: CornerEffect::default(),
            border_highlights: BorderHighlightEffect::default(),
            glow: GlowEffect::default(),
            hover: HoverEffect::default(),
            inactive_windows: InactiveWindowEffect::default(),
        }
        .sanitized()
    }

    /// Balanced desktop preset trading multi-pass blur/glow cost for responsive mid-tier defaults.
    pub fn balanced() -> Self {
        Self {
            enabled: true,
            transparency: TransparencyEffect::new(true, 0.86),
            blur: BlurEffect::new(
                true,
                16.0,
                BlurQuality::Medium,
                BlurBackdropSource::SampledWallpaper,
            ),
            frost: FrostEffect::new(true, 0.50, 0.20),
            reflections: ReflectionEffect::new(true, 0.70, 0.65),
            shadows: ShadowEffect::new(true, 12.0, 0.0, 2.0, 0.40),
            gradients: GradientEffect::new(true, 1.0, 180.0),
            corners: CornerEffect::new(true, None),
            border_highlights: BorderHighlightEffect::new(true, 1.0, 0.60),
            glow: GlowEffect::new(true, 0.65, 16.0),
            hover: HoverEffect::new(true, 1.0, true),
            inactive_windows: InactiveWindowEffect::new(true, 0.08, 1.0),
        }
    }

    /// Minimal preset keeping only zero-shader rounded geometry and instant hover feedback active,
    /// while retaining sensible non-zero parameters on disabled backdrop/lighting toggles.
    pub fn minimal() -> Self {
        let mut s = Self::balanced();
        s.transparency.enabled = false;
        s.blur.enabled = false;
        s.frost.enabled = false;
        s.reflections.enabled = false;
        s.shadows.enabled = false;
        s.gradients.enabled = false;
        s.border_highlights.enabled = false;
        s.glow.enabled = false;
        s.inactive_windows.enabled = false;
        s
    }

    /// Master-Off preset: `enabled == false` short-circuits all 11 effects to zero cost while
    /// retaining full default parameters underneath for instant `with_enabled(true)` restore.
    pub fn off() -> Self {
        Self::full().with_enabled(false)
    }

    /// Sanitize all numeric fields across all 11 effect structs without losing saved state.
    pub fn sanitized(self) -> Self {
        Self {
            enabled: self.enabled,
            transparency: self.transparency.sanitized(),
            blur: self.blur.sanitized(),
            frost: self.frost.sanitized(),
            reflections: self.reflections.sanitized(),
            shadows: self.shadows.sanitized(),
            gradients: self.gradients.sanitized(),
            corners: self.corners.sanitized(),
            border_highlights: self.border_highlights.sanitized(),
            glow: self.glow.sanitized(),
            hover: self.hover.sanitized(),
            inactive_windows: self.inactive_windows.sanitized(),
        }
    }

    /// Toggle master `enabled` while preserving every individual toggle and parameter.
    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self.sanitized()
    }

    pub fn with_transparency(mut self, transparency: TransparencyEffect) -> Self {
        self.transparency = transparency.sanitized();
        self
    }

    pub fn with_blur(mut self, blur: BlurEffect) -> Self {
        self.blur = blur.sanitized();
        self
    }

    pub fn with_frost(mut self, frost: FrostEffect) -> Self {
        self.frost = frost.sanitized();
        self
    }

    pub fn with_reflections(mut self, reflections: ReflectionEffect) -> Self {
        self.reflections = reflections.sanitized();
        self
    }

    pub fn with_shadows(mut self, shadows: ShadowEffect) -> Self {
        self.shadows = shadows.sanitized();
        self
    }

    pub fn with_gradients(mut self, gradients: GradientEffect) -> Self {
        self.gradients = gradients.sanitized();
        self
    }

    pub fn with_corners(mut self, corners: CornerEffect) -> Self {
        self.corners = corners.sanitized();
        self
    }

    pub fn with_border_highlights(mut self, border_highlights: BorderHighlightEffect) -> Self {
        self.border_highlights = border_highlights.sanitized();
        self
    }

    pub fn with_glow(mut self, glow: GlowEffect) -> Self {
        self.glow = glow.sanitized();
        self
    }

    pub fn with_hover(mut self, hover: HoverEffect) -> Self {
        self.hover = hover.sanitized();
        self
    }

    pub fn with_inactive_windows(mut self, inactive_windows: InactiveWindowEffect) -> Self {
        self.inactive_windows = inactive_windows.sanitized();
        self
    }

    pub fn effective_transparency(&self) -> TransparencyEffect {
        let mut e = self.transparency.sanitized();
        e.enabled &= self.enabled;
        e
    }

    pub fn effective_blur(&self) -> BlurEffect {
        let mut e = self.blur.sanitized();
        e.enabled &= self.enabled;
        e
    }

    pub fn effective_frost(&self) -> FrostEffect {
        let mut e = self.frost.sanitized();
        e.enabled &= self.enabled;
        e
    }

    pub fn effective_reflections(&self) -> ReflectionEffect {
        let mut e = self.reflections.sanitized();
        e.enabled &= self.enabled;
        e
    }

    pub fn effective_shadows(&self) -> ShadowEffect {
        let mut e = self.shadows.sanitized();
        e.enabled &= self.enabled;
        e
    }

    pub fn effective_gradients(&self) -> GradientEffect {
        let mut e = self.gradients.sanitized();
        e.enabled &= self.enabled;
        e
    }

    pub fn effective_corners(&self) -> CornerEffect {
        let mut e = self.corners.sanitized();
        e.enabled &= self.enabled;
        e
    }

    pub fn effective_border_highlights(&self) -> BorderHighlightEffect {
        let mut e = self.border_highlights.sanitized();
        e.enabled &= self.enabled;
        e
    }

    pub fn effective_glow(&self) -> GlowEffect {
        let mut e = self.glow.sanitized();
        e.enabled &= self.enabled;
        e
    }

    pub fn effective_hover(&self) -> HoverEffect {
        let mut e = self.hover.sanitized();
        e.enabled &= self.enabled;
        e
    }

    pub fn effective_inactive_windows(&self) -> InactiveWindowEffect {
        let mut e = self.inactive_windows.sanitized();
        e.enabled &= self.enabled;
        e
    }

    /// Pipeline-level backdrop check: skips backdrop readback whenever transparency resolves opaque.
    pub fn should_sample_backdrop(&self) -> bool {
        self.effective_transparency().should_sample_backdrop()
    }

    /// Pipeline-level blur check: skips blur passes whenever either transparency is opaque or blur is Off.
    pub fn should_blur_backdrop(&self) -> bool {
        self.should_sample_backdrop() && self.effective_blur().needs_blur_pass()
    }

    /// Build the canonical [`EffectCacheKey`] for `scale` and `renderer`.
    pub fn cache_key(&self, scale: ScaleFactor, renderer: EffectRendererMode) -> EffectCacheKey {
        EffectCacheKey::new(self, scale, renderer)
    }

    /// Build the canonical [`EffectCacheKey`] using the active process [`EffectRendererMode`].
    pub fn cache_key_for_scale(&self, scale: ScaleFactor) -> EffectCacheKey {
        EffectCacheKey::new(self, scale, EffectRendererMode::current())
    }

    pub fn has_any_active_effect(&self) -> bool {
        !self
            .cache_key(ScaleFactor::default(), EffectRendererMode::Cpu)
            .is_all_off()
    }

    /// Generate CSS `@define-color` effect tokens and widget-level override rules layered above
    /// `Theme::to_css()` (`FX16`–`FX21`).
    pub fn to_css_overrides(&self, theme: &Theme) -> String {
        let tr = self.effective_transparency();
        let fr = self.effective_frost();
        let sh = self.effective_shadows();
        let gr = self.effective_gradients();
        let co = self.effective_corners();
        let bh = self.effective_border_highlights();
        let hv = self.effective_hover();

        let panel_fill = tr.resolve_surface_color(
            fr.resolve_surface_fill(theme.palette.surfaces.panel, ThemeColor::WHITE),
        );
        let popup_fill = tr.resolve_surface_color(
            fr.resolve_surface_fill(theme.palette.surfaces.popup, ThemeColor::WHITE),
        );
        let text_primary = tr.resolve_text_color(theme.palette.text.primary);
        let hover_fill = hv.resolve_hover_fill(theme, theme.palette.surfaces.elevated);
        let rim_color = bh
            .resolve_rim_color(theme.palette.surfaces.card)
            .unwrap_or(ThemeColor::TRANSPARENT);
        let focus_ring = theme.palette.borders.focus_ring;

        let mut css = String::with_capacity(2048);
        let _ = writeln!(css, "@define-color effect_surface_panel {};", panel_fill.to_css());
        let _ = writeln!(css, "@define-color effect_surface_popup {};", popup_fill.to_css());
        let _ = writeln!(css, "@define-color effect_text_primary {};", text_primary.to_css());
        let _ = writeln!(css, "@define-color effect_hover_fill {};", hover_fill.to_css());
        let _ = writeln!(css, "@define-color effect_rim_highlight {};", rim_color.to_css());
        let _ = writeln!(css, "@define-color effect_focus_ring {};", focus_ring.to_css());

        if !co.enabled {
            let _ = writeln!(
                css,
                ".card, .hextk-card, list, listbox, dialog.message, messagedialog, button, combobox button, entry, spinbutton, textview, text, menu, popover, tooltip, menuitem, calendar, .calendar, scale trough, progressbar trough, scale highlight, progressbar progress, scale slider, switch, switch slider, check, scrollbar slider, button.titlebutton {{ border-radius: 0px; }}"
            );
        } else if let Some(custom) = co.custom_radius_px {
            let r = custom.round().max(0.0) as i32;
            let card_r = if r == 0 { 0 } else { ((custom * 1.25).round() as i32).min(28) };
            let dialog_r = if r == 0 { 0 } else { ((custom * 1.75).round() as i32).min(32) };
            let item_r = (r - 2).max(0);
            let check_r = (r / 2).clamp(0, 6);
            let pill_r = if r == 0 { 0 } else { 999 };
            let _ = writeln!(
                css,
                ".card, .hextk-card, list, listbox, menu, popover, tooltip, calendar, .calendar {{ border-radius: {card_r}px; }}"
            );
            let _ = writeln!(css, "dialog.message, messagedialog {{ border-radius: {dialog_r}px; }}");
            let _ = writeln!(
                css,
                "button, combobox button, entry, spinbutton, textview, text {{ border-radius: {r}px; }}"
            );
            let _ = writeln!(css, "menuitem {{ border-radius: {item_r}px; }}");
            let _ = writeln!(css, "check, scrollbar slider {{ border-radius: {check_r}px; }}");
            let _ = writeln!(
                css,
                "scale trough, progressbar trough, scale highlight, progressbar progress, scale slider, switch, switch slider, button.titlebutton {{ border-radius: {pill_r}px; }}"
            );
        }

        if !sh.needs_shadow_pass() {
            let _ = writeln!(
                css,
                "window, dialog, messagedialog, menu, popover, tooltip, .card, .hextk-card, button {{ box-shadow: none; }}"
            );
        }

        if !gr.needs_gradient_pass() {
            let _ = writeln!(
                css,
                ".hextk-gradient, progressbar progress, scale highlight, headerbar, .titlebar, button {{ background-image: none; }}"
            );
        }

        if !hv.needs_hover_pass() {
            let m = theme.metrics.sanitized();
            let fw = m.focus_ring_width.round() as i32;
            let fo = m.focus_ring_offset.round() as i32;
            let _ = write!(
                css,
                r#".card row:hover, row:hover {{ background-color: transparent; }}
.card row:selected:hover, row:selected:hover {{ background-color: @accent_soft; color: @on_accent_soft; }}
button:hover, combobox button:hover {{ background-color: @surface_elevated; border-color: @border_default; }}
button:active:hover, button:checked:hover {{ background-color: @accent_soft; border-color: @accent_active; color: @on_accent_soft; }}
button:disabled, button:disabled:hover, button:disabled label {{ background-color: @surface_window; border-color: @border_subtle; color: @text_disabled; }}
button.flat:hover {{ background-color: transparent; border-color: transparent; }}
button.suggested-action:hover {{ background-color: @accent; border-color: @accent_active; }}
button.suggested-action:active:hover {{ background-color: @accent_active; border-color: @accent_active; }}
button.suggested-action:disabled, button.suggested-action:disabled:hover {{ background-color: @surface_window; border-color: @border_subtle; color: @text_disabled; }}
notebook tab:hover {{ background-color: transparent; }}
notebook tab:checked:hover {{ background-color: @surface_card; border-bottom-color: @accent; }}
button.titlebutton:hover {{ background-color: transparent; border-color: transparent; }}
button:focus, button:focus:hover, button.suggested-action:focus, button.warning-action:focus, button.destructive-action:focus, entry:focus, spinbutton:focus, textview:focus, combobox button:focus {{ border-color: @focus_ring; outline-color: @focus_ring; outline-style: solid; outline-width: {fw}px; outline-offset: {fo}px; }}
"#
            );
        }

        css
    }

    pub fn to_stylesheet(&self, theme: &Theme, priority: u32) -> ToolkitResult<CssStylesheet> {
        CssStylesheet::parse(&self.to_css_overrides(theme), priority).map_err(ToolkitError::from)
    }
}

impl Default for EffectSettings {
    fn default() -> Self {
        Self::full()
    }
}

// ============================================================================
// Event-Driven `EffectEngine` & Global / Thread-Local Subscriptions
// ============================================================================

/// Opaque subscription handle returned by [`EffectEngine::subscribe`] and [`subscribe_effects`].
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Hash)]
pub struct EffectSubscriptionId(u64);

/// Event payload delivered to live effect subscribers (`FX12`–`FX22`).
#[derive(Clone, Debug, PartialEq)]
pub struct EffectChange {
    pub generation: u64,
    pub previous: EffectSettings,
    pub current: EffectSettings,
}

type EffectSubscriberCallback = Rc<dyn Fn(&EffectChange)>;

struct EffectEngineInner {
    settings: RefCell<EffectSettings>,
    generation: Cell<u64>,
    priority: Cell<u32>,
    provider: CssProvider,
    subscribers: RefCell<Vec<(EffectSubscriptionId, EffectSubscriberCallback)>>,
}

impl EffectEngineInner {
    fn reload_css(&self, theme: &Theme) {
        let css = self.settings.borrow().to_css_overrides(theme);
        let _ = self.provider.load_from_data(&css, self.priority.get());
    }
}

/// Event-driven UI-thread visual-effects manager owning a live `CssProvider`, generation counter,
/// screen/context bindings, and change subscribers (`FX12`–`FX22`).
#[derive(Clone)]
pub struct EffectEngine {
    inner: Rc<EffectEngineInner>,
}

impl Default for EffectEngine {
    fn default() -> Self {
        Self::new(EffectSettings::default())
    }
}

impl EffectEngine {
    pub fn new(settings: EffectSettings) -> Self {
        Self::with_priority(settings, EFFECT_PROVIDER_PRIORITY)
    }

    pub fn with_priority(settings: EffectSettings, priority: u32) -> Self {
        let sanitized = settings.sanitized();
        let provider = CssProvider::new();
        let css = sanitized.to_css_overrides(&crate::theme::current_theme());
        let _ = provider.load_from_data(&css, priority);
        Self {
            inner: Rc::new(EffectEngineInner {
                settings: RefCell::new(sanitized),
                generation: Cell::new(1),
                priority: Cell::new(priority),
                provider,
                subscribers: RefCell::new(Vec::new()),
            }),
        }
    }

    pub fn same_engine(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.inner, &other.inner)
    }

    pub fn settings(&self) -> EffectSettings {
        *self.inner.settings.borrow()
    }

    pub fn generation(&self) -> u64 {
        self.inner.generation.get()
    }

    pub fn priority(&self) -> u32 {
        self.inner.priority.get()
    }

    pub fn css_provider(&self) -> &CssProvider {
        &self.inner.provider
    }

    pub fn refresh_for_theme(&self, theme: &Theme) {
        self.inner.reload_css(theme);
    }

    pub fn bind_screen(
        &self,
        environment: &StyleEnvironment,
        screen: &GdkScreen,
    ) -> StyleScreenProviderId {
        self.bind_screen_with_priority(environment, screen, self.priority())
    }

    pub fn bind_screen_with_priority(
        &self,
        environment: &StyleEnvironment,
        screen: &GdkScreen,
        priority: u32,
    ) -> StyleScreenProviderId {
        environment.add_css_provider_for_screen(screen, &self.inner.provider, priority)
    }

    pub fn unbind_screen(&self, environment: &StyleEnvironment, screen: &GdkScreen) {
        environment.remove_css_provider_for_screen(screen, &self.inner.provider);
    }

    pub fn bind_context(&self, context: &StyleContext) -> StyleProviderId {
        self.bind_context_with_priority(context, self.priority())
    }

    pub fn bind_context_with_priority(
        &self,
        context: &StyleContext,
        priority: u32,
    ) -> StyleProviderId {
        context.add_css_provider(&self.inner.provider, priority)
    }

    pub fn unbind_context(&self, context: &StyleContext) {
        context.remove_css_provider(&self.inner.provider);
    }

    pub fn set_settings(&self, next: EffectSettings) -> bool {
        self.apply_settings(next, None)
    }

    pub fn set_enabled(&self, enabled: bool) -> bool {
        self.set_settings(self.settings().with_enabled(enabled))
    }

    pub fn update_settings(&self, edit: impl FnOnce(EffectSettings) -> EffectSettings) -> bool {
        self.set_settings(edit(self.settings()))
    }

    pub fn subscribe(&self, callback: impl Fn(&EffectChange) + 'static) -> EffectSubscriptionId {
        let id = EffectSubscriptionId(NEXT_EFFECT_SUBSCRIPTION_ID.fetch_add(1, Ordering::Relaxed));
        self.inner
            .subscribers
            .borrow_mut()
            .push((id, Rc::new(callback)));
        id
    }

    pub fn unsubscribe(&self, id: EffectSubscriptionId) -> bool {
        let mut subs = self.inner.subscribers.borrow_mut();
        subs.iter()
            .position(|(k, _)| *k == id)
            .map(|pos| subs.remove(pos))
            .is_some()
    }

    fn apply_settings(&self, next: EffectSettings, forced_generation: Option<u64>) -> bool {
        let next = next.sanitized();
        let previous = {
            let current = self.inner.settings.borrow();
            if *current == next && forced_generation.is_none_or(|g| g == self.generation()) {
                return false;
            }
            *current
        };
        let generation =
            forced_generation.unwrap_or_else(|| self.inner.generation.get().saturating_add(1));
        *self.inner.settings.borrow_mut() = next;
        self.inner.generation.set(generation);
        self.inner.reload_css(&crate::theme::current_theme());
        let callbacks: Vec<EffectSubscriberCallback> = self
            .inner
            .subscribers
            .borrow()
            .iter()
            .map(|(_, cb)| cb.clone())
            .collect();
        let event = EffectChange {
            generation,
            previous,
            current: next,
        };
        for callback in callbacks {
            callback(&event);
        }
        true
    }
}

static GLOBAL_EFFECT_GENERATION: AtomicU64 = AtomicU64::new(1);
static NEXT_EFFECT_SUBSCRIPTION_ID: AtomicU64 = AtomicU64::new(1);

fn global_effect_store() -> &'static RwLock<EffectSettings> {
    static STORE: OnceLock<RwLock<EffectSettings>> = OnceLock::new();
    STORE.get_or_init(|| RwLock::new(EffectSettings::default()))
}

pub(crate) fn build_island_effect_engine() -> EffectEngine {
    let engine = EffectEngine::new(current_effect_settings());
    engine.inner.generation.set(effect_generation());
    let weak: Weak<EffectEngineInner> = Rc::downgrade(&engine.inner);
    let _ = crate::theme::default_style_engine().subscribe(move |change| {
        if let Some(inner) = weak.upgrade() {
            inner.reload_css(&change.current);
        }
    });
    engine
}

pub(crate) fn sync_current_island_effects() {
    let engine = crate::island::default_effect_engine();
    let global_gen = effect_generation();
    if engine.generation() != global_gen {
        let _ = engine.apply_settings(current_effect_settings(), Some(global_gen));
    }
}

/// Return the current UI island's default [`EffectEngine`], synchronized with global effect state.
pub fn default_effect_engine() -> EffectEngine {
    let engine = crate::island::default_effect_engine();
    let global_gen = effect_generation();
    if engine.generation() != global_gen {
        let _ = engine.apply_settings(current_effect_settings(), Some(global_gen));
    }
    engine
}

/// Snapshot the active process-wide [`EffectSettings`].
pub fn current_effect_settings() -> EffectSettings {
    *global_effect_store()
        .read()
        .unwrap_or_else(|e| e.into_inner())
}

/// Monotonic generation counter incremented on each actual process-wide [`EffectSettings`] change.
pub fn effect_generation() -> u64 {
    GLOBAL_EFFECT_GENERATION.load(Ordering::Acquire)
}

/// Replace the process-wide [`EffectSettings`], updating the current island and broadcasting to
/// all active UI islands when the sanitized settings actually changed.
pub fn set_effect_settings(next: EffectSettings) -> bool {
    let next = next.sanitized();
    let generation = {
        let mut guard = global_effect_store()
            .write()
            .unwrap_or_else(|e| e.into_inner());
        if *guard == next {
            return false;
        }
        *guard = next;
        GLOBAL_EFFECT_GENERATION.fetch_add(1, Ordering::AcqRel) + 1
    };
    let origin = crate::island::current_island_id_if_bound();
    if origin.is_some() {
        let engine = crate::island::default_effect_engine();
        let _ = engine.apply_settings(next, Some(generation));
    }
    crate::island::broadcast_effect_settings_changed(origin);
    true
}

/// Toggle the master `EffectSettings::enabled` switch while preserving all 11 individual toggles
/// and configured strengths/radii.
pub fn set_effects_enabled(enabled: bool) -> bool {
    set_effect_settings(current_effect_settings().with_enabled(enabled))
}

/// Read-modify-write the process-wide [`EffectSettings`] atomically on the UI thread.
pub fn update_effect_settings(edit: impl FnOnce(EffectSettings) -> EffectSettings) -> bool {
    set_effect_settings(edit(current_effect_settings()))
}

/// Subscribe to live [`EffectChange`] notifications on the current thread's default [`EffectEngine`].
pub fn subscribe_effects(callback: impl Fn(&EffectChange) + 'static) -> EffectSubscriptionId {
    default_effect_engine().subscribe(callback)
}

/// Unsubscribe a previously registered [`EffectSubscriptionId`] from the default [`EffectEngine`].
pub fn unsubscribe_effects(id: EffectSubscriptionId) -> bool {
    default_effect_engine().unsubscribe(id)
}

// ============================================================================
// Unit Tests (`FX12`–`FX22`, Master Precedence, Cache Keys, Live `EffectEngine`)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::RgbProfile;
    use crate::css::CssState;
    use crate::gdk_desktop::GdkDisplay;
    use crate::geometry::PixelDimensions;
    use crate::image::ImagePixels;
    use crate::style_context::StylePropertyValue;
    use crate::surface::{CpuSurface, RgbaPixel};
    use crate::theme::{AccentColor, StyleEngine};
    use crate::vector_path::PathPoint;
    use crate::vector_render::{
        VectorGradientSpread, VectorImageExtend, VectorImageFilter, VectorImageInterpolation,
        VectorImagePaint, VectorLinearGradient,
    };
    use crate::vector_transform::VectorTransform;
    use crate::widget::WidgetState;
    use crate::widget_path::WidgetPathState;
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    use std::sync::{Arc, Mutex};

    static GLOBAL_EFFECT_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn hash_of(key: EffectCacheKey) -> u64 {
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        hasher.finish()
    }

    fn make_screen() -> (GdkScreen, StyleEnvironment) {
        let display = GdkDisplay::new(":98").unwrap();
        (
            GdkScreen::new(&display, 0, ":98.0").unwrap(),
            StyleEnvironment::new(),
        )
    }

    fn bound_context(
        screen: &GdkScreen,
        env: &StyleEnvironment,
        node: &str,
        classes: &[&str],
    ) -> (WidgetState, StyleContext) {
        let widget = WidgetState::new();
        let ctx = StyleContext::new(&widget, node, None, classes, CssState::default()).unwrap();
        ctx.set_screen(Some(screen), Some(env));
        (widget, ctx)
    }

    #[test]
    fn fx12_transparency_retains_opacity_skips_backdrop_when_off_and_keeps_text_opaque() {
        let panel = ThemeColor::from_hex(0xefeff4);
        let ink = ThemeColor::rgba(23, 32, 46, 180);

        let tr_on = TransparencyEffect::new(true, 0.72);
        assert!(tr_on.should_sample_backdrop());
        assert!(!tr_on.is_effectively_opaque());
        assert!((tr_on.effective_opacity() - 0.72).abs() < 1e-6);
        assert_eq!(tr_on.effective_text_opacity(), 1.0);
        assert_eq!(tr_on.resolve_text_color(ink).0.alpha, u8::MAX);
        assert_eq!(tr_on.resolve_surface_color(panel).0.alpha, 184);

        // Turning Off resolves to 1.0 opaque surface and skips backdrop sampling while retaining 0.72.
        let tr_off = tr_on.with_enabled(false);
        assert!(!tr_off.should_sample_backdrop());
        assert!(tr_off.is_effectively_opaque());
        assert_eq!(tr_off.effective_opacity(), 1.0);
        assert!((tr_off.saved_opacity() - 0.72).abs() < 1e-6);
        assert_eq!(tr_off.resolve_surface_color(panel), panel.with_alpha(u8::MAX));
        assert_eq!(tr_off.resolve_text_color(ink).0.alpha, u8::MAX);

        // Toggling Off -> On restores exact saved partial opacity.
        let restored = tr_off.with_enabled(true);
        assert_eq!(restored, tr_on);
        assert!((restored.effective_opacity() - 0.72).abs() < 1e-6);
        assert!(restored.should_sample_backdrop());

        // Sanitization clamps out-of-range and NaN values safely; 1.0 opacity also skips backdrop.
        let opaque_on = TransparencyEffect::new(true, 1.4);
        assert_eq!(opaque_on.effective_opacity(), 1.0);
        assert!(!opaque_on.should_sample_backdrop());
        assert_eq!(
            TransparencyEffect::new(true, f32::NAN).effective_opacity(),
            0.78
        );
    }

    #[test]
    fn fx13_blur_short_circuits_passes_when_off_without_breaking_transparency() {
        let settings_on = EffectSettings::full()
            .with_transparency(TransparencyEffect::new(true, 0.74))
            .with_blur(BlurEffect::new(
                true,
                32.0,
                BlurQuality::High,
                BlurBackdropSource::LiveBackdrop,
            ));
        assert!(settings_on.should_sample_backdrop());
        assert!(settings_on.should_blur_backdrop());
        assert_eq!(settings_on.effective_blur().effective_radius_px(), 32.0);
        assert_eq!(settings_on.effective_blur().effective_passes(), 3);

        // Turning blur Off keeps translucent opacity usable with zero blur passes.
        let blur_off = settings_on.with_blur(settings_on.blur.with_enabled(false));
        assert_eq!(blur_off.effective_blur().effective_radius_px(), 0.0);
        assert_eq!(blur_off.effective_blur().effective_passes(), 0);
        assert!(!blur_off.effective_blur().needs_blur_pass());
        assert!(!blur_off.should_blur_backdrop());
        assert!(blur_off.should_sample_backdrop());
        assert!((blur_off.effective_transparency().effective_opacity() - 0.74).abs() < 1e-6);

        // Toggling Off -> On restores radius, quality, and source.
        let blur_restored = blur_off.with_blur(blur_off.blur.with_enabled(true));
        assert_eq!(blur_restored.blur, settings_on.blur);
        assert_eq!(blur_restored.effective_blur().effective_passes(), 3);
        assert_eq!(
            blur_restored.effective_blur().source,
            BlurBackdropSource::LiveBackdrop
        );
    }

    #[test]
    fn fx14_frost_separates_tint_and_diffusion_from_blur_opacity_and_reflections() {
        let base = ThemeColor::rgba(30, 38, 60, 200);
        let tint = ThemeColor::rgb(238, 243, 255);
        let settings = EffectSettings::full()
            .with_frost(FrostEffect::new(true, 0.60, 0.45))
            .with_blur(BlurEffect::new(
                true,
                24.0,
                BlurQuality::Medium,
                BlurBackdropSource::SampledWallpaper,
            ));

        let frosted = settings.effective_frost().resolve_surface_fill(base, tint);
        assert_ne!(frosted, base);
        assert_eq!(frosted.0.alpha, base.0.alpha);
        assert!(settings.effective_frost().sample_diffusion_grain(17, 29).abs() > 0.0);

        // Turning frost Off resolves to clean flat base fill without changing blur, opacity, or text contrast.
        let frost_off = settings.with_frost(settings.frost.with_enabled(false));
        assert!(!frost_off.effective_frost().needs_frost_pass());
        assert_eq!(
            frost_off.effective_frost().resolve_surface_fill(base, tint),
            base
        );
        assert_eq!(frost_off.effective_frost().sample_diffusion_grain(17, 29), 0.0);
        assert_eq!(frost_off.effective_blur().effective_radius_px(), 24.0);
        assert_eq!(
            frost_off.effective_transparency().effective_opacity(),
            settings.effective_transparency().effective_opacity()
        );
        assert_eq!(
            frost_off.frost.with_enabled(true),
            FrostEffect::new(true, 0.60, 0.45)
        );
    }

    #[test]
    fn fx15_reflections_preserve_shape_and_accent_when_off_and_restore_saved_gloss() {
        let accent = AccentColor::VIOLET.base();
        let refl_on = ReflectionEffect::new(true, 0.80, 0.75);
        assert!(refl_on.needs_reflection_pass());
        let glossy = refl_on.apply_specular(accent, 0.5);
        assert_ne!(glossy, accent);
        assert_eq!(glossy.0.alpha, accent.0.alpha);

        let refl_off = refl_on.with_enabled(false);
        assert_eq!(refl_off.effective_strength(), 0.0);
        assert_eq!(refl_off.effective_brightness(), 0.0);
        assert!(!refl_off.needs_reflection_pass());
        assert_eq!(refl_off.apply_specular(accent, 0.5), accent);

        let restored = refl_off.with_enabled(true);
        assert_eq!(restored, refl_on);
        assert_eq!(restored.apply_specular(accent, 0.5), glossy);
    }

    #[test]
    fn fx16_shadows_negotiate_single_owner_never_double_draw_and_skip_when_off() {
        let shadow = ShadowEffect::new(true, 20.0, 2.0, 4.0, 0.55);
        assert!(shadow.needs_shadow_pass());

        for support in [
            CompositorShadowSupport::ClientSideOnly,
            CompositorShadowSupport::ServerSideFramesOnly,
            CompositorShadowSupport::ServerSideAll,
            CompositorShadowSupport::Unsupported,
        ] {
            for role in [
                ShadowSurfaceRole::WindowFrame,
                ShadowSurfaceRole::Panel,
                ShadowSurfaceRole::Popup,
            ] {
                let client = shadow.should_draw_client_shadow(role, support);
                let server = shadow.should_request_server_shadow(role, support);
                assert!(
                    !(client && server),
                    "double shadow drawn for {role:?} on {support:?}"
                );
            }
        }

        assert_eq!(
            shadow.negotiate_role_ownership(
                ShadowSurfaceRole::WindowFrame,
                CompositorShadowSupport::ServerSideFramesOnly
            ),
            ShadowOwnership::ServerSide
        );
        assert_eq!(
            shadow.negotiate_role_ownership(
                ShadowSurfaceRole::Popup,
                CompositorShadowSupport::ServerSideFramesOnly
            ),
            ShadowOwnership::ClientSide
        );
        assert_eq!(
            shadow.negotiate_role_ownership(
                ShadowSurfaceRole::Popup,
                CompositorShadowSupport::ServerSideAll
            ),
            ShadowOwnership::ServerSide
        );

        // Turning Off skips shadow pass across every role and compositor mode while retaining params.
        let off = shadow.with_enabled(false);
        assert!(!off.needs_shadow_pass());
        assert_eq!(off.effective_radius_px(), 0.0);
        assert_eq!(off.effective_offset(), (0.0, 0.0));
        assert_eq!(off.effective_strength(), 0.0);
        assert_eq!(
            off.negotiate_ownership(CompositorShadowSupport::ClientSideOnly),
            ShadowOwnership::None
        );
        assert_eq!(
            off.negotiate_ownership(CompositorShadowSupport::ServerSideAll),
            ShadowOwnership::None
        );
        assert_eq!(off.with_enabled(true), shadow);
    }

    #[test]
    fn fx17_gradients_collapse_to_solid_midpoint_when_off_and_leave_images_untouched() {
        let stops = [
            GradientStop::new(0.0, ThemeColor::rgb(20, 40, 200)),
            GradientStop::new(1.0, ThemeColor::rgb(100, 200, 240)),
        ];
        let grad_on = GradientEffect::new(true, 0.85, 135.0);
        assert!(grad_on.needs_gradient_pass());
        let resolved_on = grad_on.resolve_gradient_stops(&stops);
        assert_eq!(resolved_on.len(), 2);
        assert_ne!(resolved_on[0].color, resolved_on[1].color);

        let grad_off = grad_on.with_enabled(false);
        assert!(!grad_off.needs_gradient_pass());
        let collapsed = grad_off.resolve_gradient_stops(&stops);
        assert_eq!(collapsed.len(), 1);
        let expected_mid = ThemeColor::rgb(60, 120, 220);
        assert_eq!(collapsed[0].color, expected_mid);
        assert_eq!(grad_off.sample_gradient(&stops, 0.0), expected_mid);
        assert_eq!(grad_off.sample_gradient(&stops, 0.5), expected_mid);
        assert_eq!(grad_off.sample_gradient(&stops, 1.0), expected_mid);

        // VectorPaint::LinearGradient collapses to Solid when Off, while VectorPaint::Image stays Image!
        let vstops = vec![
            VectorGradientStop {
                offset: 0.0,
                color: stops[0].color.profiled(),
            },
            VectorGradientStop {
                offset: 1.0,
                color: stops[1].color.profiled(),
            },
        ];
        let linear = VectorPaint::LinearGradient(
            VectorLinearGradient::new(
                PathPoint::new(0.0, 0.0).unwrap(),
                PathPoint::new(100.0, 0.0).unwrap(),
                VectorGradientSpread::Pad,
                vstops,
            )
            .unwrap(),
        );
        match grad_off.resolve_vector_paint(&linear) {
            VectorPaint::Solid(c) => assert_eq!(ThemeColor::from(c), expected_mid),
            other => panic!("expected collapsed Solid paint, got {other:?}"),
        }

        let dims = PixelDimensions::new(4, 4).unwrap();
        let surf = CpuSurface::new(dims, RgbaPixel::new(12, 99, 210, 255)).unwrap();
        let pixels = Arc::new(ImagePixels::new(surf, RgbProfile::Srgb));
        let img_paint = VectorPaint::Image(
            VectorImagePaint::new(
                pixels.clone(),
                dims.bounds(),
                VectorTransform::from_scale(ScaleFactor::default()),
                VectorImageExtend::Pad,
                VectorImageFilter::Bilinear,
                VectorImageInterpolation::LinearLight,
            )
            .unwrap(),
        );
        match grad_off.resolve_vector_paint(&img_paint) {
            VectorPaint::Image(preserved) => {
                assert!(Arc::ptr_eq(preserved.pixels(), &pixels));
            }
            other => panic!("image content must remain untouched, got {other:?}"),
        }

        assert_eq!(grad_off.with_enabled(true), grad_on);
    }

    #[test]
    fn fx18_corners_resolve_zero_when_off_and_keep_hit_masks_pixel_aligned_across_scales() {
        let logical = PixelRect::new(8, 12, 120, 44).unwrap();
        let scales = [
            ScaleFactor::new(1, 1).unwrap(), // 100%
            ScaleFactor::new(5, 4).unwrap(), // 125%
            ScaleFactor::new(2, 1).unwrap(), // 200%
        ];

        let corners_on = CornerEffect::new(true, Some(10.0));
        let corners_off = corners_on.with_enabled(false);
        assert_eq!(corners_off.custom_radius_px, Some(10.0));

        for scale in scales {
            assert_eq!(corners_off.resolve_radius_px(8.0, scale), 0);
            assert_eq!(corners_off.resolve_device_radius_f32(8.0, scale), 0.0);

            let snapped = corners_off.snap_device_bounds(logical, scale).unwrap();
            let square_mask = corners_off
                .resolve_hit_region_scanlines(logical, 8.0, scale)
                .unwrap();
            assert_eq!(square_mask, vec![snapped]);

            let rounded_r = corners_on.resolve_radius_px(8.0, scale);
            assert!(rounded_r >= 10);
            let rounded_mask = corners_on
                .resolve_hit_region_scanlines(logical, 8.0, scale)
                .unwrap();
            assert!(rounded_mask.len() > 1);
            // Every scanline must stay strictly within the snapped physical bounds.
            for rect in &rounded_mask {
                assert!(rect.x() >= snapped.x());
                assert!(rect.right() <= snapped.right());
                assert!(rect.y() >= snapped.y());
                assert!(rect.bottom() <= snapped.bottom());
            }
        }

        assert_eq!(corners_off.with_enabled(true), corners_on);
    }

    #[test]
    fn fx19_border_highlights_vanish_when_off_while_preserving_functional_focus_outlines() {
        let theme = Theme::dark().with_accent(AccentColor::TEAL);
        let card = theme.palette.surfaces.card;

        let rim_on = BorderHighlightEffect::new(true, 1.5, 0.70);
        assert!(rim_on.needs_rim_pass());
        assert_eq!(rim_on.effective_rim_thickness(), 1.5);
        assert!(rim_on.resolve_rim_color(card).is_some());

        let rim_off = rim_on.with_enabled(false);
        assert!(!rim_off.needs_rim_pass());
        assert_eq!(rim_off.effective_rim_thickness(), 0.0);
        assert_eq!(rim_off.resolve_rim_color(card), None);

        // Functional keyboard focus outline MUST remain visible even when decorative rims & master effects are Off!
        assert!(rim_off.preserve_focus_outline());
        let focus = rim_off.resolve_focus_outline(&theme, true).unwrap();
        assert_eq!(focus.color, theme.palette.borders.focus_ring);
        assert!(focus.width_px >= 1.0);
        assert!(rim_off.resolve_focus_outline(&theme, false).is_none());

        let master_off = EffectSettings::off();
        let focus_master_off = master_off
            .effective_border_highlights()
            .resolve_focus_outline(&theme, true)
            .unwrap();
        assert_eq!(focus_master_off, focus);
        assert_eq!(rim_off.with_enabled(true), rim_on);
    }

    #[test]
    fn fx20_glow_operates_independently_of_reflections_and_selection_color() {
        let theme = Theme::light().with_accent(AccentColor::CRIMSON);
        let selection_color = theme.resolved_accent.soft;
        let glow_tint = theme.resolved_accent.hover;

        let settings = EffectSettings::full()
            .with_reflections(ReflectionEffect::new(false, 0.85, 1.0))
            .with_glow(GlowEffect::new(true, 0.80, 20.0));
        assert!(!settings.effective_reflections().needs_reflection_pass());
        assert!(settings.effective_glow().needs_glow_pass());
        assert_eq!(settings.effective_glow().effective_intensity(), 0.80);
        assert_eq!(settings.effective_glow().effective_spread_px(), 20.0);

        let lit = settings
            .effective_glow()
            .apply_glow(selection_color, glow_tint, 0.6);
        assert_ne!(lit, selection_color);

        let glow_off = settings.with_glow(settings.glow.with_enabled(false));
        assert!(!glow_off.effective_glow().needs_glow_pass());
        assert_eq!(glow_off.effective_glow().effective_intensity(), 0.0);
        assert_eq!(glow_off.effective_glow().effective_spread_px(), 0.0);
        assert_eq!(
            glow_off
                .effective_glow()
                .apply_glow(selection_color, glow_tint, 0.6),
            selection_color
        );
        assert_eq!(glow_off.glow.with_enabled(true), settings.glow);
    }

    #[test]
    fn fx21_hover_resolves_instantly_preserves_focus_and_active_when_off_and_never_highlights_disabled()
    {
        let theme = Theme::light().with_accent(AccentColor::BLUE);
        let hover_on = HoverEffect::new(true, 0.90, true);
        let hover_off = hover_on.with_enabled(false);

        let normal = hover_on.resolve_control_state(&theme, ControlInteractionState::default());
        let hovered_on = hover_on.resolve_control_state(
            &theme,
            ControlInteractionState {
                hovered: true,
                ..Default::default()
            },
        );
        assert!(hovered_on.hover_applied);
        assert_ne!(hovered_on.fill, normal.fill);

        // Hover Off: hovered control matches normal fill, while focused & active states resolve normally.
        let hovered_off = hover_off.resolve_control_state(
            &theme,
            ControlInteractionState {
                hovered: true,
                ..Default::default()
            },
        );
        assert!(!hovered_off.hover_applied);
        assert_eq!(hovered_off.fill, normal.fill);

        let focused_off = hover_off.resolve_control_state(
            &theme,
            ControlInteractionState {
                hovered: true,
                focused: true,
                ..Default::default()
            },
        );
        assert!(focused_off.show_focus_ring);
        assert_eq!(focused_off.border, theme.palette.borders.focus_ring);

        let active_off = hover_off.resolve_control_state(
            &theme,
            ControlInteractionState {
                hovered: true,
                active: true,
                ..Default::default()
            },
        );
        assert_eq!(active_off.fill, theme.resolved_accent.soft);
        assert_eq!(active_off.foreground, theme.resolved_accent.on_soft);

        // Disabled controls NEVER highlight even if hovered, active, and focused are all set.
        for hv in [hover_on, hover_off] {
            let disabled = hv.resolve_control_state(
                &theme,
                ControlInteractionState {
                    hovered: true,
                    focused: true,
                    active: true,
                    disabled: true,
                },
            );
            assert!(!disabled.hover_applied);
            assert!(!disabled.show_focus_ring);
            assert_eq!(disabled.fill, theme.palette.surfaces.window);
            assert_eq!(disabled.foreground, theme.palette.text.disabled);
        }

        assert_eq!(hover_off.with_enabled(true), hover_on);
    }

    #[test]
    fn fx22_inactive_windows_leave_foreground_and_buffers_unaltered_and_report_capabilities_honestly()
    {
        let dims = PixelDimensions::new(2, 2).unwrap();
        let pixel = RgbaPixel::new(210, 80, 140, 255);
        let client_surface = CpuSurface::new(dims, pixel).unwrap();
        let client_pixels = ImagePixels::new(client_surface, RgbProfile::DisplayP3);
        let before_pixel = client_pixels.surface().pixel(0, 0).unwrap();
        let before_profile = client_pixels.profile();

        let effect = InactiveWindowEffect::new(true, 0.18, 0.75);

        // Foreground window is always 1.0 opaque / 1.0 saturated regardless of backend capability.
        let fg = effect.resolve_window(true, BackendColorCapability::FULL_SHADER);
        assert_eq!((fg.opacity, fg.dim_factor, fg.saturation), (1.0, 0.0, 1.0));
        assert!(!fg.dimming_applied && !fg.saturation_applied);
        assert!(fg.preserves_client_buffer_and_icc);

        // Full shader backend applies both dimming and desaturation to inactive windows.
        let bg_gpu = effect.resolve_window(false, BackendColorCapability::FULL_SHADER);
        assert!(bg_gpu.dimming_applied && bg_gpu.saturation_applied);
        assert!(!bg_gpu.saturation_unsupported && !bg_gpu.dimming_unsupported);
        assert!((bg_gpu.opacity - 0.82).abs() < 1e-6);
        assert!((bg_gpu.saturation - 0.75).abs() < 1e-6);

        // Dimming-only backend applies dimming and honestly reports unsupported saturation.
        let bg_x11 = effect.resolve_window(false, BackendColorCapability::DIMMING_ONLY);
        assert!(bg_x11.dimming_applied);
        assert!(!bg_x11.saturation_applied);
        assert!(bg_x11.saturation_unsupported);
        assert_eq!(bg_x11.saturation, 1.0);
        assert!((bg_x11.opacity - 0.82).abs() < 1e-6);

        // Client pixel buffer and DisplayP3 ICC/RGB profile remain 100% untouched.
        assert_eq!(client_pixels.surface().pixel(0, 0).unwrap(), before_pixel);
        assert_eq!(client_pixels.profile(), before_profile);

        // Toggling Off -> On restores exact dim_strength and saturation.
        let off = effect.with_enabled(false);
        let bg_off = off.resolve_window(false, BackendColorCapability::FULL_SHADER);
        assert_eq!((bg_off.opacity, bg_off.saturation), (1.0, 1.0));
        assert!(!bg_off.saturation_unsupported);
        assert_eq!(off.with_enabled(true), effect);
    }

    #[test]
    fn master_off_overrides_all_eleven_effects_and_collapses_to_canonical_cache_key() {
        let s100 = ScaleFactor::new(1, 1).unwrap();
        let s125 = ScaleFactor::new(5, 4).unwrap();

        let custom_a = EffectSettings::full()
            .with_transparency(TransparencyEffect::new(true, 0.62))
            .with_blur(BlurEffect::new(
                true,
                44.0,
                BlurQuality::High,
                BlurBackdropSource::LiveBackdrop,
            ))
            .with_glow(GlowEffect::new(true, 0.95, 36.0));
        let custom_b = EffectSettings::balanced()
            .with_transparency(TransparencyEffect::new(true, 0.91))
            .with_blur(BlurEffect::new(
                true,
                8.0,
                BlurQuality::Low,
                BlurBackdropSource::SampledWallpaper,
            ))
            .with_corners(CornerEffect::new(true, Some(18.0)));

        let off_a = custom_a.with_enabled(false);
        let off_b = custom_b.with_enabled(false);
        let mut manual_all_off = custom_a;
        manual_all_off.transparency.enabled = false;
        manual_all_off.blur.enabled = false;
        manual_all_off.frost.enabled = false;
        manual_all_off.reflections.enabled = false;
        manual_all_off.shadows.enabled = false;
        manual_all_off.gradients.enabled = false;
        manual_all_off.corners.enabled = false;
        manual_all_off.border_highlights.enabled = false;
        manual_all_off.glow.enabled = false;
        manual_all_off.hover.enabled = false;
        manual_all_off.inactive_windows.enabled = false;

        assert!(!off_a.has_any_active_effect());
        assert!(!off_a.should_sample_backdrop());
        assert!(!off_a.should_blur_backdrop());

        // All Off configurations collapse to one identical canonical EffectCacheKey & hash!
        let key_off_a = off_a.cache_key(s100, EffectRendererMode::Vulkan);
        let key_off_b = off_b.cache_key(s100, EffectRendererMode::Vulkan);
        let key_manual_off = manual_all_off.cache_key(s100, EffectRendererMode::Vulkan);
        assert!(key_off_a.is_all_off());
        assert_eq!(key_off_a, key_off_b);
        assert_eq!(key_off_a, key_manual_off);
        assert_eq!(hash_of(key_off_a), hash_of(key_off_b));

        // Scale and renderer mode still partition cache keys cleanly.
        assert_ne!(
            key_off_a,
            off_a.cache_key(s125, EffectRendererMode::Vulkan)
        );
        assert_ne!(key_off_a, off_a.cache_key(s100, EffectRendererMode::Cpu));

        // Re-enabling master switch restores every individual toggle & parameter losslessly.
        assert_eq!(off_a.with_enabled(true), custom_a);
        assert_eq!(off_b.with_enabled(true), custom_b);
        assert_ne!(
            custom_a.cache_key(s100, EffectRendererMode::Vulkan),
            custom_b.cache_key(s100, EffectRendererMode::Vulkan)
        );
    }

    #[test]
    fn live_effect_engine_updates_css_provider_and_notifies_subscribers_without_polling() {
        let _guard = GLOBAL_EFFECT_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let _ = crate::theme::set_theme(Theme::light());
        let _ = set_effect_settings(EffectSettings::full());

        let (screen, env) = make_screen();
        let style_engine = StyleEngine::new(Theme::light());
        style_engine.bind_screen(&env, &screen);

        let effect_engine = default_effect_engine();
        effect_engine.bind_screen(&env, &screen);
        assert!(effect_engine.css_provider().take_unhandled_error().is_none());

        let (_bw, button_ctx) = bound_context(&screen, &env, "button", &[]);
        assert_eq!(
            button_ctx
                .get_property("border-radius", WidgetPathState::NORMAL)
                .unwrap(),
            StylePropertyValue::Length(8.0)
        );

        let observed = Rc::new(RefCell::new(Vec::new()));
        let obs_clone = observed.clone();
        let sub_id = subscribe_effects(move |change| {
            obs_clone.borrow_mut().push((
                change.generation,
                change.previous.enabled,
                change.current.enabled,
                change.current.effective_corners().enabled,
            ));
        });

        let gen0 = effect_generation();
        // Idempotent set does not increment generation or fire duplicate callbacks.
        assert!(!set_effect_settings(current_effect_settings()));
        assert_eq!((effect_generation(), observed.borrow().len()), (gen0, 0));

        // Turn corners Off via update_effect_settings: CSS border-radius immediately becomes 0px.
        assert!(update_effect_settings(|mut s| {
            s.corners.enabled = false;
            s
        }));
        assert!(effect_engine.css_provider().take_unhandled_error().is_none());
        let gen1 = effect_generation();
        assert_eq!(gen1, gen0 + 1);
        assert_eq!(
            button_ctx
                .get_property("border-radius", WidgetPathState::NORMAL)
                .unwrap(),
            StylePropertyValue::Length(0.0)
        );

        // Validate every built-in preset produces zero CSS parse errors.
        for preset in [
            EffectSettings::balanced(),
            EffectSettings::minimal(),
            EffectSettings::off(),
            EffectSettings::full().with_corners(CornerEffect::new(true, Some(14.0))),
        ] {
            assert!(set_effect_settings(preset));
            assert!(effect_engine.css_provider().take_unhandled_error().is_none());
            assert!(preset.to_stylesheet(&Theme::dark(), EFFECT_PROVIDER_PRIORITY).is_ok());
        }
        assert_eq!(
            button_ctx
                .get_property("border-radius", WidgetPathState::NORMAL)
                .unwrap(),
            StylePropertyValue::Length(14.0)
        );

        // Master Off forces button border-radius to 0px while keeping focus outline color intact!
        assert!(set_effects_enabled(false));
        assert_eq!(
            button_ctx
                .get_property("border-radius", WidgetPathState::NORMAL)
                .unwrap(),
            StylePropertyValue::Length(0.0)
        );
        assert_eq!(
            button_ctx
                .get_border_color(WidgetPathState::FOCUSED)
                .unwrap()
                .to_pixel(),
            Theme::light().palette.borders.focus_ring.pixel()
        );

        assert!(unsubscribe_effects(sub_id));
        assert!(!unsubscribe_effects(sub_id));
        let count_after_unsub = observed.borrow().len();
        assert!(set_effects_enabled(true));
        assert_eq!(observed.borrow().len(), count_after_unsub);

        // Restore defaults cleanly.
        let _ = set_effect_settings(EffectSettings::full());
    }
}

#[path = "chrome.rs"]
pub mod chrome;
pub use chrome::*;

