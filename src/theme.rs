//! Module: hex_toolkit::theme
//! Purpose: Own centralized semantic theme tokens, accent contrast derivation, shape/density
//! metrics, generated CSS rules, and event-driven live `StyleEngine` invalidation.
//! Architecture: `Theme` is the single source of truth for Light and Dark toolkit
//! presets, independent accent/shape/density/typography inputs, direct Rust paint colors
//! (`ThemeColor` / `RgbaPixel` / `ProfiledColor` / `GdkRgba`), and a managed `CssProvider`
//! stylesheet bound to `GdkScreen`s or `StyleContext`s with zero periodic file polling.

#![deny(unsafe_code)]

use crate::color::{GdkRgba, ProfiledColor, RgbProfile};
use crate::css::{CssProvider, CssStylesheet};
use crate::error::{ToolkitError, ToolkitResult};
use crate::gdk_desktop::GdkScreen;
use crate::scaling::ScaleFactor;
use crate::style_context::{
    StyleContext, StyleEnvironment, StyleProviderId, StyleScreenProviderId,
};
use crate::surface::RgbaPixel;
use std::cell::{Cell, RefCell};
use std::fmt::{self, Write as _};
use std::ops::Deref;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{OnceLock, RwLock};

/// Default priority of `StyleEngine`'s managed `CssProvider` (above `APPLICATION = 600`,
/// below user overrides at `800`).
pub const THEME_PROVIDER_PRIORITY: u32 = 620;
/// Minimum accessible interactive hit-target dimension in logical pixels (`FX09`).
pub const MIN_ACCESSIBLE_HIT_TARGET_PX: i32 = 28;
/// Maximum clamped logical corner radius (`0.0` produces square corners for `FX18`).
pub const MAX_THEME_CORNER_RADIUS_PX: f64 = 24.0;

/// Straight sRGB theme color bridging direct Rust painters (`RgbaPixel`, `ProfiledColor`,
/// `GdkRgba`) and generated `@define-color` CSS tokens without rounding drift.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ThemeColor(pub RgbaPixel);

impl std::hash::Hash for ThemeColor {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        [self.0.red, self.0.green, self.0.blue, self.0.alpha].hash(state);
    }
}

impl ThemeColor {
    pub const TRANSPARENT: Self = Self(RgbaPixel::TRANSPARENT);
    pub const BLACK: Self = Self(RgbaPixel::BLACK);
    pub const WHITE: Self = Self(RgbaPixel::WHITE);

    pub const fn rgb(red: u8, green: u8, blue: u8) -> Self { Self(RgbaPixel::new(red, green, blue, u8::MAX)) }
    pub const fn rgba(red: u8, green: u8, blue: u8, alpha: u8) -> Self { Self(RgbaPixel::new(red, green, blue, alpha)) }
    pub const fn from_hex(rgb24: u32) -> Self { Self::rgb((rgb24 >> 16) as u8, (rgb24 >> 8) as u8, rgb24 as u8) }
    pub const fn from_hex_rgba(rgba32: u32) -> Self {
        Self::rgba((rgba32 >> 24) as u8, (rgba32 >> 16) as u8, (rgba32 >> 8) as u8, rgba32 as u8)
    }
    pub const fn from_pixel(pixel: RgbaPixel) -> Self { Self(pixel) }
    pub const fn pixel(self) -> RgbaPixel { self.0 }
    pub const fn with_alpha(self, alpha: u8) -> Self { Self::rgba(self.0.red, self.0.green, self.0.blue, alpha) }
    pub fn profiled(self) -> ProfiledColor { ProfiledColor::from_pixel(self.0, RgbProfile::Srgb) }
    pub fn profiled_in(self, profile: RgbProfile) -> ProfiledColor { self.profiled().convert(profile).color }

    pub fn gdk_rgba(self) -> GdkRgba {
        let [r, g, b] = self.profiled().channels();
        GdkRgba::new(r, g, b, f64::from(self.0.alpha) / 255.0)
    }

    pub fn mix(self, other: Self, factor: f64) -> Self {
        let t = clamp_finite(factor, 0.0, 0.0, 1.0);
        let ch = |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round().clamp(0.0, 255.0) as u8;
        Self::rgba(ch(self.0.red, other.0.red), ch(self.0.green, other.0.green), ch(self.0.blue, other.0.blue), ch(self.0.alpha, other.0.alpha))
    }

    /// WCAG 2.1 linearized relative luminance in `[0.0, 1.0]`.
    pub fn relative_luminance(self) -> f64 {
        let lin = |c: u8| {
            let s = f64::from(c) / 255.0;
            if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * lin(self.0.red) + 0.7152 * lin(self.0.green) + 0.0722 * lin(self.0.blue)
    }

    /// WCAG 2.1 contrast ratio in `[1.0, 21.0]`.
    pub fn contrast_ratio(self, other: Self) -> f64 {
        let (l1, l2) = (self.relative_luminance(), other.relative_luminance());
        (l1.max(l2) + 0.05) / (l1.min(l2) + 0.05)
    }

    /// Lossless CSS hex representation (`#rrggbb` or `#rrggbbaa`).
    pub fn to_css(self) -> String {
        let RgbaPixel { red: r, green: g, blue: b, alpha: a } = self.0;
        if a == u8::MAX { format!("#{r:02x}{g:02x}{b:02x}") } else { format!("#{r:02x}{g:02x}{b:02x}{a:02x}") }
    }
}

impl Deref for ThemeColor {
    type Target = RgbaPixel;
    fn deref(&self) -> &Self::Target { &self.0 }
}

impl fmt::Display for ThemeColor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(&self.to_css()) }
}

impl From<RgbaPixel> for ThemeColor { fn from(p: RgbaPixel) -> Self { Self(p) } }
impl From<ThemeColor> for RgbaPixel { fn from(c: ThemeColor) -> Self { c.0 } }
impl From<ThemeColor> for ProfiledColor { fn from(c: ThemeColor) -> Self { c.profiled() } }
impl From<ProfiledColor> for ThemeColor { fn from(c: ProfiledColor) -> Self { Self(c.convert(RgbProfile::Srgb).color.to_pixel()) } }
impl From<ThemeColor> for GdkRgba { fn from(c: ThemeColor) -> Self { c.gdk_rgba() } }
impl From<GdkRgba> for ThemeColor {
    fn from(rgba: GdkRgba) -> Self {
        let b = |v: f64| (clamp_finite(v, 0.0, 0.0, 1.0) * 255.0).round() as u8;
        Self::rgba(b(rgba.red), b(rgba.green), b(rgba.blue), b(rgba.alpha))
    }
}

/// Built-in two-choice toolkit theme variant (`Light` and `Dark`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum ThemeVariant {
    #[default]
    Light,
    Dark,
}

impl ThemeVariant {
    pub const ALL: [Self; 2] = [Self::Light, Self::Dark];
    pub const fn label(self) -> &'static str { match self { Self::Light => "Light", Self::Dark => "Dark" } }
    pub const fn slug(self) -> &'static str { match self { Self::Light => "light", Self::Dark => "dark" } }
    pub const fn is_dark(self) -> bool { matches!(self, Self::Dark) }

    pub fn parse(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "light" | "classic-light" | "classic_light" | "classic light" => Some(Self::Light),
            "dark" | "classic-dark" | "classic_dark" | "classic dark" => Some(Self::Dark),
            _ => None,
        }
    }
}

/// Named semantic surface tokens (`FX06`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ThemeSurfaces {
    pub canvas: ThemeColor,
    pub window: ThemeColor,
    pub panel: ThemeColor,
    pub popup: ThemeColor,
    pub card: ThemeColor,
    pub inset: ThemeColor,
    pub elevated: ThemeColor,
    pub overlay: ThemeColor,
}

/// Named semantic text tokens (`FX06`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ThemeText {
    pub primary: ThemeColor,
    pub secondary: ThemeColor,
    pub muted: ThemeColor,
    pub disabled: ThemeColor,
    pub on_accent: ThemeColor,
}

/// Named semantic border and divider tokens (`FX06`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ThemeBorders {
    pub subtle: ThemeColor,
    pub default: ThemeColor,
    pub strong: ThemeColor,
    pub focus_ring: ThemeColor,
    pub divider: ThemeColor,
}

/// Semantic status tokens kept visually distinct from user accent colors (`FX06`, `FX07`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ThemeStatus {
    pub warning: ThemeColor,
    pub warning_bg: ThemeColor,
    pub destructive: ThemeColor,
    pub destructive_bg: ThemeColor,
    pub success: ThemeColor,
    pub success_bg: ThemeColor,
}

/// Complete semantic color palette for a theme preset or application override.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Default)]
pub struct ThemePalette {
    pub surfaces: ThemeSurfaces,
    pub text: ThemeText,
    pub borders: ThemeBorders,
    pub status: ThemeStatus,
}

impl Default for ThemeSurfaces { fn default() -> Self { ThemePalette::light().surfaces } }
impl Default for ThemeText { fn default() -> Self { ThemePalette::light().text } }
impl Default for ThemeBorders { fn default() -> Self { ThemePalette::light().borders } }
impl Default for ThemeStatus { fn default() -> Self { ThemePalette::light().status } }

impl ThemePalette {
    /// Default neutral Light toolkit palette.
    pub const fn light() -> Self {
        const fn h(v: u32) -> ThemeColor { ThemeColor::from_hex(v) }
        Self {
            surfaces: ThemeSurfaces {
                canvas: h(0xf2f3f6), window: h(0xfafafb), panel: h(0xefeff4), popup: h(0xffffff),
                card: h(0xffffff), inset: h(0xffffff), elevated: h(0xf4f4f8), overlay: ThemeColor::rgba(18, 20, 32, 82),
            },
            text: ThemeText {
                primary: h(0x17202e), secondary: h(0x565966), muted: h(0x6e7280), disabled: h(0x9a9da8), on_accent: ThemeColor::WHITE,
            },
            borders: ThemeBorders {
                subtle: h(0xeaeaf0), default: h(0xcfd1d8), strong: h(0x8e919c), focus_ring: h(0x0066cc), divider: h(0xdcdde3),
            },
            status: ThemeStatus {
                warning: h(0x9f4f00), warning_bg: h(0xfff3d8), destructive: h(0xb81838),
                destructive_bg: h(0xfde8ee), success: h(0x167947), success_bg: h(0xe2f7ec),
            },
        }
    }

