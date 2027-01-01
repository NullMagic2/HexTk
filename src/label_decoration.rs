//! Module: hex_toolkit.label_decoration
//! Purpose: Shared layout, theme resolution, and CPU/GPU vector painting for decorated HexTk
//! base labels and SectionHeading components.
//! Created: 2026-12-26
//! Architecture: Orthogonal role, decoration placement, rule style, alignment, and appearance
//! overrides computed once from placed text bounds and rendered via WidgetDrawContext.

#![deny(unsafe_code)]

use crate::accessibility::AccessibleRole;
use crate::color::{ProfiledColor, RgbProfile};
use crate::effects::{EffectSettings, current_effect_settings};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::PixelRect;
use crate::scaling::ScaleFactor;
use crate::surface::RgbaPixel;
use crate::text_layout::TextEllipsizeMode;
use crate::theme::{Theme, ThemeVariant, current_theme};
use crate::vector_path::{
    FlattenOptions, FlattenedPath, PathBuilder, PathCommand, PathFillRule, PathPoint,
};
use crate::vector_render::{
    VectorClipRect, VectorClippedPaintFill, VectorGradientInterpolation, VectorGradientSpread,
    VectorGradientStop, VectorLinearGradient, VectorPaint, VectorPaintFill,
};
use crate::widget::{Label, LabelWrapMode, WidgetDrawContext, WidgetState};
use crate::widget_layout::WidgetLayoutDirection;
use crate::widget_object::{OwnedWidget, WidgetObject};
use std::sync::Arc;

/// Default gap between heading/label text and adjacent side rules in logical pixels.
pub const LABEL_DECORATION_DEFAULT_GAP_PX: f64 = 13.0;
/// Compact gap used in dense label decoration galleries in logical pixels.
pub const LABEL_DECORATION_COMPACT_GAP_PX: f64 = 7.0;
/// Default hairline stroke thickness in logical pixels.
pub const LABEL_DECORATION_DEFAULT_STROKE_PX: f64 = 1.0;
/// Default minimum decorated height for vertical/framed label placements in logical pixels.
pub const LABEL_DECORATION_MIN_HEIGHT_PX: u32 = 36;
/// Default double-line clear gap between the two strokes in logical pixels.
pub const LABEL_DECORATION_DOUBLE_GAP_PX: f64 = 2.0;
/// Default dotted rule dot diameter and center-to-center spacing in logical pixels.
pub const LABEL_DECORATION_DOT_DIAMETER_PX: f64 = 2.0;
pub const LABEL_DECORATION_DOT_SPACING_PX: f64 = 6.0;
/// Default accent segment length and thickness in logical pixels.
pub const LABEL_DECORATION_ACCENT_LENGTH_PX: f64 = 32.0;
pub const LABEL_DECORATION_ACCENT_THICKNESS_PX: f64 = 2.0;
/// Default vertical padding for Above, Below, AboveBelow, and Rectangle placements.
pub const LABEL_DECORATION_VERTICAL_PAD_PX: f64 = 7.0;
/// Default horizontal inner padding for Rectangle and InsetCaption frames.
pub const LABEL_DECORATION_HORIZONTAL_PAD_PX: f64 = 10.0;
/// Default body height below the top edge for InsetCaption frames in logical pixels.
pub const LABEL_DECORATION_INSET_BODY_PX: f64 = 20.0;

/// CSS class added to Label widgets using LabelRole::SectionHeading.
pub const SECTION_HEADING_STYLE_CLASS: &str = "section-heading";

/// Semantic text role shared by Label and SectionHeading.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum LabelRole {
    /// Ordinary label text (undecorated by default, preserves legacy metrics).
    #[default]
    Label,
    /// Section heading with stronger title typography and AccessibleRole::HEADING semantics.
    SectionHeading,
}

impl LabelRole {
    pub const fn accessible_role(self) -> AccessibleRole {
        match self {
            Self::Label => AccessibleRole::LABEL,
            Self::SectionHeading => AccessibleRole::HEADING,
        }
    }
}

/// Independent horizontal alignment convenience enum mapping onto Label's fractional xalign.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum LabelAlignment {
    /// Follows the reading direction.
    Start,
    Center,
    /// Opposite the start of the reading direction.
    End,
    /// Physical left edge, including in right-to-left layouts.
    Left,
    /// Physical right edge, including in right-to-left layouts.
    Right,
}

impl LabelAlignment {
    pub const fn to_xalign(self) -> f32 {
        match self {
            Self::Start | Self::Left => 0.0,
            Self::Center => 0.5,
            Self::End | Self::Right => 1.0,
        }
    }

    pub fn from_xalign(xalign: f32) -> Self {
        if xalign <= 0.25 {
            Self::Start
        } else if xalign >= 0.75 {
            Self::End
        } else {
            Self::Center
        }
    }
}

/// Independent decoration placement around a Label or SectionHeading.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum LabelDecoration {
    /// No decoration and no reserved decoration space.
    #[default]
    None,
    /// Physical left rule from the left edge to the gap before the text.
    Left,
    /// Physical right rule from the gap after the text to the right edge.
    Right,
    /// Logical leading rule (Left in LTR, Right in RTL).
    Leading,
    /// Logical trailing rule (Right in LTR, Left in RTL).
    Trailing,
    /// Rules on both sides of the text with identical gaps.
    BothSides,
    /// Full-width rule above the text.
    Above,
    /// Full-width rule below the text.
    Below,
    /// Full-width rules both above and below the text with open sides.
    AboveBelow,
    /// Closed, square-cornered hairline enclosing the text with no fill.
    Rectangle,
    /// Frame whose top edge is interrupted around the straddling caption text.
    InsetCaption,
}

