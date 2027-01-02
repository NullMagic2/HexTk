//! Module: hex_toolkit.window_chrome
//! Purpose: Centralized base window decoration geometry, shared SVG control artwork,
//! theme-configurable Classic Light/Dark/Ocaso palettes, 140ms reduced-motion-aware
//! button animations, hit-testing, and unified CPU/GPU native frame rendering.
//! Created: 2026-12-26
//! Architecture: Single source of truth shared by HexTk Window, HeaderBar, Wayland shadow,
//! and Hexface WM title bars. Preserves custom application title bars and Ocaso palettes.

#![deny(unsafe_code)]

use crate::color::{ProfiledColor, RgbProfile};
use crate::css_animation::CssTiming;
use crate::effects::{EffectSettings, current_effect_settings};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::GdkRectangle;
use crate::image::{ImageError, ImageIcon, ImageIconProvider, ImageIconRequest, ImagePixels};
use crate::motion::current_motion_settings;
use crate::scaling::ScaleFactor;
use crate::surface::RgbaPixel;
use crate::svg::SvgDocument;
use crate::theme::{Theme, ThemeColor, ThemeVariant, current_theme};
use crate::vector_path::{FlattenOptions, FlattenedPath, PathBuilder, PathCommand, PathFillRule, PathPoint};
use crate::vector_render::{
    VectorClipRect, VectorClippedPaintFill, VectorGradientInterpolation, VectorGradientSpread,
    VectorGradientStop, VectorLinearGradient, VectorPaint, VectorPaintFill,
};
use crate::vector_stroke::{StrokeCap, StrokeGeometry, StrokeJoin, StrokeOptions};
use crate::widget::WidgetDrawContext;
use crate::window::WindowControlRequest;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

/// Default restored window corner radius in logical pixels (Gemini Neon Classic Light).
pub const CLASSIC_CORNER_RADIUS_PX: f64 = 20.0;
/// Minimum total title bar height in logical pixels including the 1 px bottom divider.
pub const CLASSIC_TITLEBAR_HEIGHT_PX: u32 = 47;
/// Diameter of each circular window control button in logical pixels.
pub const CLASSIC_BUTTON_DIAMETER_PX: u32 = 27;
/// Gap between adjacent circular window control buttons in logical pixels.
pub const CLASSIC_BUTTON_GAP_PX: u32 = 6;
/// Inset from the trailing inner window edge to the trailing-most control button.
pub const CLASSIC_BUTTON_TRAILING_INSET_PX: u32 = 10;
/// Rendered logical size of window control SVG symbols (from 16x16 viewBox).
pub const CLASSIC_CONTROL_ICON_PX: u32 = 18;
/// Symmetric horizontal reserve on both sides of the title for 3-button centered layout.
pub const CLASSIC_TITLE_RESERVE_PX: u32 = 111;
/// Window width breakpoint at or below which compact leading-aligned title layout engages.
pub const CLASSIC_COMPACT_BREAKPOINT_PX: u32 = 350;
/// Leading title inset in compact mode (<= 350 px).
pub const CLASSIC_COMPACT_LEADING_INSET_PX: u32 = 14;
/// Title font sizes in logical pixels (normal and compact).
pub const CLASSIC_TITLE_FONT_PX: f64 = 16.0;
pub const CLASSIC_TITLE_COMPACT_FONT_PX: f64 = 15.0;
pub const CLASSIC_TITLE_LINE_HEIGHT: f64 = 1.3;
pub const CLASSIC_TITLE_TRACKING_EM: f64 = -0.015;
/// Restored windows use a single edge. Custom styles can opt into a second highlight.
pub const CLASSIC_OUTER_RIM_WIDTH_PX: f64 = 1.0;
pub const CLASSIC_INNER_HIGHLIGHT_WIDTH_PX: f64 = 0.0;
/// Restored window drop shadow geometry (#171524 at 32%, offset 0/12, blur 26, spread -7).
pub const CLASSIC_SHADOW_COLOR: RgbaPixel = RgbaPixel::new(0x17, 0x15, 0x24, 82);
pub const CLASSIC_SHADOW_OFFSET_X_PX: f64 = 0.0;
pub const CLASSIC_SHADOW_OFFSET_Y_PX: f64 = 12.0;
pub const CLASSIC_SHADOW_BLUR_PX: f64 = 26.0;
pub const CLASSIC_SHADOW_SPREAD_PX: f64 = -7.0;
/// Control hover transition duration in milliseconds (clamped to 0 under reduced motion).
pub const CLASSIC_HOVER_TRANSITION_MS: u32 = 140;
/// Brightness multiplier applied to window control circles while pressed.
pub const CLASSIC_PRESSED_BRIGHTNESS: f32 = 0.91;
/// Keyboard focus ring metrics around window control buttons.
pub const CLASSIC_FOCUS_RING_WIDTH_PX: f64 = 2.0;
pub const CLASSIC_FOCUS_RING_OFFSET_PX: f64 = 1.0;

const SVG_MINIMIZE: &str = include_str!("resources/window_controls/minimize.svg");
const SVG_MAXIMIZE: &str = include_str!("resources/window_controls/maximize.svg");
const SVG_RESTORE: &str = include_str!("resources/window_controls/restore.svg");
const SVG_CLOSE: &str = include_str!("resources/window_controls/close.svg");

const QUARTER_ARC_KAPPA: f64 = 0.552_284_749_830_793_6;
const MAX_ICON_CACHE_ENTRIES: usize = 64;

/// Canonical window decoration control kinds shared by HexTk and Hexface.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum WindowControlKind {
    Minimize,
    Maximize,
    Restore,
    Close,
}

impl WindowControlKind {
    pub const fn from_request(action: WindowControlRequest) -> Self {
        match action {
            WindowControlRequest::Minimize => Self::Minimize,
            WindowControlRequest::Maximize => Self::Maximize,
            WindowControlRequest::Restore => Self::Restore,
            WindowControlRequest::Close => Self::Close,
        }
    }

    pub(crate) const fn icon_name(self) -> &'static str {
        match self {
            Self::Minimize => "window-minimize-symbolic",
            Self::Maximize => "window-maximize-symbolic",
            Self::Restore => "window-restore-symbolic",
            Self::Close => "window-close-symbolic",
        }
    }

    pub fn from_icon_name(name: &str) -> Option<Self> {
        match name {
            "window-minimize-symbolic" | "window-minimize" => Some(Self::Minimize),
            "window-maximize-symbolic" | "window-maximize" => Some(Self::Maximize),
            "window-restore-symbolic" | "window-restore" => Some(Self::Restore),
            "window-close-symbolic" | "window-close" => Some(Self::Close),
            _ => None,
        }
    }

    pub const fn svg_source(self) -> &'static str {
        match self {
            Self::Minimize => SVG_MINIMIZE,
            Self::Maximize => SVG_MAXIMIZE,
            Self::Restore => SVG_RESTORE,
            Self::Close => SVG_CLOSE,
        }
    }

    pub const fn css_class(self) -> &'static str {
        match self {
            Self::Minimize => "minimize",
            Self::Maximize | Self::Restore => "maximize",
            Self::Close => "close",
        }
    }

    pub const fn accessible_name(self) -> &'static str {
        match self {
            Self::Minimize => "Minimize",
            Self::Maximize => "Maximize",
            Self::Restore => "Restore",
            Self::Close => "Close",
        }
    }
}

