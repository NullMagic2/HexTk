//! Module: hex_toolkit::effects::chrome
//! Purpose: Application-agnostic glass, pill, and progress chrome resolvers (`FX11`),
//! CPU rounded-box rasterizer, and bounded deterministic LRU surface cache (`FX36`).
//! Architecture: Consumes semantic `Theme` tokens and `EffectSettings` without hardcoding
//! application palettes or CSS selectors. Disabled effects short-circuit to zero-cost
//! solid/square fallbacks, and targeted cache invalidation preserves unaffected surfaces.

#![deny(unsafe_code)]

use crate::effects::{
    ControlInteractionState, EffectCacheKey, EffectSettings, FunctionalFocusOutline, GradientStop,
    MAX_CORNER_RADIUS_OVERRIDE_PX, ShadowSurfaceRole,
};
use crate::error::{ToolkitError, ToolkitResult};
use crate::geometry::{PixelDimensions, PixelRect};
use crate::scaling::ScaleFactor;
use crate::surface::{CpuSurface, RGBA_CHANNEL_COUNT, RgbaPixel};
use crate::theme::{ResolvedAccent, Theme, ThemeColor};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// Default entry capacity for [`ChromeSurfaceCache`] (`FX36`).
pub const DEFAULT_CHROME_CACHE_MAX_ENTRIES: usize = 96;
/// Default byte budget (`32 MiB`) for [`ChromeSurfaceCache`] (`FX36`).
pub const DEFAULT_CHROME_CACHE_MAX_BYTES: usize = 32 * 1024 * 1024;
/// Nominal `100%` (`1.0x`) display scale expressed in milli-units.
pub const DEFAULT_CHROME_SCALE_MILLI: u32 = 1_000;
const MIN_CHROME_SCALE_MILLI: u32 = 250;
const MAX_CHROME_SCALE_MILLI: u32 = 16_000;

impl EffectSettings {
    /// Effective rounded-corner boolean respecting both `corners.enabled` and master `enabled`.
    pub fn effective_rounded_corners(&self) -> bool {
        self.effective_corners().enabled
    }
}

impl Theme {
    /// Return the resolved accessible accent ramp for this theme.
    pub const fn resolve_accent(&self) -> ResolvedAccent {
        self.resolved_accent
    }
}

fn sanitize_scale_milli(scale_milli: u32) -> u32 {
    if scale_milli == 0 {
        DEFAULT_CHROME_SCALE_MILLI
    } else {
        scale_milli.clamp(MIN_CHROME_SCALE_MILLI, MAX_CHROME_SCALE_MILLI)
    }
}

/// Convert a milli-scale integer (`1000` = `100%`, `1250` = `125%`, `2000` = `200%`) into an
/// exact reduced [`ScaleFactor`].
pub fn scale_factor_from_milli(scale_milli: u32) -> ScaleFactor {
    let clamped = sanitize_scale_milli(scale_milli);
    ScaleFactor::new(clamped, DEFAULT_CHROME_SCALE_MILLI).unwrap_or_default()
}

/// Convert an exact [`ScaleFactor`] into rounded milli-units (`1000` = `100%`).
pub fn scale_milli_from_factor(scale: ScaleFactor) -> u32 {
    let num = u64::from(scale.numerator());
    let den = u64::from(scale.denominator()).max(1);
    let milli = (num * u64::from(DEFAULT_CHROME_SCALE_MILLI) + den / 2) / den;
    (milli as u32).clamp(MIN_CHROME_SCALE_MILLI, MAX_CHROME_SCALE_MILLI)
}

/// Deterministic 64-bit FNV-1a hash of a [`Theme`] across variant, semantic tokens, metrics,
/// and typography (`FX36`).
pub fn hash_theme(theme: &Theme) -> u64 {
    const OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0100_0000_01b3;

    fn mix_bytes(mut hash: u64, bytes: &[u8]) -> u64 {
        for &b in bytes {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(PRIME);
        }
        hash
    }

    let mut h = OFFSET_BASIS;
    h = mix_bytes(h, &[u8::from(theme.variant.is_dark())]);
    for (_, color) in theme.defined_colors() {
        let p = color.pixel();
        h = mix_bytes(h, &[p.red, p.green, p.blue, p.alpha]);
    }
    let m = theme.metrics.sanitized();
    for bits in [
        m.corner_radius.to_bits(),
        m.border_width.to_bits(),
        m.focus_ring_width.to_bits(),
        m.focus_ring_offset.to_bits(),
        m.spacing_scale.to_bits(),
    ] {
        h = mix_bytes(h, &bits.to_le_bytes());
    }
    h = mix_bytes(h, &m.min_hit_target.to_le_bytes());
    h = mix_bytes(h, &[u8::from(matches!(m.density, crate::theme::ThemeDensity::Compact))]);
    h = mix_bytes(h, theme.typography.font_family.as_bytes());
    h = mix_bytes(h, &theme.typography.base_size_pt.to_bits().to_le_bytes());
    h = mix_bytes(h, &theme.typography.title_size_pt.to_bits().to_le_bytes());
    h = mix_bytes(h, theme.typography.mono_family.as_bytes());
    h
}

fn readable_on(bg: ThemeColor) -> ThemeColor {
    const DARK_INK: ThemeColor = ThemeColor::from_hex(0x04050a);
    if ThemeColor::WHITE.contrast_ratio(bg) >= DARK_INK.contrast_ratio(bg) {
        ThemeColor::WHITE
    } else {
        DARK_INK
    }
}

// ============================================================================
// FX11 — Semantic Chrome Surface Roles, Pill Variants, and Interaction States
// ============================================================================

/// Semantic surface role painted by the shared chrome pipeline (`FX11`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum ChromeSurfaceRole {
    #[default]
    PanelBar,
    PopupSheet,
    Tile,
    Pill,
    DialogSurface,
    ProgressTrack,
    ProgressFill,
}

impl ChromeSurfaceRole {
    pub const ALL: [Self; 7] = [
        Self::PanelBar,
        Self::PopupSheet,
        Self::Tile,
        Self::Pill,
        Self::DialogSurface,
        Self::ProgressTrack,
        Self::ProgressFill,
    ];

    pub const fn code(self) -> u8 {
        match self {
            Self::PanelBar => 1,
            Self::PopupSheet => 2,
            Self::Tile => 3,
            Self::Pill => 4,
            Self::DialogSurface => 5,
            Self::ProgressTrack => 6,
            Self::ProgressFill => 7,
        }
    }

    /// True for surface roles that blend over a desktop or window backdrop when translucency is On.
    pub const fn supports_backdrop_translucency(self) -> bool {
        matches!(
            self,
            Self::PanelBar | Self::PopupSheet | Self::Tile | Self::DialogSurface
        )
    }

    /// Map this chrome surface role to its compositor shadow negotiation category (`FX16`).
    pub const fn shadow_surface_role(self) -> ShadowSurfaceRole {
        match self {
            Self::PanelBar => ShadowSurfaceRole::Panel,
            Self::PopupSheet => ShadowSurfaceRole::Popup,
            Self::DialogSurface | Self::Tile | Self::Pill | Self::ProgressTrack | Self::ProgressFill => {
                ShadowSurfaceRole::WindowFrame
            }
        }
    }
}

/// Semantic visual variant for capsule/pill controls and indicators (`FX11`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum PillVariant {
    #[default]
    Neutral,
    Accent,
    ActiveIndicator,
    Destructive,
}

impl PillVariant {
    pub const ALL: [Self; 4] = [
        Self::Neutral,
        Self::Accent,
        Self::ActiveIndicator,
        Self::Destructive,
    ];

    pub const fn code(self) -> u8 {
        match self {
            Self::Neutral => 1,
            Self::Accent => 2,
            Self::ActiveIndicator => 3,
            Self::Destructive => 4,
        }
    }
}

/// Interactive control state driving synchronous chrome appearance (`FX11`, `FX21`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum ChromeInteractionState {
    #[default]
    Normal,
    Hovered,
    Pressed,
    Focused,
    Selected,
    Disabled,
}