impl LabelDecoration {
    /// Resolves logical Leading/Trailing into physical Left/Right for the widget's direction.
    pub const fn resolve_physical(self, direction: WidgetLayoutDirection) -> Self {
        let rtl = matches!(direction, WidgetLayoutDirection::RightToLeft);
        match self {
            Self::Leading => {
                if rtl {
                    Self::Right
                } else {
                    Self::Left
                }
            }
            Self::Trailing => {
                if rtl {
                    Self::Left
                } else {
                    Self::Right
                }
            }
            other => other,
        }
    }

    pub const fn is_none(self) -> bool {
        matches!(self, Self::None)
    }

    pub const fn has_vertical_chrome(self) -> bool {
        matches!(
            self,
            Self::Above | Self::Below | Self::AboveBelow | Self::Rectangle | Self::InsetCaption
        )
    }
}

/// Independent reusable stroke treatment applied to any LabelDecoration placement.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub enum LabelRuleStyle {
    /// One clean hairline stroke.
    #[default]
    Single,
    /// Three-band sunken groove: dark top/left edge, subtle center, white lower/right highlight.
    Sunken,
    /// Reversed three-band raised ridge: white top/left highlight, pale center, dark lower/right edge.
    Raised,
    /// Two single hairline strokes separated by a clear 2 px gap.
    Double,
    /// Round 2 px dots at 6 px center spacing.
    Dotted,
    /// Gradient fading from near the text to transparent at the outer edge (mirrored per side).
    Fading,
    /// Accent-colored 32 x 2 px segment adjacent to the text followed by a 1 px neutral line.
    Accent,
}

/// Optional per-widget overrides for decoration metrics, colors, and effects.
/// Unset fields inherit live from the active Theme and EffectSettings.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LabelDecorationStyle {
    pub gap: Option<f64>,
    pub stroke_width: Option<f64>,
    pub min_height: Option<u32>,
    pub vertical_padding: Option<f64>,
    pub horizontal_padding: Option<f64>,
    pub line_color: Option<RgbaPixel>,
    pub dark_edge_color: Option<RgbaPixel>,
    pub mid_color: Option<RgbaPixel>,
    pub highlight_color: Option<RgbaPixel>,
    pub fading_color: Option<RgbaPixel>,
    pub accent_color: Option<RgbaPixel>,
    pub accent_length: Option<f64>,
    pub accent_thickness: Option<f64>,
    pub dot_diameter: Option<f64>,
    pub dot_spacing: Option<f64>,
    pub double_gap: Option<f64>,
    pub lower_highlight: bool,
    pub effect_strength: Option<f32>,
}

/// Theme-resolved decoration palette and metrics consumed by layout and painting.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedLabelDecorationStyle {
    pub gap: f64,
    pub stroke_width: f64,
    pub min_height: u32,
    pub vertical_padding: f64,
    pub horizontal_padding: f64,
    pub line_color: RgbaPixel,
    pub dark_edge_color: RgbaPixel,
    pub dot_color: RgbaPixel,
    pub mid_color: RgbaPixel,
    pub raised_mid_color: RgbaPixel,
    pub highlight_color: RgbaPixel,
    pub fading_color: RgbaPixel,
    pub accent_color: RgbaPixel,
    pub accent_length: f64,
    pub accent_thickness: f64,
    pub dot_diameter: f64,
    pub dot_spacing: f64,
    pub double_gap: f64,
    pub lower_highlight: bool,
    pub effects_enabled: bool,
    pub effect_strength: f32,
}