    /// Default neutral Dark toolkit palette.
    pub const fn dark() -> Self {
        const fn h(v: u32) -> ThemeColor { ThemeColor::from_hex(v) }
        Self {
            surfaces: ThemeSurfaces {
                canvas: h(0x111526), window: h(0x171b2b), panel: h(0x1d2236), popup: h(0x21273d),
                card: h(0x232940), inset: h(0x131725), elevated: h(0x2a314c), overlay: ThemeColor::rgba(5, 7, 15, 148),
            },
            text: ThemeText {
                primary: h(0xf2f4fa), secondary: h(0xb8bfd4), muted: h(0x8e96b0), disabled: h(0x666e88), on_accent: ThemeColor::WHITE,
            },
            borders: ThemeBorders {
                subtle: h(0x2b324b), default: h(0x3b4362), strong: h(0x5b668a), focus_ring: h(0x4da3ff), divider: h(0x313854),
            },
            status: ThemeStatus {
                warning: h(0xf5a623), warning_bg: h(0x3b2a10), destructive: h(0xff5c77),
                destructive_bg: h(0x411724), success: h(0x3dd68c), success_bg: h(0x123826),
            },
        }
    }

    pub const fn for_variant(variant: ThemeVariant) -> Self {
        match variant { ThemeVariant::Light => Self::light(), ThemeVariant::Dark => Self::dark() }
    }
}

/// Independent accent input color with generic sRGB color presets.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct AccentColor {
    base: ThemeColor,
}

/// Auto-derived accessible accent state ramp.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResolvedAccent {
    pub base: ThemeColor,
    pub hover: ThemeColor,
    pub active: ThemeColor,
    pub soft: ThemeColor,
    pub soft_hover: ThemeColor,
    pub focus_ring: ThemeColor,
    pub on_accent: ThemeColor,
    pub on_soft: ThemeColor,
}

impl AccentColor {
    pub const BLUE: Self = Self::from_hex(0x0066cc);
    pub const ROSE: Self = Self::from_hex(0xc1186c);
    pub const VIOLET: Self = Self::from_hex(0x6343ae);
    pub const CRIMSON: Self = Self::from_hex(0xcb1156);
    pub const TEAL: Self = Self::from_hex(0x0e7c86);
    pub const AMBER: Self = Self::from_hex(0xc96a00);

    pub const fn new(base: ThemeColor) -> Self { Self { base: base.with_alpha(u8::MAX) } }
    pub const fn from_rgb(red: u8, green: u8, blue: u8) -> Self { Self::new(ThemeColor::rgb(red, green, blue)) }
    pub const fn from_hex(rgb24: u32) -> Self { Self::new(ThemeColor::from_hex(rgb24)) }
    pub const fn base(self) -> ThemeColor { self.base }

    /// Resolve hover, active, soft selection tint, accessible focus ring (`>= 3:1`), and
    /// WCAG AA `on_accent` / `on_soft` foregrounds (`>= 4.5:1`) for `variant` and `surface_bg`.
    pub fn resolve(self, variant: ThemeVariant, surface_bg: ThemeColor) -> ResolvedAccent {
        let base = self.base.with_alpha(u8::MAX);
        let (hover, active, soft_mix, hover_mix) = match variant {
            ThemeVariant::Light => (base.mix(ThemeColor::WHITE, 0.14), base.mix(ThemeColor::BLACK, 0.18), 0.18, 0.10),
            ThemeVariant::Dark => (base.mix(ThemeColor::WHITE, 0.22), base.mix(ThemeColor::BLACK, 0.16), 0.28, 0.16),
        };
        let bg = surface_bg.with_alpha(u8::MAX);
        let (soft, soft_hover) = (bg.mix(base, soft_mix), bg.mix(base, hover_mix));
        ResolvedAccent {
            base, hover, active, soft, soft_hover,
            focus_ring: ensure_contrast_against(base, bg, variant, 3.1),
            on_accent: readable_foreground(base),
            on_soft: readable_foreground(soft),
        }
    }
}

impl Default for AccentColor { fn default() -> Self { Self::BLUE } }

fn readable_foreground(bg: ThemeColor) -> ThemeColor {
    const DARK_INK: ThemeColor = ThemeColor::from_hex(0x04050a);
    if ThemeColor::WHITE.contrast_ratio(bg) >= DARK_INK.contrast_ratio(bg) { ThemeColor::WHITE } else { DARK_INK }
}

fn ensure_contrast_against(color: ThemeColor, surface: ThemeColor, variant: ThemeVariant, min_ratio: f64) -> ThemeColor {
    if color.contrast_ratio(surface) >= min_ratio { return color; }
    let pole = if variant.is_dark() { ThemeColor::WHITE } else { ThemeColor::from_hex(0x080a12) };
    for step in 1..=16 {
        let candidate = color.mix(pole, f64::from(step) / 16.0);
        if candidate.contrast_ratio(surface) >= min_ratio { return candidate; }
    }
    readable_foreground(surface)
}

/// Shared typography tokens (`FX06`).
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeTypography {
    pub font_family: String,
    pub base_size_pt: f64,
    pub title_size_pt: f64,
    pub mono_family: String,
}

impl ThemeTypography {
    pub fn sanitized(mut self) -> Self {
        self.font_family = sanitize_font_family(&self.font_family, "Sans");
        self.mono_family = sanitize_font_family(&self.mono_family, "Monospace");
        self.base_size_pt = clamp_finite(self.base_size_pt, 11.0, 6.0, 48.0);
        self.title_size_pt = clamp_finite(self.title_size_pt, 15.0, self.base_size_pt, 72.0);
        self
    }

    pub fn base_size_px(&self, dpi: f64) -> f64 { self.base_size_pt * clamp_finite(dpi, 96.0, 36.0, 768.0) / 72.0 }
    pub fn title_size_px(&self, dpi: f64) -> f64 { self.title_size_pt * clamp_finite(dpi, 96.0, 36.0, 768.0) / 72.0 }
}

impl Default for ThemeTypography {
    fn default() -> Self {
        Self { font_family: "Sans".to_owned(), base_size_pt: 11.0, title_size_pt: 15.0, mono_family: "Monospace".to_owned() }
    }
}

/// Layout density mode (`FX09`).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum ThemeDensity {
    #[default]
    Regular,
    Compact,
}

impl ThemeDensity {
    pub const fn factor(self) -> f64 { match self { Self::Regular => 1.0, Self::Compact => 0.78 } }
    pub const fn min_hit_target_px(self) -> i32 { match self { Self::Regular => 32, Self::Compact => MIN_ACCESSIBLE_HIT_TARGET_PX } }
}

/// Shape, border width, focus outline, and density metrics in logical pixels (`FX09`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThemeMetrics {
    pub corner_radius: f64,
    pub border_width: f64,
    pub focus_ring_width: f64,
    pub focus_ring_offset: f64,
    pub density: ThemeDensity,
    pub spacing_scale: f64,
    pub min_hit_target: i32,
}

/// Device-scaled physical metrics computed once without double-rounding (`FX09`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScaledThemeMetrics {
    pub scale_factor: f64,
    pub corner_radius_px: f64,
    pub card_radius_px: f64,
    pub dialog_radius_px: f64,
    pub border_width_px: f64,
    pub focus_ring_width_px: f64,
    pub focus_ring_offset_px: f64,
    pub control_padding_v_px: i32,
    pub control_padding_h_px: i32,
    pub row_spacing_px: i32,
    pub section_padding_px: i32,
    pub logical_min_hit_target: i32,
    pub min_hit_target_px: i32,
}

impl ThemeMetrics {
    pub const fn regular() -> Self {
        Self { corner_radius: 8.0, border_width: 1.0, focus_ring_width: 2.0, focus_ring_offset: 1.0, density: ThemeDensity::Regular, spacing_scale: 1.0, min_hit_target: 32 }
    }
    pub const fn compact() -> Self { Self { density: ThemeDensity::Compact, min_hit_target: MIN_ACCESSIBLE_HIT_TARGET_PX, ..Self::regular() } }

    pub fn sanitized(self) -> Self {
        Self {
            corner_radius: clamp_finite(self.corner_radius, 8.0, 0.0, MAX_THEME_CORNER_RADIUS_PX),
            border_width: clamp_finite(self.border_width, 1.0, 0.0, 6.0),
            focus_ring_width: clamp_finite(self.focus_ring_width, 2.0, 1.0, 6.0),
            focus_ring_offset: clamp_finite(self.focus_ring_offset, 1.0, -4.0, 8.0),
            density: self.density,
            spacing_scale: clamp_finite(self.spacing_scale, 1.0, 0.65, 2.0),
            min_hit_target: self.min_hit_target.max(self.density.min_hit_target_px()).max(MIN_ACCESSIBLE_HIT_TARGET_PX),
        }
    }

    pub fn with_corner_radius(mut self, corner_radius: f64) -> Self { self.corner_radius = corner_radius; self.sanitized() }
    pub fn with_border_width(mut self, border_width: f64) -> Self { self.border_width = border_width; self.sanitized() }
    pub fn with_focus_ring_width(mut self, focus_ring_width: f64) -> Self { self.focus_ring_width = focus_ring_width; self.sanitized() }
    pub fn with_density(mut self, density: ThemeDensity) -> Self { self.density = density; self.min_hit_target = density.min_hit_target_px(); self.sanitized() }
    pub fn with_spacing_scale(mut self, spacing_scale: f64) -> Self { self.spacing_scale = spacing_scale; self.sanitized() }
    pub fn effective_spacing_factor(&self) -> f64 { let s = self.sanitized(); s.density.factor() * s.spacing_scale }
    pub fn card_radius(&self) -> f64 { let r = self.sanitized().corner_radius; if r <= 0.0 { 0.0 } else { (r * 1.25).min(28.0) } }
    pub fn dialog_radius(&self) -> f64 { let r = self.sanitized().corner_radius; if r <= 0.0 { 0.0 } else { (r * 1.75).min(32.0) } }
    pub fn control_padding_v(&self) -> i32 { (6.0 * self.effective_spacing_factor()).round().max(3.0) as i32 }
    pub fn control_padding_h(&self) -> i32 {
        let s = self.sanitized();
        ((12.0 * self.effective_spacing_factor()).round().max(6.0) as i32).max((s.corner_radius * 0.5).ceil() as i32 + 2)
    }
    pub fn row_spacing(&self) -> i32 { (8.0 * self.effective_spacing_factor()).round().max(4.0) as i32 }
    pub fn section_padding(&self) -> i32 { (16.0 * self.effective_spacing_factor()).round().max(8.0) as i32 }