impl ChromeInteractionState {
    pub const ALL: [Self; 6] = [
        Self::Normal,
        Self::Hovered,
        Self::Pressed,
        Self::Focused,
        Self::Selected,
        Self::Disabled,
    ];

    pub const fn code(self) -> u8 {
        match self {
            Self::Normal => 0,
            Self::Hovered => 1,
            Self::Pressed => 2,
            Self::Focused => 3,
            Self::Selected => 4,
            Self::Disabled => 5,
        }
    }

    pub const fn to_control_state(self) -> ControlInteractionState {
        ControlInteractionState {
            hovered: matches!(self, Self::Hovered),
            focused: matches!(self, Self::Focused),
            active: matches!(self, Self::Pressed | Self::Selected),
            disabled: matches!(self, Self::Disabled),
        }
    }
}

// ============================================================================
// FX11 — Application-Agnostic Glass, Pill & Progress Chrome Resolvers
// ============================================================================

/// Resolved device-scaled glass/surface parameters derived from [`Theme`] and [`EffectSettings`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassChromeSpec {
    pub role: ChromeSurfaceRole,
    pub scale_milli: u32,
    pub background: ThemeColor,
    pub frost_tint: ThemeColor,
    pub frost_tint_strength: f32,
    pub frost_diffusion: f32,
    pub samples_backdrop: bool,
    pub blur_radius_px: u32,
    pub blur_passes: u8,
    pub border: ThemeColor,
    pub border_width_px: u32,
    pub top_highlight_alpha: u8,
    pub corner_radius_px: u32,
    pub shadow_radius_px: u32,
    pub shadow_offset_px: (i32, i32),
    pub shadow_alpha: u8,
}

/// Resolve device-scaled glass chrome parameters for `role` from semantic [`Theme`] tokens and
/// [`EffectSettings`] (`FX11`).
///
/// Respects `effects.enabled == false` (collapsing to opaque fill, zero blur, zero frost,
/// zero top highlight, square `0` corners, and zero shadow elevation).
pub fn resolve_glass_chrome(
    theme: &Theme,
    effects: &EffectSettings,
    role: ChromeSurfaceRole,
    scale_milli: u32,
) -> GlassChromeSpec {
    let scale_milli = sanitize_scale_milli(scale_milli);
    let scale = scale_factor_from_milli(scale_milli);
    let scale_f = scale_milli as f32 / DEFAULT_CHROME_SCALE_MILLI as f32;
    let metrics = theme.metrics.sanitized();
    let surfaces = &theme.palette.surfaces;
    let borders = &theme.palette.borders;
    let accent = theme.resolve_accent();

    let (base_surface, base_border, logical_radius, opacity_scale, shadow_weight) = match role {
        ChromeSurfaceRole::PanelBar => (
            surfaces.panel,
            borders.divider,
            metrics.corner_radius as f32,
            1.0_f32,
            0.65_f32,
        ),
        ChromeSurfaceRole::PopupSheet => (
            surfaces.popup,
            borders.default,
            metrics.dialog_radius() as f32,
            1.0,
            1.0,
        ),
        ChromeSurfaceRole::Tile => (
            surfaces.card,
            borders.subtle,
            metrics.card_radius() as f32,
            0.72,
            0.40,
        ),
        ChromeSurfaceRole::Pill => (
            surfaces.elevated,
            borders.default,
            if metrics.corner_radius <= 0.0 {
                0.0
            } else {
                MAX_CORNER_RADIUS_OVERRIDE_PX
            },
            1.0,
            0.35,
        ),
        ChromeSurfaceRole::DialogSurface => (
            surfaces.elevated,
            borders.default,
            metrics.dialog_radius() as f32,
            0.92,
            1.25,
        ),
        ChromeSurfaceRole::ProgressTrack => (
            surfaces.inset,
            borders.subtle,
            if metrics.corner_radius <= 0.0 {
                0.0
            } else {
                MAX_CORNER_RADIUS_OVERRIDE_PX
            },
            1.0,
            0.0,
        ),
        ChromeSurfaceRole::ProgressFill => (
            accent.base,
            accent.active,
            if metrics.corner_radius <= 0.0 {
                0.0
            } else {
                MAX_CORNER_RADIUS_OVERRIDE_PX
            },
            1.0,
            0.0,
        ),
    };

    let fr = effects.effective_frost();
    let frost_pole = if theme.variant.is_dark() {
        surfaces.elevated.mix(ThemeColor::WHITE, 0.18)
    } else {
        ThemeColor::WHITE
    };
    let (frost_tint, frost_tint_strength, frost_diffusion) = if fr.needs_frost_pass() {
        (
            fr.resolve_surface_fill(base_surface, frost_pole),
            fr.effective_tint_strength(),
            fr.effective_intensity(),
        )
    } else {
        (base_surface, 0.0, 0.0)
    };

    let tr = effects.effective_transparency();
    let samples_backdrop = role.supports_backdrop_translucency() && tr.should_sample_backdrop();
    let background = if samples_backdrop {
        let effective_alpha = (tr.effective_opacity() * opacity_scale).clamp(0.0, 1.0);
        let alpha_u8 = (effective_alpha * 255.0).round().clamp(0.0, 255.0) as u8;
        frost_tint.with_alpha(alpha_u8)
    } else {
        frost_tint.with_alpha(u8::MAX)
    };

    let bl = effects.effective_blur();
    let (blur_radius_px, blur_passes) = if samples_backdrop && bl.needs_blur_pass() {
        let px = bl.effective_device_radius_px(scale).round().max(0.0) as u32;
        (px, if px > 0 { bl.effective_passes() } else { 0 })
    } else {
        (0, 0)
    };

    let bh = effects.effective_border_highlights();
    let rf = effects.effective_reflections();
    let border_width_px = if metrics.border_width <= 0.0 {
        0
    } else {
        (metrics.border_width as f32 * scale_f).round().max(1.0) as u32
    };
    let border = if let Some(rim) = bh.resolve_rim_color(base_surface) {
        base_border.mix(rim, f64::from((bh.effective_brightness() * 0.45).clamp(0.0, 1.0)))
    } else {
        base_border
    };
    let top_highlight_alpha = if bh.needs_rim_pass() {
        (bh.effective_brightness() * 184.0).round().clamp(1.0, 255.0) as u8
    } else if rf.needs_reflection_pass() {
        (rf.effective_brightness() * rf.effective_strength() * 96.0)
            .round()
            .clamp(1.0, 255.0) as u8
    } else {
        0
    };

    let corner_radius_px = if !effects.effective_rounded_corners() {
        0
    } else {
        effects
            .effective_corners()
            .resolve_radius_px(logical_radius, scale)
    };

    let sh = effects.effective_shadows();
    let (shadow_radius_px, shadow_offset_px, shadow_alpha) =
        if sh.needs_shadow_pass() && shadow_weight > 0.0 {
            let radius = (sh.effective_radius_px() * shadow_weight * scale_f)
                .round()
                .max(0.0) as u32;
            let (ox, oy) = sh.effective_offset();
            let offset = (
                (ox * shadow_weight * scale_f).round() as i32,
                (oy * shadow_weight * scale_f).round() as i32,
            );
            let alpha = (sh.effective_strength() * shadow_weight.min(1.0) * 160.0)
                .round()
                .clamp(0.0, 255.0) as u8;
            (radius, offset, alpha)
        } else {
            (0, (0, 0), 0)
        };

    GlassChromeSpec {
        role,
        scale_milli,
        background,
        frost_tint,
        frost_tint_strength,
        frost_diffusion,
        samples_backdrop,
        blur_radius_px,
        blur_passes,
        border,
        border_width_px,
        top_highlight_alpha,
        corner_radius_px,
        shadow_radius_px,
        shadow_offset_px,
        shadow_alpha,
    }
}

/// Resolved device-scaled capsule/pill parameters derived from [`Theme`] and [`EffectSettings`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PillChromeSpec {
    pub variant: PillVariant,
    pub state: ChromeInteractionState,
    pub scale_milli: u32,
    pub background: ThemeColor,
    pub gradient_top: ThemeColor,
    pub gradient_bottom: ThemeColor,
    pub has_gradient: bool,
    pub border: ThemeColor,
    pub border_width_px: u32,
    pub text: ThemeColor,
    pub focus_ring: Option<FunctionalFocusOutline>,
    pub specular_alpha: u8,
    pub glow_color: ThemeColor,
    pub glow_radius_px: u32,
    pub glow_alpha: u8,
    pub pill_radius_px: u32,
}