impl ResolvedLabelDecorationStyle {
    /// Resolves effective metrics and colors for Classic Light, Classic Dark, or custom (Ocaso) themes.
    pub fn resolve(
        role: LabelRole,
        overrides: &LabelDecorationStyle,
        theme: &Theme,
        effects: &EffectSettings,
    ) -> Self {
        let is_dark = theme.variant == ThemeVariant::Dark;
        let default_theme = Theme::for_variant(theme.variant);
        let custom_palette = theme.palette.surfaces.window != default_theme.palette.surfaces.window
            || theme.palette.borders.divider != default_theme.palette.borders.divider;

        let (mut line, mut dark_edge, mut mid, mut raised_mid, mut highlight, mut fading, mut accent) =
            if is_dark {
                (
                    RgbaPixel::new(0xA4, 0xB3, 0xC8, 72),
                    RgbaPixel::new(0x0B, 0x0E, 0x14, 165),
                    RgbaPixel::new(0x3C, 0x45, 0x54, 90),
                    RgbaPixel::new(0x4C, 0x55, 0x66, 150),
                    RgbaPixel::new(0xFF, 0xFF, 0xFF, 48),
                    RgbaPixel::new(0x88, 0xA2, 0xCC, 160),
                    theme.resolved_accent.base.pixel(),
                )
            } else {
                // Exact Classic Light Gemini Neon reference values.
                let base_line = match role {
                    LabelRole::SectionHeading => RgbaPixel::new(0x4B, 0x5B, 0x73, 82), // #4B5B73 @ 32%
                    LabelRole::Label => RgbaPixel::new(0x43, 0x41, 0x6D, 107),         // #43416D @ 42%
                };
                let light_accent = if theme.accent == default_theme.accent {
                    RgbaPixel::new(0x45, 0x66, 0x9E, 255) // #45669E Classic Light accent
                } else {
                    theme.resolved_accent.base.pixel()
                };
                (
                    base_line,
                    RgbaPixel::new(0x47, 0x53, 0x66, 122), // #475366 @ 48%
                    RgbaPixel::new(0x65, 0x78, 0x91, 41),  // #657891 @ 16%
                    RgbaPixel::new(0xE0, 0xE6, 0xEE, 220), // #E0E6EE pale center
                    RgbaPixel::new(0xFF, 0xFF, 0xFF, 245), // white @ 96%
                    RgbaPixel::new(0x59, 0x6D, 0x8E, 171), // #596D8E @ 67%
                    light_accent,
                )
            };

        let mut dot = if is_dark {
            RgbaPixel::new(0xA4, 0xB3, 0xC8, 145)
        } else {
            dark_edge
        };

        if custom_palette {
            let div = theme.palette.borders.divider.pixel();
            let acc = theme.resolved_accent.base.pixel();
            line = RgbaPixel::new(div.red, div.green, div.blue, line.alpha.max(92));
            dark_edge = RgbaPixel::new(div.red, div.green, div.blue, dark_edge.alpha.max(130));
            dot = RgbaPixel::new(div.red, div.green, div.blue, 145);
            fading = RgbaPixel::new(acc.red, acc.green, acc.blue, 170);
            accent = acc;
        }

        if let Some(c) = overrides.line_color {
            line = c;
        }
        if let Some(c) = overrides.dark_edge_color {
            dark_edge = c;
            dot = c;
        }
        if let Some(c) = overrides.mid_color {
            mid = c;
            raised_mid = c;
        }
        if let Some(c) = overrides.highlight_color {
            highlight = c;
        }
        if let Some(c) = overrides.fading_color {
            fading = c;
        }
        if let Some(c) = overrides.accent_color {
            accent = c;
        }

        let fx_on = effects.effective_border_highlights().needs_rim_pass()
            || effects.effective_gradients().needs_gradient_pass();
        let strength = overrides
            .effect_strength
            .unwrap_or(if fx_on { 1.0 } else { 0.0 })
            .clamp(0.0, 1.0);

        Self {
            gap: overrides
                .gap
                .unwrap_or(LABEL_DECORATION_DEFAULT_GAP_PX)
                .max(0.0),
            stroke_width: overrides
                .stroke_width
                .unwrap_or(LABEL_DECORATION_DEFAULT_STROKE_PX)
                .clamp(0.5, 8.0),
            min_height: overrides.min_height.unwrap_or(LABEL_DECORATION_MIN_HEIGHT_PX),
            vertical_padding: overrides
                .vertical_padding
                .unwrap_or(LABEL_DECORATION_VERTICAL_PAD_PX)
                .max(0.0),
            horizontal_padding: overrides
                .horizontal_padding
                .unwrap_or(LABEL_DECORATION_HORIZONTAL_PAD_PX)
                .max(0.0),
            line_color: line,
            dark_edge_color: dark_edge,
            dot_color: dot,
            mid_color: mid,
            raised_mid_color: raised_mid,
            highlight_color: highlight,
            fading_color: fading,
            accent_color: accent,
            accent_length: overrides
                .accent_length
                .unwrap_or(LABEL_DECORATION_ACCENT_LENGTH_PX)
                .max(0.0),
            accent_thickness: overrides
                .accent_thickness
                .unwrap_or(LABEL_DECORATION_ACCENT_THICKNESS_PX)
                .clamp(1.0, 8.0),
            dot_diameter: overrides
                .dot_diameter
                .unwrap_or(LABEL_DECORATION_DOT_DIAMETER_PX)
                .clamp(1.0, 8.0),
            dot_spacing: overrides
                .dot_spacing
                .unwrap_or(LABEL_DECORATION_DOT_SPACING_PX)
                .max(2.0),
            double_gap: overrides
                .double_gap
                .unwrap_or(LABEL_DECORATION_DOUBLE_GAP_PX)
                .max(1.0),
            lower_highlight: overrides.lower_highlight,
            effects_enabled: fx_on && strength > 0.0,
            effect_strength: strength,
        }
    }

    pub fn current(role: LabelRole, overrides: &LabelDecorationStyle) -> Self {
        Self::resolve(role, overrides, &current_theme(), &current_effect_settings())
    }
}

/// Extra layout reservation required by vertical or framed decorations.
/// Side-only decorations (Left, Right, Leading, Trailing, BothSides) reserve zero extra space so
/// text alignment and measurements remain invariant when toggling side rules.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LabelDecorationInsets {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub min_height: u32,
}

impl LabelDecorationInsets {
    pub fn for_decoration(
        decoration: LabelDecoration,
        style: LabelRuleStyle,
        resolved: &ResolvedLabelDecorationStyle,
    ) -> Self {
        let band = rule_band_height(style, resolved).ceil() as i32;
        let vpad = resolved.vertical_padding.ceil() as i32;
        let hpad = resolved.horizontal_padding.ceil() as i32;
        match decoration {
            LabelDecoration::None
            | LabelDecoration::Left
            | LabelDecoration::Right
            | LabelDecoration::Leading
            | LabelDecoration::Trailing
            | LabelDecoration::BothSides => Self::default(),
            LabelDecoration::Above => Self {
                left: 0,
                top: band + vpad,
                right: 0,
                bottom: 0,
                min_height: resolved.min_height,
            },
            LabelDecoration::Below => Self {
                left: 0,
                top: 0,
                right: 0,
                bottom: band + vpad,
                min_height: resolved.min_height,
            },
            LabelDecoration::AboveBelow => Self {
                left: 0,
                top: band + vpad,
                right: 0,
                bottom: band + vpad,
                min_height: resolved.min_height,
            },
            LabelDecoration::Rectangle => Self {
                left: band + hpad,
                top: band + vpad,
                right: band + hpad,
                bottom: band + vpad,
                min_height: resolved.min_height,
            },
            LabelDecoration::InsetCaption => {
                // Top half of text sits above the top border; reserve box body below the text.
                Self {
                    left: band + hpad,
                    top: 0,
                    right: band + hpad,
                    bottom: LABEL_DECORATION_INSET_BODY_PX.ceil() as i32 + band,
                    min_height: resolved.min_height.max(36),
                }
            }
        }
    }
}

/// Horizontal span in logical coordinates, directed from text-adjacent end toward outer edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DecorationRuleSpan {
    pub x0: f64,
    pub x1: f64,
    pub y: f64,
    /// True when the label text is at x0 (rule extends rightward); false when text is at x1.
    pub text_at_start: bool,
}

impl DecorationRuleSpan {
    pub fn length(self) -> f64 {
        (self.x1 - self.x0).max(0.0)
    }
}