    /// Accessible minimum interactive outer box dimension in logical pixels (`>= 28`).
    pub fn effective_hit_target(&self) -> i32 {
        let s = self.sanitized();
        s.min_hit_target.max(s.density.min_hit_target_px()).max(MIN_ACCESSIBLE_HIT_TARGET_PX).max((2.0 * s.border_width.round()) as i32 + 20)
    }

    pub fn css_content_min_height(&self) -> i32 {
        let insets = 2 * self.control_padding_v() + 2 * (self.sanitized().border_width.round() as i32);
        (self.effective_hit_target() - insets).max(16)
    }

    pub fn css_content_min_width(&self) -> i32 {
        let insets = 2 * self.control_padding_h() + 2 * (self.sanitized().border_width.round() as i32);
        (self.effective_hit_target() - insets).max(0)
    }

    /// Scale logical sizes once to device pixels while preserving accessible hit targets (`FX09`).
    pub fn scaled(&self, scale_factor: f64) -> ScaledThemeMetrics {
        let s = self.sanitized();
        let scale = clamp_finite(scale_factor, 1.0, 0.25, 16.0);
        let factor = s.density.factor() * s.spacing_scale * scale;
        let logical_hit = self.effective_hit_target();
        let min_hit_px = ((f64::from(logical_hit) * scale).round() as i32)
            .max((f64::from(MIN_ACCESSIBLE_HIT_TARGET_PX) * scale).ceil() as i32)
            .max(1);
        let corner_px = s.corner_radius * scale;
        let pad_h_base = (12.0 * factor).round().max((6.0 * scale).round()) as i32;
        let pad_h_clear = (corner_px * 0.5).ceil() as i32 + (2.0 * scale).round() as i32;
        ScaledThemeMetrics {
            scale_factor: scale,
            corner_radius_px: corner_px,
            card_radius_px: self.card_radius() * scale,
            dialog_radius_px: self.dialog_radius() * scale,
            border_width_px: if s.border_width <= 0.0 { 0.0 } else { (s.border_width * scale).max(1.0) },
            focus_ring_width_px: (s.focus_ring_width * scale).max(1.0),
            focus_ring_offset_px: s.focus_ring_offset * scale,
            control_padding_v_px: (6.0 * factor).round().max((3.0 * scale).round()) as i32,
            control_padding_h_px: pad_h_base.max(pad_h_clear),
            row_spacing_px: (8.0 * factor).round().max((4.0 * scale).round()) as i32,
            section_padding_px: (16.0 * factor).round().max((8.0 * scale).round()) as i32,
            logical_min_hit_target: logical_hit,
            min_hit_target_px: min_hit_px,
        }
    }

    pub fn scaled_for(&self, scale: ScaleFactor) -> ScaledThemeMetrics {
        self.scaled(f64::from(scale.numerator()) / f64::from(scale.denominator()))
    }
}

impl Default for ThemeMetrics { fn default() -> Self { Self::regular() } }

/// Centralized HexTk theme uniting variant, semantic tokens, resolved accent, typography,
/// and shape/density metrics (`FX06`–`FX09`).
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub variant: ThemeVariant,
    pub palette: ThemePalette,
    pub accent: AccentColor,
    pub resolved_accent: ResolvedAccent,
    pub typography: ThemeTypography,
    pub metrics: ThemeMetrics,
}

impl Theme {
    pub(crate) const PROGRESS_SAPPHIRE: ThemeColor = ThemeColor::from_hex(0x255ac3);

    pub fn light() -> Self { Self::build(ThemeVariant::Light, ThemePalette::light(), AccentColor::BLUE, ThemeTypography::default(), ThemeMetrics::regular()) }
    pub fn dark() -> Self { Self::build(ThemeVariant::Dark, ThemePalette::dark(), AccentColor::BLUE, ThemeTypography::default(), ThemeMetrics::regular()) }
    pub fn for_variant(variant: ThemeVariant) -> Self { match variant { ThemeVariant::Light => Self::light(), ThemeVariant::Dark => Self::dark() } }

    fn build(variant: ThemeVariant, mut palette: ThemePalette, accent: AccentColor, typography: ThemeTypography, metrics: ThemeMetrics) -> Self {
        let resolved_accent = accent.resolve(variant, palette.surfaces.window);
        palette.text.on_accent = resolved_accent.on_accent;
        palette.borders.focus_ring = resolved_accent.focus_ring;
        Self { variant, palette, accent, resolved_accent, typography: typography.sanitized(), metrics: metrics.sanitized() }
    }

    pub fn with_variant(self, variant: ThemeVariant) -> Self { Self::build(variant, ThemePalette::for_variant(variant), self.accent, self.typography, self.metrics) }
    pub fn with_palette(self, palette: ThemePalette) -> Self { Self::build(self.variant, palette, self.accent, self.typography, self.metrics) }
    pub fn with_surfaces(mut self, surfaces: ThemeSurfaces) -> Self { self.palette.surfaces = surfaces; Self::build(self.variant, self.palette, self.accent, self.typography, self.metrics) }
    pub fn with_text(mut self, text: ThemeText) -> Self { self.palette.text = text; self.palette.text.on_accent = self.resolved_accent.on_accent; self }
    pub fn with_borders(mut self, borders: ThemeBorders) -> Self { self.palette.borders = borders; self }
    pub fn with_status(mut self, status: ThemeStatus) -> Self { self.palette.status = status; self }
    pub fn with_accent(self, accent: AccentColor) -> Self { Self::build(self.variant, self.palette, accent, self.typography, self.metrics) }
    pub fn with_metrics(mut self, metrics: ThemeMetrics) -> Self { self.metrics = metrics.sanitized(); self }
    pub fn with_density(mut self, density: ThemeDensity) -> Self { self.metrics = self.metrics.with_density(density); self }
    pub fn with_corner_radius(mut self, corner_radius: f64) -> Self { self.metrics = self.metrics.with_corner_radius(corner_radius); self }
    pub fn with_border_width(mut self, border_width: f64) -> Self { self.metrics = self.metrics.with_border_width(border_width); self }
    pub fn with_typography(mut self, typography: ThemeTypography) -> Self { self.typography = typography.sanitized(); self }

    /// Neutral Button fill. Keep raised windows and dialogs independent, and
    /// honor themes that already customize the elevated surface for buttons.
    pub fn button_face(&self) -> ThemeColor {
        let elevated = self.palette.surfaces.elevated;
        if self.variant == ThemeVariant::Light && elevated == ThemePalette::light().surfaces.elevated {
            ThemeColor::from_hex(0xe4e4e9)
        } else {
            elevated
        }
    }

    // Use the same Button tokens in the fallback and settings stylesheets
    // even when no StyleEngine has been attached to the screen.
    pub(crate) fn with_button_defaults(&self, css: &str) -> String {
        format!("@define-color button_face {};\n@define-color border_default {};\n{css}",
            self.button_face(), self.palette.borders.default) + &self.link_button_css()
    }