/// Resolve device-scaled pill chrome parameters for `(variant, state)` from [`Theme`] roles and
/// [`EffectSettings`] (`FX11`).
///
/// Collapses `gradient_top` and `gradient_bottom` to the midpoint solid `background` when
/// gradients are Off, zeroes `specular_alpha` when reflections are Off, zeroes `pill_radius_px`
/// when rounded corners are Off, and preserves functional keyboard `focus_ring` when `Focused`.
pub fn resolve_pill_chrome(
    theme: &Theme,
    effects: &EffectSettings,
    variant: PillVariant,
    state: ChromeInteractionState,
    scale_milli: u32,
) -> PillChromeSpec {
    let scale_milli = sanitize_scale_milli(scale_milli);
    let scale = scale_factor_from_milli(scale_milli);
    let scale_f = scale_milli as f32 / DEFAULT_CHROME_SCALE_MILLI as f32;
    let metrics = theme.metrics.sanitized();
    let surfaces = &theme.palette.surfaces;
    let text_tokens = &theme.palette.text;
    let borders = &theme.palette.borders;
    let status = &theme.palette.status;
    let accent = theme.resolve_accent();

    let border_width_px = if metrics.border_width <= 0.0 {
        0
    } else {
        (metrics.border_width as f32 * scale_f).round().max(1.0) as u32
    };
    let pill_radius_px = if !effects.effective_rounded_corners() || metrics.corner_radius <= 0.0 {
        0
    } else {
        effects
            .effective_corners()
            .resolve_radius_px(MAX_CORNER_RADIUS_OVERRIDE_PX, scale)
    };

    if state == ChromeInteractionState::Disabled {
        let flat = surfaces.window.with_alpha(u8::MAX);
        return PillChromeSpec {
            variant,
            state,
            scale_milli,
            background: flat,
            gradient_top: flat,
            gradient_bottom: flat,
            has_gradient: false,
            border: borders.subtle,
            border_width_px,
            text: text_tokens.disabled.with_alpha(u8::MAX),
            focus_ring: None,
            specular_alpha: 0,
            glow_color: ThemeColor::TRANSPARENT,
            glow_radius_px: 0,
            glow_alpha: 0,
            pill_radius_px,
        };
    }

    let hv = effects.effective_hover();
    let hover_t = f64::from(hv.effective_strength());

    let (seed_fill, mut border, raw_text, glow_color, base_glow_weight, base_spec_weight) =
        match variant {
            PillVariant::Neutral => {
                let (fill, bdr, txt) = match state {
                    ChromeInteractionState::Hovered if hv.needs_hover_pass() => {
                        let target_bdr = if hv.use_accent_tint {
                            accent.hover
                        } else {
                            borders.strong
                        };
                        (
                            hv.resolve_hover_fill(theme, surfaces.elevated),
                            borders.default.mix(target_bdr, hover_t),
                            text_tokens.primary,
                        )
                    }
                    ChromeInteractionState::Pressed => (
                        surfaces.inset.mix(accent.soft, 0.35),
                        accent.active,
                        text_tokens.primary,
                    ),
                    ChromeInteractionState::Selected => {
                        (accent.soft, accent.active, accent.on_soft)
                    }
                    _ => (surfaces.elevated, borders.default, text_tokens.primary),
                };
                let gw = match state {
                    ChromeInteractionState::Hovered | ChromeInteractionState::Selected => 0.45_f32,
                    ChromeInteractionState::Focused => 0.35,
                    _ => 0.0,
                };
                (fill, bdr, txt, accent.hover, gw, 0.56_f32)
            }
            PillVariant::Accent => {
                let (fill, bdr) = match state {
                    ChromeInteractionState::Hovered if hv.needs_hover_pass() => {
                        (accent.base.mix(accent.hover, hover_t), accent.base)
                    }
                    ChromeInteractionState::Pressed | ChromeInteractionState::Selected => {
                        (accent.active, accent.active)
                    }
                    _ => (accent.base, accent.active),
                };
                let gw = match state {
                    ChromeInteractionState::Hovered | ChromeInteractionState::Selected => 0.72,
                    ChromeInteractionState::Focused => 0.60,
                    ChromeInteractionState::Pressed => 0.48,
                    _ => 0.36,
                };
                (fill, bdr, accent.on_accent, accent.hover, gw, 0.72)
            }
            PillVariant::ActiveIndicator => {
                let (fill, bdr) = match state {
                    ChromeInteractionState::Hovered if hv.needs_hover_pass() => (
                        accent.base.mix(accent.hover, hover_t),
                        accent.hover.mix(ThemeColor::WHITE, 0.20),
                    ),
                    ChromeInteractionState::Pressed => (accent.active, accent.base),
                    _ => (accent.base, accent.hover),
                };
                let gw = match state {
                    ChromeInteractionState::Hovered => 1.0,
                    ChromeInteractionState::Focused | ChromeInteractionState::Selected => 0.90,
                    ChromeInteractionState::Pressed => 0.75,
                    _ => 0.82,
                };
                (
                    fill,
                    bdr,
                    accent.on_accent,
                    accent.hover.mix(ThemeColor::WHITE, 0.32),
                    gw,
                    0.88,
                )
            }
            PillVariant::Destructive => {
                let dest = status.destructive;
                let on_dest = readable_on(dest);
                let dark_dest = dest.mix(ThemeColor::BLACK, 0.20);
                let (fill, bdr) = match state {
                    ChromeInteractionState::Hovered if hv.needs_hover_pass() => {
                        let lighter = dest.mix(ThemeColor::WHITE, 0.16);
                        (dest.mix(lighter, hover_t), dest)
                    }
                    ChromeInteractionState::Pressed | ChromeInteractionState::Selected => {
                        (dest.mix(ThemeColor::BLACK, 0.18), dest.mix(ThemeColor::BLACK, 0.28))
                    }
                    _ => (dest, dark_dest),
                };
                let gw = match state {
                    ChromeInteractionState::Hovered | ChromeInteractionState::Selected => 0.68,
                    ChromeInteractionState::Focused => 0.55,
                    ChromeInteractionState::Pressed => 0.45,
                    _ => 0.32,
                };
                (
                    fill,
                    bdr,
                    on_dest,
                    dest.mix(ThemeColor::WHITE, 0.28),
                    gw,
                    0.72,
                )
            }
        };

    let focused = state == ChromeInteractionState::Focused;
    if focused {
        border = borders.focus_ring;
    }
    let focus_ring = effects
        .effective_border_highlights()
        .resolve_focus_outline(theme, focused);

    let (top_lift, bottom_shade) = if theme.variant.is_dark() {
        (0.14, 0.16)
    } else {
        (0.16, 0.12)
    };
    let raw_top = seed_fill.mix(ThemeColor::WHITE, top_lift).with_alpha(u8::MAX);
    let raw_bottom = seed_fill
        .mix(ThemeColor::BLACK, bottom_shade)
        .with_alpha(u8::MAX);
    let stops = [
        GradientStop::new(0.0, raw_top),
        GradientStop::new(1.0, raw_bottom),
    ];
    let gr = effects.effective_gradients();
    let midpoint = gr.resolve_solid_fallback(&stops).with_alpha(u8::MAX);
    let (gradient_top, gradient_bottom, has_gradient) = if gr.needs_gradient_pass() {
        let resolved = gr.resolve_gradient_stops(&stops);
        let top = resolved[0].color.with_alpha(u8::MAX);
        let bottom = resolved[resolved.len() - 1].color.with_alpha(u8::MAX);
        (top, bottom, top != bottom)
    } else {
        (midpoint, midpoint, false)
    };

    let text = effects.effective_transparency().resolve_text_color(raw_text);

    let rf = effects.effective_reflections();
    let specular_alpha = if rf.needs_reflection_pass() {
        let state_mod = match state {
            ChromeInteractionState::Hovered => 1.12_f32,
            ChromeInteractionState::Pressed => 0.65,
            _ => 1.0,
        };
        (base_spec_weight
            * state_mod
            * rf.effective_brightness()
            * rf.effective_strength()
            * 220.0)
            .round()
            .clamp(1.0, 255.0) as u8
    } else {
        0
    };

    let gl = effects.effective_glow();
    let (glow_radius_px, glow_alpha) = if gl.needs_glow_pass() && base_glow_weight > 0.0 {
        let radius = gl.effective_device_spread_px(scale).round().max(1.0) as u32;
        let alpha = (gl.effective_intensity() * base_glow_weight * 180.0)
            .round()
            .clamp(1.0, 255.0) as u8;
        (radius, alpha)
    } else {
        (0, 0)
    };

    PillChromeSpec {
        variant,
        state,
        scale_milli,
        background: midpoint,
        gradient_top,
        gradient_bottom,
        has_gradient,
        border,
        border_width_px,
        text,
        focus_ring,
        specular_alpha,
        glow_color,
        glow_radius_px,
        glow_alpha,
        pill_radius_px,
    }
}