/// Frame geometry for Rectangle and InsetCaption placements.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DecorationFrameRect {
    pub left: f64,
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    /// Optional caption gap `[gap_left, gap_right]` cut out of the top edge for InsetCaption.
    pub top_gap: Option<(f64, f64)>,
}

/// Computed decoration geometry derived from the label's actual placed text bounds.
#[derive(Clone, Debug, PartialEq)]
pub struct LabelDecorationLayout {
    pub placement: LabelDecoration,
    pub bounds: PixelRect,
    pub text_x: f64,
    pub text_y: f64,
    pub text_width: f64,
    pub text_height: f64,
    pub left_span: Option<DecorationRuleSpan>,
    pub right_span: Option<DecorationRuleSpan>,
    pub above_span: Option<DecorationRuleSpan>,
    pub below_span: Option<DecorationRuleSpan>,
    pub frame: Option<DecorationFrameRect>,
}

impl LabelDecorationLayout {
    /// Computes exact decoration spans from the label bounds and its already-placed text rect.
    /// Text bounds are never mutated here, guaranteeing alignment invariance across placements.
    pub fn compute(
        decoration: LabelDecoration,
        direction: WidgetLayoutDirection,
        bounds: PixelRect,
        text_x: f64,
        text_y: f64,
        text_width: f64,
        text_height: f64,
        style: LabelRuleStyle,
        resolved: &ResolvedLabelDecorationStyle,
    ) -> Self {
        let physical = decoration.resolve_physical(direction);
        let bx0 = bounds.x() as f64;
        let by0 = bounds.y() as f64;
        let bx1 = bounds.right() as f64;
        let by1 = bounds.bottom() as f64;
        let gap = resolved.gap;
        let mid_y = text_y + text_height * 0.5;
        let band = rule_band_height(style, resolved);

        let mut layout = Self {
            placement: physical,
            bounds,
            text_x,
            text_y,
            text_width,
            text_height,
            left_span: None,
            right_span: None,
            above_span: None,
            below_span: None,
            frame: None,
        };

        let left_end = (text_x - gap).clamp(bx0, bx1);
        let right_start = (text_x + text_width + gap).clamp(bx0, bx1);

        match physical {
            LabelDecoration::None => {}
            LabelDecoration::Left => {
                if left_end > bx0 {
                    layout.left_span = Some(DecorationRuleSpan {
                        x0: bx0,
                        x1: left_end,
                        y: mid_y,
                        text_at_start: false,
                    });
                }
            }
            LabelDecoration::Right => {
                if bx1 > right_start {
                    layout.right_span = Some(DecorationRuleSpan {
                        x0: right_start,
                        x1: bx1,
                        y: mid_y,
                        text_at_start: true,
                    });
                }
            }
            LabelDecoration::BothSides => {
                if left_end > bx0 {
                    layout.left_span = Some(DecorationRuleSpan {
                        x0: bx0,
                        x1: left_end,
                        y: mid_y,
                        text_at_start: false,
                    });
                }
                if bx1 > right_start {
                    layout.right_span = Some(DecorationRuleSpan {
                        x0: right_start,
                        x1: bx1,
                        y: mid_y,
                        text_at_start: true,
                    });
                }
            }
            LabelDecoration::Above => {
                let y = by0 + band * 0.5;
                if bx1 > bx0 {
                    layout.above_span = Some(DecorationRuleSpan {
                        x0: bx0,
                        x1: bx1,
                        y,
                        text_at_start: true,
                    });
                }
            }
            LabelDecoration::Below => {
                let y = (by1 - band * 0.5).max(by0);
                if bx1 > bx0 {
                    layout.below_span = Some(DecorationRuleSpan {
                        x0: bx0,
                        x1: bx1,
                        y,
                        text_at_start: true,
                    });
                }
            }
            LabelDecoration::AboveBelow => {
                if bx1 > bx0 {
                    layout.above_span = Some(DecorationRuleSpan {
                        x0: bx0,
                        x1: bx1,
                        y: by0 + band * 0.5,
                        text_at_start: true,
                    });
                    layout.below_span = Some(DecorationRuleSpan {
                        x0: bx0,
                        x1: bx1,
                        y: (by1 - band * 0.5).max(by0),
                        text_at_start: true,
                    });
                }
            }
            LabelDecoration::Rectangle => {
                if bx1 > bx0 && by1 > by0 {
                    layout.frame = Some(DecorationFrameRect {
                        left: bx0,
                        top: by0,
                        right: bx1,
                        bottom: by1,
                        top_gap: None,
                    });
                }
            }
            LabelDecoration::InsetCaption => {
                if bx1 > bx0 && by1 > by0 {
                    let top_edge = mid_y.clamp(by0, (by1 - band).max(by0));
                    let gap_l = (text_x - gap).clamp(bx0, bx1);
                    let gap_r = (text_x + text_width + gap).clamp(gap_l, bx1);
                    let top_gap = (gap_r > gap_l).then_some((gap_l, gap_r));
                    layout.frame = Some(DecorationFrameRect {
                        left: bx0,
                        top: top_edge,
                        right: bx1,
                        bottom: by1,
                        top_gap,
                    });
                }
            }
            LabelDecoration::Leading | LabelDecoration::Trailing => unreachable!(),
        }

        layout
    }
}

/// Computes the vertical logical height occupied by one horizontal rule treatment.
pub fn rule_band_height(style: LabelRuleStyle, resolved: &ResolvedLabelDecorationStyle) -> f64 {
    let s = resolved.stroke_width;
    match style {
        LabelRuleStyle::Single => {
            if resolved.lower_highlight && resolved.effects_enabled {
                s + 1.0
            } else {
                s
            }
        }
        LabelRuleStyle::Sunken | LabelRuleStyle::Raised => {
            if resolved.effects_enabled {
                s * 3.0
            } else {
                s
            }
        }
        LabelRuleStyle::Double => s * 2.0 + resolved.double_gap,
        LabelRuleStyle::Dotted => resolved.dot_diameter,
        LabelRuleStyle::Fading => s,
        LabelRuleStyle::Accent => resolved.accent_thickness.max(s),
    }
}