/// Returns the canonical SVG source for one shared window control symbol.
pub const fn window_control_svg(kind: WindowControlKind) -> &'static str {
    kind.svg_source()
}

/// Shared logical metrics for the unified base window frame and title bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowChromeMetrics {
    pub corner_radius: f64,
    pub outer_rim_width: f64,
    pub inner_highlight_width: f64,
    pub titlebar_height: u32,
    pub divider_height: u32,
    pub button_diameter: u32,
    pub button_gap: u32,
    pub button_trailing_inset: u32,
    pub icon_size: u32,
    pub title_reserve: u32,
    pub compact_breakpoint: u32,
    pub compact_leading_inset: u32,
    pub title_font_px: f64,
    pub title_compact_font_px: f64,
    pub hover_transition_ms: u32,
    pub pressed_brightness: f32,
    pub focus_ring_width: f64,
    pub focus_ring_offset: f64,
}

impl Default for WindowChromeMetrics {
    fn default() -> Self {
        Self::classic()
    }
}

impl WindowChromeMetrics {
    pub const fn classic() -> Self {
        Self {
            corner_radius: CLASSIC_CORNER_RADIUS_PX,
            outer_rim_width: CLASSIC_OUTER_RIM_WIDTH_PX,
            inner_highlight_width: CLASSIC_INNER_HIGHLIGHT_WIDTH_PX,
            titlebar_height: CLASSIC_TITLEBAR_HEIGHT_PX,
            divider_height: 1,
            button_diameter: CLASSIC_BUTTON_DIAMETER_PX,
            button_gap: CLASSIC_BUTTON_GAP_PX,
            button_trailing_inset: CLASSIC_BUTTON_TRAILING_INSET_PX,
            icon_size: CLASSIC_CONTROL_ICON_PX,
            title_reserve: CLASSIC_TITLE_RESERVE_PX,
            compact_breakpoint: CLASSIC_COMPACT_BREAKPOINT_PX,
            compact_leading_inset: CLASSIC_COMPACT_LEADING_INSET_PX,
            title_font_px: CLASSIC_TITLE_FONT_PX,
            title_compact_font_px: CLASSIC_TITLE_COMPACT_FONT_PX,
            hover_transition_ms: CLASSIC_HOVER_TRANSITION_MS,
            pressed_brightness: CLASSIC_PRESSED_BRIGHTNESS,
            focus_ring_width: CLASSIC_FOCUS_RING_WIDTH_PX,
            focus_ring_offset: CLASSIC_FOCUS_RING_OFFSET_PX,
        }
    }

    /// Computes horizontal space consumed by `count` trailing circular controls plus trailing inset.
    pub const fn controls_trailing_span(&self, count: usize) -> u32 {
        if count == 0 {
            return self.compact_leading_inset;
        }
        let n = count as u32;
        let buttons = n.saturating_mul(self.button_diameter);
        let gaps = n.saturating_sub(1).saturating_mul(self.button_gap);
        self.button_trailing_inset + buttons + gaps + 8
    }

    /// Returns effective hover transition duration in ms honoring reduced motion.
    pub fn effective_transition_ms(&self) -> u32 {
        let motion = current_motion_settings();
        if motion.effective_motion_enabled() {
            self.hover_transition_ms
        } else {
            0
        }
    }
}

/// Independently configurable color and effect palette for the unified base window frame.
/// Classic Light, Classic Dark, and Ocaso/Verano themes each configure their own colors
/// while sharing one layout, control artwork, interaction, and rendering pipeline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowChromeStyle {
    pub metrics: WindowChromeMetrics,
    pub surface_top: RgbaPixel,
    pub surface_mid: RgbaPixel,
    pub surface_mid_stop: f32,
    pub surface_bottom: RgbaPixel,
    pub surface_angle_deg: f32,
    pub titlebar_top: RgbaPixel,
    pub titlebar_bottom: RgbaPixel,
    pub titlebar_backdrop: RgbaPixel,
    pub divider: RgbaPixel,
    pub divider_highlight: RgbaPixel,
    pub outer_rim: RgbaPixel,
    pub inner_highlight: RgbaPixel,
    pub shadow_color: RgbaPixel,
    pub shadow_offset: (f64, f64),
    pub shadow_blur: f64,
    pub shadow_spread: f64,
    pub title_text: RgbaPixel,
    pub title_backdrop: RgbaPixel,
    pub button_fill_rest: RgbaPixel,
    pub button_fill_hover: RgbaPixel,
    pub button_top_highlight: RgbaPixel,
    pub button_shadow: RgbaPixel,
    pub button_glyph_rest: RgbaPixel,
    pub close_fill_hover: RgbaPixel,
    pub close_glyph_hover: RgbaPixel,
    pub focus_ring: RgbaPixel,
}

impl Default for WindowChromeStyle {
    fn default() -> Self {
        Self::classic_light()
    }
}

