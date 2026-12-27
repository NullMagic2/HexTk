//! Module: hex_toolkit.toggle_style
//! Purpose: Theme-resolved Classic ToggleButton styling, interruptible state/hover/press
//! transitions, and unified CPU/GPU vector painting without indicator glyphs or layout shift.
//! Created: 2026-12-27
//! Architecture: Reads persistent state from WidgetStateFlags::CHECKED (never duplicating logical
//! state), shares Frame rounded-rect/gradient helpers, and returns paint-time integer Y offset.

#![deny(unsafe_code)]

use crate::color::{ProfiledColor, RgbProfile};
use crate::css_animation::CssTiming;
use crate::effects::{EffectSettings, current_effect_settings};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::frame::{blend_rgba, linear_gradient_paint, rounded_rect_path, snap_thickness};
use crate::geometry::PixelRect;
use crate::motion::current_motion_settings;
use crate::scaling::ScaleFactor;
use crate::surface::RgbaPixel;
use crate::theme::{Theme, ThemeColor, ThemeVariant, current_theme};
use crate::vector_path::PathFillRule;
use crate::vector_render::{
    VectorClipRect, VectorClippedPaintFill, VectorPaint, VectorPaintFill,
};
use crate::vector_stroke::{StrokeCap, StrokeGeometry, StrokeJoin, StrokeOptions};
use crate::widget::{WidgetDrawContext, WidgetStateFlags};
use std::sync::Arc;

/// Default corner radius of a Classic ToggleButton in logical pixels.
pub const TOGGLE_CORNER_RADIUS_PX: f64 = 8.0;
/// Standard horizontal content padding of a Classic ToggleButton in logical pixels.
pub const TOGGLE_HORIZONTAL_PADDING_PX: u32 = 9;
/// Minimum touch target dimension in logical pixels when touch mode is enabled.
pub const TOGGLE_TOUCH_TARGET_PX: u32 = 44;
/// Persistent Off/On tint, border, shadow, and content-offset transition duration in ms.
pub const TOGGLE_STATE_TRANSITION_MS: f32 = 145.0;
/// Transient hover/press brightness transition duration in ms.
pub const TOGGLE_BRIGHTNESS_TRANSITION_MS: f32 = 110.0;
/// Paint-time downward content offset when toggled On in integer logical pixels.
pub const TOGGLE_ON_CONTENT_OFFSET_Y_PX: i64 = 1;
/// Outer clip expansion in logical pixels covering hover halo, focus ring, and outer shadow.
pub const TOGGLE_CLIP_EXPANSION_PX: i32 = 6;

const TOGGLE_HALO_WIDTH_PX: f64 = 3.0;
const TOGGLE_FOCUS_RING_WIDTH_PX: f64 = 2.0;
const TOGGLE_FOCUS_RING_OFFSET_PX: f64 = 3.0;
const TRANSITION_EPSILON: f32 = 1e-4;

fn mix_srgb(base: RgbaPixel, overlay: RgbaPixel, overlay_weight: f32) -> RgbaPixel {
    let t = overlay_weight.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    let ch = |a: u8, b: u8| (f32::from(a) * inv + f32::from(b) * t).round().clamp(0.0, 255.0) as u8;
    RgbaPixel::new(
        ch(base.red, overlay.red),
        ch(base.green, overlay.green),
        ch(base.blue, overlay.blue),
        ch(base.alpha, overlay.alpha),
    )
}

fn scale_brightness(pixel: RgbaPixel, factor: f32) -> RgbaPixel {
    let ch = |v: u8| (f32::from(v) * factor).round().clamp(0.0, 255.0) as u8;
    RgbaPixel::new(ch(pixel.red), ch(pixel.green), ch(pixel.blue), pixel.alpha)
}

fn with_alpha(pixel: RgbaPixel, alpha: u8) -> RgbaPixel {
    RgbaPixel::new(pixel.red, pixel.green, pixel.blue, alpha)
}