/// Paints a computed LabelDecorationLayout through WidgetDrawContext (CPU and GPU paths).
/// Aligns thin strokes to device pixels at fractional scales and clips strictly to bounds.
pub fn paint_label_decoration(
    ctx: &WidgetDrawContext,
    layout: &LabelDecorationLayout,
    style: LabelRuleStyle,
    resolved: &ResolvedLabelDecorationStyle,
) -> Result<(), ToolkitError> {
    if layout.placement.is_none() || layout.bounds.is_empty() {
        return Ok(());
    }
    let Some(visible) = ctx.clip.intersection(layout.bounds) else {
        return Ok(());
    };
    let clip = Some(VectorClipRect::from_rect(visible)?);
    let scale = ctx.device_scale();
    let mut paints = Vec::new();

    for span in [
        layout.left_span,
        layout.right_span,
        layout.above_span,
        layout.below_span,
    ]
    .into_iter()
    .flatten()
    {
        emit_horizontal_rule(&mut paints, span, style, resolved, scale, clip)?;
    }

    if let Some(frame) = layout.frame {
        emit_frame(&mut paints, frame, style, resolved, scale, clip)?;
    }

    if !paints.is_empty() {
        ctx.paint_vector_paints(&paints)?;
    }
    Ok(())
}

fn snap_coord(val: f64, scale: ScaleFactor) -> f64 {
    let sf = f64::from(scale.numerator()) / f64::from(scale.denominator().max(1));
    (val * sf).round() / sf
}

fn snap_thickness(val: f64, scale: ScaleFactor) -> f64 {
    let sf = f64::from(scale.numerator()) / f64::from(scale.denominator().max(1));
    (val * sf).round().max(1.0) / sf
}

fn scale_alpha(c: RgbaPixel, factor: f32) -> RgbaPixel {
    let a = (f32::from(c.alpha) * factor.clamp(0.0, 1.0)).round() as u8;
    RgbaPixel::new(c.red, c.green, c.blue, a)
}

fn push_solid_rect(
    out: &mut Vec<VectorClippedPaintFill>,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    color: RgbaPixel,
    clip: Option<VectorClipRect>,
) -> Result<(), ToolkitError> {
    if w <= 0.0 || h <= 0.0 || color.alpha == 0 {
        return Ok(());
    }
    let path = rect_path(x, y, w, h)?;
    out.push(VectorClippedPaintFill {
        fill: VectorPaintFill {
            path: Arc::new(path),
            rule: PathFillRule::NonZero,
            paint: VectorPaint::Solid(ProfiledColor::from_pixel(color, RgbProfile::Srgb)),
        },
        clip,
    });
    Ok(())
}

fn push_circle(
    out: &mut Vec<VectorClippedPaintFill>,
    cx: f64,
    cy: f64,
    radius: f64,
    color: RgbaPixel,
    clip: Option<VectorClipRect>,
) -> Result<(), ToolkitError> {
    if radius <= 0.0 || color.alpha == 0 {
        return Ok(());
    }
    let k = radius * 0.552_284_749_830_793_6;
    let pt = |px, py| {
        PathPoint::new(px, py)
            .map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "dot point"))
    };
    let pe = |_| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "dot cmd");
    let mut b = PathBuilder::new();
    b.push(PathCommand::Move(pt(cx, cy - radius)?)).map_err(pe)?;
    b.push(PathCommand::Cubic {
        control_one: pt(cx + k, cy - radius)?,
        control_two: pt(cx + radius, cy - k)?,
        end: pt(cx + radius, cy)?,
    })
    .map_err(pe)?;
    b.push(PathCommand::Cubic {
        control_one: pt(cx + radius, cy + k)?,
        control_two: pt(cx + k, cy + radius)?,
        end: pt(cx, cy + radius)?,
    })
    .map_err(pe)?;
    b.push(PathCommand::Cubic {
        control_one: pt(cx - k, cy + radius)?,
        control_two: pt(cx - radius, cy + k)?,
        end: pt(cx - radius, cy)?,
    })
    .map_err(pe)?;
    b.push(PathCommand::Cubic {
        control_one: pt(cx - radius, cy - k)?,
        control_two: pt(cx - k, cy - radius)?,
        end: pt(cx, cy - radius)?,
    })
    .map_err(pe)?;
    b.push(PathCommand::Close).map_err(pe)?;
    let path = b
        .snapshot()
        .flatten(FlattenOptions::default())
        .map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::Render, "dot flatten"))?;
    out.push(VectorClippedPaintFill {
        fill: VectorPaintFill {
            path: Arc::new(path),
            rule: PathFillRule::NonZero,
            paint: VectorPaint::Solid(ProfiledColor::from_pixel(color, RgbProfile::Srgb)),
        },
        clip,
    });
    Ok(())
}

fn rect_path(x: f64, y: f64, w: f64, h: f64) -> Result<FlattenedPath, ToolkitError> {
    let pt = |px, py| {
        PathPoint::new(px, py)
            .map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "rule point"))
    };
    let pe = |_| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "rule cmd");
    let mut b = PathBuilder::new();
    b.push(PathCommand::Move(pt(x, y)?)).map_err(pe)?;
    b.push(PathCommand::Line(pt(x + w, y)?)).map_err(pe)?;
    b.push(PathCommand::Line(pt(x + w, y + h)?)).map_err(pe)?;
    b.push(PathCommand::Line(pt(x, y + h)?)).map_err(pe)?;
    b.push(PathCommand::Close).map_err(pe)?;
    b.snapshot()
        .flatten(FlattenOptions::default())
        .map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::Render, "rule flatten"))
}