impl WindowChromeStyle {
    /// Exact Gemini Neon Classic Light visual contract (balanced silver body gradient).
    pub const fn classic_light() -> Self {
        Self {
            metrics: WindowChromeMetrics::classic(),
            surface_top: RgbaPixel::new(0xFB, 0xFC, 0xFD, 255),
            surface_mid: RgbaPixel::new(0xED, 0xF0, 0xF3, 255),
            surface_mid_stop: 0.50,
            surface_bottom: RgbaPixel::new(0xD6, 0xDB, 0xE2, 255),
            surface_angle_deg: 180.0,
            titlebar_top: RgbaPixel::new(0xE8, 0xE8, 0xE9, 255),
            titlebar_bottom: RgbaPixel::new(0xD9, 0xDA, 0xDD, 255),
            titlebar_backdrop: RgbaPixel::new(0xEE, 0xEF, 0xF1, 255),
            divider: RgbaPixel::new(0x38, 0x3B, 0x44, 51),
            divider_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 163),
            outer_rim: RgbaPixel::new(0xB4, 0xBB, 0xC7, 255),
            inner_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 128),
            shadow_color: CLASSIC_SHADOW_COLOR,
            shadow_offset: (CLASSIC_SHADOW_OFFSET_X_PX, CLASSIC_SHADOW_OFFSET_Y_PX),
            shadow_blur: CLASSIC_SHADOW_BLUR_PX,
            shadow_spread: CLASSIC_SHADOW_SPREAD_PX,
            title_text: RgbaPixel::new(0x28, 0x2B, 0x31, 255),
            title_backdrop: RgbaPixel::new(0x6E, 0x73, 0x7E, 255),
            button_fill_rest: RgbaPixel::new(0xFF, 0xFF, 0xFF, 122),
            button_fill_hover: RgbaPixel::new(0xFF, 0xFF, 0xFF, 240),
            button_top_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 82),
            button_shadow: RgbaPixel::new(0x24, 0x26, 0x33, 9),
            button_glyph_rest: RgbaPixel::new(0x26, 0x29, 0x32, 255),
            close_fill_hover: RgbaPixel::new(0xC4, 0x3D, 0x4A, 255),
            close_glyph_hover: RgbaPixel::new(0xFF, 0xFF, 0xFF, 255),
            focus_ring: RgbaPixel::new(0x46, 0x67, 0xA0, 255),
        }
    }

    /// Classic Dark sibling palette preserving identical geometry and control shapes.
    pub const fn classic_dark() -> Self {
        Self {
            metrics: WindowChromeMetrics::classic(),
            surface_top: RgbaPixel::new(0x23, 0x25, 0x2B, 255),
            surface_mid: RgbaPixel::new(0x1E, 0x20, 0x26, 255),
            surface_mid_stop: 0.47,
            surface_bottom: RgbaPixel::new(0x18, 0x1A, 0x20, 255),
            surface_angle_deg: 170.0,
            titlebar_top: RgbaPixel::new(0x30, 0x33, 0x3B, 255),
            titlebar_bottom: RgbaPixel::new(0x27, 0x2A, 0x31, 255),
            titlebar_backdrop: RgbaPixel::new(0x24, 0x26, 0x2C, 255),
            divider: RgbaPixel::new(0x0B, 0x0C, 0x10, 120),
            divider_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 24),
            outer_rim: RgbaPixel::new(0x54, 0x59, 0x66, 255),
            inner_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 20),
            shadow_color: RgbaPixel::new(0x06, 0x07, 0x0D, 140),
            shadow_offset: (CLASSIC_SHADOW_OFFSET_X_PX, CLASSIC_SHADOW_OFFSET_Y_PX),
            shadow_blur: CLASSIC_SHADOW_BLUR_PX,
            shadow_spread: CLASSIC_SHADOW_SPREAD_PX,
            title_text: RgbaPixel::new(0xEA, 0xEC, 0xF2, 255),
            title_backdrop: RgbaPixel::new(0x9A, 0xA0, 0xAE, 255),
            button_fill_rest: RgbaPixel::new(0xFF, 0xFF, 0xFF, 28),
            button_fill_hover: RgbaPixel::new(0xFF, 0xFF, 0xFF, 64),
            button_top_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 32),
            button_shadow: RgbaPixel::new(0x00, 0x00, 0x00, 36),
            button_glyph_rest: RgbaPixel::new(0xEB, 0xEE, 0xF5, 255),
            close_fill_hover: RgbaPixel::new(0xC4, 0x3D, 0x4A, 255),
            close_glyph_hover: RgbaPixel::new(0xFF, 0xFF, 0xFF, 255),
            focus_ring: RgbaPixel::new(0x6D, 0x98, 0xDF, 255),
        }
    }

    /// Resolves window chrome colors from a Theme and EffectSettings while preserving
    /// custom theme palettes (such as Hexface Ocaso / Verano) independently from Classic Light.
    pub fn for_theme(theme: &Theme, effects: &EffectSettings) -> Self {
        let mut style = if theme.variant == ThemeVariant::Dark {
            Self::classic_dark()
        } else {
            Self::classic_light()
        };

        // Detect custom/Ocaso palettes whose window/elevated surfaces differ from plain Classic.
        let default_theme = Theme::for_variant(theme.variant);
        let custom_palette = theme.palette.surfaces.elevated != default_theme.palette.surfaces.elevated
            || theme.palette.surfaces.panel != default_theme.palette.surfaces.panel
            || theme.palette.surfaces.window != default_theme.palette.surfaces.window;

        if custom_palette {
            let win = theme.palette.surfaces.window;
            let elev = theme.palette.surfaces.elevated;
            let div = theme.palette.borders.divider;
            let txt = theme.palette.text.primary;
            let muted = theme.palette.text.muted;
            let focus = theme.palette.borders.focus_ring;

            style.surface_top = win.mix(ThemeColor::WHITE, 0.06).pixel();
            style.surface_mid = win.pixel();
            style.surface_bottom = win.mix(div, 0.08).pixel();
            style.titlebar_top = elev.mix(ThemeColor::WHITE, 0.05).pixel();
            style.titlebar_bottom = elev.mix(div, 0.10).pixel();
            style.titlebar_backdrop = win.pixel();
            style.divider = div.pixel();
            style.outer_rim = win.mix(div, 0.65).pixel();
            style.title_text = txt.pixel();
            style.title_backdrop = muted.pixel();
            style.button_glyph_rest = txt.pixel();
            style.focus_ring = focus.pixel();
        }

        if !effects.effective_corners().enabled {
            style.metrics.corner_radius = 0.0;
        }
        if !effects.effective_gradients().needs_gradient_pass() {
            style.surface_top = style.surface_mid;
            style.surface_bottom = style.surface_mid;
            style.titlebar_top = style.titlebar_bottom;
        }
        if !effects.effective_border_highlights().needs_rim_pass() {
            style.outer_rim = RgbaPixel::new(0, 0, 0, 0);
            style.inner_highlight = RgbaPixel::new(0, 0, 0, 0);
            style.divider_highlight = RgbaPixel::new(0, 0, 0, 0);
        }
        style
    }

    /// Resolves the live global base window style from current Theme and EffectSettings.
    pub fn current() -> Self {
        Self::for_theme(&current_theme(), &current_effect_settings())
    }

    /// Generates scoped CSS rules for HexTk default-decoration windows and header bars.
    /// Does not override custom application title bars or non-default-decoration headers.
    pub fn to_scoped_css(&self, transition_ms: u32) -> String {
        let m = self.metrics;
        let radius = m.corner_radius.round() as u32;
        let tb_h = m.titlebar_height;
        let btn_d = m.button_diameter;
        let fw = m.focus_ring_width.round() as u32;
        let fo = m.focus_ring_offset.round() as u32;
        let surf_top = rgba_css(self.surface_top);
        let surf_mid = rgba_css(self.surface_mid);
        let surf_bot = rgba_css(self.surface_bottom);
        let mid_pct = (self.surface_mid_stop * 100.0).round() as u32;
        let tb_top = rgba_css(self.titlebar_top);
        let tb_bot = rgba_css(self.titlebar_bottom);
        let tb_back = rgba_css(self.titlebar_backdrop);
        let div = rgba_css(self.divider);
        let div_hi = rgba_css(self.divider_highlight);
        let title_col = rgba_css(self.title_text);
        let title_back = rgba_css(self.title_backdrop);
        let btn_rest = rgba_css(self.button_fill_rest);
        let btn_hover = rgba_css(self.button_fill_hover);
        let btn_hi = rgba_css(self.button_top_highlight);
        let btn_sh = rgba_css(self.button_shadow);
        let glyph = rgba_css(self.button_glyph_rest);
        let close_bg = rgba_css(self.close_fill_hover);
        let close_fg = rgba_css(self.close_glyph_hover);
        let focus = rgba_css(self.focus_ring);
        let btn_active = rgba_css(scale_rgb_brightness(self.button_fill_hover, m.pressed_brightness));
        let close_active = rgba_css(scale_rgb_brightness(self.close_fill_hover, m.pressed_brightness));
        let transition_decl = if transition_ms > 0 {
            format!("transition-property: background-color, color; transition-duration: {transition_ms}ms; transition-timing-function: ease;")
        } else {
            "transition-property: none; transition-duration: 0ms;".to_owned()
        };

        format!(
            concat!(
                "window.csd.default-decoration, window.solid-csd.default-decoration {{ border-radius: {radius}px; background-color: {surf_mid}; background-image: linear-gradient(180deg, {surf_top}, {surf_mid} {mid_pct}%, {surf_bot}); color: {title_col}; }}\n",
                "window.csd.default-decoration.maximized, window.csd.default-decoration.fullscreen, window.solid-csd.default-decoration.maximized, window.solid-csd.default-decoration.fullscreen {{ border-radius: 0px; }}\n",
                "headerbar.default-decoration {{ min-height: {tb_h}px; padding: 0px; border: 0px solid transparent; border-bottom: 1px solid {div}; border-radius: {radius}px {radius}px 0px 0px; color: {title_col}; background-color: {tb_top}; background-image: linear-gradient(180deg, {tb_top}, {tb_bot}); box-shadow: 0px 1px 0px {div_hi}; }}\n",
                "window.maximized headerbar.default-decoration, window.fullscreen headerbar.default-decoration {{ border-radius: 0px; }}\n",
                "headerbar.default-decoration:backdrop {{ background-color: {tb_back}; background-image: none; color: {title_back}; }}\n",
                "headerbar.default-decoration .title {{ font-family: Ubuntu, Cantarell, \"Noto Sans\", sans-serif; font-size: 16px; font-weight: 700; letter-spacing: -0.24px; color: {title_col}; padding: 0px; }}\n",
                "headerbar.default-decoration.compact .title {{ font-size: 15px; letter-spacing: -0.22px; }}\n",
                "headerbar.default-decoration:backdrop .title {{ color: {title_back}; }}\n",
                "headerbar.default-decoration button.titlebutton {{ min-width: {btn_d}px; min-height: {btn_d}px; padding: 0px; margin: 0px; border: 0px solid transparent; border-radius: 9999px; color: {glyph}; background-color: {btn_rest}; background-image: none; box-shadow: inset 0px 1px 0px {btn_hi}, 0px 1px 2px {btn_sh}; {transition_decl} }}\n",
                "headerbar.default-decoration button.titlebutton:hover {{ background-color: {btn_hover}; border: 0px solid transparent; }}\n",
                "headerbar.default-decoration button.titlebutton:active {{ background-color: {btn_active}; border: 0px solid transparent; }}\n",
                "headerbar.default-decoration button.titlebutton.close:hover {{ background-color: {close_bg}; color: {close_fg}; border: 0px solid transparent; }}\n",
                "headerbar.default-decoration button.titlebutton.close:hover image {{ color: {close_fg}; }}\n",
                "headerbar.default-decoration button.titlebutton.close:active {{ background-color: {close_active}; color: {close_fg}; border: 0px solid transparent; }}\n",
                "headerbar.default-decoration button.titlebutton.close:active image {{ color: {close_fg}; }}\n",
                "headerbar.default-decoration button.titlebutton:focus {{ outline-color: {focus}; outline-style: solid; outline-width: {fw}px; outline-offset: {fo}px; border: 0px solid transparent; }}\n",
                "headerbar.default-decoration button.titlebutton:backdrop {{ color: {title_back}; }}\n"
            ),
            radius = radius,
            surf_top = surf_top,
            surf_mid = surf_mid,
            mid_pct = mid_pct,
            surf_bot = surf_bot,
            tb_h = tb_h,
            div = div,
            tb_top = tb_top,
            tb_bot = tb_bot,
            tb_back = tb_back,
            div_hi = div_hi,
            title_col = title_col,
            title_back = title_back,
            btn_d = btn_d,
            glyph = glyph,
            btn_rest = btn_rest,
            btn_hi = btn_hi,
            btn_sh = btn_sh,
            transition_decl = transition_decl,
            btn_hover = btn_hover,
            btn_active = btn_active,
            close_bg = close_bg,
            close_fg = close_fg,
            close_active = close_active,
            focus = focus,
            fw = fw,
            fo = fo,
        )
    }
}