/// Theme-resolved colors, radii, and effect switches for Classic ToggleButton rendering.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToggleStyle {
    pub corner_radius: f64,
    pub off_face_top: RgbaPixel,
    pub off_face_mid: RgbaPixel,
    pub off_face_bottom: RgbaPixel,
    pub off_solid: RgbaPixel,
    pub off_border: RgbaPixel,
    pub off_top_highlight: RgbaPixel,
    pub off_bottom_highlight: RgbaPixel,
    pub off_outer_shadow: RgbaPixel,
    pub off_ink: RgbaPixel,
    pub on_face_top: RgbaPixel,
    pub on_face_bottom: RgbaPixel,
    pub on_solid: RgbaPixel,
    pub on_border: RgbaPixel,
    pub on_inset_top: RgbaPixel,
    pub on_inset_hairline: RgbaPixel,
    pub on_bottom_edge: RgbaPixel,
    pub on_ink: RgbaPixel,
    pub hover_border: RgbaPixel,
    pub hover_halo: RgbaPixel,
    pub pressed_inset: RgbaPixel,
    pub focus_ring: RgbaPixel,
    pub disabled_off_face: RgbaPixel,
    pub disabled_off_border: RgbaPixel,
    pub disabled_off_ink: RgbaPixel,
    pub disabled_on_face_top: RgbaPixel,
    pub disabled_on_face_bottom: RgbaPixel,
    pub disabled_on_border: RgbaPixel,
    pub disabled_on_ink: RgbaPixel,
    pub gradients_enabled: bool,
    pub shadows_enabled: bool,
    pub highlights_enabled: bool,
}