/// Resolved device-scaled progress track, fill, border, and reflection glint specification (`FX11`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProgressChromeSpec {
    pub scale_milli: u32,
    pub fraction: f32,
    pub track_bg: ThemeColor,
    pub track_border: ThemeColor,
    pub fill_bg: ThemeColor,
    pub fill_gradient_top: ThemeColor,
    pub fill_gradient_bottom: ThemeColor,
    pub has_fill_gradient: bool,
    pub fill_border: ThemeColor,
    pub border_width_px: u32,
    pub track_height_px: u32,
    pub corner_radius_px: u32,
    pub glint_center: Option<f32>,
    pub glint_width_fraction: f32,
    pub glint_alpha: u8,
}

impl ProgressChromeSpec {
    /// Compute the clamped device-pixel fill width for `total_width_px`.
    pub fn fill_width_px(&self, total_width_px: u32) -> u32 {
        if self.fraction <= 0.0 || total_width_px == 0 {
            0
        } else {
            ((total_width_px as f32 * self.fraction).round() as u32).clamp(1, total_width_px)
        }
    }

    /// Compute the clipped `(x_offset_px, width_px)` glint band within `fill_width_px`.
    pub fn glint_band_px(&self, fill_width_px: u32) -> Option<(u32, u32)> {
        let center = self.glint_center?;
        if self.glint_alpha == 0 || fill_width_px == 0 || self.glint_width_fraction <= 0.0 {
            return None;
        }
        let band_w = ((fill_width_px as f32 * self.glint_width_fraction).round() as i32).max(1);
        let travel = fill_width_px as i32 + band_w;
        let left = (center * travel as f32).round() as i32 - band_w;
        let start = left.max(0) as u32;
        let end = (left + band_w).clamp(0, fill_width_px as i32) as u32;
        (end > start).then_some((start, end - start))
    }
}

/// Resolve progress track, fill, border, and specular glint geometry & colors (`FX11`).
///
/// `fraction` is clamped to `[0.0, 1.0]` (`NaN` / negative values clamp to `0.0`, `+Inf` / `> 1.0`
/// clamp to `1.0`). Specular glint is suppressed automatically whenever `glint_phase` is `None`,
/// `fraction == 0.0`, or reflections are disabled.
pub fn resolve_progress_chrome(
    theme: &Theme,
    effects: &EffectSettings,
    fraction: f32,
    glint_phase: Option<f32>,
    scale_milli: u32,
) -> ProgressChromeSpec {
    let scale_milli = sanitize_scale_milli(scale_milli);
    let scale = scale_factor_from_milli(scale_milli);
    let scale_f = scale_milli as f32 / DEFAULT_CHROME_SCALE_MILLI as f32;
    let clamped_fraction = if fraction.is_finite() {
        let f = fraction.clamp(0.0, 1.0);
        if f == 0.0 { 0.0 } else { f }
    } else if fraction.is_sign_positive() && fraction.is_infinite() {
        1.0
    } else {
        0.0
    };

    let metrics = theme.metrics.sanitized();
    let surfaces = &theme.palette.surfaces;
    let borders = &theme.palette.borders;
    let accent = theme.resolve_accent();

    let border_width_px = if metrics.border_width <= 0.0 {
        0
    } else {
        (metrics.border_width as f32 * scale_f).round().max(1.0) as u32
    };
    let track_height_px = (10.0 * metrics.effective_spacing_factor() as f32 * scale_f)
        .round()
        .max(4.0) as u32;
    let corner_radius_px = if !effects.effective_rounded_corners() || metrics.corner_radius <= 0.0 {
        0
    } else {
        match effects.effective_corners().custom_radius_px {
            Some(custom) => effects.effective_corners().resolve_radius_px(custom, scale),
            None => track_height_px.div_ceil(2),
        }
    };

    let raw_top = accent.hover.with_alpha(u8::MAX);
    let raw_bottom = accent.active.with_alpha(u8::MAX);
    let stops = [
        GradientStop::new(0.0, raw_top),
        GradientStop::new(1.0, raw_bottom),
    ];
    let gr = effects.effective_gradients();
    let midpoint = gr.resolve_solid_fallback(&stops).with_alpha(u8::MAX);
    let (fill_gradient_top, fill_gradient_bottom, has_fill_gradient) = if gr.needs_gradient_pass() {
        let resolved = gr.resolve_gradient_stops(&stops);
        let top = resolved[0].color.with_alpha(u8::MAX);
        let bottom = resolved[resolved.len() - 1].color.with_alpha(u8::MAX);
        (top, bottom, top != bottom)
    } else {
        (midpoint, midpoint, false)
    };

    let rf = effects.effective_reflections();
    let (glint_center, glint_width_fraction, glint_alpha) = match glint_phase {
        Some(phase) if phase.is_finite() && clamped_fraction > 0.0 && rf.needs_reflection_pass() => {
            let p = phase.clamp(0.0, 1.0);
            let alpha = (rf.effective_brightness() * rf.effective_strength() * 140.0)
                .round()
                .clamp(1.0, 255.0) as u8;
            (Some(if p == 0.0 { 0.0 } else { p }), 0.35, alpha)
        }
        _ => (None, 0.0, 0),
    };

    ProgressChromeSpec {
        scale_milli,
        fraction: clamped_fraction,
        track_bg: surfaces.inset.with_alpha(u8::MAX),
        track_border: borders.subtle.with_alpha(u8::MAX),
        fill_bg: midpoint,
        fill_gradient_top,
        fill_gradient_bottom,
        has_fill_gradient,
        fill_border: accent.active.with_alpha(u8::MAX),
        border_width_px,
        track_height_px,
        corner_radius_px,
        glint_center,
        glint_width_fraction,
        glint_alpha,
    }
}

// ============================================================================
// FX11 — Shared CPU Chrome Box Rasterizer (`render_chrome_box`)
// ============================================================================

fn scale_pixel_alpha(pixel: RgbaPixel, coverage: f32) -> RgbaPixel {
    let alpha = (f32::from(pixel.alpha) * coverage.clamp(0.0, 1.0))
        .round()
        .clamp(0.0, 255.0) as u8;
    RgbaPixel::new(pixel.red, pixel.green, pixel.blue, alpha)
}

fn rounded_inset_distance(px: f32, py: f32, wf: f32, hf: f32, r: f32) -> f32 {
    let dx = (px - wf * 0.5).abs() - wf * 0.5 + r;
    let dy = (py - hf * 0.5).abs() - hf * 0.5 + r;
    if dx <= 0.0 || dy <= 0.0 {
        r - dx.max(dy)
    } else {
        r - (dx * dx + dy * dy).sqrt()
    }
}