/// Returns the canonical Classic Light default-decoration stylesheet (respecting current motion).
pub fn classic_light_decoration_css() -> String {
    let style = WindowChromeStyle::classic_light();
    style.to_scoped_css(style.metrics.effective_transition_ms())
}

/// Positioned circular control slot inside a WindowChromeLayout.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WindowChromeButtonSlot {
    pub kind: WindowControlKind,
    /// Logical rect (27x27 px) inside window coordinates.
    pub logical_rect: GdkRectangle,
    /// Device-pixel rect snapped at the layout's ScaleFactor.
    pub device_rect: GdkRectangle,
    /// Index counting inward from the trailing edge (0 = Close in default layout).
    pub index_from_trailing: usize,
}

/// Unified logical & device-pixel layout for a base window's title bar, title label, and controls.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowChromeLayout {
    pub width: u32,
    pub height: u32,
    pub scale: ScaleFactor,
    pub rtl: bool,
    pub compact: bool,
    pub maximized_or_fullscreen: bool,
    pub corner_radii: [f64; 4],
    pub titlebar_rect: GdkRectangle,
    pub divider_rect: GdkRectangle,
    pub divider_highlight_rect: GdkRectangle,
    pub content_rect: GdkRectangle,
    pub title_rect: GdkRectangle,
    pub title_centered: bool,
    pub title_font_px: f64,
    pub buttons: Vec<WindowChromeButtonSlot>,
}

impl WindowChromeLayout {
    /// Computes exact window chrome geometry for any logical size, fractional scale, control list,
    /// RTL direction, and maximized/fullscreen state.
    pub fn compute(
        metrics: WindowChromeMetrics,
        width: u32,
        height: u32,
        scale: ScaleFactor,
        controls: &[WindowControlKind],
        rtl: bool,
        maximized: bool,
        fullscreen: bool,
    ) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        let max_or_full = maximized || fullscreen;
        let corner_radii = if max_or_full {
            [0.0; 4]
        } else {
            [metrics.corner_radius; 4]
        };

        let tb_h = if fullscreen { 0 } else { metrics.titlebar_height.min(h) };
        let div_h = if tb_h > 0 { metrics.divider_height.min(tb_h) } else { 0 };
        let titlebar_rect = GdkRectangle {
            x: 0,
            y: 0,
            width: w as i32,
            height: tb_h as i32,
        };
        let divider_rect = GdkRectangle {
            x: 0,
            y: tb_h.saturating_sub(div_h) as i32,
            width: w as i32,
            height: div_h as i32,
        };
        let divider_highlight_rect = GdkRectangle {
            x: 0,
            y: tb_h as i32,
            width: w as i32,
            height: if tb_h < h && tb_h > 0 { 1 } else { 0 },
        };
        let content_rect = GdkRectangle {
            x: 0,
            y: tb_h as i32,
            width: w as i32,
            height: h.saturating_sub(tb_h) as i32,
        };

        let btn_d = metrics.button_diameter as i32;
        let gap = metrics.button_gap as i32;
        let inset = metrics.button_trailing_inset as i32;
        let btn_y = ((tb_h as i32 - div_h as i32) - btn_d).max(0) / 2;

        let mut buttons = Vec::with_capacity(controls.len());
        let count = controls.len();
        if tb_h > 0 && count > 0 {
            // Controls are ordered leading-to-trailing (e.g. [Minimize, Maximize, Close]).
            // In LTR they sit at the right edge; in RTL they mirror to the left edge.
            for (idx, &kind) in controls.iter().enumerate() {
                let from_trailing = count - 1 - idx;
                let offset_from_edge = inset + (from_trailing as i32) * (btn_d + gap);
                let bx = if rtl {
                    offset_from_edge
                } else {
                    (w as i32) - offset_from_edge - btn_d
                };
                let logical_rect = GdkRectangle {
                    x: bx,
                    y: btn_y,
                    width: btn_d,
                    height: btn_d,
                };
                let device_rect = snap_rect(logical_rect, scale);
                buttons.push(WindowChromeButtonSlot {
                    kind,
                    logical_rect,
                    device_rect,
                    index_from_trailing: from_trailing,
                });
            }
        }