impl ToggleStyle {
    /// Resolves toggle colors and relief switches for Classic Light, Classic Dark, or custom themes.
    pub fn resolve(theme: &Theme, effects: &EffectSettings) -> Self {
        let is_dark = theme.variant == ThemeVariant::Dark;
        let defaults = Theme::for_variant(theme.variant);
        let custom_accent = theme.accent != defaults.accent;
        let gradients_enabled = effects.effective_gradients().needs_gradient_pass();
        let shadows_enabled = effects.effective_shadows().needs_shadow_pass();
        let highlights_enabled = effects.effective_border_highlights().needs_rim_pass();
        let radius = if effects.effective_corners().enabled {
            TOGGLE_CORNER_RADIUS_PX
        } else {
            0.0
        };

        if is_dark {
            let acc = if custom_accent {
                theme.resolved_accent.base.pixel()
            } else {
                ThemeColor::from_hex(0x4E76B8).pixel()
            };
            let base_dark = ThemeColor::from_hex(0x282D36).pixel();
            let on_top = mix_srgb(base_dark, acc, 0.34);
            let on_bottom = mix_srgb(base_dark, acc, 0.20);
            let on_solid = mix_srgb(base_dark, acc, 0.28);
            let on_border = mix_srgb(acc, RgbaPixel::WHITE, 0.16);
            let focus = theme.palette.borders.focus_ring.pixel();
            Self {
                corner_radius: radius,
                off_face_top: RgbaPixel::new(0x3A, 0x40, 0x4C, 255),
                off_face_mid: RgbaPixel::new(0x33, 0x38, 0x42, 255),
                off_face_bottom: RgbaPixel::new(0x2B, 0x30, 0x3A, 255),
                off_solid: RgbaPixel::new(0x33, 0x38, 0x42, 255),
                off_border: RgbaPixel::new(0x52, 0x5A, 0x69, 255),
                off_top_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 28),
                off_bottom_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 10),
                off_outer_shadow: RgbaPixel::new(0x00, 0x00, 0x00, 96),
                off_ink: RgbaPixel::new(0xEC, 0xEF, 0xF4, 255),
                on_face_top: on_top,
                on_face_bottom: on_bottom,
                on_solid,
                on_border,
                on_inset_top: RgbaPixel::new(0x09, 0x0D, 0x14, 128),
                on_inset_hairline: RgbaPixel::new(0x09, 0x0D, 0x14, 84),
                on_bottom_edge: RgbaPixel::new(0xFF, 0xFF, 0xFF, 36),
                on_ink: mix_srgb(RgbaPixel::WHITE, acc, 0.12),
                hover_border: on_border,
                hover_halo: with_alpha(acc, 48),
                pressed_inset: RgbaPixel::new(0x06, 0x0A, 0x10, 140),
                focus_ring: focus,
                disabled_off_face: RgbaPixel::new(0x2D, 0x31, 0x3A, 255),
                disabled_off_border: RgbaPixel::new(0x41, 0x47, 0x54, 255),
                disabled_off_ink: RgbaPixel::new(0x7C, 0x83, 0x91, 255),
                disabled_on_face_top: mix_srgb(RgbaPixel::new(0x2D, 0x31, 0x3A, 255), acc, 0.18),
                disabled_on_face_bottom: mix_srgb(RgbaPixel::new(0x2D, 0x31, 0x3A, 255), acc, 0.10),
                disabled_on_border: mix_srgb(RgbaPixel::new(0x4A, 0x51, 0x60, 255), acc, 0.35),
                disabled_on_ink: RgbaPixel::new(0x9E, 0xAD, 0xC4, 255),
                gradients_enabled,
                shadows_enabled,
                highlights_enabled,
            }
        } else {
            let acc = if custom_accent {
                theme.resolved_accent.base.pixel()
            } else {
                RgbaPixel::new(0x41, 0x65, 0x9F, 255)
            };
            // Reference sRGB mixes: 38% accent into white (top), 19% accent into white (bottom).
            let on_top = mix_srgb(RgbaPixel::WHITE, acc, 0.38);
            let on_bottom = mix_srgb(RgbaPixel::WHITE, acc, 0.19);
            let on_solid = mix_srgb(RgbaPixel::WHITE, acc, 0.28);
            // Deep accent ink: 45% accent mixed with 55% #0C172C.
            let deep_navy = RgbaPixel::new(0x0C, 0x17, 0x2C, 255);
            let on_ink = mix_srgb(deep_navy, acc, 0.45);
            let focus = if custom_accent {
                acc
            } else {
                RgbaPixel::new(0x41, 0x65, 0x9F, 255)
            };
            Self {
                corner_radius: radius,
                off_face_top: RgbaPixel::new(0xFF, 0xFF, 0xFF, 255),
                off_face_mid: RgbaPixel::new(0xF6, 0xF7, 0xF9, 255),
                off_face_bottom: RgbaPixel::new(0xE2, 0xE6, 0xED, 255),
                off_solid: RgbaPixel::new(0xF4, 0xF6, 0xF9, 255),
                off_border: RgbaPixel::new(0xA2, 0xAC, 0xBA, 255),
                off_top_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 255),
                off_bottom_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 115),
                off_outer_shadow: RgbaPixel::new(0x23, 0x33, 0x47, 36),
                off_ink: RgbaPixel::new(0x24, 0x2B, 0x38, 255),
                on_face_top: on_top,
                on_face_bottom: on_bottom,
                on_solid,
                on_border: acc,
                on_inset_top: RgbaPixel::new(0x17, 0x34, 0x59, 56),
                on_inset_hairline: RgbaPixel::new(0x12, 0x3B, 0x69, 36),
                on_bottom_edge: RgbaPixel::new(0xFF, 0xFF, 0xFF, 235),
                on_ink,
                hover_border: acc,
                hover_halo: with_alpha(acc, 28),
                pressed_inset: RgbaPixel::new(0x20, 0x32, 0x4A, 51),
                focus_ring: focus,
                disabled_off_face: RgbaPixel::new(0xEB, 0xEE, 0xF3, 255),
                disabled_off_border: RgbaPixel::new(0xC2, 0xC9, 0xD4, 255),
                disabled_off_ink: RgbaPixel::new(0x81, 0x89, 0x97, 255),
                disabled_on_face_top: mix_srgb(RgbaPixel::new(0xEB, 0xEE, 0xF3, 255), acc, 0.22),
                disabled_on_face_bottom: mix_srgb(RgbaPixel::new(0xEB, 0xEE, 0xF3, 255), acc, 0.12),
                disabled_on_border: mix_srgb(RgbaPixel::new(0xB4, 0xBC, 0xC9, 255), acc, 0.45),
                disabled_on_ink: mix_srgb(RgbaPixel::new(0x6D, 0x77, 0x88, 255), acc, 0.25),
                gradients_enabled,
                shadows_enabled,
                highlights_enabled,
            }
        }
    }

    pub fn current() -> Self {
        Self::resolve(&current_theme(), &current_effect_settings())
    }

    /// Returns the content ink color for a toggle button's active/disabled state.
    pub fn content_ink(&self, checked: bool, disabled: bool) -> RgbaPixel {
        match (checked, disabled) {
            (false, false) => self.off_ink,
            (true, false) => self.on_ink,
            (false, true) => self.disabled_off_ink,
            (true, true) => self.disabled_on_ink,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct ScalarTransition {
    start: f32,
    current: f32,
    target: f32,
    elapsed_ms: f32,
    duration_ms: f32,
}

impl ScalarTransition {
    const fn settled(value: f32, duration_ms: f32) -> Self {
        Self {
            start: value,
            current: value,
            target: value,
            elapsed_ms: duration_ms,
            duration_ms,
        }
    }

    fn set_target(&mut self, next: f32, animate: bool) -> bool {
        let next = next.clamp(0.0, 1.0);
        if (self.target - next).abs() <= TRANSITION_EPSILON
            && (!animate || !self.is_animating())
        {
            if !animate {
                self.current = next;
                self.start = next;
                self.elapsed_ms = self.duration_ms;
            }
            return false;
        }
        self.target = next;
        if !animate || self.duration_ms <= 0.0 || (self.current - next).abs() <= TRANSITION_EPSILON {
            self.start = next;
            self.current = next;
            self.elapsed_ms = self.duration_ms;
            return true;
        }
        self.start = self.current;
        self.elapsed_ms = 0.0;
        true
    }

    fn is_animating(self) -> bool {
        (self.current - self.target).abs() > TRANSITION_EPSILON && self.elapsed_ms < self.duration_ms
    }

    fn step(&mut self, dt_ms: f32) -> bool {
        if !self.is_animating() {
            self.current = self.target;
            return false;
        }
        self.elapsed_ms = (self.elapsed_ms + dt_ms.max(0.0)).min(self.duration_ms);
        let raw = (self.elapsed_ms / self.duration_ms).clamp(0.0, 1.0);
        let eased = CssTiming::Bezier([0.0, 0.0, 0.58, 1.0]).apply(f64::from(raw)) as f32;
        self.current = self.start + (self.target - self.start) * eased;
        if raw >= 1.0 || (self.current - self.target).abs() <= TRANSITION_EPSILON {
            self.current = self.target;
            self.elapsed_ms = self.duration_ms;
        }
        self.is_animating()
    }
}

/// Interruptible visual transition state for a Classic ToggleButton.
#[derive(Clone, Copy, Debug)]
pub struct ToggleVisualState {
    checked: ScalarTransition,
    hover: ScalarTransition,
    press: ScalarTransition,
}

impl ToggleVisualState {
    pub const fn new(checked: bool) -> Self {
        let v = if checked { 1.0 } else { 0.0 };
        Self {
            checked: ScalarTransition::settled(v, TOGGLE_STATE_TRANSITION_MS),
            hover: ScalarTransition::settled(0.0, TOGGLE_BRIGHTNESS_TRANSITION_MS),
            press: ScalarTransition::settled(0.0, TOGGLE_BRIGHTNESS_TRANSITION_MS),
        }
    }

    /// Synchronizes targets from WidgetStateFlags (CHECKED / INCONSISTENT / PRELIGHT / ACTIVE).
    pub fn sync_flags(&mut self, flags: WidgetStateFlags, allow_animation: bool) -> bool {
        let animate = allow_animation && current_motion_settings().effective_motion_enabled();
        let disabled = flags.contains(WidgetStateFlags::INSENSITIVE);
        let checked_target = if flags.contains(WidgetStateFlags::CHECKED) {
            1.0
        } else if flags.contains(WidgetStateFlags::INCONSISTENT) {
            0.5
        } else {
            0.0
        };
        let hover_target = if !disabled && flags.contains(WidgetStateFlags::PRELIGHT) {
            1.0
        } else {
            0.0
        };
        let press_target = if !disabled && flags.contains(WidgetStateFlags::ACTIVE) {
            1.0
        } else {
            0.0
        };
        let a = self.checked.set_target(checked_target, animate);
        let b = self.hover.set_target(hover_target, animate);
        let c = self.press.set_target(press_target, animate);
        a || b || c
    }

    pub fn step(&mut self, dt_ms: f32) -> bool {
        let a = self.checked.step(dt_ms);
        let b = self.hover.step(dt_ms);
        let c = self.press.step(dt_ms);
        a || b || c
    }

    pub fn is_animating(&self) -> bool {
        self.checked.is_animating() || self.hover.is_animating() || self.press.is_animating()
    }

    pub fn checked_progress(&self) -> f32 {
        self.checked.current
    }

    pub fn hover_progress(&self) -> f32 {
        self.hover.current
    }

    pub fn press_progress(&self) -> f32 {
        self.press.current
    }
}

fn push_solid(
    out: &mut Vec<VectorClippedPaintFill>,
    path: crate::vector_path::FlattenedPath,
    color: RgbaPixel,
    clip: Option<VectorClipRect>,
) {
    if color.alpha == 0 {
        return;
    }
    out.push(VectorClippedPaintFill {
        fill: VectorPaintFill {
            path: Arc::new(path),
            rule: PathFillRule::NonZero,
            paint: VectorPaint::Solid(ProfiledColor::from_pixel(color, RgbProfile::Srgb)),
        },
        clip,
    });
}

fn push_stroke(
    out: &mut Vec<VectorClippedPaintFill>,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    radius: f64,
    thickness: f64,
    color: RgbaPixel,
    clip: Option<VectorClipRect>,
) -> Result<(), ToolkitError> {
    if color.alpha == 0 || thickness <= 0.0 || w <= 0.0 || h <= 0.0 {
        return Ok(());
    }
    let path = rounded_rect_path(x, y, w, h, [radius; 4])?;
    let stroked = StrokeGeometry::prepare(
        &path,
        &StrokeOptions {
            width: thickness,
            join: StrokeJoin::Round,
            cap: StrokeCap::Round,
            ..StrokeOptions::default()
        },
    )
    .map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::Render, "toggle stroke"))?
    .into_flattened();
    push_solid(out, stroked, color, clip);
    Ok(())
}