/// Rasterize an anti-aliased rounded or square chrome box onto a [`CpuSurface`] (`FX11`).
///
/// Accepts either [`ThemeColor`] or [`RgbaPixel`] for `spec_fill` and `border`. When
/// `corner_radius_px == 0`, uses fast integer rectangle fills with crisp square corners.
pub fn render_chrome_box(
    spec_fill: impl Into<RgbaPixel>,
    border: impl Into<RgbaPixel>,
    corner_radius_px: u32,
    highlight_alpha: u8,
    width: u32,
    height: u32,
) -> ToolkitResult<CpuSurface> {
    let dims = PixelDimensions::new(width, height)?;
    let fill_px: RgbaPixel = spec_fill.into();
    let border_px: RgbaPixel = border.into();
    let clamped_r = corner_radius_px.min(width / 2).min(height / 2);

    if clamped_r == 0 {
        let mut surface = CpuSurface::new(dims, fill_px)?;
        if border_px.alpha > 0 {
            if width <= 2 || height <= 2 {
                surface.composite_rect(dims.bounds(), border_px);
            } else {
                surface.composite_rect(PixelRect::new(0, 0, width, 1)?, border_px);
                surface.composite_rect(
                    PixelRect::new(0, i64::from(height - 1), width, 1)?,
                    border_px,
                );
                surface.composite_rect(PixelRect::new(0, 1, 1, height - 2)?, border_px);
                surface.composite_rect(
                    PixelRect::new(i64::from(width - 1), 1, 1, height - 2)?,
                    border_px,
                );
            }
        }
        if highlight_alpha > 0 {
            let hi = RgbaPixel::new(u8::MAX, u8::MAX, u8::MAX, highlight_alpha);
            let inset_x = u32::from(border_px.alpha > 0 && width > 2);
            let hi_y = u32::from(border_px.alpha > 0 && height > 2);
            let hi_w = width.saturating_sub(inset_x * 2);
            if hi_w > 0 && hi_y < height {
                surface.composite_rect(
                    PixelRect::new(i64::from(inset_x), i64::from(hi_y), hi_w, 1)?,
                    hi,
                );
            }
        }
        return Ok(surface);
    }

    let mut surface = CpuSurface::new(dims, RgbaPixel::TRANSPARENT)?;
    let wf = width as f32;
    let hf = height as f32;
    let rf = clamped_r as f32;
    let margin = (clamped_r + 3).min(width / 2);
    let inner_hi_center = if border_px.alpha > 0 { 1.5_f32 } else { 0.5_f32 };
    let hi_band_limit = (rf + 2.0).min(hf * 0.5).max(2.0);

    for y in 0..height {
        let py = y as f32 + 0.5;
        let in_middle_rows = y >= clamped_r + 2 && y + clamped_r + 2 < height;
        let fast_span = if in_middle_rows && width > margin * 2 {
            Some((margin, width - margin))
        } else {
            None
        };

        if let Some((x0, x1)) = fast_span
            && let Some(row) = surface.row_mut(x0, y, (x1 - x0) as usize)
        {
            row.fill(fill_px);
        }

        let top_falloff = if highlight_alpha > 0 && py <= hi_band_limit {
            1.0 - (py / hi_band_limit).clamp(0.0, 1.0)
        } else {
            0.0
        };

        let mut x = 0;
        while x < width {
            if let Some((x0, x1)) = fast_span
                && x == x0
            {
                x = x1;
                continue;
            }
            let px = x as f32 + 0.5;
            let d = rounded_inset_distance(px, py, wf, hf, rf);
            let outer_cov = (d + 0.5).clamp(0.0, 1.0);
            if outer_cov > 0.0 {
                let mut color = fill_px;
                if top_falloff > 0.0 {
                    let ring = (1.0 - (d - inner_hi_center).abs()).clamp(0.0, 1.0);
                    let hi_weight = ring * top_falloff;
                    if hi_weight > 0.0 {
                        let hi = RgbaPixel::new(
                            u8::MAX,
                            u8::MAX,
                            u8::MAX,
                            (f32::from(highlight_alpha) * hi_weight).round() as u8,
                        );
                        color = hi.source_over(color);
                    }
                }
                if border_px.alpha > 0 {
                    let border_cov = (1.5 - d).clamp(0.0, 1.0);
                    if border_cov > 0.0 {
                        let edge_px = scale_pixel_alpha(border_px, border_cov);
                        color = edge_px.source_over(color);
                    }
                }
                let final_px = scale_pixel_alpha(color, outer_cov);
                if final_px.alpha > 0 {
                    surface.set_pixel(x, y, final_px)?;
                }
            }
            x += 1;
        }
    }

    Ok(surface)
}

// ============================================================================
// FX36 — Bounded Deterministic LRU Effect & Surface Cache
// ============================================================================

/// Composite key identifying a rasterized chrome surface across theme, scale, backdrop,
/// renderer backend, effective visual effects, surface role, geometry, and variant state (`FX36`).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct ChromeCacheKey {
    pub theme_hash: u64,
    pub scale_milli: u32,
    pub backdrop_hash: u64,
    pub is_gpu: bool,
    pub effects: EffectCacheKey,
    pub role: ChromeSurfaceRole,
    pub width: u32,
    pub height: u32,
    pub variant_bits: u32,
    pub depends_on_backdrop: bool,
}

impl ChromeCacheKey {
    /// Canonicalize `scale_milli` and collapse `backdrop_hash` to `0` whenever
    /// `!depends_on_backdrop`, ensuring opaque pills/buttons/progress bars continue hitting cache
    /// across wallpaper or backdrop updates.
    pub fn normalized(mut self) -> Self {
        self.scale_milli = sanitize_scale_milli(self.scale_milli);
        if !self.depends_on_backdrop {
            self.backdrop_hash = 0;
        }
        self
    }
}

/// Residency and hit/miss/eviction/invalidation counters for [`ChromeSurfaceCache`] (`FX36`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ChromeCacheStats {
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
    pub invalidations: u64,
    pub resident_entries: usize,
    pub resident_bytes: usize,
}

#[derive(Clone, Debug)]
struct CachedChromeSurface {
    surface: Arc<CpuSurface>,
    byte_size: usize,
    lru_seq: u64,
}

/// Compute the RGBA pixel buffer footprint in bytes for `surface`.
pub const fn chrome_surface_bytes(surface: &CpuSurface) -> usize {
    (surface.dimensions().pixel_count() as usize).saturating_mul(RGBA_CHANNEL_COUNT)
}

/// Bounded deterministic LRU cache for rasterized chrome surfaces (`FX36`).
///
/// Enforces both `max_entries` (default `96`) and `max_bytes` (default `32 MiB`) budgets,
/// and supports targeted invalidation by backdrop, theme, display scale, effect key, or renderer.
#[derive(Debug)]
pub struct ChromeSurfaceCache {
    max_entries: usize,
    max_bytes: usize,
    resident_bytes: usize,
    next_seq: u64,
    entries: HashMap<ChromeCacheKey, CachedChromeSurface>,
    lru_order: BTreeMap<u64, ChromeCacheKey>,
    hits: u64,
    misses: u64,
    evictions: u64,
    invalidations: u64,
}

impl Default for ChromeSurfaceCache {
    fn default() -> Self {
        Self::new()
    }
}

impl ChromeSurfaceCache {
    /// Create a cache with default bounds (`96` entries, `32 MiB`).
    pub fn new() -> Self {
        Self::with_limits(DEFAULT_CHROME_CACHE_MAX_ENTRIES, DEFAULT_CHROME_CACHE_MAX_BYTES)
    }