fn emit_horizontal_rule(
    out: &mut Vec<VectorClippedPaintFill>,
    span: DecorationRuleSpan,
    style: LabelRuleStyle,
    resolved: &ResolvedLabelDecorationStyle,
    scale: ScaleFactor,
    clip: Option<VectorClipRect>,
) -> Result<(), ToolkitError> {
    let x0 = snap_coord(span.x0, scale);
    let x1 = snap_coord(span.x1, scale);
    let w = x1 - x0;
    if w <= 0.0 {
        return Ok(());
    }
    let s = snap_thickness(resolved.stroke_width, scale);
    let effective_style = if !resolved.effects_enabled
        && matches!(
            style,
            LabelRuleStyle::Sunken | LabelRuleStyle::Raised | LabelRuleStyle::Fading
        ) {
        LabelRuleStyle::Single
    } else {
        style
    };

    match effective_style {
        LabelRuleStyle::Single => {
            let y = snap_coord(span.y - s * 0.5, scale);
            push_solid_rect(out, x0, y, w, s, resolved.line_color, clip)?;
            if resolved.lower_highlight && resolved.effects_enabled {
                let hi = scale_alpha(resolved.highlight_color, 0.55 * resolved.effect_strength);
                push_solid_rect(out, x0, y + s, w, s, hi, clip)?;
            }
        }
        LabelRuleStyle::Sunken => {
            let top_y = snap_coord(span.y - s * 1.5, scale);
            let k = resolved.effect_strength;
            push_solid_rect(out, x0, top_y, w, s, scale_alpha(resolved.dark_edge_color, k), clip)?;
            push_solid_rect(out, x0, top_y + s, w, s, scale_alpha(resolved.mid_color, k), clip)?;
            push_solid_rect(
                out,
                x0,
                top_y + s * 2.0,
                w,
                s,
                scale_alpha(resolved.highlight_color, k),
                clip,
            )?;
        }
        LabelRuleStyle::Raised => {
            let top_y = snap_coord(span.y - s * 1.5, scale);
            let k = resolved.effect_strength;
            push_solid_rect(out, x0, top_y, w, s, scale_alpha(resolved.highlight_color, k), clip)?;
            push_solid_rect(
                out,
                x0,
                top_y + s,
                w,
                s,
                scale_alpha(resolved.raised_mid_color, k),
                clip,
            )?;
            push_solid_rect(
                out,
                x0,
                top_y + s * 2.0,
                w,
                s,
                scale_alpha(resolved.dark_edge_color, k),
                clip,
            )?;
        }
        LabelRuleStyle::Double => {
            let gap = snap_thickness(resolved.double_gap, scale);
            let total = s * 2.0 + gap;
            let top_y = snap_coord(span.y - total * 0.5, scale);
            push_solid_rect(out, x0, top_y, w, s, resolved.line_color, clip)?;
            push_solid_rect(out, x0, top_y + s + gap, w, s, resolved.line_color, clip)?;
        }
        LabelRuleStyle::Dotted => {
            let d = resolved.dot_diameter;
            let r = d * 0.5;
            let step = resolved.dot_spacing;
            let cy = snap_coord(span.y, scale);
            let mut cx = x0 + r;
            while cx + r <= x1 + 0.01 {
                push_circle(out, cx, cy, r, resolved.dot_color, clip)?;
                cx += step;
            }
        }
        LabelRuleStyle::Fading => {
            let y = snap_coord(span.y - s * 0.5, scale);
            let path = rect_path(x0, y, w, s)?;
            let near = scale_alpha(resolved.fading_color, resolved.effect_strength);
            let far = RgbaPixel::new(near.red, near.green, near.blue, 0);
            let (p_start, p_end) = if span.text_at_start {
                (PathPoint::new(x0, y), PathPoint::new(x1, y))
            } else {
                (PathPoint::new(x1, y), PathPoint::new(x0, y))
            };
            let p_start = p_start.map_err(|_| {
                ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "fade start")
            })?;
            let p_end = p_end.map_err(|_| {
                ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "fade end")
            })?;
            let grad = VectorLinearGradient::new(
                p_start,
                p_end,
                VectorGradientSpread::Pad,
                vec![
                    VectorGradientStop {
                        offset: 0.0,
                        color: ProfiledColor::from_pixel(near, RgbProfile::Srgb),
                    },
                    VectorGradientStop {
                        offset: 1.0,
                        color: ProfiledColor::from_pixel(far, RgbProfile::Srgb),
                    },
                ],
            )?
            .with_interpolation(VectorGradientInterpolation::EncodedSrgb)?;
            out.push(VectorClippedPaintFill {
                fill: VectorPaintFill {
                    path: Arc::new(path),
                    rule: PathFillRule::NonZero,
                    paint: VectorPaint::LinearGradient(grad),
                },
                clip,
            });
        }
        LabelRuleStyle::Accent => {
            let acc_h = snap_thickness(resolved.accent_thickness, scale);
            let acc_w = resolved.accent_length.min(w);
            let y_line = snap_coord(span.y - s * 0.5, scale);
            let y_acc = snap_coord(span.y - acc_h * 0.5, scale);
            if span.text_at_start {
                push_solid_rect(out, x0, y_acc, acc_w, acc_h, resolved.accent_color, clip)?;
                if w > acc_w {
                    push_solid_rect(out, x0 + acc_w, y_line, w - acc_w, s, resolved.line_color, clip)?;
                }
            } else {
                let acc_x = x1 - acc_w;
                if w > acc_w {
                    push_solid_rect(out, x0, y_line, w - acc_w, s, resolved.line_color, clip)?;
                }
                push_solid_rect(out, acc_x, y_acc, acc_w, acc_h, resolved.accent_color, clip)?;
            }
        }
    }
    Ok(())
}