        let compact = w <= metrics.compact_breakpoint;
        let trailing_span = metrics.controls_trailing_span(count);
        let (title_x, title_w, title_centered, title_font_px) = if tb_h == 0 {
            (0, 0, false, metrics.title_font_px)
        } else if compact {
            let lead = metrics.compact_leading_inset;
            let trail = trailing_span;
            let avail = w.saturating_sub(lead + trail);
            let x = if rtl { trail } else { lead };
            (x as i32, avail as i32, false, metrics.title_compact_font_px)
        } else {
            let reserve = metrics.title_reserve.max(trailing_span);
            let avail = w.saturating_sub(reserve.saturating_mul(2));
            (reserve as i32, avail as i32, true, metrics.title_font_px)
        };

        let title_rect = GdkRectangle {
            x: title_x,
            y: 0,
            width: title_w,
            height: tb_h.saturating_sub(div_h) as i32,
        };

        Self {
            width: w,
            height: h,
            scale,
            rtl,
            compact,
            maximized_or_fullscreen: max_or_full,
            corner_radii,
            titlebar_rect,
            divider_rect,
            divider_highlight_rect,
            content_rect,
            title_rect,
            title_centered,
            title_font_px,
            buttons,
        }
    }

    /// Hit-tests a logical point against the exact circular control buttons.
    /// Clicks in the 6 px gaps or margins strictly return None.
    pub fn hit_test_logical(&self, x: f64, y: f64) -> Option<WindowControlKind> {
        self.hit_test_slot_logical(x, y).map(|slot| slot.kind)
    }

    /// Hit-tests a logical point and returns the matching button slot.
    pub fn hit_test_slot_logical(&self, x: f64, y: f64) -> Option<WindowChromeButtonSlot> {
        for &slot in &self.buttons {
            let r = slot.logical_rect;
            let radius = f64::from(r.width) * 0.5;
            let cx = f64::from(r.x) + radius;
            let cy = f64::from(r.y) + radius;
            if (x - cx).hypot(y - cy) <= radius {
                return Some(slot);
            }
        }
        None
    }

    /// Hit-tests a device-pixel point (used by X11/Wayland WMs such as Hexface WM).
    /// Returns the button index counted from the trailing edge, or None for gaps/margins.
    pub fn hit_test_device_index(&self, dev_x: i32, dev_y: i32) -> Option<usize> {
        let scale_f = f64::from(self.scale.numerator()) / f64::from(self.scale.denominator().max(1));
        let lx = (f64::from(dev_x) + 0.5) / scale_f;
        let ly = (f64::from(dev_y) + 0.5) / scale_f;
        self.hit_test_slot_logical(lx, ly)
            .map(|slot| slot.index_from_trailing)
    }
}

/// Interactive state for one window control button.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct WindowControlState {
    pub hovered: bool,
    pub pressed: bool,
    pub focused: bool,
}

/// Per-button 140 ms ease animation controller for window chrome controls.
/// Respects reduced motion (snaps immediately) and stops all work at rest.
#[derive(Clone, Debug)]
pub struct WindowChromeAnimator {
    progress: [f32; 4],
    targets: [f32; 4],
    elapsed_ms: [f32; 4],
    start_vals: [f32; 4],
    duration_ms: u32,
}

impl Default for WindowChromeAnimator {
    fn default() -> Self {
        Self::new(CLASSIC_HOVER_TRANSITION_MS)
    }
}

impl WindowChromeAnimator {
    pub const fn new(duration_ms: u32) -> Self {
        Self {
            progress: [0.0; 4],
            targets: [0.0; 4],
            elapsed_ms: [0.0; 4],
            start_vals: [0.0; 4],
            duration_ms,
        }
    }

    const fn slot(kind: WindowControlKind) -> usize {
        match kind {
            WindowControlKind::Minimize => 0,
            WindowControlKind::Maximize => 1,
            WindowControlKind::Restore => 2,
            WindowControlKind::Close => 3,
        }
    }

    /// Sets the target hover state for one control, snapping immediately under reduced motion.
    pub fn set_hovered(&mut self, kind: WindowControlKind, hovered: bool, reduced_motion: bool) {
        let i = Self::slot(kind);
        let target = if hovered { 1.0 } else { 0.0 };
        if (self.targets[i] - target).abs() < 1e-4 {
            return;
        }
        self.targets[i] = target;
        if reduced_motion || self.duration_ms == 0 {
            self.progress[i] = target;
            self.start_vals[i] = target;
            self.elapsed_ms[i] = self.duration_ms as f32;
        } else {
            self.start_vals[i] = self.progress[i];
            self.elapsed_ms[i] = 0.0;
        }
    }

    /// Advances active hover transitions by `dt_ms`. Returns true while any animation is active.
    pub fn tick(&mut self, dt_ms: f32, reduced_motion: bool) -> bool {
        let ease = CssTiming::Bezier([0.25, 0.1, 0.25, 1.0]);
        let mut active = false;
        for i in 0..4 {
            if (self.progress[i] - self.targets[i]).abs() < 1e-4 {
                self.progress[i] = self.targets[i];
                continue;
            }
            if reduced_motion || self.duration_ms == 0 {
                self.progress[i] = self.targets[i];
                continue;
            }
            self.elapsed_ms[i] = (self.elapsed_ms[i] + dt_ms.max(0.0)).min(self.duration_ms as f32);
            let frac = f64::from(self.elapsed_ms[i]) / f64::from(self.duration_ms);
            let eased = ease.apply(frac) as f32;
            self.progress[i] = self.start_vals[i] + (self.targets[i] - self.start_vals[i]) * eased;
            if (self.progress[i] - self.targets[i]).abs() >= 1e-4 {
                active = true;
            } else {
                self.progress[i] = self.targets[i];
            }
        }
        active
    }

    pub fn hover_progress(&self, kind: WindowControlKind) -> f32 {
        self.progress[Self::slot(kind)]
    }

    /// Returns true if any button is mid-transition; false at rest (zero animation work).
    pub fn is_animating(&self) -> bool {
        (0..4).any(|i| (self.progress[i] - self.targets[i]).abs() >= 1e-4)
    }

    /// Resolves animated (circle_fill, glyph_color) for a control given its current state.
    pub fn resolve_colors(
        &self,
        style: &WindowChromeStyle,
        kind: WindowControlKind,
        pressed: bool,
    ) -> (RgbaPixel, RgbaPixel) {
        let t = self.hover_progress(kind);
        let (target_fill, target_glyph) = if kind == WindowControlKind::Close {
            (style.close_fill_hover, style.close_glyph_hover)
        } else {
            (style.button_fill_hover, style.button_glyph_rest)
        };
        let mut fill = lerp_rgba(style.button_fill_rest, target_fill, t);
        let mut glyph = lerp_rgba(style.button_glyph_rest, target_glyph, t);
        // Keep glyphs strictly opaque as specified in the visual contract.
        glyph.alpha = 255;
        if pressed {
            fill = scale_rgb_brightness(fill, style.metrics.pressed_brightness);
            glyph = scale_rgb_brightness(glyph, style.metrics.pressed_brightness);
        }
        (fill, glyph)
    }
}