    /// Create a cache with custom entry-count and byte-budget limits.
    pub fn with_limits(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            max_entries,
            max_bytes,
            resident_bytes: 0,
            next_seq: 1,
            entries: HashMap::new(),
            lru_order: BTreeMap::new(),
            hits: 0,
            misses: 0,
            evictions: 0,
            invalidations: 0,
        }
    }

    pub const fn max_entries(&self) -> usize {
        self.max_entries
    }

    pub const fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub const fn resident_bytes(&self) -> usize {
        self.resident_bytes
    }

    /// Snapshot cumulative cache statistics and current residency.
    pub fn stats(&self) -> ChromeCacheStats {
        ChromeCacheStats {
            hits: self.hits,
            misses: self.misses,
            evictions: self.evictions,
            invalidations: self.invalidations,
            resident_entries: self.entries.len(),
            resident_bytes: self.resident_bytes,
        }
    }

    /// Adjust `max_entries` and `max_bytes`, immediately evicting least-recently-used entries if
    /// current residency exceeds the new bounds.
    pub fn set_limits(&mut self, max_entries: usize, max_bytes: usize) {
        self.max_entries = max_entries;
        self.max_bytes = max_bytes;
        self.evict_to_fit(0);
    }

    /// Check whether `key` is currently resident without mutating LRU order or hit counters.
    pub fn contains(&self, key: &ChromeCacheKey) -> bool {
        self.entries.contains_key(&key.normalized())
    }

    /// Fetch `key` if resident, touching its LRU position and incrementing `hits`.
    pub fn get(&mut self, key: &ChromeCacheKey) -> Option<Arc<CpuSurface>> {
        let norm = key.normalized();
        let seq = self.alloc_seq();
        let entry = self.entries.get_mut(&norm)?;
        let old_seq = entry.lru_seq;
        entry.lru_seq = seq;
        let surface = entry.surface.clone();
        self.lru_order.remove(&old_seq);
        self.lru_order.insert(seq, norm);
        self.hits = self.hits.saturating_add(1);
        Some(surface)
    }

    /// Look up `key` (touching LRU order on hit) or invoke `render` once on miss, inserting the
    /// resulting surface while enforcing `max_entries` and `max_bytes`.
    pub fn get_or_render(
        &mut self,
        key: ChromeCacheKey,
        render: impl FnOnce() -> ToolkitResult<CpuSurface>,
    ) -> ToolkitResult<Arc<CpuSurface>> {
        let norm = key.normalized();
        if let Some(hit) = self.get(&norm) {
            return Ok(hit);
        }
        self.misses = self.misses.saturating_add(1);
        let rendered = render()?;
        let byte_size = chrome_surface_bytes(&rendered);
        let shared = Arc::new(rendered);

        if self.max_entries == 0 || byte_size > self.max_bytes {
            return Ok(shared);
        }

        self.evict_to_fit(byte_size);
        let seq = self.alloc_seq();
        self.lru_order.insert(seq, norm);
        self.entries.insert(
            norm,
            CachedChromeSurface {
                surface: shared.clone(),
                byte_size,
                lru_seq: seq,
            },
        );
        self.resident_bytes = self.resident_bytes.saturating_add(byte_size);
        Ok(shared)
    }

    /// Evict ONLY entries with `depends_on_backdrop == true` whose `backdrop_hash != new_backdrop_hash`.
    /// Opaque pills, tiles, buttons, and progress surfaces remain resident (`FX36`).
    pub fn invalidate_backdrop(&mut self, new_backdrop_hash: u64) -> usize {
        self.invalidate_matching(|key| {
            key.depends_on_backdrop && key.backdrop_hash != new_backdrop_hash
        })
    }

    /// Evict all entries rendered under a theme hash other than `new_theme_hash`.
    pub fn invalidate_theme(&mut self, new_theme_hash: u64) -> usize {
        self.invalidate_matching(|key| key.theme_hash != new_theme_hash)
    }

    /// Evict all entries rendered at a display scale other than `new_scale_milli`.
    pub fn invalidate_scale(&mut self, new_scale_milli: u32) -> usize {
        let target = sanitize_scale_milli(new_scale_milli);
        self.invalidate_matching(|key| key.scale_milli != target)
    }

    /// Evict all entries rendered with an [`EffectCacheKey`] other than `new_effects`.
    pub fn invalidate_effects(&mut self, new_effects: EffectCacheKey) -> usize {
        self.invalidate_matching(|key| key.effects != new_effects)
    }

    /// Evict all entries rendered for a different CPU/GPU backend flag (`key.is_gpu != is_gpu`).
    pub fn invalidate_renderer(&mut self, is_gpu: bool) -> usize {
        self.invalidate_matching(|key| key.is_gpu != is_gpu)
    }

    /// Clear every resident entry and record the count in `invalidations`.
    pub fn clear(&mut self) -> usize {
        let removed = self.entries.len();
        self.entries.clear();
        self.lru_order.clear();
        self.resident_bytes = 0;
        self.invalidations = self.invalidations.saturating_add(removed as u64);
        removed
    }

    fn alloc_seq(&mut self) -> u64 {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        seq
    }

    fn evict_to_fit(&mut self, incoming_bytes: usize) {
        while !self.entries.is_empty()
            && (self.entries.len() >= self.max_entries
                || self.entries.len() > self.max_entries
                || self.resident_bytes.saturating_add(incoming_bytes) > self.max_bytes)
        {
            if incoming_bytes == 0
                && self.entries.len() <= self.max_entries
                && self.resident_bytes <= self.max_bytes
            {
                break;
            }
            let Some((_, oldest_key)) = self.lru_order.pop_first() else {
                break;
            };
            if let Some(removed) = self.entries.remove(&oldest_key) {
                self.resident_bytes = self.resident_bytes.saturating_sub(removed.byte_size);
                self.evictions = self.evictions.saturating_add(1);
            }
        }
    }

    fn invalidate_matching(&mut self, mut predicate: impl FnMut(&ChromeCacheKey) -> bool) -> usize {
        let doomed: Vec<(u64, ChromeCacheKey)> = self
            .lru_order
            .iter()
            .filter_map(|(&seq, &key)| predicate(&key).then_some((seq, key)))
            .collect();
        let count = doomed.len();
        for (seq, key) in doomed {
            self.lru_order.remove(&seq);
            if let Some(removed) = self.entries.remove(&key) {
                self.resident_bytes = self.resident_bytes.saturating_sub(removed.byte_size);
            }
        }
        self.invalidations = self.invalidations.saturating_add(count as u64);
        count
    }
}

impl From<ToolkitError> for ChromeCacheStats {
    fn from(_: ToolkitError) -> Self {
        Self::default()
    }
}