fn emit_vertical_rule(
    out: &mut Vec<VectorClippedPaintFill>,
    x: f64,
    y0: f64,
    y1: f64,
    style: LabelRuleStyle,
    resolved: &ResolvedLabelDecorationStyle,
    scale: ScaleFactor,
    clip: Option<VectorClipRect>,
    is_left_side: bool,
) -> Result<(), ToolkitError> {
    let x = snap_coord(x, scale);
    let y0 = snap_coord(y0, scale);
    let y1 = snap_coord(y1, scale);
    let h = y1 - y0;
    if h <= 0.0 {
        return Ok(());
    }
    let s = snap_thickness(resolved.stroke_width, scale);
    let effective_style = if !resolved.effects_enabled
        && matches!(
            style,
            LabelRuleStyle::Sunken | LabelRuleStyle::Raised | LabelRuleStyle::Fading
        ) {
        LabelRuleStyle::Single
    } else {
        style
    };

    match effective_style {
        LabelRuleStyle::Single | LabelRuleStyle::Fading | LabelRuleStyle::Accent => {
            push_solid_rect(out, x, y0, s, h, resolved.line_color, clip)?;
        }
        LabelRuleStyle::Sunken => {
            let k = resolved.effect_strength;
            let (outer, inner) = if is_left_side {
                (
                    scale_alpha(resolved.dark_edge_color, k),
                    scale_alpha(resolved.highlight_color, k),
                )
            } else {
                (
                    scale_alpha(resolved.highlight_color, k),
                    scale_alpha(resolved.dark_edge_color, k),
                )
            };
            push_solid_rect(out, x, y0, s, h, outer, clip)?;
            push_solid_rect(out, x + s, y0, s, h, inner, clip)?;
        }
        LabelRuleStyle::Raised => {
            let k = resolved.effect_strength;
            let (outer, inner) = if is_left_side {
                (
                    scale_alpha(resolved.highlight_color, k),
                    scale_alpha(resolved.dark_edge_color, k),
                )
            } else {
                (
                    scale_alpha(resolved.dark_edge_color, k),
                    scale_alpha(resolved.highlight_color, k),
                )
            };
            push_solid_rect(out, x, y0, s, h, outer, clip)?;
            push_solid_rect(out, x + s, y0, s, h, inner, clip)?;
        }
        LabelRuleStyle::Double => {
            let gap = snap_thickness(resolved.double_gap, scale);
            push_solid_rect(out, x, y0, s, h, resolved.line_color, clip)?;
            push_solid_rect(out, x + s + gap, y0, s, h, resolved.line_color, clip)?;
        }
        LabelRuleStyle::Dotted => {
            let d = resolved.dot_diameter;
            let r = d * 0.5;
            let step = resolved.dot_spacing;
            let cx = x + r;
            let mut cy = y0 + r;
            while cy + r <= y1 + 0.01 {
                push_circle(out, cx, cy, r, resolved.dot_color, clip)?;
                cy += step;
            }
        }
    }
    Ok(())
}

fn emit_frame(
    out: &mut Vec<VectorClippedPaintFill>,
    frame: DecorationFrameRect,
    style: LabelRuleStyle,
    resolved: &ResolvedLabelDecorationStyle,
    scale: ScaleFactor,
    clip: Option<VectorClipRect>,
) -> Result<(), ToolkitError> {
    let s = snap_thickness(resolved.stroke_width, scale);
    let band = match style {
        LabelRuleStyle::Sunken | LabelRuleStyle::Raised if resolved.effects_enabled => s * 2.0,
        LabelRuleStyle::Double => s * 2.0 + snap_thickness(resolved.double_gap, scale),
        LabelRuleStyle::Dotted => resolved.dot_diameter,
        _ => s,
    };
    let left = snap_coord(frame.left, scale);
    let top = snap_coord(frame.top, scale);
    let right = snap_coord(frame.right, scale);
    let bottom = snap_coord(frame.bottom, scale);
    if right - left < band * 2.0 || bottom - top < band * 2.0 {
        return Ok(());
    }

    // For Sunken/Raised frames, paint crisp 2-band bevel edges (dark + highlight) cleanly around
    // all four sides (interrupting only the top edge around InsetCaption).
    let relief_frame = resolved.effects_enabled
        && matches!(style, LabelRuleStyle::Sunken | LabelRuleStyle::Raised);
    if relief_frame {
        let k = resolved.effect_strength;
        let dark = scale_alpha(resolved.dark_edge_color, k);
        let light = scale_alpha(resolved.highlight_color, k);
        let (tl_outer, tl_inner, br_outer, br_inner) = if style == LabelRuleStyle::Sunken {
            (dark, light, light, dark)
        } else {
            (light, dark, dark, light)
        };
        let mut draw_top_seg = |x0: f64, x1: f64| -> Result<(), ToolkitError> {
            let x0 = snap_coord(x0, scale);
            let x1 = snap_coord(x1, scale);
            if x1 > x0 {
                push_solid_rect(out, x0, top, x1 - x0, s, tl_outer, clip)?;
                push_solid_rect(out, x0, top + s, x1 - x0, s, tl_inner, clip)?;
            }
            Ok(())
        };
        if let Some((gl, gr)) = frame.top_gap {
            draw_top_seg(left, gl)?;
            draw_top_seg(gr, right)?;
        } else {
            draw_top_seg(left, right)?;
        }
        // Bottom edge
        push_solid_rect(out, left, bottom - s * 2.0, right - left, s, br_inner, clip)?;
        push_solid_rect(out, left, bottom - s, right - left, s, br_outer, clip)?;
        // Left edge
        push_solid_rect(out, left, top, s, bottom - top, tl_outer, clip)?;
        push_solid_rect(out, left + s, top + s, s, (bottom - top - s * 2.0).max(0.0), tl_inner, clip)?;
        // Right edge
        push_solid_rect(out, right - s * 2.0, top + s, s, (bottom - top - s * 2.0).max(0.0), br_inner, clip)?;
        push_solid_rect(out, right - s, top, s, bottom - top, br_outer, clip)?;
        return Ok(());
    }

    // Standard frame (Single, Double, Dotted, Fading, Accent) reusing the shared horizontal & vertical rules.
    let top_y = top + band * 0.5;
    let bot_y = bottom - band * 0.5;
    if let Some((gl, gr)) = frame.top_gap {
        if gl > left {
            emit_horizontal_rule(
                out,
                DecorationRuleSpan {
                    x0: left,
                    x1: gl,
                    y: top_y,
                    text_at_start: false,
                },
                style,
                resolved,
                scale,
                clip,
            )?;
        }
        if right > gr {
            emit_horizontal_rule(
                out,
                DecorationRuleSpan {
                    x0: gr,
                    x1: right,
                    y: top_y,
                    text_at_start: true,
                },
                style,
                resolved,
                scale,
                clip,
            )?;
        }
    } else {
        emit_horizontal_rule(
            out,
            DecorationRuleSpan {
                x0: left,
                x1: right,
                y: top_y,
                text_at_start: true,
            },
            style,
            resolved,
            scale,
            clip,
        )?;
    }

    emit_horizontal_rule(
        out,
        DecorationRuleSpan {
            x0: left,
            x1: right,
            y: bot_y,
            text_at_start: true,
        },
        style,
        resolved,
        scale,
        clip,
    )?;

    emit_vertical_rule(out, left, top, bottom, style, resolved, scale, clip, true)?;
    emit_vertical_rule(
        out,
        right - band,
        top,
        bottom,
        style,
        resolved,
        scale,
        clip,
        false,
    )?;
    Ok(())
}