    fn link_button_css(&self) -> String {
        let ink = |color| ensure_contrast_against(color, self.palette.surfaces.window, self.variant, 4.5);
        let base = self.resolved_accent.base;
        let normal = ink(if self.variant.is_dark() { base.mix(ThemeColor::WHITE, 0.42) }
                        else { self.resolved_accent.active });
        let visited = ink(normal.mix(AccentColor::VIOLET.base(), 0.68));
        let hover = ink(normal.mix(self.palette.text.primary, 0.25));
        let pressed = ink(normal.mix(self.palette.text.primary, 0.52));
        let disabled = self.palette.text.disabled;
        let focus = self.palette.borders.focus_ring;
        format!(r#"
button.link.flat {{ background-color: transparent; background-image: none; border: 1px solid transparent; box-shadow: none; padding: 3px 6px; min-width: 0; min-height: 20px; }}
button.link.flat:focus {{ border-color: {focus}; }}
button.link, button.link label, button.link image {{ color: {normal}; }}
button.link:visited, button.link:visited label, button.link:visited image {{ color: {visited}; }}
button.link:hover, button.link:hover label, button.link:hover image {{ color: {hover}; }}
button.link:active, button.link:active label, button.link:active image {{ color: {pressed}; }}
button.link:disabled, button.link:disabled label, button.link:disabled image {{ color: {disabled}; }}
"#)
    }

    /// Canonical table of all CSS `@define-color` token names and resolved colors.
    pub fn defined_colors(&self) -> [(&'static str, ThemeColor); 38] {
        let (s, t, b, st, a) = (&self.palette.surfaces, &self.palette.text, &self.palette.borders, &self.palette.status, &self.resolved_accent);
        [
            ("surface_canvas", s.canvas), ("surface_window", s.window), ("surface_panel", s.panel), ("surface_popup", s.popup),
            ("surface_card", s.card), ("surface_inset", s.inset), ("surface_elevated", s.elevated), ("surface_overlay", s.overlay),
            ("button_face", self.button_face()),
            ("text_primary", t.primary), ("text_secondary", t.secondary), ("text_muted", t.muted), ("text_disabled", t.disabled),
            ("text_on_accent", t.on_accent), ("border_subtle", b.subtle), ("border_default", b.default), ("border_strong", b.strong),
            ("border_focus_ring", b.focus_ring), ("border_divider", b.divider), ("status_warning", st.warning), ("status_warning_bg", st.warning_bg),
            ("status_destructive", st.destructive), ("status_destructive_bg", st.destructive_bg), ("status_success", st.success),
            ("status_success_bg", st.success_bg), ("accent", a.base), ("accent_hover", a.hover), ("accent_active", a.active),
            ("accent_soft", a.soft), ("accent_soft_hover", a.soft_hover), ("focus_ring", b.focus_ring), ("on_accent", t.on_accent),
            ("on_accent_soft", a.on_soft), ("panel", s.panel), ("hover", a.soft_hover), ("active", a.soft), ("menu", s.popup), ("focus", b.focus_ring),
        ]
    }

    /// Look up any semantic color token by its CSS `@define-color` name or dotted path.
    pub fn token_color(&self, name: &str) -> Option<ThemeColor> {
        let key = name.trim().replace('.', "_");
        self.defined_colors().into_iter().find_map(|(k, v)| (k == key).then_some(v))
    }

    /// Generate the complete HexTk CSS stylesheet mapping all semantic tokens, typography,
    /// and shape/density metrics to `@define-color` variables and native widget selectors.
    pub fn to_css(&self) -> String {
        let m = self.metrics.sanitized();
        let ty = self.typography.clone().sanitized();
        let (r, card_r, dialog_r) = (m.corner_radius.round() as i32, m.card_radius().round() as i32, m.dialog_radius().round() as i32);
        let (item_r, check_r, pill_r) = ((r - 2).max(0), (r / 2).clamp(0, 6), if r == 0 { 0 } else { 999 });
        let (bw, fw, fo) = (m.border_width.round() as i32, m.focus_ring_width.round() as i32, m.focus_ring_offset.round() as i32);
        let (pad_v, pad_h) = (m.control_padding_v(), m.control_padding_h());
        let (min_h, min_w, row_min_h) = (m.css_content_min_height(), m.css_content_min_width(), m.effective_hit_target());
        // Inset the row paint without shrinking its clickable band.
        let list_gap = m.row_spacing() / 4;
        let list_edge = m.row_spacing() / 2;
        let list_pad = pad_h + pad_v;
        let (font_family, mono_family) = (escape_css_string(&ty.font_family), escape_css_string(&ty.mono_family));
        let (base_pt, title_pt, dim_pt) = (format_css_num(ty.base_size_pt), format_css_num(ty.title_size_pt), format_css_num((ty.base_size_pt * 0.88).max(6.0)));
        let spin_top = self.button_face().mix(ThemeColor::WHITE, if self.variant.is_dark() { 0.06 } else { 0.55 });
        let spin_bottom = self.button_face().mix(ThemeColor::BLACK, 0.025);
        let track = if self.variant.is_dark() { "#252b39, #414a5e 46%, #4e576c" } else { "#b6c2d2, #cbd2de 46%, #e2e8f1" };
        let progress_fill = if self.variant.is_dark() && self.accent == AccentColor::BLUE {
            Self::PROGRESS_SAPPHIRE.to_css()
        } else {
            "@accent".to_owned()
        };
        let lock_pt = format_css_num(ty.base_size_pt + 1.0);
        let on_destructive = readable_foreground(self.palette.status.destructive).to_css();

        let mut css = String::with_capacity(4864);
        for (name, color) in self.defined_colors() {
            let _ = writeln!(css, "@define-color {name} {};", color.to_css());
        }
        let _ = write!(
            css,
            r#"window, dialog, messagedialog, viewport, stack {{ background-color: @surface_window; color: @text_primary; font-family: "{font_family}"; font-size: {base_pt}pt; }}
window.popup, .glass-popup {{ background-color: transparent; }}
.hextk-canvas {{ background-color: @surface_canvas; color: @text_primary; }}
.hextk-panel {{ background-color: @surface_panel; color: @text_primary; }}
.hextk-overlay {{ background-color: @surface_overlay; }}
label {{ color: @text_primary; }}
label:disabled {{ color: @text_disabled; }}
.dim-label {{ color: @text_secondary; font-size: {dim_pt}pt; }}
.hextk-muted, .calendar-other, .calendar label.calendar-other {{ color: @text_muted; }}
.dialog-title, .title {{ color: @text_primary; font-size: {title_pt}pt; font-weight: bold; }}
monospace, .monospace {{ font-family: "{mono_family}"; }}
.card, .hextk-card, list, listbox {{ background-color: @surface_card; color: @text_primary; border: {bw}px solid @border_default; border-radius: {card_r}px; }}
.card row, row {{ background-color: transparent; color: @text_primary; border-bottom: {bw}px solid @border_subtle; min-height: {row_min_h}px; padding: 0px {pad_h}px; }}
.card row:last-child, row:last-child {{ border-bottom-width: 0px; }}
.card row:hover, row:hover {{ background-color: @accent_soft_hover; }}
.card row:selected, row:selected, treeview:selected {{ background-color: @accent_soft; color: @on_accent_soft; }}
list, listbox {{ padding: {list_gap}px 0px; }}
list > row, listbox > row {{ margin: {list_gap}px {list_edge}px; padding: 0px {list_pad}px; border-width: 0px; border-radius: {item_r}px; }}
list > row:selected > label, listbox > row:selected > label {{ color: @on_accent_soft; }}
list > row > label:disabled, listbox > row > label:disabled {{ color: @text_disabled; }}
treeview {{ background-color: @surface_card; color: @text_primary; }}
dialog.message, messagedialog {{ background-color: @surface_elevated; background-image: none; color: @text_primary; border: {bw}px solid @border_default; border-radius: {dialog_r}px; }}
button, combobox button {{ background-color: @button_face; background-image: none; color: @text_primary; border: {bw}px solid @border_default; border-radius: {r}px; padding: {pad_v}px {pad_h}px; min-height: {min_h}px; min-width: {min_w}px; outline-color: @focus_ring; outline-width: {fw}px; outline-offset: {fo}px; }}
button label {{ color: @text_primary; }}
button.lock {{ min-width: 134px; min-height: 30px; }}
button.lock label {{ font-weight: bold; font-size: {lock_pt}pt; }}
button.lock image {{ color: @text_primary; }}
button.lock:disabled image {{ color: @text_disabled; }}
button:hover, combobox button:hover {{ background-color: @accent_soft_hover; border-color: @accent_hover; }}
button:active {{ background-color: @accent_soft; border-color: @accent_active; color: @on_accent_soft; }}
button:checked {{ background-color: @accent_soft; border-color: @accent; color: @on_accent_soft; }}
button:checked label {{ color: @on_accent_soft; }}
button:disabled label {{ background-color: transparent; color: @text_disabled; }}
button:disabled {{ background-color: @surface_window; background-image: none; border-color: @border_subtle; color: @text_disabled; }}
button.flat {{ background-color: transparent; background-image: none; border-color: transparent; }}
button.flat:hover {{ background-color: @accent_soft_hover; border-color: transparent; }}
toolbutton.radio-tool button.flat:checked:hover {{ border-color: @accent_hover; }}
toolbutton.radio-tool button.flat:focus {{ border-color: @focus_ring; }}
button.suggested-action {{ background-color: @accent; background-image: none; border-color: @accent_active; color: @on_accent; }}
button.suggested-action label {{ color: @on_accent; }}
button.suggested-action:hover {{ background-color: @accent_hover; border-color: @accent; }}
button.suggested-action:active {{ background-color: @accent_active; border-color: @accent_active; }}
button.suggested-action:disabled label {{ background-color: transparent; color: @text_disabled; }}
button.suggested-action:disabled {{ background-color: @surface_window; border-color: @border_subtle; color: @text_disabled; }}
button.warning-action, .warning {{ background-color: @status_warning_bg; background-image: none; border-color: @status_warning; color: @status_warning; }}
button.warning-action label {{ color: @status_warning; }}
button.destructive-action {{ background-color: @status_destructive; background-image: none; border-color: @status_destructive; color: {on_destructive}; }}
button.destructive-action label {{ color: {on_destructive}; }}
button:focus, button.suggested-action:focus, button.warning-action:focus, button.destructive-action:focus, spinbutton:focus, combobox button:focus {{ border-color: @focus_ring; outline-color: @focus_ring; outline-style: solid; outline-width: {fw}px; outline-offset: {fo}px; }}
.destructive {{ background-color: @status_destructive_bg; border-color: @status_destructive; color: @status_destructive; }}
.success {{ background-color: @status_success_bg; border-color: @status_success; color: @status_success; }}
spinbutton, text {{ background-color: @surface_inset; background-image: none; color: @text_primary; caret-color: @accent; border: {bw}px solid @border_default; border-radius: {r}px; padding: {pad_v}px {pad_h}px; min-height: {min_h}px; }}
spinbutton.horizontal {{ border-radius: {pill_r}px; padding: 5px; }}
spinbutton.horizontal button {{ background-image: linear-gradient(to bottom, {spin_top}, {spin_bottom}); border-radius: {pill_r}px; min-width: 16px; min-height: 16px; padding: 7px; }}
spinbutton.horizontal button:hover, spinbutton.horizontal button:active, spinbutton.horizontal button:disabled {{ background-image: none; }}
spinbutton:disabled {{ background-color: @surface_window; border-color: @border_subtle; color: @text_disabled; }}
entry selection, textview selection, text selection, label selection {{ background-color: @accent_soft; color: @on_accent_soft; }}
menu, popover, tooltip {{ background-color: @surface_popup; color: @text_primary; border: {bw}px solid @border_default; border-radius: {r}px; padding: 6px; }}
menu {{ min-width: 144px; }}
popover.menu {{ margin: 2px 12px; }}
popover.menu stack {{ background-color: transparent; }}
menuitem, modelbutton {{ background-color: transparent; color: @text_primary; border-radius: {item_r}px; padding: 4px 10px; min-height: 24px; }}
menuitem:hover, menuitem:selected, modelbutton:hover, modelbutton:focus, modelbutton:active {{ background-color: @accent_soft; color: @on_accent_soft; }}
modelbutton:hover label, modelbutton:focus label, modelbutton:active label {{ color: @on_accent_soft; }}
modelbutton arrow {{ min-width: 12px; min-height: 12px; margin: 0 3px; color: @text_primary; }}
modelbutton:disabled {{ background-color: transparent; }}
modelbutton:disabled label, modelbutton:disabled arrow {{ color: @text_disabled; }}
menuitem accelerator {{ color: @text_secondary; }}
menuitem arrow {{ min-width: 12px; min-height: 12px; margin-left: 8px; color: @text_primary; }}
menuitem arrow.left {{ margin-left: 0; margin-right: 8px; }}
menuitem:disabled, menuitem:disabled label, menuitem:disabled accelerator, menuitem:disabled arrow {{ color: @text_disabled; }}
menubar {{ background-color: @surface_panel; color: @text_primary; border-bottom: {bw}px solid @border_divider; padding: 4px 12px 0px 12px; min-height: 36px; }}
menubar > menuitem {{ background-color: transparent; color: @text_primary; border: {bw}px solid transparent; border-bottom-width: 0px; border-radius: {item_r}px {item_r}px 0px 0px; padding: 5px 12px; min-height: 26px; margin: 0px 1px; }}
menubar > menuitem:hover {{ background-color: @accent_soft_hover; color: @text_primary; border-color: transparent; border-radius: {item_r}px; }}
menubar > menuitem:selected {{ background-color: @accent_soft; color: @on_accent_soft; border-color: @accent; border-bottom-width: 0px; border-radius: {item_r}px {item_r}px 0px 0px; }}
separator, menu separator {{ background-color: @border_divider; min-height: 1px; min-width: 1px; margin: 4px 6px; }}
calendar, .calendar {{ background-color: @surface_popup; color: @text_primary; border: {bw}px solid @border_default; border-radius: {card_r}px; padding: 8px; }}
calendar.header {{ background-color: transparent; border-width: 0px; color: @text_primary; font-weight: bold; }}
calendar.button {{ background-color: transparent; border-width: 0px; border-radius: {item_r}px; color: @text_primary; }}
calendar.button:hover {{ background-color: @accent_soft_hover; }}
calendar.highlight {{ background-color: transparent; color: @text_primary; }}
calendar:selected, .calendar label.calendar-today {{ background-color: @accent; color: @on_accent; border-radius: {item_r}px; }}
calendar:hover {{ background-color: @accent_soft_hover; color: @text_primary; border-radius: {item_r}px; }}
calendar:indeterminate {{ color: @text_muted; }}
calendar:focus {{ outline-color: @focus_ring; outline-style: solid; outline-width: {fw}px; }}
calendar:disabled {{ background-color: @surface_window; border-color: @border_subtle; color: @text_disabled; }}
.calendar label.calendar-reached {{ border-color: @focus_ring; }}
scale trough {{ background-color: @surface_inset; border: {bw}px solid @border_subtle; border-radius: {pill_r}px; min-height: 8px; min-width: 8px; }}
progressbar trough {{ background-color: @border_default; background-image: linear-gradient(to bottom, {track}); border-radius: {pill_r}px; }}
progressbar.horizontal trough, progressbar.horizontal progress {{ min-height: 25px; }}
progressbar.vertical trough, progressbar.vertical progress {{ min-width: 25px; }}
scale highlight {{ background-color: @accent; border-radius: {pill_r}px; }}
progressbar progress {{ background-color: {progress_fill}; border-radius: {pill_r}px; }}
scale slider {{ background-color: @surface_card; border: {bw}px solid @accent; border-radius: {pill_r}px; min-width: 18px; min-height: 18px; }}
scale slider:hover, scale:focus slider {{ background-color: @accent_hover; border-color: @focus_ring; }}
switch {{ background-color: @border_strong; border-radius: {pill_r}px; padding: 2px; }}
switch:checked {{ background-color: @accent; }}
switch slider {{ background-color: @surface_card; border-radius: {pill_r}px; min-width: 20px; min-height: 20px; }}
check, radio {{ background-color: @surface_inset; border: {bw}px solid @border_strong; min-width: 16px; min-height: 16px; }}
check {{ border-radius: {check_r}px; }}
radio {{ border-radius: 999px; }}
check:checked, radio:checked {{ background-color: @accent; border-color: @accent; color: @on_accent; }}
modelbutton check:checked, modelbutton radio:checked {{ border-width: 0; padding: {bw}px; }}
menuitem:disabled radio, modelbutton:disabled radio, modelbutton:disabled check {{ border-color: @border_subtle; }}
menuitem:disabled radio:checked, modelbutton:disabled radio:checked, modelbutton:disabled check:checked {{ background-color: @text_disabled; border-color: @text_disabled; }}
notebook > header {{ background-color: transparent; border-width: 0px; padding: 0px; }}
notebook > stack {{ background-color: @surface_card; color: @text_primary; border: {bw}px solid @border_default; border-radius: {r}px; }}
notebook tab {{ background-color: @surface_panel; color: @text_primary; border-radius: 3px 3px 0px 0px; padding: 8px 18px; border-width: 0px; }}
notebook tab label {{ color: @text_primary; }}
notebook tab:hover {{ background-color: @accent_soft_hover; color: @text_primary; }}
notebook tab:checked, notebook tab:checked label {{ background-color: @surface_card; color: @text_primary; font-weight: bold; }}
headerbar, .titlebar {{ background-color: @surface_elevated; background-image: none; color: @text_primary; border-bottom: {bw}px solid @border_divider; }}
headerbar:backdrop, .titlebar:backdrop {{ background-color: @surface_window; color: @text_muted; }}
button.titlebutton {{ min-width: 24px; min-height: 24px; padding: 4px; border-radius: {pill_r}px; background-color: transparent; border-color: transparent; }}
button.titlebutton:hover {{ background-color: @accent_soft_hover; border-color: @border_default; }}
"#
        );
        let chrome_style = crate::window_chrome::WindowChromeStyle::for_theme(
            self,
            &crate::effects::current_effect_settings(),
        );
        css.push_str(&chrome_style.to_scoped_css(chrome_style.metrics.effective_transition_ms()));
        let is_dark = self.variant == ThemeVariant::Dark;
        css.push_str(crate::label_decoration::section_heading_css(is_dark));
        let defaults = Theme::for_variant(self.variant);
        let toggle_accent = if self.accent != defaults.accent {
            self.resolved_accent.base.to_css()
        } else if is_dark {
            "#4e76b8".to_owned()
        } else {
            "#41659f".to_owned()
        };
        css.push_str(&crate::toggle_style::toggle_button_css(is_dark, &toggle_accent));
        css.push_str(&self.link_button_css());
        let default_palette = if is_dark { ThemePalette::dark() } else { ThemePalette::light() };
        if self.palette.text.primary != default_palette.text.primary {
            let _ = writeln!(
                css,
                "label.section-heading {{ color: {}; }}",
                self.palette.text.primary.to_css(),
            );
        }
        let custom_text = self.palette.text.primary != default_palette.text.primary;
        let caption_fg = if custom_text {
            self.palette.text.primary.to_css()
        } else if is_dark {
            "#d8dee9".to_owned()
        } else {
            "#303b4d".to_owned()
        };
        let radio_fg = if custom_text {
            self.palette.text.primary.to_css()
        } else if is_dark {
            "#eaecf2".to_owned()
        } else {
            "#282b31".to_owned()
        };
        let radio_dis = if self.palette.text.disabled != default_palette.text.disabled {
            self.palette.text.disabled.to_css()
        } else if is_dark {
            "#6c7488".to_owned()
        } else {
            "#818997".to_owned()
        };
        let check_dis = if self.palette.text.disabled != default_palette.text.disabled {
            self.palette.text.disabled.to_css()
        } else if is_dark {
            "#6c7488".to_owned()
        } else {
            "#747e8c".to_owned()
        };
        let entry_fg = if custom_text {
            self.palette.text.primary.to_css()
        } else if is_dark {
            "#eceff5".to_owned()
        } else {
            "#262e39".to_owned()
        };
        let custom_accent = self.accent != defaults.accent;
        let custom_border = self.palette.borders.default != default_palette.borders.default;
        let custom_surface = self.palette.surfaces.card != default_palette.surfaces.card;
        let gradients_on = crate::effects::current_effect_settings().effective_gradients().enabled;
        let tree_bg = if custom_surface {
            self.palette.surfaces.card.to_css()
        } else if is_dark {
            self.palette.surfaces.card.to_css()
        } else {
            "#ffffff".to_owned()
        };
        let tree_fg = if custom_text {
            self.palette.text.primary.to_css()
        } else if is_dark {
            self.palette.text.primary.to_css()
        } else {
            "#233049".to_owned()
        };
        let tree_frame_border = if custom_border {
            self.palette.borders.default.to_css()
        } else if is_dark {
            self.palette.borders.default.to_css()
        } else {
            "#bdc6d4".to_owned()
        };
        let (tree_sel_bg, tree_sel_fg) = if custom_accent || is_dark {
            (self.resolved_accent.soft.to_css(), self.resolved_accent.on_soft.to_css())
        } else {
            ("#d1e4ff".to_owned(), "#173f74".to_owned())
        };
        let preview_surface = if custom_surface || is_dark { self.palette.surfaces.card } else { ThemeColor::WHITE };
        let (rail, thumb, thumb_hover, thumb_active) = if is_dark {
            (0x171d2c, 0x929cb6, 0xb5c1d8, 0x88b0eb)
        } else {
            (0xf5f6f9, 0x8d94a2, 0x656f81, 0x3565a2)
        };
        let rail = if custom_surface { preview_surface } else { ThemeColor::from_hex(rail) };
        let thumb = if custom_border { self.palette.borders.strong } else { ThemeColor::from_hex(thumb) };
        let thumb_hover = if custom_border { thumb.mix(self.palette.text.primary, 0.35) } else { ThemeColor::from_hex(thumb_hover) };
        let thumb_active = if custom_accent { self.resolved_accent.base } else { ThemeColor::from_hex(thumb_active) };
        let hover_ms = chrome_style.metrics.effective_transition_ms();
        let muted_arrow = rail.mix(self.palette.text.primary, 0.34).to_css();
        let (rail, thumb, thumb_hover, thumb_active) = (rail.to_css(), thumb.to_css(), thumb_hover.to_css(), thumb_active.to_css());
        let _ = write!(css, r#"
scrollbar {{ background-color: transparent; }}
scrollbar contents {{ background-color: {rail}; border-radius: {item_r}px; }}
scrollbar button {{ min-width: 12px; min-height: 12px; padding: 3px; border-width: 0px; border-radius: {item_r}px; background-color: transparent; color: @text_primary; }}
scrollbar button:hover {{ background-color: {tree_sel_bg}; color: {tree_sel_fg}; }}
scrollbar button:active {{ background-color: {thumb_active}; color: {tree_bg}; }}
scrollbar button:disabled {{ background-color: transparent; color: {muted_arrow}; }}
scrollbar.vertical trough {{ min-width: 18px; }}
scrollbar.horizontal trough {{ min-height: 18px; }}
scrollbar slider {{ background-color: {thumb}; border-radius: {pill_r}px; min-width: 8px; min-height: 8px; transition: background-color {hover_ms}ms ease-out, min-width {hover_ms}ms ease-out, min-height {hover_ms}ms ease-out; }}
scrollbar.horizontal slider {{ min-width: 26px; }}
scrollbar.vertical slider {{ min-height: 26px; }}
scrollbar slider:hover {{ background-color: {thumb_hover}; }}
scrollbar.vertical slider:hover, scrollbar.vertical slider:active {{ min-width: 10px; }}
scrollbar.horizontal slider:hover, scrollbar.horizontal slider:active {{ min-height: 10px; }}
scrollbar slider:active {{ background-color: {thumb_active}; }}
scrollbar slider:disabled {{ background-color: {muted_arrow}; }}
"#);
        let list_tint = preview_surface.mix(self.resolved_accent.soft, if is_dark { 0.34 } else { 0.53 }).to_css();
        let list_selection = self.resolved_accent.soft.mix(self.resolved_accent.base, if is_dark { 0.28 } else { 0.12 }).to_css();
        let (tree_hdr_bg, tree_hdr_grad, tree_hdr_sep, tree_hdr_bot, tree_hdr_hover, tree_hdr_active) = if is_dark {
            let top = self.palette.surfaces.elevated.to_css();
            let bot = self.palette.surfaces.panel.to_css();
            let grad = if gradients_on {
                format!("linear-gradient(to bottom, {top}, {bot})")
            } else {
                "none".to_owned()
            };
            (
                bot,
                grad,
                self.palette.borders.divider.to_css(),
                self.palette.borders.default.to_css(),
                self.resolved_accent.soft_hover.to_css(),
                self.resolved_accent.soft.to_css(),
            )
        } else {
            let grad = if gradients_on {
                "linear-gradient(to bottom, #fafbfd, #e7ebf0)".to_owned()
            } else {
                "none".to_owned()
            };
            let hover = if custom_accent { self.resolved_accent.soft_hover.to_css() } else { "#e2edff".to_owned() };
            let active = if custom_accent { self.resolved_accent.soft.to_css() } else { "#d1e4ff".to_owned() };
            (
                "#eaedf2".to_owned(),
                grad,
                "#d0d6df".to_owned(),
                "#c3cbd6".to_owned(),
                hover,
                active,
            )
        };
        let field_placeholder = if is_dark {
            self.palette.text.muted.to_css()
        } else if self.palette.text.muted != default_palette.text.muted {
            self.palette.text.muted.to_css()
        } else {
            "#7c8696".to_owned()
        };
        let field_bg = if self.palette.surfaces.inset != default_palette.surfaces.inset || is_dark {
            self.palette.surfaces.inset.to_css()
        } else {
            "#ffffff".to_owned()
        };
        let field_fg = if custom_text || is_dark {
            self.palette.text.primary.to_css()
        } else {
            "#19263c".to_owned()
        };
        let field_border = if custom_border || is_dark {
            self.palette.borders.default.to_css()
        } else {
            "#abb6c8".to_owned()
        };
        let field_focus = if custom_accent || is_dark {
            self.palette.borders.focus_ring.to_css()
        } else {
            "#386ace".to_owned()
        };
        let field_dis_bg = if self.palette.surfaces.window != default_palette.surfaces.window || is_dark {
            self.palette.surfaces.window.to_css()
        } else {
            "#e5e8ec".to_owned()
        };
        let field_dis_border = if self.palette.borders.subtle != default_palette.borders.subtle || is_dark {
            self.palette.borders.subtle.to_css()
        } else {
            "#cbd1d9".to_owned()
        };
        let field_dis_fg = if self.palette.text.disabled != default_palette.text.disabled || is_dark {
            self.palette.text.disabled.to_css()
        } else {
            "#828b98".to_owned()
        };
        // Reserve the focus border inside the field so text and icons stay put.
        let field_height = min_h.max((24.0 * m.effective_spacing_factor()).round() as i32);
        let extra = (fw - bw).clamp(0, pad_v.min(pad_h));
        let (focus_border, focus_v, focus_h) = (bw + extra, pad_v - extra, pad_h - extra);
        let readonly_bg = self.palette.surfaces.inset.mix(self.palette.borders.default, 0.25).to_css();
        let search_radius = if m.corner_radius <= 0.0 { 0 } else { 11 };
        let search_font_px = (16.0 * (ty.base_size_pt / 10.5)).round().max(12.0) as i32;
        let _ = write!(
            css,
            "@define-color placeholder_text_color {field_placeholder};\n\
             frame, frame border {{ background-color: transparent; border-width: 0px; padding: 0px; }}\n\
             label.frame-caption {{ font-family: Ubuntu, Cantarell, \"Noto Sans\", sans-serif; font-size: 14px; font-weight: 500; color: {caption_fg}; background-color: transparent; }}\n\
             radiobutton, checkbutton {{ background-color: transparent; background-image: none; border-width: 0px; padding: 0px; min-height: 0px; min-width: 0px; }}\n\
             radiobutton:hover, radiobutton:active, radiobutton:checked, radiobutton:focus, radiobutton:disabled, checkbutton:hover, checkbutton:active, checkbutton:checked, checkbutton:focus, checkbutton:disabled {{ background-color: transparent; background-image: none; border-width: 0px; outline-width: 0px; }}\n\
             radiobutton label, checkbutton label {{ font-family: Ubuntu, Cantarell, \"Noto Sans\", sans-serif; font-size: 14px; font-weight: 400; color: {radio_fg}; background-color: transparent; }}\n\
             radiobutton:disabled label {{ color: {radio_dis}; }}\n\
             checkbutton:disabled label {{ color: {check_dis}; }}\n\
             entry {{ background-color: {field_bg}; background-image: none; color: {field_fg}; caret-color: {field_focus}; border: {bw}px solid {field_border}; border-radius: {r}px; padding: {pad_v}px {pad_h}px; min-height: {field_height}px; outline-width: 0px; outline-style: none; }}\n\
             entry.read-only {{ background-color: {readonly_bg}; }}\n\
             entry:focus {{ border: {focus_border}px solid {field_focus}; padding: {focus_v}px {focus_h}px; }}\n\
             entry:disabled {{ background-color: {field_dis_bg}; color: {field_dis_fg}; border: {bw}px solid {field_dis_border}; padding: {pad_v}px {pad_h}px; }}\n\
             entry.combo-entry {{ background-color: transparent; background-image: none; border-width: 0px; border-radius: 0px; padding: 0px 12px; min-height: 0px; font-family: Ubuntu, Cantarell, \"Noto Sans\", sans-serif; font-size: 14px; font-weight: 400; color: {entry_fg}; }}\n\
             entry.combo-entry:focus {{ border-width: 0px; outline-width: 0px; }}\n\
             entry.combo-entry:disabled {{ background-color: transparent; border-width: 0px; color: {radio_dis}; }}\n\
             entry.search {{ font-size: {search_font_px}px; border: 1px solid {field_border}; border-radius: {search_radius}px; padding: 8px 14px; min-height: 28px; }}\n\
             entry.search:focus {{ border: 2px solid {field_focus}; padding: 7px 13px; outline-width: 0px; outline-style: none; }}\n\
             entry.search:disabled {{ border: 1px solid {field_dis_border}; }}\n\
             entry.search image.left {{ margin-right: 8px; padding: 2px; background-color: transparent; border-width: 0px; }}\n\
             entry.search image.right {{ margin-left: 8px; padding: 2px; background-color: transparent; border-width: 0px; }}\n\
             scrolledwindow.frame, paned.frame {{ background-color: {tree_bg}; border: 1px solid {tree_frame_border}; border-radius: 0px; }}\n\
             scrolledwindow.text-editor {{ background-color: @surface_inset; border: 1px solid {tree_frame_border}; border-radius: {r}px; padding: 4px; }}\n\
             textview, textview text {{ background-color: @surface_inset; color: @text_primary; caret-color: @accent; border-width: 0px; outline-width: 0px; padding: 0px; }}\n\
             textview:disabled, textview:disabled text {{ background-color: @surface_window; color: @text_disabled; }}\n\
             scrolledwindow.rounded-list {{ border-radius: {r}px; padding: 4px; }}\n\
             treeview.rounded-list:selected {{ background-color: {tree_sel_bg}; border-radius: {item_r}px; margin: 1px 0px; }}\n\
             paned > separator {{ background-color: {tree_frame_border}; min-width: 1px; min-height: 1px; margin: 0; }}\n\
             paned > separator:hover, paned > separator:selected {{ background-color: @accent; }}\n\
             paned.file-browser {{ background-color: {tree_bg}; border-bottom: 1px solid {tree_frame_border}; }}\n\
             image.thumbnail {{ border-radius: {r}px; }}\n\
             treeview.preview-list {{ background-color: {list_tint}; color: {tree_fg}; font-size: 16px; }}\n\
             treeview.preview-list:selected {{ background-color: {list_selection}; color: {tree_fg}; border-radius: {item_r}px; margin: 2px 8px; }}\n\
             treeview.preview-list header button.treeview-header {{ background-image: none; background-color: {list_tint}; border: 0px solid transparent; padding: 0px 15px; min-height: 46px; }}\n\
             treeview.preview-list header button.treeview-header:hover {{ background-color: {tree_hdr_hover}; }}\n\
             treeview.preview-list header button.treeview-header label {{ font-size: 17px; color: {tree_fg}; }}\n\
             treeview {{ background-color: {tree_bg}; color: {tree_fg}; font-size: 15px; }}\n\
             treeview:selected {{ background-color: {tree_sel_bg}; color: {tree_sel_fg}; }}\n\
             treeview header button, button.treeview-header {{ background-color: {tree_hdr_bg}; background-image: {tree_hdr_grad}; color: {tree_fg}; border: 0px solid transparent; border-right: 1px solid {tree_hdr_sep}; border-bottom: 1px solid {tree_hdr_bot}; border-radius: 0px; min-height: 38px; min-width: 0px; padding: 0px 14px; }}\n\
             treeview header button.treeview-header-last, button.treeview-header.treeview-header-last {{ border-right-width: 0px; }}\n\
             treeview header button:hover, button.treeview-header:hover {{ background-color: {tree_hdr_hover}; background-image: none; border-right: 1px solid {tree_hdr_sep}; border-bottom: 1px solid {tree_hdr_bot}; }}\n\
             treeview header button.treeview-header-last:hover, button.treeview-header.treeview-header-last:hover {{ border-right-width: 0px; }}\n\
             treeview header button:active, button.treeview-header:active {{ background-color: {tree_hdr_active}; background-image: none; border-right: 1px solid {tree_hdr_sep}; border-bottom: 1px solid {tree_hdr_bot}; }}\n\
             treeview header button.treeview-header-last:active, button.treeview-header.treeview-header-last:active {{ border-right-width: 0px; }}\n\
             treeview header button:disabled, button.treeview-header:disabled {{ background-color: @surface_window; background-image: none; color: @text_disabled; }}\n\
             treeview header button label, button.treeview-header label {{ font-weight: bold; font-size: 15px; color: {tree_fg}; }}\n\
             treeview header button:disabled label, button.treeview-header:disabled label {{ color: @text_disabled; }}\n"
        );
        css
    }

    pub fn to_stylesheet(&self, priority: u32) -> ToolkitResult<CssStylesheet> {
        CssStylesheet::parse(&self.to_css(), priority).map_err(ToolkitError::from)
    }
}

impl Default for Theme { fn default() -> Self { Self::light() } }

/// Opaque subscription handle returned by [`StyleEngine::subscribe`] and [`subscribe`].
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Hash)]
pub struct ThemeSubscriptionId(u64);

/// Event payload delivered to live theme subscribers (`FX10`).
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeChange {
    pub generation: u64,
    pub previous: Theme,
    pub current: Theme,
}

type SubscriberCallback = Rc<dyn Fn(&ThemeChange)>;

struct StyleEngineInner {
    theme: RefCell<Theme>,
    generation: Cell<u64>,
    priority: Cell<u32>,
    provider: CssProvider,
    subscribers: RefCell<Vec<(ThemeSubscriptionId, SubscriberCallback)>>,
}

/// Event-driven UI-thread style manager owning a live `CssProvider`, generation counter,
/// screen/context bindings, and change subscribers (`FX10`).
#[derive(Clone)]
pub struct StyleEngine {
    inner: Rc<StyleEngineInner>,
}

impl Default for StyleEngine { fn default() -> Self { Self::new(Theme::light()) } }

impl StyleEngine {
    pub fn new(theme: Theme) -> Self { Self::with_priority(theme, THEME_PROVIDER_PRIORITY) }