/// Paints a Classic ToggleButton face (raised Off, recessed accent-tinted On, hover halo, press,
/// focus ring, disabled) via WidgetDrawContext and returns the integer paint-time Y content offset.
pub fn paint_classic_toggle_button(
    ctx: &WidgetDrawContext,
    bounds: PixelRect,
    flags: WidgetStateFlags,
    visual: &ToggleVisualState,
    style: &ToggleStyle,
) -> Result<i64, ToolkitError> {
    if bounds.is_empty() {
        return Ok(0);
    }
    let scale: ScaleFactor = ctx.device_scale();
    let stroke = snap_thickness(1.0, scale);
    let x = bounds.x() as f64;
    let y = bounds.y() as f64;
    let w = f64::from(bounds.width());
    let h = f64::from(bounds.height());
    let r = style.corner_radius.min(w * 0.5).min(h * 0.5);
    let inner_r = (r - stroke).max(0.0);

    let disabled = flags.contains(WidgetStateFlags::INSENSITIVE);
    let focused = !disabled && flags.contains(WidgetStateFlags::FOCUSED);
    let checked_t = visual.checked_progress().clamp(0.0, 1.0);
    let hover_t = if disabled { 0.0 } else { visual.hover_progress().clamp(0.0, 1.0) };
    let press_t = if disabled { 0.0 } else { visual.press_progress().clamp(0.0, 1.0) };

    let mut fills: Vec<VectorClippedPaintFill> = Vec::with_capacity(10);

    // 1. Hover 3 px accent halo outside border (visible in both Off and On states).
    if hover_t > 0.01 && style.highlights_enabled {
        let halo = with_alpha(
            style.hover_halo,
            (f32::from(style.hover_halo.alpha) * hover_t).round() as u8,
        );
        let halo_pad = TOGGLE_HALO_WIDTH_PX * 0.5;
        push_stroke(
            &mut fills,
            x - halo_pad,
            y - halo_pad,
            w + halo_pad * 2.0,
            h + halo_pad * 2.0,
            r + halo_pad,
            TOGGLE_HALO_WIDTH_PX,
            halo,
            None,
        )?;
    }

    // 2. Outer drop shadow (Off raised) transitioning into fine light bottom edge (On recessed).
    if !disabled && style.shadows_enabled {
        let off_weight = (1.0 - checked_t) * (1.0 - press_t * 0.8);
        if off_weight > 0.02 {
            let shadow = with_alpha(
                style.off_outer_shadow,
                (f32::from(style.off_outer_shadow.alpha) * off_weight).round() as u8,
            );
            let spath = rounded_rect_path(x, y + 1.0, w, h, [r; 4])?;
            push_solid(&mut fills, spath, shadow, None);
        }
    }
    if !disabled && style.highlights_enabled && checked_t > 0.02 {
        let edge_alpha = (f32::from(style.on_bottom_edge.alpha) * checked_t).round() as u8;
        let edge_col = with_alpha(style.on_bottom_edge, edge_alpha);
        let clip_bot = VectorClipRect::from_rect(PixelRect::new(
            bounds.x(),
            bounds.bottom() - 2,
            bounds.width(),
            4,
        ).unwrap_or(bounds)).ok();
        let epath = rounded_rect_path(x, y + 1.0, w, h, [r; 4])?;
        push_solid(&mut fills, epath, edge_col, clip_bot);
    }

    // 3. Main button face fill (Off 3-stop raised gradient blended smoothly into On recessed tint).
    let ix = x + stroke * 0.5;
    let iy = y + stroke * 0.5;
    let iw = (w - stroke).max(1.0);
    let ih = (h - stroke).max(1.0);
    let face_path = rounded_rect_path(ix, iy, iw, ih, [inner_r; 4])?;
    let brightness = 1.0 + hover_t * 0.032 - press_t * 0.06;

    let (face_paint, border_color) = if disabled {
        let b = blend_rgba(style.disabled_off_border, style.disabled_on_border, checked_t);
        if style.gradients_enabled && checked_t > 0.01 {
            let top = blend_rgba(style.disabled_off_face, style.disabled_on_face_top, checked_t);
            let bot = blend_rgba(style.disabled_off_face, style.disabled_on_face_bottom, checked_t);
            (linear_gradient_paint(ix, iy, ix, iy + ih, &[(0.0, top), (1.0, bot)])?, b)
        } else {
            let solid = blend_rgba(style.disabled_off_face, style.disabled_on_face_top, checked_t);
            (VectorPaint::Solid(ProfiledColor::from_pixel(solid, RgbProfile::Srgb)), b)
        }
    } else {
        let base_border = blend_rgba(style.off_border, style.on_border, checked_t);
        let border = blend_rgba(base_border, style.hover_border, hover_t);
        if style.gradients_enabled {
            let off_mid_on = mix_srgb(style.on_face_top, style.on_face_bottom, 0.46);
            let top = scale_brightness(blend_rgba(style.off_face_top, style.on_face_top, checked_t), brightness);
            let mid = scale_brightness(blend_rgba(style.off_face_mid, off_mid_on, checked_t), brightness);
            let bot = scale_brightness(blend_rgba(style.off_face_bottom, style.on_face_bottom, checked_t), brightness);
            (linear_gradient_paint(ix, iy, ix, iy + ih, &[(0.0, top), (0.46, mid), (1.0, bot)])?, border)
        } else {
            let solid = scale_brightness(blend_rgba(style.off_solid, style.on_solid, checked_t), brightness);
            (VectorPaint::Solid(ProfiledColor::from_pixel(solid, RgbProfile::Srgb)), border)
        }
    };

    fills.push(VectorClippedPaintFill {
        fill: VectorPaintFill {
            path: Arc::new(face_path),
            rule: PathFillRule::NonZero,
            paint: face_paint,
        },
        clip: None,
    });

    // 4. Inner relief: Off white top/bottom bevel highlights vs On/Pressed top inner shadow.
    let inner_clip = VectorClipRect::from_rect(PixelRect::new(
        bounds.x() + 1,
        bounds.y() + 1,
        bounds.width().saturating_sub(2).max(1),
        bounds.height().saturating_sub(2).max(1),
    ).unwrap_or(bounds)).ok();

    if !disabled && style.highlights_enabled {
        let raised_strength = (1.0 - checked_t) * (1.0 - press_t);
        if raised_strength > 0.02 {
            let top_hi = with_alpha(
                style.off_top_highlight,
                (f32::from(style.off_top_highlight.alpha) * raised_strength).round() as u8,
            );
            let top_band = VectorClipRect::from_rect(PixelRect::new(
                bounds.x() + 1,
                bounds.y() + 1,
                bounds.width().saturating_sub(2).max(1),
                3,
            ).unwrap_or(bounds)).ok();
            push_stroke(&mut fills, x + stroke, y + stroke, w - stroke * 2.0, h - stroke * 2.0, inner_r, stroke, top_hi, top_band)?;

            let bot_hi = with_alpha(
                style.off_bottom_highlight,
                (f32::from(style.off_bottom_highlight.alpha) * raised_strength).round() as u8,
            );
            let bot_band = VectorClipRect::from_rect(PixelRect::new(
                bounds.x() + 1,
                bounds.bottom().saturating_sub(3),
                bounds.width().saturating_sub(2).max(1),
                3,
            ).unwrap_or(bounds)).ok();
            push_stroke(&mut fills, x + stroke, y + stroke, w - stroke * 2.0, h - stroke * 2.0, inner_r, stroke, bot_hi, bot_band)?;
        }
    }

    let inset_strength = checked_t.max(press_t * 0.9);
    if style.shadows_enabled && inset_strength > 0.02 && bounds.height() >= 8 {
        let inset_h = (5.0_f64).min(ih * 0.35);
        let base_top = if press_t > checked_t {
            style.pressed_inset
        } else {
            style.on_inset_top
        };
        let alpha_scale = if disabled { 0.45 } else { 1.0 } * inset_strength;
        let top_col = with_alpha(base_top, (f32::from(base_top.alpha) * alpha_scale).round() as u8);
        let fade_col = with_alpha(base_top, 0);
        let inset_path = rounded_rect_path(ix, iy, iw, inset_h + inner_r, [inner_r; 4])?;
        let inset_band = VectorClipRect::from_rect(PixelRect::new(
            bounds.x() + 1,
            bounds.y() + 1,
            bounds.width().saturating_sub(2).max(1),
            inset_h.ceil() as u32,
        ).unwrap_or(bounds)).ok();
        fills.push(VectorClippedPaintFill {
            fill: VectorPaintFill {
                path: Arc::new(inset_path),
                rule: PathFillRule::NonZero,
                paint: linear_gradient_paint(ix, iy, ix, iy + inset_h, &[(0.0, top_col), (1.0, fade_col)])?,
            },
            clip: inset_band.or(inner_clip),
        });
        if !disabled && checked_t > 0.02 {
            let line_col = with_alpha(
                style.on_inset_hairline,
                (f32::from(style.on_inset_hairline.alpha) * checked_t).round() as u8,
            );
            let top_line_clip = VectorClipRect::from_rect(PixelRect::new(
                bounds.x() + 1,
                bounds.y() + 1,
                bounds.width().saturating_sub(2).max(1),
                2,
            ).unwrap_or(bounds)).ok();
            push_stroke(
                &mut fills,
                x + stroke,
                y + stroke,
                w - stroke * 2.0,
                h - stroke * 2.0,
                inner_r,
                stroke,
                line_col,
                top_line_clip,
            )?;
        }
    }

    // 5. Crisp 1 px outer rounded border.
    push_stroke(
        &mut fills,
        x + stroke * 0.5,
        y + stroke * 0.5,
        w - stroke,
        h - stroke,
        r,
        stroke,
        border_color,
        None,
    )?;

    // 6. Distinct 2 px keyboard focus ring at 3 px outer clearance (visible in Off and On).
    if focused {
        let ring_w = snap_thickness(TOGGLE_FOCUS_RING_WIDTH_PX, scale);
        let pad = TOGGLE_FOCUS_RING_OFFSET_PX + ring_w * 0.5;
        push_stroke(
            &mut fills,
            x - pad,
            y - pad,
            w + pad * 2.0,
            h + pad * 2.0,
            r + pad,
            ring_w,
            style.focus_ring,
            None,
        )?;
    }

    ctx.paint_vector_paints(&fills)?;

    // Paint-time integer 1 px downward content shift when On (snapped at midpoint so text stays sharp).
    let content_offset_y = if checked_t >= 0.5 || (!disabled && press_t >= 0.5) {
        TOGGLE_ON_CONTENT_OFFSET_Y_PX
    } else {
        0
    };
    Ok(content_offset_y)
}

/// Returns scoped Classic Light/Dark CSS defaults for ToggleButton label foreground inheritance.
pub fn toggle_button_css(is_dark: bool, accent_hex: &str) -> String {
    if is_dark {
        format!(
            "button:checked {{ background-color: #354764; border-color: {accent_hex}; color: #f2f6ff; }}\n\
             button:checked label {{ color: #f2f6ff; }}\n\
             button:disabled:checked, button:disabled:checked label {{ color: #9eadc4; }}\n"
        )
    } else {
        let on_ink = if accent_hex.eq_ignore_ascii_case("#41659f") {
            "#243a60".to_owned()
        } else {
            "#1c2f4f".to_owned()
        };
        format!(
            "button:checked {{ background-color: #ced9eb; border-color: {accent_hex}; color: {on_ink}; }}\n\
             button:checked label {{ color: {on_ink}; }}\n\
             button:disabled:checked, button:disabled:checked label {{ color: #64738b; }}\n"
        )
    }
}