/// Shared scale-aware SVG icon provider for window decoration controls.
/// Renders the 4 canonical SVG files cleanly at any fractional scale with zero host theme dependency.
#[derive(Clone, Copy, Debug, Default)]
pub struct WindowControlIconProvider;

#[derive(Clone, Copy, Eq, PartialEq, Hash)]
struct IconCacheKey {
    kind: WindowControlKind,
    width_px: u32,
    height_px: u32,
    color_rgba: u32,
}

/// Renders one shared window control symbol into crisp device-scaled pixels.
pub fn render_control_icon_pixels(
    kind: WindowControlKind,
    logical_size: u32,
    scale: ScaleFactor,
    color: RgbaPixel,
) -> Result<Arc<ImagePixels>, ToolkitError> {
    static CACHE: OnceLock<Mutex<HashMap<IconCacheKey, Arc<ImagePixels>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let logical = logical_size.max(1);
    let dev_w = scale.snap_edge(i64::from(logical)).unwrap_or(i64::from(logical)).max(1) as u32;
    let dev_h = dev_w;
    let color_rgba = ((u32::from(color.red)) << 24)
        | ((u32::from(color.green)) << 16)
        | ((u32::from(color.blue)) << 8)
        | u32::from(color.alpha);
    let key = IconCacheKey {
        kind,
        width_px: dev_w,
        height_px: dev_h,
        color_rgba,
    };

    if let Ok(guard) = cache.lock()
        && let Some(cached) = guard.get(&key)
    {
        return Ok(Arc::clone(cached));
    }

    let hex = format!("#{:02x}{:02x}{:02x}", color.red, color.green, color.blue);
    let tinted_svg = kind.svg_source().replace("currentColor", &hex);
    let doc = SvgDocument::parse(tinted_svg.as_bytes()).map_err(|e| {
        ToolkitError::message(ErrorDomain::Render, ErrorKind::InvalidArgument, format!("window control svg: {e}"))
    })?;
    let pixels = doc.render(dev_w, dev_h, None).map_err(|e| {
        ToolkitError::message(ErrorDomain::Render, ErrorKind::Render, format!("window control render: {e}"))
    })?;
    let arc = Arc::new(pixels);
    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= MAX_ICON_CACHE_ENTRIES {
            guard.clear();
        }
        guard.insert(key, Arc::clone(&arc));
    }
    Ok(arc)
}

impl ImageIconProvider for WindowControlIconProvider {
    fn load(&self, request: &ImageIconRequest) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        self.load_for_scale(request, ScaleFactor::default())
    }

    fn load_for_scale(
        &self,
        request: &ImageIconRequest,
        scale: ScaleFactor,
    ) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        let ImageIcon::Name(name) = &request.icon else {
            return Ok(None);
        };
        let Some(kind) = WindowControlKind::from_icon_name(name) else {
            return Ok(None);
        };
        let color = request
            .symbolic
            .as_ref()
            .map(|s| s.foreground.to_pixel())
            .unwrap_or(WindowChromeStyle::classic_light().button_glyph_rest);
        // Keep glyphs strictly opaque as required by the visual contract.
        let opaque = RgbaPixel::new(color.red, color.green, color.blue, 255);
        let logical = if request.force_size && request.width > 0 {
            request.width
        } else {
            CLASSIC_CONTROL_ICON_PX
        };
        let pixels = render_control_icon_pixels(kind, logical, scale, opaque).map_err(|e| {
            ImageError::message(ErrorDomain::Render, ErrorKind::Render, format!("window control icon: {e}"))
        })?;
        Ok(Some(pixels))
    }
}

/// Returns true if `clip` intersects the border band or any rounded corner of `bounds`.
fn clip_intersects_chrome_border(
    clip: crate::geometry::PixelRect,
    bounds: crate::geometry::PixelRect,
    radii: [f64; 4],
    border_band: i64,
) -> bool {
    let Some(vis) = clip.intersection(bounds) else {
        return false;
    };
    let bx0 = bounds.x();
    let by0 = bounds.y();
    let bx1 = bounds.right();
    let by1 = bounds.bottom();
    if vis.x() < bx0 + border_band
        || vis.y() < by0 + border_band
        || vis.right() > bx1 - border_band
        || vis.bottom() > by1 - border_band
    {
        return true;
    }
    let corner_checks = [
        (radii[0], bx0, by0, true, true),
        (radii[1], bx1, by0, false, true),
        (radii[2], bx1, by1, false, false),
        (radii[3], bx0, by1, true, false),
    ];
    for (r, cx, cy, left, top) in corner_checks {
        let span = (r.ceil() as i64) + border_band;
        if span <= border_band {
            continue;
        }
        let x0 = if left { cx } else { cx - span };
        let x1 = if left { cx + span } else { cx };
        let y0 = if top { cy } else { cy - span };
        let y1 = if top { cy + span } else { cy };
        if vis.x() < x1 && vis.right() > x0 && vis.y() < y1 && vis.bottom() > y0 {
            return true;
        }
    }
    false
}

/// Paints the unified base title bar gradient and bottom divider on GPU (or analytical CPU)
/// without invoking per-frame CPU vector rasterization.
pub fn paint_window_chrome_titlebar(
    ctx: &WidgetDrawContext,
    rect: GdkRectangle,
    radii: [f64; 4],
    backdrop: bool,
    style: &WindowChromeStyle,
) -> Result<(), ToolkitError> {
    if rect.width <= 0 || rect.height <= 0 {
        return Ok(());
    }
    let bounds = crate::geometry::PixelRect::new(
        i64::from(rect.x),
        i64::from(rect.y),
        rect.width as u32,
        rect.height as u32,
    )?;
    if bounds.intersection(ctx.clip).is_none() {
        return Ok(());
    }
    if backdrop {
        ctx.fill_rounded_box_radii(bounds, radii, style.titlebar_backdrop, 0.0, RgbaPixel::TRANSPARENT)?;
    } else if style.titlebar_top == style.titlebar_bottom {
        ctx.fill_rounded_box_radii(bounds, radii, style.titlebar_top, 0.0, RgbaPixel::TRANSPARENT)?;
    } else {
        let mid = lerp_rgba(style.titlebar_top, style.titlebar_bottom, 0.5);
        ctx.fill_rounded_vertical_gradient(
            bounds,
            radii,
            style.titlebar_top,
            mid,
            style.titlebar_bottom,
            bounds.y() as f64,
            bounds.bottom() as f64,
            0.5,
        )?;
    }
    let div_h = style.metrics.divider_height.min(bounds.height());
    if div_h > 0 && style.divider.alpha > 0 {
        let div_rect = crate::geometry::PixelRect::new(
            bounds.x(),
            bounds.bottom() - i64::from(div_h),
            bounds.width(),
            div_h,
        )?;
        if div_rect.intersection(ctx.clip).is_some() {
            let _ = ctx.fill(div_rect, style.divider)?;
        }
    }
    Ok(())
}