    pub fn with_priority(theme: Theme, priority: u32) -> Self {
        let provider = CssProvider::new();
        let _ = provider.load_from_data(&theme.to_css(), priority);
        Self {
            inner: Rc::new(StyleEngineInner {
                theme: RefCell::new(theme),
                generation: Cell::new(1),
                priority: Cell::new(priority),
                provider,
                subscribers: RefCell::new(Vec::new()),
            }),
        }
    }

    pub fn same_engine(&self, other: &Self) -> bool { Rc::ptr_eq(&self.inner, &other.inner) }
    pub fn theme(&self) -> Theme { self.inner.theme.borrow().clone() }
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

    pub fn bind_context(&self, context: &StyleContext) -> StyleProviderId { self.bind_context_with_priority(context, self.priority()) }
    pub fn bind_context_with_priority(&self, context: &StyleContext, priority: u32) -> StyleProviderId {
        context.add_css_provider(&self.inner.provider, priority)
    }
    pub fn unbind_context(&self, context: &StyleContext) { context.remove_css_provider(&self.inner.provider); }

    pub fn set_theme(&self, next: Theme) -> bool { self.apply_theme(next, None) }
    pub fn set_variant(&self, variant: ThemeVariant) -> bool { self.set_theme(self.theme().with_variant(variant)) }
    pub fn set_accent(&self, accent: AccentColor) -> bool { self.set_theme(self.theme().with_accent(accent)) }
    pub fn set_metrics(&self, metrics: ThemeMetrics) -> bool { self.set_theme(self.theme().with_metrics(metrics)) }
    pub fn set_density(&self, density: ThemeDensity) -> bool { self.set_theme(self.theme().with_density(density)) }
    pub fn update_theme(&self, edit: impl FnOnce(Theme) -> Theme) -> bool { self.set_theme(edit(self.theme())) }