// ============================================================================
// Unit Tests (`FX11` + `FX36`)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects::{
        BlurBackdropSource, BlurEffect, BlurQuality, CornerEffect, EffectRendererMode, FrostEffect,
        GlowEffect, GradientEffect, HoverEffect, ReflectionEffect, ShadowEffect,
        TransparencyEffect,
    };
    use crate::error::ErrorKind;
    use crate::theme::AccentColor;
    use std::cell::Cell;

    fn sample_key(
        theme: &Theme,
        effects: &EffectSettings,
        scale_milli: u32,
        backdrop_hash: u64,
        role: ChromeSurfaceRole,
        (width, height): (u32, u32),
        depends_on_backdrop: bool,
    ) -> ChromeCacheKey {
        let scale = scale_factor_from_milli(scale_milli);
        ChromeCacheKey {
            theme_hash: hash_theme(theme),
            scale_milli,
            backdrop_hash,
            is_gpu: false,
            effects: effects.cache_key(scale, EffectRendererMode::Cpu),
            role,
            width,
            height,
            variant_bits: u32::from(role.code()),
            depends_on_backdrop,
        }
    }

    #[test]
    fn warm_reopen_hits_cache_with_zero_rerenders() {
        let theme = Theme::light();
        let effects = EffectSettings::full();
        let mut cache = ChromeSurfaceCache::new();
        assert_eq!(cache.max_entries(), 96);
        assert_eq!(cache.max_bytes(), 32 * 1024 * 1024);

        let popup_spec =
            resolve_glass_chrome(&theme, &effects, ChromeSurfaceRole::PopupSheet, 1_000);
        let pill_spec = resolve_pill_chrome(
            &theme,
            &effects,
            PillVariant::ActiveIndicator,
            ChromeInteractionState::Selected,
            1_000,
        );
        let popup_key = sample_key(
            &theme,
            &effects,
            1_000,
            0xABCD_1234,
            ChromeSurfaceRole::PopupSheet,
            (240, 160),
            true,
        );
        let pill_key = sample_key(
            &theme,
            &effects,
            1_000,
            0xABCD_1234,
            ChromeSurfaceRole::Pill,
            (112, 38),
            false,
        );

        let render_calls = Cell::new(0_u32);
        let first_popup = cache
            .get_or_render(popup_key, || {
                render_calls.set(render_calls.get() + 1);
                render_chrome_box(
                    popup_spec.background,
                    popup_spec.border,
                    popup_spec.corner_radius_px,
                    popup_spec.top_highlight_alpha,
                    240,
                    160,
                )
            })
            .unwrap();
        let first_pill = cache
            .get_or_render(pill_key, || {
                render_calls.set(render_calls.get() + 1);
                render_chrome_box(
                    pill_spec.background,
                    pill_spec.border,
                    pill_spec.pill_radius_px,
                    pill_spec.specular_alpha,
                    112,
                    38,
                )
            })
            .unwrap();
        assert_eq!(render_calls.get(), 2);

        // Simulate popup close + warm re-open: zero re-renders and pointer-identical Arcs.
        render_calls.set(0);
        for _ in 0..5 {
            let warm_popup = cache
                .get_or_render(popup_key, || {
                    render_calls.set(render_calls.get() + 1);
                    unreachable!("warm popup re-open must not re-render");
                })
                .unwrap();
            let warm_pill = cache
                .get_or_render(pill_key, || {
                    render_calls.set(render_calls.get() + 1);
                    unreachable!("warm pill re-open must not re-render");
                })
                .unwrap();
            assert!(Arc::ptr_eq(&first_popup, &warm_popup));
            assert!(Arc::ptr_eq(&first_pill, &warm_pill));
        }
        assert_eq!(render_calls.get(), 0);
        let stats = cache.stats();
        assert_eq!(stats.misses, 2);
        assert_eq!(stats.hits, 10);
        assert_eq!(stats.evictions, 0);
        assert_eq!(stats.resident_entries, 2);
    }

    #[test]
    fn targeted_backdrop_invalidation_preserves_opaque_pill_and_progress_entries() {
        let theme = Theme::dark().with_accent(AccentColor::TEAL);
        let effects = EffectSettings::full();
        let mut cache = ChromeSurfaceCache::new();

        let backdrop_sheet_old = sample_key(
            &theme,
            &effects,
            1_000,
            101,
            ChromeSurfaceRole::PopupSheet,
            (120, 80),
            true,
        );
        let backdrop_panel_new = sample_key(
            &theme,
            &effects,
            1_000,
            202,
            ChromeSurfaceRole::PanelBar,
            (120, 32),
            true,
        );
        let opaque_pill = sample_key(
            &theme,
            &effects,
            1_000,
            101,
            ChromeSurfaceRole::Pill,
            (96, 36),
            false,
        );
        let opaque_progress = sample_key(
            &theme,
            &effects,
            1_000,
            101,
            ChromeSurfaceRole::ProgressFill,
            (140, 12),
            false,
        );

        for key in [
            backdrop_sheet_old,
            backdrop_panel_new,
            opaque_pill,
            opaque_progress,
        ] {
            cache
                .get_or_render(key, || {
                    render_chrome_box(
                        ThemeColor::rgb(40, 90, 140),
                        ThemeColor::rgb(80, 130, 180),
                        6,
                        64,
                        key.width,
                        key.height,
                    )
                })
                .unwrap();
        }
        assert_eq!(cache.len(), 4);

        // Switching backdrop to hash 202 evicts ONLY backdrop_sheet_old (hash 101, depends_on_backdrop=true).
        let evicted = cache.invalidate_backdrop(202);
        assert_eq!(evicted, 1);
        assert!(!cache.contains(&backdrop_sheet_old));
        assert!(cache.contains(&backdrop_panel_new));
        assert!(cache.contains(&opaque_pill));
        assert!(cache.contains(&opaque_progress));

        // Even when queried with the new backdrop hash 202, opaque entries still hit without re-rendering!
        let mut opaque_pill_after = opaque_pill;
        opaque_pill_after.backdrop_hash = 202;
        let rerendered = Cell::new(false);
        cache
            .get_or_render(opaque_pill_after, || {
                rerendered.set(true);
                render_chrome_box(ThemeColor::BLACK, ThemeColor::WHITE, 0, 0, 96, 36)
            })
            .unwrap();
        assert!(!rerendered.get());
        assert_eq!(cache.stats().invalidations, 1);
    }

    #[test]
    fn lru_entry_and_byte_budget_eviction_across_scale_switches() {
        let theme = Theme::light();
        let effects = EffectSettings::balanced();

        // Each 100x50 surface consumes 100 * 50 * 4 = 20_000 bytes.
        // Cap byte budget to 50_000 bytes (at most 2 surfaces resident at once) and 3 entries.
        let mut byte_bounded = ChromeSurfaceCache::with_limits(3, 50_000);
        let scales = [1_000_u32, 1_250, 1_500, 2_000];
        let keys: Vec<ChromeCacheKey> = scales
            .iter()
            .map(|&s| {
                sample_key(
                    &theme,
                    &effects,
                    s,
                    0,
                    ChromeSurfaceRole::Tile,
                    (100, 50),
                    false,
                )
            })
            .collect();

        // Insert 100% and 125% (40_000 bytes <= 50_000 bytes).
        for &k in &keys[..2] {
            byte_bounded
                .get_or_render(k, || {
                    render_chrome_box(ThemeColor::WHITE, ThemeColor::BLACK, 8, 40, 100, 50)
                })
                .unwrap();
        }
        assert_eq!(byte_bounded.len(), 2);
        assert_eq!(byte_bounded.resident_bytes(), 40_000);

        // Touch 100% so 125% becomes the least-recently-used entry.
        assert!(byte_bounded.get(&keys[0]).is_some());

        // Insert 150% -> exceeds 50_000 bytes, must deterministically evict 125% (keeping 100% and 150%).
        byte_bounded
            .get_or_render(keys[2], || {
                render_chrome_box(ThemeColor::WHITE, ThemeColor::BLACK, 12, 40, 100, 50)
            })
            .unwrap();
        assert!(byte_bounded.contains(&keys[0]));
        assert!(!byte_bounded.contains(&keys[1]));
        assert!(byte_bounded.contains(&keys[2]));
        assert!(byte_bounded.resident_bytes() <= 50_000);

        // Insert 200% -> evicts 100%, keeping 150% and 200%.
        byte_bounded
            .get_or_render(keys[3], || {
                render_chrome_box(ThemeColor::WHITE, ThemeColor::BLACK, 16, 40, 100, 50)
            })
            .unwrap();
        assert!(!byte_bounded.contains(&keys[0]));
        assert!(byte_bounded.contains(&keys[2]));
        assert!(byte_bounded.contains(&keys[3]));
        assert_eq!(byte_bounded.stats().evictions, 2);

        // Entry-count eviction check when byte budget is ample.
        let mut entry_bounded = ChromeSurfaceCache::with_limits(2, 4 * 1024 * 1024);
        for &k in &keys {
            entry_bounded
                .get_or_render(k, || {
                    render_chrome_box(ThemeColor::WHITE, ThemeColor::BLACK, 4, 0, 16, 16)
                })
                .unwrap();
            assert!(entry_bounded.len() <= 2);
        }
        assert!(!entry_bounded.contains(&keys[0]));
        assert!(!entry_bounded.contains(&keys[1]));
        assert!(entry_bounded.contains(&keys[2]));
        assert!(entry_bounded.contains(&keys[3]));
        assert_eq!(entry_bounded.stats().evictions, 2);
    }

    #[test]
    fn master_off_collapses_effect_cache_key_and_zeroes_chrome_effects() {
        let theme = Theme::dark().with_accent(AccentColor::VIOLET);
        let custom_a = EffectSettings::full()
            .with_transparency(TransparencyEffect::new(true, 0.55))
            .with_blur(BlurEffect::new(
                true,
                48.0,
                BlurQuality::High,
                BlurBackdropSource::LiveBackdrop,
            ))
            .with_frost(FrostEffect::new(true, 0.90, 0.70))
            .with_reflections(ReflectionEffect::new(true, 0.95, 0.90))
            .with_shadows(ShadowEffect::new(true, 32.0, 4.0, 8.0, 0.85))
            .with_gradients(GradientEffect::new(true, 0.85, 135.0))
            .with_corners(CornerEffect::new(true, Some(18.0)))
            .with_glow(GlowEffect::new(true, 0.95, 36.0))
            .with_hover(HoverEffect::new(true, 0.80, true))
            .with_enabled(false);
        let custom_b = EffectSettings::balanced()
            .with_corners(CornerEffect::new(true, Some(6.0)))
            .with_enabled(false);

        let scale = scale_factor_from_milli(1_500);
        let key_a = custom_a.cache_key(scale, EffectRendererMode::Cpu);
        let key_b = custom_b.cache_key(scale, EffectRendererMode::Cpu);
        assert_eq!(key_a, key_b);
        assert!(key_a.is_all_off());

        let glass = resolve_glass_chrome(&theme, &custom_a, ChromeSurfaceRole::PopupSheet, 1_500);
        assert_eq!(glass.corner_radius_px, 0);
        assert_eq!(glass.blur_radius_px, 0);
        assert_eq!(glass.blur_passes, 0);
        assert_eq!(glass.frost_tint_strength, 0.0);
        assert_eq!(glass.frost_diffusion, 0.0);
        assert_eq!(glass.top_highlight_alpha, 0);
        assert_eq!(glass.shadow_radius_px, 0);
        assert_eq!(glass.shadow_alpha, 0);
        assert!(!glass.samples_backdrop);
        assert_eq!(glass.background.pixel().alpha, u8::MAX);

        let pill = resolve_pill_chrome(
            &theme,
            &custom_a,
            PillVariant::Accent,
            ChromeInteractionState::Focused,
            1_500,
        );
        assert_eq!(pill.pill_radius_px, 0);
        assert!(!pill.has_gradient);
        assert_eq!(pill.gradient_top, pill.background);
        assert_eq!(pill.gradient_bottom, pill.background);
        assert_eq!(pill.specular_alpha, 0);
        assert_eq!(pill.glow_radius_px, 0);
        assert_eq!(pill.glow_alpha, 0);
        // Functional focus ring must remain active even when master effects are Off (`FX19`).
        assert!(pill.focus_ring.is_some());

        let progress = resolve_progress_chrome(&theme, &custom_a, 0.65, Some(0.4), 1_500);
        assert_eq!(progress.corner_radius_px, 0);
        assert!(!progress.has_fill_gradient);
        assert_eq!(progress.fill_gradient_top, progress.fill_bg);
        assert_eq!(progress.fill_gradient_bottom, progress.fill_bg);
        assert_eq!(progress.glint_center, None);
        assert_eq!(progress.glint_alpha, 0);
    }

    #[test]
    fn theme_tokens_propagate_across_glass_pill_and_progress_specs() {
        let effects = EffectSettings::full();
        let light_blue = Theme::light().with_accent(AccentColor::BLUE);
        let dark_amber = Theme::dark().with_accent(AccentColor::AMBER);

        let glass_light =
            resolve_glass_chrome(&light_blue, &effects, ChromeSurfaceRole::PanelBar, 1_000);
        let glass_dark =
            resolve_glass_chrome(&dark_amber, &effects, ChromeSurfaceRole::PanelBar, 2_000);
        assert_ne!(glass_light.background, glass_dark.background);
        assert_ne!(glass_light.border, glass_dark.border);
        assert!(glass_dark.corner_radius_px > glass_light.corner_radius_px);
        assert!(glass_dark.blur_radius_px > glass_light.blur_radius_px);

        let pill_blue = resolve_pill_chrome(
            &light_blue,
            &effects,
            PillVariant::Accent,
            ChromeInteractionState::Normal,
            1_000,
        );
        let pill_amber = resolve_pill_chrome(
            &dark_amber,
            &effects,
            PillVariant::Accent,
            ChromeInteractionState::Normal,
            1_000,
        );
        let pill_destructive = resolve_pill_chrome(
            &dark_amber,
            &effects,
            PillVariant::Destructive,
            ChromeInteractionState::Normal,
            1_000,
        );
        assert_ne!(pill_blue.background, pill_amber.background);
        assert_ne!(pill_amber.background, pill_destructive.background);
        assert!(pill_blue.has_gradient);
        assert!(pill_blue.specular_alpha > 0);
        assert!(pill_blue.glow_radius_px > 0);
        assert_eq!(pill_blue.text.pixel().alpha, u8::MAX);

        let prog_clamped_low = resolve_progress_chrome(&light_blue, &effects, -0.5, Some(0.5), 1_000);
        let prog_clamped_high =
            resolve_progress_chrome(&dark_amber, &effects, 1.75, Some(0.5), 2_000);
        assert_eq!(prog_clamped_low.fraction, 0.0);
        assert_eq!(prog_clamped_low.fill_width_px(200), 0);
        assert_eq!(prog_clamped_low.glint_center, None);
        assert_eq!(prog_clamped_high.fraction, 1.0);
        assert_eq!(prog_clamped_high.fill_width_px(200), 200);
        assert_eq!(prog_clamped_high.track_bg, dark_amber.palette.surfaces.inset);
        assert_ne!(prog_clamped_low.fill_bg, prog_clamped_high.fill_bg);
        assert!(prog_clamped_high.glint_band_px(200).is_some());
    }

    #[test]
    fn targeted_theme_scale_effects_and_renderer_invalidations_evict_precisely() {
        let light = Theme::light();
        let dark = Theme::dark();
        let fx_full = EffectSettings::full();
        let fx_min = EffectSettings::minimal();
        let mut cache = ChromeSurfaceCache::new();

        let k_base = sample_key(
            &light,
            &fx_full,
            1_000,
            0,
            ChromeSurfaceRole::Pill,
            (80, 32),
            false,
        );
        let mut k_dark = k_base;
        k_dark.theme_hash = hash_theme(&dark);
        let mut k_scale = k_base;
        k_scale.scale_milli = 2_000;
        let mut k_fx = k_base;
        k_fx.effects = fx_min.cache_key(ScaleFactor::default(), EffectRendererMode::Cpu);
        let mut k_gpu = k_base;
        k_gpu.is_gpu = true;

        for key in [k_base, k_dark, k_scale, k_fx, k_gpu] {
            cache
                .get_or_render(key, || {
                    render_chrome_box(ThemeColor::WHITE, ThemeColor::BLACK, 4, 32, 80, 32)
                })
                .unwrap();
        }
        assert_eq!(cache.len(), 5);

        // Renderer switch to CPU (`is_gpu == false`) evicts only `k_gpu`.
        assert_eq!(cache.invalidate_renderer(false), 1);
        assert!(!cache.contains(&k_gpu));
        assert_eq!(cache.len(), 4);

        // Scale switch to 1000 evicts only `k_scale`.
        assert_eq!(cache.invalidate_scale(1_000), 1);
        assert!(!cache.contains(&k_scale));
        assert_eq!(cache.len(), 3);

        // Effects update to `fx_full` evicts only `k_fx`.
        assert_eq!(cache.invalidate_effects(k_base.effects), 1);
        assert!(!cache.contains(&k_fx));
        assert_eq!(cache.len(), 2);

        // Theme switch to `light` evicts only `k_dark`, leaving `k_base` untouched.
        assert_eq!(cache.invalidate_theme(k_base.theme_hash), 1);
        assert!(!cache.contains(&k_dark));
        assert!(cache.contains(&k_base));
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn render_chrome_box_handles_rounded_square_and_invalid_dimensions() {
        let err = render_chrome_box(ThemeColor::WHITE, ThemeColor::BLACK, 8, 0, 0, 24).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::InvalidGeometry);

        let fill = ThemeColor::rgb(30, 100, 200);
        let border = ThemeColor::rgb(10, 40, 90);

        // Square corners (`corner_radius_px == 0`) keep outer corner pixels opaque.
        let square = render_chrome_box(fill, border, 0, 90, 40, 24).unwrap();
        assert_eq!(square.pixel(0, 0), Some(border.pixel()));
        assert_eq!(square.pixel(20, 12), Some(fill.pixel()));
        // Top inner highlight row (`y = 1`) is brighter than the interior fill.
        assert!(square.pixel(20, 1).unwrap().red > fill.pixel().red);

        // Rounded corners (`corner_radius_px == 10`) leave the exterior corner `(0, 0)` transparent.
        let rounded = render_chrome_box(fill, border, 10, 90, 40, 24).unwrap();
        assert_eq!(rounded.pixel(0, 0).unwrap().alpha, 0);
        assert_eq!(rounded.pixel(20, 12), Some(fill.pixel()));
    }
}