/// Paints the opaque window body gradient clipped to the window outline.
/// For vertical gradients (180 deg), stops span the visible client area from the bottom of the
/// allocated title bar to the inside of the bottom rim (0%, 50%, 100%) with no double offset.
pub fn paint_window_chrome_background(
    ctx: &WidgetDrawContext,
    rect: GdkRectangle,
    titlebar_height: i32,
    radii: [f64; 4],
    maximized_or_fullscreen: bool,
    style: &WindowChromeStyle,
) -> Result<(), ToolkitError> {
    if rect.width <= 0 || rect.height <= 0 {
        return Ok(());
    }
    let bounds = crate::geometry::PixelRect::new(
        i64::from(rect.x),
        i64::from(rect.y),
        rect.width as u32,
        rect.height as u32,
    )?;
    if bounds.intersection(ctx.clip).is_none() {
        return Ok(());
    }

    // Solid fallback when gradients are disabled (all three stops identical).
    if style.surface_top == style.surface_mid && style.surface_mid == style.surface_bottom {
        ctx.fill_rounded_box_radii(bounds, radii, style.surface_mid, 0.0, RgbaPixel::TRANSPARENT)?;
        return Ok(());
    }

    // Standard vertical 3-stop gradient (180 deg): GPU SDF shader / analytical CPU row fill.
    if (style.surface_angle_deg - 180.0).abs() < 0.01 {
        let rim_inset = if maximized_or_fullscreen {
            0.0
        } else {
            style.metrics.outer_rim_width
        };
        let ry = f64::from(rect.y);
        let rh = f64::from(rect.height);
        let body_top = ry + f64::from(titlebar_height.max(0));
        let body_bottom = (ry + rh - rim_inset).max(body_top + 1.0);
        let mid_stop = f64::from(style.surface_mid_stop).clamp(0.01, 0.99);
        ctx.fill_rounded_vertical_gradient(
            bounds,
            radii,
            style.surface_top,
            style.surface_mid,
            style.surface_bottom,
            body_top,
            body_bottom,
            mid_stop,
        )?;
        return Ok(());
    }

    // Non-vertical theme gradient angle (CSS linear-gradient: 0deg = up, 90deg = right, 180deg = down).
    let rx = f64::from(rect.x);
    let ry = f64::from(rect.y);
    let rw = f64::from(rect.width);
    let rh = f64::from(rect.height);
    let cx = rx + rw * 0.5;
    let cy = ry + rh * 0.5;
    let rad = f64::from(style.surface_angle_deg).to_radians();
    let dx = rad.sin();
    let dy = -rad.cos();
    let half_len = (rw * dx.abs() + rh * dy.abs()).max(1.0) * 0.5;
    let start = PathPoint::new(cx - dx * half_len, cy - dy * half_len)
        .map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "chrome gradient start"))?;
    let end = PathPoint::new(cx + dx * half_len, cy + dy * half_len)
        .map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "chrome gradient end"))?;
    let mid_stop = f64::from(style.surface_mid_stop).clamp(0.01, 0.99);
    if ctx.fill_rounded_gradient(
        bounds, radii, [style.surface_top, style.surface_mid, style.surface_bottom],
        [start.x(), start.y()], [end.x(), end.y()], mid_stop,
    )? {
        return Ok(());
    }
    let path = rounded_rect_path(rx, ry, rw, rh, radii)?;
    let clip = Some(VectorClipRect::new(rx, ry, rx + rw, ry + rh)?);
    let stops = vec![
        VectorGradientStop {
            offset: 0.0,
            color: ProfiledColor::from_pixel(style.surface_top, RgbProfile::Srgb),
        },
        VectorGradientStop {
            offset: mid_stop,
            color: ProfiledColor::from_pixel(style.surface_mid, RgbProfile::Srgb),
        },
        VectorGradientStop {
            offset: 1.0,
            color: ProfiledColor::from_pixel(style.surface_bottom, RgbProfile::Srgb),
        },
    ];
    let gradient = VectorLinearGradient::new(start, end, VectorGradientSpread::Pad, stops)?
        .with_interpolation(VectorGradientInterpolation::EncodedSrgb)?;
    ctx.paint_vector_paints(&[VectorClippedPaintFill {
        fill: VectorPaintFill {
            path: Arc::new(path),
            rule: PathFillRule::NonZero,
            paint: VectorPaint::LinearGradient(gradient),
        },
        clip,
    }])?;
    Ok(())
}

/// Paint the themed frame and title divider highlight on CPU and GPU surfaces.
pub fn paint_window_chrome_overlay(
    ctx: &WidgetDrawContext,
    rect: GdkRectangle,
    titlebar_height: i32,
    radii: [f64; 4],
    style: &WindowChromeStyle,
    maximized_or_fullscreen: bool,
) -> Result<(), ToolkitError> {
    if rect.width <= 0 || rect.height <= 0 {
        return Ok(());
    }
    let bounds = crate::geometry::PixelRect::new(
        i64::from(rect.x),
        i64::from(rect.y),
        rect.width as u32,
        rect.height as u32,
    )?;
    if bounds.intersection(ctx.clip).is_none() {
        return Ok(());
    }

    // Highlight directly below the title bar divider (1 px solid GPU FillRect).
    if titlebar_height > 0 && titlebar_height < rect.height && style.divider_highlight.alpha > 0 {
        let hi_rect = crate::geometry::PixelRect::new(
            i64::from(rect.x),
            i64::from(rect.y + titlebar_height),
            rect.width as u32,
            1,
        )?;
        if hi_rect.intersection(ctx.clip).is_some() {
            let _ = ctx.fill(hi_rect, style.divider_highlight)?;
        }
    }

    // The outer rim and inner highlight only exist around the window perimeter & corners.
    if !maximized_or_fullscreen {
        let border_band = (style.metrics.outer_rim_width + style.metrics.inner_highlight_width)
            .ceil()
            .max(1.0) as i64;
        if !clip_intersects_chrome_border(ctx.clip, bounds, radii, border_band) {
            return Ok(());
        }

        let width = style.metrics.outer_rim_width;
        if style.outer_rim.alpha > 0 && width > 0.0 {
            ctx.fill_rounded_box_radii(bounds, radii, RgbaPixel::TRANSPARENT, width, style.outer_rim)?;
        }

        let hi_w = style.metrics.inner_highlight_width;
        if style.inner_highlight.alpha > 0 && hi_w > 0.0 {
            let rim_px = style.metrics.outer_rim_width.round() as i64;
            if bounds.width() > (rim_px as u32) * 2 && bounds.height() > (rim_px as u32) * 2 {
                let hb = crate::geometry::PixelRect::new(
                    bounds.x() + rim_px,
                    bounds.y() + rim_px,
                    bounds.width() - (rim_px as u32) * 2,
                    bounds.height() - (rim_px as u32) * 2,
                )?;
                let hi_radii = radii.map(|r| (r - style.metrics.outer_rim_width).max(0.0));
                ctx.fill_rounded_box_radii(hb, hi_radii, RgbaPixel::TRANSPARENT, hi_w, style.inner_highlight)?;
            }
        }
    }
    Ok(())
}