    pub fn subscribe(&self, callback: impl Fn(&ThemeChange) + 'static) -> ThemeSubscriptionId {
        let id = ThemeSubscriptionId(NEXT_SUBSCRIPTION_ID.fetch_add(1, Ordering::Relaxed));
        self.inner.subscribers.borrow_mut().push((id, Rc::new(callback)));
        id
    }

    pub fn unsubscribe(&self, id: ThemeSubscriptionId) -> bool {
        let mut subs = self.inner.subscribers.borrow_mut();
        subs.iter().position(|(k, _)| *k == id).map(|pos| subs.remove(pos)).is_some()
    }

    fn apply_theme(&self, next: Theme, forced_generation: Option<u64>) -> bool {
        let previous = {
            let current = self.inner.theme.borrow();
            if *current == next && forced_generation.is_none_or(|g| g == self.generation()) { return false; }
            current.clone()
        };
        let css = next.to_css();
        let generation = forced_generation.unwrap_or_else(|| self.inner.generation.get().saturating_add(1));
        *self.inner.theme.borrow_mut() = next.clone();
        self.inner.generation.set(generation);
        let _ = self.inner.provider.load_from_data(&css, self.priority());
        let callbacks: Vec<SubscriberCallback> = self.inner.subscribers.borrow().iter().map(|(_, cb)| cb.clone()).collect();
        let event = ThemeChange { generation, previous, current: next };
        for callback in callbacks {
            callback(&event);
        }
        true
    }
}

static GLOBAL_GENERATION: AtomicU64 = AtomicU64::new(1);
static NEXT_SUBSCRIPTION_ID: AtomicU64 = AtomicU64::new(1);

fn global_store() -> &'static RwLock<Theme> {
    static STORE: OnceLock<RwLock<Theme>> = OnceLock::new();
    STORE.get_or_init(|| RwLock::new(Theme::light()))
}