/// Reusable SectionHeading widget backed directly by HexTk's Label.
/// Starts with a trailing rule. The default decoration fills the available space
/// beside the title, so centering it produces two rules and right alignment
/// leaves one on the left. Explicit decoration placements stay independent.
#[derive(Clone)]
pub struct SectionHeading {
    label: Label,
}

impl WidgetObject for SectionHeading {
    fn widget_state(&self) -> WidgetState {
        self.label.widget().clone()
    }
}

impl SectionHeading {
    pub fn new(text: impl Into<String>) -> Self {
        let label = Label::new(text);
        label.set_role(LabelRole::SectionHeading);
        label.set_xalign(LabelAlignment::Start.to_xalign());
        label.set_decoration(LabelDecoration::BothSides);
        label.set_rule_style(LabelRuleStyle::Single);
        Self { label }
    }

    /// Returns the underlying Label for full access to selection, markup, mnemonics, and links.
    pub fn label(&self) -> &Label {
        &self.label
    }

    pub fn widget(&self) -> WidgetState {
        self.label.widget().clone()
    }

    pub fn text(&self) -> String {
        self.label.text()
    }

    pub fn set_text(&self, text: impl Into<String>) -> Result<(), ToolkitError> {
        self.label.set_text(text)
    }

    pub fn set_markup(&self, markup: impl Into<String>) -> Result<(), ToolkitError> {
        self.label.set_markup(markup)
    }

    pub fn set_use_underline(&self, use_underline: bool) -> Result<(), ToolkitError> {
        self.label.set_use_underline(use_underline)
    }

    pub fn set_mnemonic_widget(&self, target: Option<&WidgetState>) -> Result<(), ToolkitError> {
        self.label.set_mnemonic_widget(target)
    }

    pub fn set_selectable(&self, selectable: bool) -> Result<(), ToolkitError> {
        self.label.set_selectable(selectable)
    }

    pub fn set_ellipsize(&self, mode: TextEllipsizeMode) -> Result<(), ToolkitError> {
        self.label.set_ellipsize(mode)
    }

    pub fn set_line_wrap(&self, wrap: bool) -> Result<(), ToolkitError> {
        self.label.set_line_wrap(wrap)
    }

    pub fn set_line_wrap_mode(&self, mode: LabelWrapMode) -> Result<(), ToolkitError> {
        self.label.set_line_wrap_mode(mode)
    }

    pub fn role(&self) -> LabelRole {
        self.label.role()
    }

    pub fn set_role(&self, role: LabelRole) {
        self.label.set_role(role);
    }

    pub fn decoration(&self) -> LabelDecoration {
        self.label.decoration()
    }

    pub fn set_decoration(&self, decoration: LabelDecoration) {
        self.label.set_decoration(decoration);
    }

    pub fn rule_style(&self) -> LabelRuleStyle {
        self.label.rule_style()
    }

    pub fn set_rule_style(&self, style: LabelRuleStyle) {
        self.label.set_rule_style(style);
    }

    pub fn decoration_style(&self) -> LabelDecorationStyle {
        self.label.decoration_style()
    }

    pub fn set_decoration_style(&self, style: LabelDecorationStyle) {
        self.label.set_decoration_style(style);
    }

    pub fn alignment(&self) -> LabelAlignment {
        self.label.alignment()
    }

    pub fn set_alignment(&self, alignment: LabelAlignment) {
        self.label.set_alignment(alignment);
    }

    pub fn set_xalign(&self, xalign: f32) {
        self.label.set_xalign(xalign);
    }

    pub fn set_lower_highlight(&self, enabled: bool) {
        let mut style = self.label.decoration_style();
        style.lower_highlight = enabled;
        self.label.set_decoration_style(style);
    }

    pub fn into_owned_widget(self) -> OwnedWidget {
        OwnedWidget::new(self.label)
    }
}

/// Returns scoped CSS defaults for SectionHeading labels for Classic Light and Classic Dark.
pub fn section_heading_css(is_dark: bool) -> &'static str {
    if is_dark {
        "label.section-heading { font-family: Ubuntu, Cantarell, \"Noto Sans\", sans-serif; font-size: 15px; font-weight: 700; letter-spacing: -0.15px; color: #eaecf2; background-color: transparent; }\n"
    } else {
        "label.section-heading { font-family: Ubuntu, Cantarell, \"Noto Sans\", sans-serif; font-size: 15px; font-weight: 700; letter-spacing: -0.15px; color: #2b3039; background-color: transparent; }\n"
    }
}