/// Paints the circular keyboard focus ring (2 px #4667A0 with 1 px clearance) around a focused
/// circular window control button on both CPU and GPU paths without clipping to the button rect.
pub fn paint_control_focus_ring(
    ctx: &WidgetDrawContext,
    button_rect: GdkRectangle,
    clip_rect: GdkRectangle,
    style: &WindowChromeStyle,
) -> Result<(), ToolkitError> {
    if button_rect.width <= 0 || button_rect.height <= 0 || style.focus_ring.alpha == 0 {
        return Ok(());
    }
    let w = style.metrics.focus_ring_width.max(0.5);
    let offset = style.metrics.focus_ring_offset;
    let expand = offset + w * 0.5;
    let x = f64::from(button_rect.x) - expand;
    let y = f64::from(button_rect.y) - expand;
    let rw = f64::from(button_rect.width) + 2.0 * expand;
    let rh = f64::from(button_rect.height) + 2.0 * expand;
    let r = rw.min(rh) * 0.5;
    let stroke = stroke_rounded_rect(x, y, rw, rh, [r; 4], w)?;
    let clip = Some(VectorClipRect::new(
        f64::from(clip_rect.x),
        f64::from(clip_rect.y),
        f64::from(clip_rect.x + clip_rect.width),
        f64::from(clip_rect.y + clip_rect.height),
    )?);
    ctx.paint_vector_paints(&[VectorClippedPaintFill {
        fill: VectorPaintFill {
            path: Arc::new(stroke),
            rule: PathFillRule::NonZero,
            paint: VectorPaint::Solid(ProfiledColor::from_pixel(
                style.focus_ring,
                RgbProfile::Srgb,
            )),
        },
        clip,
    }])?;
    Ok(())
}

/// Computes per-row corner horizontal pixel insets for X11 SHAPE bounding masks at any scale.
pub fn corner_insets(scale: ScaleFactor, radius_logical: f64) -> Vec<u32> {
    let r = scale
        .snap_edge(radius_logical.round() as i64)
        .unwrap_or(radius_logical.round() as i64)
        .max(0) as u32;
    let edge = f64::from(r);
    (0..r)
        .map(|y| {
            let mut inset = 0u32;
            for x in 0..r {
                let dx = edge - f64::from(x) - 0.5;
                let dy = edge - f64::from(y) - 0.5;
                let cov = (edge - dx.hypot(dy) + 0.5).clamp(0.0, 1.0);
                if cov == 0.0 {
                    inset += 1;
                } else {
                    break;
                }
            }
            inset
        })
        .collect()
}

fn snap_rect(r: GdkRectangle, scale: ScaleFactor) -> GdkRectangle {
    let x0 = scale.snap_edge(i64::from(r.x)).unwrap_or(i64::from(r.x));
    let y0 = scale.snap_edge(i64::from(r.y)).unwrap_or(i64::from(r.y));
    let x1 = scale
        .snap_edge(i64::from(r.x + r.width))
        .unwrap_or(i64::from(r.x + r.width));
    let y1 = scale
        .snap_edge(i64::from(r.y + r.height))
        .unwrap_or(i64::from(r.y + r.height));
    GdkRectangle {
        x: x0 as i32,
        y: y0 as i32,
        width: (x1 - x0).max(0) as i32,
        height: (y1 - y0).max(0) as i32,
    }
}

fn rounded_rect_path(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    radii: [f64; 4],
) -> Result<FlattenedPath, ToolkitError> {
    let max_r = (w.min(h) * 0.5).max(0.0);
    let [tl, tr, br, bl] = radii.map(|r| r.clamp(0.0, max_r));
    let pt = |px, py| {
        PathPoint::new(px, py)
            .map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "chrome path point"))
    };
    let path_err = |_| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "chrome path cmd");
    let mut b = PathBuilder::new();
    b.push(PathCommand::Move(pt(x + tl, y)?)).map_err(path_err)?;
    b.push(PathCommand::Line(pt(x + w - tr, y)?)).map_err(path_err)?;
    if tr > 0.0 {
        let k = tr * QUARTER_ARC_KAPPA;
        b.push(PathCommand::Cubic {
            control_one: pt(x + w - tr + k, y)?,
            control_two: pt(x + w, y + tr - k)?,
            end: pt(x + w, y + tr)?,
        }).map_err(path_err)?;
    }
    b.push(PathCommand::Line(pt(x + w, y + h - br)?)).map_err(path_err)?;
    if br > 0.0 {
        let k = br * QUARTER_ARC_KAPPA;
        b.push(PathCommand::Cubic {
            control_one: pt(x + w, y + h - br + k)?,
            control_two: pt(x + w - br + k, y + h)?,
            end: pt(x + w - br, y + h)?,
        }).map_err(path_err)?;
    }
    b.push(PathCommand::Line(pt(x + bl, y + h)?)).map_err(path_err)?;
    if bl > 0.0 {
        let k = bl * QUARTER_ARC_KAPPA;
        b.push(PathCommand::Cubic {
            control_one: pt(x + bl - k, y + h)?,
            control_two: pt(x, y + h - bl + k)?,
            end: pt(x, y + h - bl)?,
        }).map_err(path_err)?;
    }
    b.push(PathCommand::Line(pt(x, y + tl)?)).map_err(path_err)?;
    if tl > 0.0 {
        let k = tl * QUARTER_ARC_KAPPA;
        b.push(PathCommand::Cubic {
            control_one: pt(x, y + tl - k)?,
            control_two: pt(x + tl - k, y)?,
            end: pt(x + tl, y)?,
        }).map_err(path_err)?;
    }
    b.push(PathCommand::Close).map_err(path_err)?;
    b.snapshot()
        .flatten(FlattenOptions { tolerance: 0.04, ..FlattenOptions::default() })
        .map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::Render, "chrome flatten"))
}

fn stroke_rounded_rect(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    radii: [f64; 4],
    stroke_width: f64,
) -> Result<FlattenedPath, ToolkitError> {
    let base = rounded_rect_path(x, y, w, h, radii)?;
    let opts = StrokeOptions {
        width: stroke_width.max(0.25),
        cap: StrokeCap::Round,
        join: StrokeJoin::Round,
        ..StrokeOptions::default()
    };
    let geom = StrokeGeometry::prepare(&base, &opts)
        .map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::Render, "chrome stroke"))?;
    Ok(geom.into_flattened())
}

fn lerp_u8(a: u8, b: u8, t: f32) -> u8 {
    let t = t.clamp(0.0, 1.0);
    (f32::from(a) + (f32::from(b) - f32::from(a)) * t)
        .round()
        .clamp(0.0, 255.0) as u8
}

pub(crate) fn lerp_rgba(a: RgbaPixel, b: RgbaPixel, t: f32) -> RgbaPixel {
    RgbaPixel::new(
        lerp_u8(a.red, b.red, t),
        lerp_u8(a.green, b.green, t),
        lerp_u8(a.blue, b.blue, t),
        lerp_u8(a.alpha, b.alpha, t),
    )
}

pub(crate) fn scale_rgb_brightness(c: RgbaPixel, factor: f32) -> RgbaPixel {
    let f = factor.clamp(0.0, 2.0);
    RgbaPixel::new(
        (f32::from(c.red) * f).round().clamp(0.0, 255.0) as u8,
        (f32::from(c.green) * f).round().clamp(0.0, 255.0) as u8,
        (f32::from(c.blue) * f).round().clamp(0.0, 255.0) as u8,
        c.alpha,
    )
}

fn rgba_css(c: RgbaPixel) -> String {
    if c.alpha == 255 {
        format!("#{:02x}{:02x}{:02x}", c.red, c.green, c.blue)
    } else {
        let a = f64::from(c.alpha) / 255.0;
        format!("rgba({}, {}, {}, {:.3})", c.red, c.green, c.blue, a)
    }
}