pub(crate) fn build_island_style_engine() -> StyleEngine {
    let engine = StyleEngine::new(current_theme());
    engine.inner.generation.set(theme_generation());
    engine
}

pub(crate) fn sync_current_island_theme() {
    let engine = crate::island::default_style_engine();
    let global_gen = theme_generation();
    if engine.generation() != global_gen {
        let _ = engine.apply_theme(current_theme(), Some(global_gen));
    }
}

/// Return the current UI island's default [`StyleEngine`], synchronized with global state.
pub fn default_style_engine() -> StyleEngine {
    let engine = crate::island::default_style_engine();
    let global_gen = theme_generation();
    if engine.generation() != global_gen {
        let _ = engine.apply_theme(current_theme(), Some(global_gen));
    }
    engine
}

pub fn current_theme() -> Theme { global_store().read().unwrap_or_else(|e| e.into_inner()).clone() }
pub fn theme_generation() -> u64 { GLOBAL_GENERATION.load(Ordering::Acquire) }

pub fn set_theme(next: Theme) -> bool {
    let generation = {
        let mut guard = global_store().write().unwrap_or_else(|e| e.into_inner());
        if *guard == next { return false; }
        *guard = next.clone();
        GLOBAL_GENERATION.fetch_add(1, Ordering::AcqRel) + 1
    };
    let origin = crate::island::current_island_id_if_bound();
    if origin.is_some() {
        let engine = crate::island::default_style_engine();
        let _ = engine.apply_theme(next, Some(generation));
    }
    crate::island::broadcast_theme_changed(origin);
    true
}

pub fn set_theme_variant(variant: ThemeVariant) -> bool { set_theme(current_theme().with_variant(variant)) }
pub fn set_accent(accent: AccentColor) -> bool { set_theme(current_theme().with_accent(accent)) }
pub fn set_metrics(metrics: ThemeMetrics) -> bool { set_theme(current_theme().with_metrics(metrics)) }
pub fn update_theme(edit: impl FnOnce(Theme) -> Theme) -> bool { set_theme(edit(current_theme())) }
pub fn subscribe(callback: impl Fn(&ThemeChange) + 'static) -> ThemeSubscriptionId { default_style_engine().subscribe(callback) }
pub fn unsubscribe(id: ThemeSubscriptionId) -> bool { default_style_engine().unsubscribe(id) }

fn clamp_finite(value: f64, fallback: f64, min: f64, max: f64) -> f64 {
    if value.is_finite() { value.clamp(min, max) } else { fallback.clamp(min, max) }
}

fn sanitize_font_family(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw.chars().filter(|c| !c.is_control() && !matches!(c, ';' | '{' | '}' | '\0')).collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() { fallback.to_owned() } else { trimmed.to_owned() }
}

fn escape_css_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if matches!(ch, '"' | '\\') { out.push('\\'); }
        out.push(ch);
    }
    out
}

fn format_css_num(value: f64) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    if (rounded - rounded.round()).abs() < 1e-6 {
        format!("{}", rounded.round() as i64)
    } else {
        format!("{rounded:.2}").trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

#[cfg(test)]
pub(crate) fn global_theme_test_lock() -> &'static std::sync::Mutex<()> {
    &tests::GLOBAL_TEST_LOCK
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::CssState;
    use crate::gdk_desktop::GdkDisplay;
    use crate::style_context::StylePropertyValue;
    use crate::widget::{Button, WidgetState};
    use crate::widget_layout::WidgetLayoutAxis;
    use crate::widget_path::WidgetPathState;
    use std::sync::Mutex;

    pub(super) static GLOBAL_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn make_screen() -> (GdkScreen, StyleEnvironment) {
        let display = GdkDisplay::new(":99").unwrap();
        (GdkScreen::new(&display, 0, ":99.0").unwrap(), StyleEnvironment::new())
    }

    fn bound_context(screen: &GdkScreen, env: &StyleEnvironment, node: &str, classes: &[&str]) -> (WidgetState, StyleContext) {
        let widget = WidgetState::new();
        let ctx = StyleContext::new(&widget, node, None, classes, CssState::default()).unwrap();
        ctx.set_screen(Some(screen), Some(env));
        (widget, ctx)
    }

    #[test]
    fn fx06_single_surface_and_text_token_change_propagates_to_rust_and_css() {
        let (screen, env) = make_screen();
        let engine = StyleEngine::new(Theme::light());
        engine.bind_screen(&env, &screen);
        assert!(engine.css_provider().take_unhandled_error().is_none());

        let (_dw, dialog_ctx) = bound_context(&screen, &env, "messagedialog", &[]);
        let (_cw, cal_ctx) = bound_context(&screen, &env, "calendar", &["calendar"]);
        let (_pw, panel_ctx) = bound_context(&screen, &env, "box", &["hextk-panel"]);

        let (elevated, popup, panel, ink) = (
            ThemeColor::from_hex(0xe5daf7),
            ThemeColor::from_hex(0xfbf0f6),
            ThemeColor::from_hex(0xe8effa),
            ThemeColor::from_hex(0x13294b),
        );
        engine.update_theme(|mut t| {
            t.palette.surfaces.elevated = elevated;
            t.palette.surfaces.popup = popup;
            t.palette.surfaces.panel = panel;
            t.palette.text.primary = ink;
            t
        });

        let resolved = engine.theme();
        assert_eq!(resolved.token_color("surface_elevated"), Some(elevated));
        assert_eq!(resolved.token_color("text.primary"), Some(ink));
        let css = resolved.to_css();
        assert!(css.contains("@define-color surface_elevated #e5daf7;"));
        assert!(css.contains("@define-color text_primary #13294b;"));

        assert_eq!(dialog_ctx.get_background_color(WidgetPathState::NORMAL).unwrap(), elevated.profiled());
        assert_eq!(cal_ctx.get_background_color(WidgetPathState::NORMAL).unwrap(), popup.profiled());
        assert_eq!(panel_ctx.get_background_color(WidgetPathState::NORMAL).unwrap(), panel.profiled());
        for ctx in [&dialog_ctx, &cal_ctx, &panel_ctx] {
            assert_eq!(ctx.get_color(WidgetPathState::NORMAL).unwrap().to_pixel(), ink.pixel());
            assert_eq!(ctx.theme_pixel("surface_panel").unwrap(), Some(panel.pixel()));
        }
    }

    #[test]
    fn fx07_accent_resolution_guarantees_contrast_and_preserves_warning_destructive() {
        let accents = [
            AccentColor::BLUE,
            AccentColor::ROSE,
            AccentColor::VIOLET,
            AccentColor::CRIMSON,
            AccentColor::from_hex(0xf4fc66),
            AccentColor::from_hex(0x161233),
        ];
        for variant in ThemeVariant::ALL {
            let (screen, env) = make_screen();
            let base_theme = Theme::for_variant(variant);
            let baseline_status = base_theme.palette.status;
            let engine = StyleEngine::new(base_theme);
            engine.bind_screen(&env, &screen);

            let (_cw, cta_ctx) = bound_context(&screen, &env, "button", &["suggested-action"]);
            let (_dw, danger_ctx) = bound_context(&screen, &env, "button", &["destructive-action"]);
            let (_ww, warn_ctx) = bound_context(&screen, &env, "button", &["warning-action"]);
            let (_rw, row_ctx) = bound_context(&screen, &env, "row", &[]);

            for accent in accents {
                engine.set_accent(accent);
                let theme = engine.theme();
                let ra = theme.resolved_accent;
                assert!(ra.on_accent.contrast_ratio(ra.base) >= 4.5);
                assert!(ra.on_soft.contrast_ratio(ra.soft) >= 4.5);
                assert!(ra.focus_ring.contrast_ratio(theme.palette.surfaces.window) >= 3.0);
                assert_eq!(theme.palette.status, baseline_status);
                assert_ne!(theme.palette.status.warning, theme.palette.status.destructive);

                assert_eq!(cta_ctx.get_background_color(WidgetPathState::NORMAL).unwrap().to_pixel(), ra.base.pixel());
                assert_eq!(cta_ctx.get_color(WidgetPathState::NORMAL).unwrap().to_pixel(), ra.on_accent.pixel());
                assert_eq!(cta_ctx.get_border_color(WidgetPathState::FOCUSED).unwrap().to_pixel(), ra.focus_ring.pixel());
                assert_eq!(row_ctx.get_background_color(WidgetPathState::SELECTED).unwrap().to_pixel(), ra.soft.pixel());
                assert_eq!(danger_ctx.get_background_color(WidgetPathState::NORMAL).unwrap().to_pixel(), baseline_status.destructive.pixel());
                assert_eq!(warn_ctx.get_background_color(WidgetPathState::NORMAL).unwrap().to_pixel(), baseline_status.warning_bg.pixel());
            }
        }
    }

    #[test]
    fn fx08_light_and_dark_presets_keep_accent_and_metrics_orthogonal() {
        assert_eq!(ThemeVariant::ALL.len(), 2);
        assert_eq!(ThemeVariant::parse("dark"), Some(ThemeVariant::Dark));
        assert_eq!(ThemeVariant::parse("light"), Some(ThemeVariant::Light));

        let custom_metrics = ThemeMetrics::compact().with_corner_radius(14.0).with_border_width(2.0);
        let custom_typo = ThemeTypography {
            font_family: "Noto Sans".to_owned(),
            base_size_pt: 12.0,
            title_size_pt: 17.0,
            mono_family: "JetBrains Mono".to_owned(),
        };
        let light = Theme::light()
            .with_accent(AccentColor::TEAL)
            .with_metrics(custom_metrics)
            .with_typography(custom_typo.clone());
        let dark = light.clone().with_variant(ThemeVariant::Dark);
        assert_eq!(dark.accent, AccentColor::TEAL);
        assert_eq!(dark.metrics, custom_metrics);
        assert_eq!(dark.typography, custom_typo);
        assert_eq!(dark.clone().with_variant(ThemeVariant::Light), light);
        assert!(light.palette.surfaces.window.relative_luminance() > dark.palette.surfaces.window.relative_luminance());
        for preset in [&light, &dark] {
            assert!(preset.palette.text.primary.contrast_ratio(preset.palette.surfaces.window) >= 7.0);
            assert_ne!(preset.palette.text.disabled, preset.palette.text.primary);
        }
    }

    #[test]
    fn fx09_density_fractional_scales_and_corner_radii_preserve_hit_targets() {
        let (screen, env) = make_screen();
        let engine = StyleEngine::new(Theme::light());
        engine.bind_screen(&env, &screen);

        let button = Button::new("OK");
        button.widget().show_all().unwrap();
        button.widget().get_style_context().unwrap().set_screen(Some(&screen), Some(&env));

        for density in [ThemeDensity::Regular, ThemeDensity::Compact] {
            let expected_min = density.min_hit_target_px();
            for raw_radius in [-8.0, 0.0, 8.0, 24.0, 72.0] {
                let metrics = ThemeMetrics::regular().with_density(density).with_corner_radius(raw_radius);
                assert!((0.0..=MAX_THEME_CORNER_RADIUS_PX).contains(&metrics.corner_radius));
                if raw_radius <= 0.0 {
                    assert_eq!((metrics.corner_radius, metrics.card_radius(), metrics.dialog_radius()), (0.0, 0.0, 0.0));
                }
                assert!(metrics.effective_hit_target() >= expected_min);
                for (scale_f64, ratio) in [
                    (1.0, ScaleFactor::new(1, 1).unwrap()),
                    (1.25, ScaleFactor::new(5, 4).unwrap()),
                    (1.5, ScaleFactor::new(3, 2).unwrap()),
                    (2.0, ScaleFactor::new(2, 1).unwrap()),
                ] {
                    let s1 = metrics.scaled(scale_f64);
                    assert_eq!(s1, metrics.scaled_for(ratio));
                    assert!(s1.logical_min_hit_target >= expected_min);
                    assert!(s1.min_hit_target_px >= (f64::from(expected_min) * scale_f64).round() as i32);
                    assert!(s1.focus_ring_width_px >= 1.0);
                }

                engine.set_metrics(metrics);
                let size = button.widget().preferred_axis(WidgetLayoutAxis::Vertical, -1).unwrap();
                assert!(
                    size.minimum >= expected_min && size.natural >= expected_min,
                    "button size ({}, {}) < {expected_min}",
                    size.minimum,
                    size.natural
                );
                let ctx = button.widget().get_style_context().unwrap();
                assert_eq!(
                    ctx.get_property("border-radius", WidgetPathState::NORMAL).unwrap(),
                    StylePropertyValue::Length(metrics.corner_radius.round())
                );
            }
        }
    }

    #[test]
    fn fx10_live_light_dark_light_updates_in_place_and_notifies_subscribers() {
        let _guard = GLOBAL_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let _ = set_theme(Theme::light());

        let (screen, env) = make_screen();
        let engine = default_style_engine();
        env.bind_style_engine(&screen, &engine);

        let (entry_widget, entry_ctx) = bound_context(&screen, &env, "entry", &[]);
        let (_menu_widget, menu_ctx) = bound_context(&screen, &env, "menu", &[]);
        entry_ctx.set_state_flags(WidgetPathState::DIR_LTR.union(WidgetPathState::FOCUSED));
        let entry_id_before = entry_ctx.id();

        let invalidations = Rc::new(Cell::new(0_u32));
        let inv_clone = invalidations.clone();
        let _ctx_handler = entry_ctx.connect_changed(move |_| inv_clone.set(inv_clone.get() + 1));

        let observed = Rc::new(RefCell::new(Vec::new()));
        let obs_clone = observed.clone();
        let sub_id = subscribe(move |c| {
            obs_clone.borrow_mut().push((c.generation, c.previous.variant, c.current.variant));
        });

        let gen0 = theme_generation();
        assert!(!set_theme(current_theme()));
        assert_eq!((theme_generation(), observed.borrow().len()), (gen0, 0));

        assert!(set_theme_variant(ThemeVariant::Dark));
        let gen1 = theme_generation();
        assert_eq!(gen1, gen0 + 1);
        assert_eq!(menu_ctx.get_background_color(WidgetPathState::NORMAL).unwrap().to_pixel(), ThemePalette::dark().surfaces.popup.pixel());
        assert_eq!(entry_ctx.get_background_color(WidgetPathState::FOCUSED).unwrap().to_pixel(), ThemePalette::dark().surfaces.inset.pixel());
        assert!(!entry_widget.is_destroyed());
        assert_eq!(entry_ctx.id(), entry_id_before);
        assert!(entry_ctx.get_state().contains(WidgetPathState::FOCUSED));

        assert!(set_theme_variant(ThemeVariant::Light));
        let gen2 = theme_generation();
        assert_eq!(gen2, gen1 + 1);
        assert_eq!(menu_ctx.get_background_color(WidgetPathState::NORMAL).unwrap().to_pixel(), ThemePalette::light().surfaces.popup.pixel());
        assert_eq!(
            *observed.borrow(),
            vec![(gen1, ThemeVariant::Light, ThemeVariant::Dark), (gen2, ThemeVariant::Dark, ThemeVariant::Light)]
        );
        assert!(invalidations.get() >= 2);

        assert!(unsubscribe(sub_id));
        assert!(!unsubscribe(sub_id));
        assert!(set_accent(AccentColor::VIOLET));
        assert_eq!((theme_generation(), observed.borrow().len()), (gen2 + 1, 2));

        let _ = set_theme(Theme::light());
    }
}
