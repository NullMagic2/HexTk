//! Module: hex_toolkit.css_animation
//! Purpose: Run GTK3 CSS transitions and @keyframes animations over computed styles.

#![deny(unsafe_code)]

use crate::color::{ProfiledColor, RgbProfile};
use crate::css::{
    CssBackgroundImage, CssBackgroundSize, CssBorderRadii, CssBorderWidths, CssBoxShadow,
    CssBoxShadows, CssComputedStyle, CssCornerRadius, CssIconShadows, CssIconTransform, CssImage,
    CssInsets, CssLengthPercent, CssNumberFlags, CssPosition, CssRadiusLength, CssTransformFunction,
};
use std::sync::Arc;

const US_PER_SEC: f64 = 1_000_000.0;
const EASE: [f64; 4] = [0.25, 0.1, 0.25, 1.0];
const EASE_IN: [f64; 4] = [0.42, 0.0, 1.0, 1.0];
const EASE_OUT: [f64; 4] = [0.0, 0.0, 0.58, 1.0];
const EASE_IN_OUT: [f64; 4] = [0.42, 0.0, 0.58, 1.0];
const LINEAR: [f64; 4] = [0.0, 0.0, 1.0, 1.0];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CssTiming {
    Bezier([f64; 4]),
    Steps { count: u32, start: bool },
}

impl CssTiming {
    fn parse(text: &str) -> Self {
        let text = text.trim();
        match text.to_ascii_lowercase().as_str() {
            "ease" => return Self::Bezier(EASE),
            "linear" => return Self::Bezier(LINEAR),
            "ease-in" => return Self::Bezier(EASE_IN),
            "ease-out" => return Self::Bezier(EASE_OUT),
            "ease-in-out" => return Self::Bezier(EASE_IN_OUT),
            "step-start" => return Self::Steps { count: 1, start: true },
            "step-end" => return Self::Steps { count: 1, start: false },
            _ => {}
        }
        let Some((name, body)) = crate::css::css_function(text) else { return Self::Bezier(EASE); };
        let args: Vec<&str> = body.split(',').map(str::trim).collect();
        match (name.to_ascii_lowercase().as_str(), args.as_slice()) {
            ("cubic-bezier", [x1, y1, x2, y2]) => {
                let n = |v: &str| v.parse::<f64>().unwrap_or_default();
                Self::Bezier([n(x1), n(y1), n(x2), n(y2)])
            }
            ("steps", [count, rest @ ..]) => Self::Steps {
                count: count.parse::<u32>().unwrap_or(1).max(1),
                start: rest.first().is_some_and(|p| p.eq_ignore_ascii_case("start")),
            },
            _ => Self::Bezier(EASE),
        }
    }

    pub fn apply(self, progress: f64) -> f64 {
        let p = progress.clamp(0.0, 1.0);
        match self {
            Self::Steps { count, start } => {
                let s = f64::from(count);
                ((if start { (p * s).ceil() } else { (p * s).floor() }) / s).clamp(0.0, 1.0)
            }
            Self::Bezier([x1, y1, x2, y2]) => {
                let curve = |a: f64, b: f64, t: f64| {
                    let u = 1.0 - t;
                    3.0 * u * u * t * a + 3.0 * u * t * t * b + t * t * t
                };
                let (mut lo, mut hi, mut t) = (0.0, 1.0, p);
                for _ in 0..32 {
                    let x = curve(x1, x2, t);
                    if (x - p).abs() < 1e-9 { break; }
                    if x < p { lo = t; } else { hi = t; }
                    t = (lo + hi) * 0.5;
                }
                curve(y1, y2, t)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CssTransition { pub property: Option<Arc<str>>, pub duration: f64, pub delay: f64, pub timing: CssTiming }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CssAnimationDirection { #[default] Normal, Reverse, Alternate, AlternateReverse }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CssFillMode { #[default] None, Forwards, Backwards, Both }

#[derive(Clone, Debug, PartialEq)]
pub struct CssAnimation {
    pub name: Arc<str>,
    pub duration: f64,
    pub delay: f64,
    pub timing: CssTiming,
    pub iterations: f64,
    pub direction: CssAnimationDirection,
    pub paused: bool,
    pub fill: CssFillMode,
}

pub(crate) struct CssAnimationTexts<'t> {
    pub transition_property: &'t str, pub transition_duration: &'t str,
    pub transition_timing: &'t str, pub transition_delay: &'t str,
    pub animation_name: &'t str, pub animation_duration: &'t str,
    pub animation_timing: &'t str, pub animation_iterations: &'t str,
    pub animation_direction: &'t str, pub animation_play_state: &'t str,
    pub animation_delay: &'t str, pub animation_fill: &'t str,
}

fn css_items(text: &str) -> Vec<String> {
    crate::css::css_comma_items(text, 0)
        .map(|v| v.into_iter().map(str::to_owned).collect())
        .unwrap_or_else(|_| vec![text.to_owned()])
}

fn css_seconds(text: &str) -> f64 {
    crate::css::parse_css_numeric(text, 0, CssNumberFlags::TIME).map_or(0.0, |t| t.seconds())
}

fn nth(list: &[String], i: usize) -> &str { &list[i % list.len()] }

pub(crate) fn css_animation_lists(t: &CssAnimationTexts<'_>) -> (Arc<[CssTransition]>, Arc<[CssAnimation]>) {
    let (props, tdur, ttim, tdel) = (css_items(t.transition_property), css_items(t.transition_duration), css_items(t.transition_timing), css_items(t.transition_delay));
    let transitions = props.iter().enumerate().filter(|(_, n)| !n.eq_ignore_ascii_case("none")).map(|(i, n)| CssTransition {
        property: (!n.eq_ignore_ascii_case("all")).then(|| Arc::from(n.as_str())),
        duration: css_seconds(nth(&tdur, i)), delay: css_seconds(nth(&tdel, i)), timing: CssTiming::parse(nth(&ttim, i)),
    }).collect();
    let (names, adur, atim, iters, dirs, states, adel, fills) = (
        css_items(t.animation_name), css_items(t.animation_duration), css_items(t.animation_timing),
        css_items(t.animation_iterations), css_items(t.animation_direction), css_items(t.animation_play_state),
        css_items(t.animation_delay), css_items(t.animation_fill),
    );
    let animations = names.iter().enumerate().filter(|(_, n)| !n.eq_ignore_ascii_case("none")).map(|(i, n)| CssAnimation {
        name: Arc::from(n.as_str()),
        duration: css_seconds(nth(&adur, i)), delay: css_seconds(nth(&adel, i)), timing: CssTiming::parse(nth(&atim, i)),
        iterations: match nth(&iters, i) { c if c.eq_ignore_ascii_case("infinite") => f64::INFINITY, c => c.parse::<f64>().unwrap_or(1.0).max(0.0) },
        direction: match nth(&dirs, i).to_ascii_lowercase().as_str() {
            "reverse" => CssAnimationDirection::Reverse, "alternate" => CssAnimationDirection::Alternate,
            "alternate-reverse" => CssAnimationDirection::AlternateReverse, _ => CssAnimationDirection::Normal,
        },
        paused: nth(&states, i).eq_ignore_ascii_case("paused"),
        fill: match nth(&fills, i).to_ascii_lowercase().as_str() {
            "forwards" => CssFillMode::Forwards, "backwards" => CssFillMode::Backwards,
            "both" => CssFillMode::Both, _ => CssFillMode::None,
        },
    }).collect();
    (transitions, animations)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CssAnimatedProperty {
    Color, BackgroundColor, BackgroundImage, BackgroundPosition, BackgroundSize,
    BorderColors, BorderWidths, BorderRadii, OutlineColor, OutlineWidth, OutlineOffset,
    Padding, Margin, MinWidth, MinHeight, Opacity, FontSize, LetterSpacing,
    BoxShadow, TextShadow, IconShadow, IconTransform, CaretColor, SecondaryCaretColor,
    TextDecorationColor, Dpi,
}

const ANIM_PROP_COUNT: usize = 26;
const ANIM_PROPERTIES: [(CssAnimatedProperty, &[&str]); ANIM_PROP_COUNT] = [
    (CssAnimatedProperty::Color, &["color"]),
    (CssAnimatedProperty::BackgroundColor, &["background-color", "background"]),
    (CssAnimatedProperty::BackgroundImage, &["background-image", "background"]),
    (CssAnimatedProperty::BackgroundPosition, &["background-position", "background"]),
    (CssAnimatedProperty::BackgroundSize, &["background-size", "background"]),
    (CssAnimatedProperty::BorderColors, &["border-color", "border-top-color", "border-right-color", "border-bottom-color", "border-left-color", "border"]),
    (CssAnimatedProperty::BorderWidths, &["border-width", "border-top-width", "border-right-width", "border-bottom-width", "border-left-width", "border"]),
    (CssAnimatedProperty::BorderRadii, &["border-radius", "border-top-left-radius", "border-top-right-radius", "border-bottom-right-radius", "border-bottom-left-radius"]),
    (CssAnimatedProperty::OutlineColor, &["outline-color", "outline"]),
    (CssAnimatedProperty::OutlineWidth, &["outline-width", "outline"]),
    (CssAnimatedProperty::OutlineOffset, &["outline-offset"]),
    (CssAnimatedProperty::Padding, &["padding", "padding-top", "padding-right", "padding-bottom", "padding-left"]),
    (CssAnimatedProperty::Margin, &["margin", "margin-top", "margin-right", "margin-bottom", "margin-left"]),
    (CssAnimatedProperty::MinWidth, &["min-width"]),
    (CssAnimatedProperty::MinHeight, &["min-height"]),
    (CssAnimatedProperty::Opacity, &["opacity"]),
    (CssAnimatedProperty::FontSize, &["font-size", "font"]),
    (CssAnimatedProperty::LetterSpacing, &["letter-spacing"]),
    (CssAnimatedProperty::BoxShadow, &["box-shadow"]),
    (CssAnimatedProperty::TextShadow, &["text-shadow"]),
    (CssAnimatedProperty::IconShadow, &["-gtk-icon-shadow"]),
    (CssAnimatedProperty::IconTransform, &["-gtk-icon-transform"]),
    (CssAnimatedProperty::CaretColor, &["caret-color"]),
    (CssAnimatedProperty::SecondaryCaretColor, &["-gtk-secondary-caret-color"]),
    (CssAnimatedProperty::TextDecorationColor, &["text-decoration-color", "text-decoration"]),
    (CssAnimatedProperty::Dpi, &["-gtk-dpi"]),
];

#[inline]
fn lerp(a: f64, b: f64, t: f64) -> f64 { a + (b - a) * t }

impl CssAnimatedProperty {
    pub const ALL: [Self; ANIM_PROP_COUNT] = {
        let mut all = [Self::Color; ANIM_PROP_COUNT];
        let mut i = 0;
        while i < all.len() { all[i] = ANIM_PROPERTIES[i].0; i += 1; }
        all
    };

    pub fn named(self, name: &str) -> bool {
        ANIM_PROPERTIES.iter().find(|(p, _)| *p == self).is_some_and(|(_, ns)| ns.iter().any(|k| name.eq_ignore_ascii_case(k)))
    }

    pub const fn is_compositor_safe(self) -> bool {
        matches!(self, Self::Opacity | Self::BorderRadii | Self::IconTransform)
    }

    pub fn differs(self, from: &CssComputedStyle, to: &CssComputedStyle) -> bool {
        let mut probe = to.clone();
        self.interpolate(from, from, 0.0, &mut probe);
        probe != *to
    }

    pub fn interpolate(self, from: &CssComputedStyle, to: &CssComputedStyle, p: f64, into: &mut CssComputedStyle) {
        let whole = |a: u32, b: u32| lerp(f64::from(a), f64::from(b), p).round().max(0.0) as u32;
        let signed = |a: i32, b: i32| lerp(f64::from(a), f64::from(b), p).round() as i32;
        let col = |a: ProfiledColor, b: ProfiledColor| mix_color(a, b, p);
        match self {
            Self::Color => into.color = col(from.color, to.color),
            Self::BackgroundColor => into.background = col(from.background, to.background),
            Self::BackgroundImage => into.background_image = mix_image(from, to, p),
            Self::BackgroundPosition | Self::BackgroundSize => mix_layer_geometry(self, from, to, p, into),
            Self::BorderColors => {
                into.border = col(from.border, to.border); into.border_right = col(from.border_right, to.border_right);
                into.border_bottom = col(from.border_bottom, to.border_bottom); into.border_left = col(from.border_left, to.border_left);
            }
            Self::BorderWidths => {
                let (a, b) = (from.border_widths.sides(), to.border_widths.sides());
                into.border_widths = CssBorderWidths { top: lerp(a[0], b[0], p), right: lerp(a[1], b[1], p), bottom: lerp(a[2], b[2], p), left: lerp(a[3], b[3], p) };
                into.border_width = into.border_widths.top.round() as u32;
            }
            Self::BorderRadii => {
                let c = |a: CssCornerRadius, b: CssCornerRadius| CssCornerRadius { x: mix_radius(a.x, b.x, p), y: mix_radius(a.y, b.y, p) };
                into.border_radii = CssBorderRadii {
                    top_left: c(from.border_radii.top_left, to.border_radii.top_left),
                    top_right: c(from.border_radii.top_right, to.border_radii.top_right),
                    bottom_right: c(from.border_radii.bottom_right, to.border_radii.bottom_right),
                    bottom_left: c(from.border_radii.bottom_left, to.border_radii.bottom_left),
                };
            }
            Self::OutlineColor => into.outline.color = col(from.outline.color, to.outline.color),
            Self::OutlineWidth => into.outline.width = lerp(from.outline.width, to.outline.width, p),
            Self::OutlineOffset => into.outline.offset = lerp(from.outline.offset, to.outline.offset, p),
            Self::Padding => into.padding = crate::widget_paint::WidgetPaintPadding {
                left: whole(from.padding.left, to.padding.left), top: whole(from.padding.top, to.padding.top),
                right: whole(from.padding.right, to.padding.right), bottom: whole(from.padding.bottom, to.padding.bottom),
            },
            Self::Margin => into.margin = CssInsets {
                left: signed(from.margin.left, to.margin.left), top: signed(from.margin.top, to.margin.top),
                right: signed(from.margin.right, to.margin.right), bottom: signed(from.margin.bottom, to.margin.bottom),
            },
            Self::MinWidth => into.minimum_width = whole(from.minimum_width, to.minimum_width),
            Self::MinHeight => into.minimum_height = whole(from.minimum_height, to.minimum_height),
            Self::Opacity => into.opacity = lerp(from.opacity, to.opacity, p).clamp(0.0, 1.0),
            Self::FontSize => into.font_size = lerp(from.font_size, to.font_size, p).max(0.0),
            Self::LetterSpacing => into.letter_spacing = lerp(from.letter_spacing, to.letter_spacing, p),
            Self::BoxShadow => if let Some(s) = mix_shadows(from.box_shadows.shadows(), to.box_shadows.shadows(), p) { into.box_shadows = CssBoxShadows::new(&s).unwrap_or(to.box_shadows); },
            Self::TextShadow => if let Some(s) = mix_shadows(from.text_shadows.shadows(), to.text_shadows.shadows(), p) { into.text_shadows = CssIconShadows::new(&s).unwrap_or(to.text_shadows); },
            Self::IconShadow => if let Some(s) = mix_shadows(from.icon_shadows.shadows(), to.icon_shadows.shadows(), p) { into.icon_shadows = CssIconShadows::new(&s).unwrap_or(to.icon_shadows); },
            Self::IconTransform => into.icon_transform = mix_transform(&from.icon_transform, &to.icon_transform, p),
            Self::CaretColor => into.caret_color = col(from.caret_color, to.caret_color),
            Self::SecondaryCaretColor => into.secondary_caret_color = col(from.secondary_caret_color, to.secondary_caret_color),
            Self::TextDecorationColor => into.text_decoration.color = col(from.text_decoration.color, to.text_decoration.color),
            Self::Dpi => into.dpi = lerp(from.dpi, to.dpi, p),
        }
    }
}

/// Returns true when a CSS property name can be animated directly on the compositor thread.
pub fn is_compositor_safe_css_property(name: &str) -> bool {
    let trimmed = name.trim();
    trimmed.eq_ignore_ascii_case("transform")
        || CssAnimatedProperty::ALL
            .iter()
            .any(|prop| prop.is_compositor_safe() && prop.named(trimmed))
}

fn mix_color(from: ProfiledColor, to: ProfiledColor, progress: f64) -> ProfiledColor {
    let (from, to) = (from.convert(RgbProfile::Srgb).color, to.convert(RgbProfile::Srgb).color);
    let p = progress.clamp(0.0, 1.0);
    let alpha = from.alpha() * (1.0 - p) + to.alpha() * p;
    if alpha <= 0.0 { return ProfiledColor::from_pixel(crate::surface::RgbaPixel::TRANSPARENT, RgbProfile::Srgb); }
    let ([r0, g0, b0], [r1, g1, b1]) = (from.channels(), to.channels());
    let ch = |a: f64, b: f64| ((a * from.alpha() * (1.0 - p) + b * to.alpha() * p) / alpha).clamp(0.0, 1.0);
    ProfiledColor::new([ch(r0, r1), ch(g0, g1), ch(b0, b1)], alpha.clamp(0.0, 1.0), RgbProfile::Srgb).unwrap_or(to)
}

fn mix_radius(from: CssRadiusLength, to: CssRadiusLength, p: f64) -> CssRadiusLength {
    match (from, to) {
        (CssRadiusLength::Pixels(a), CssRadiusLength::Pixels(b)) => CssRadiusLength::Pixels(lerp(a, b, p)),
        (CssRadiusLength::Percent(a), CssRadiusLength::Percent(b)) => CssRadiusLength::Percent(lerp(a, b, p)),
        _ if p < 1.0 => from,
        _ => to,
    }
}

fn mix_lp(a: CssLengthPercent, b: CssLengthPercent, p: f64) -> CssLengthPercent {
    CssLengthPercent { pixels: lerp(a.pixels, b.pixels, p), percent: lerp(a.percent, b.percent, p) }
}

fn mix_bg_size(from: CssBackgroundSize, to: CssBackgroundSize, p: f64) -> CssBackgroundSize {
    let axis = |a: Option<CssLengthPercent>, b: Option<CssLengthPercent>| match (a, b) {
        (Some(a), Some(b)) => Some(Some(mix_lp(a, b, p))), (None, None) => Some(None), _ => None,
    };
    match (from, to) {
        (CssBackgroundSize::Cover, CssBackgroundSize::Cover) | (CssBackgroundSize::Contain, CssBackgroundSize::Contain) => to,
        (CssBackgroundSize::Explicit([ax, ay]), CssBackgroundSize::Explicit([bx, by])) => match (axis(ax, bx), axis(ay, by)) {
            (Some(x), Some(y)) => CssBackgroundSize::Explicit([x, y]), _ if p < 1.0 => from, _ => to,
        },
        _ if p < 1.0 => from, _ => to,
    }
}

fn mix_layer_geometry(prop: CssAnimatedProperty, from: &CssComputedStyle, to: &CssComputedStyle, p: f64, into: &mut CssComputedStyle) {
    let (Some(start), Some(end), Some(shown)) = (from.background_image.as_ref(), to.background_image.as_ref(), into.background_image.as_ref()) else { return; };
    let layers = shown.layers().iter().enumerate().map(|(i, layer)| {
        let mut layer = layer.clone();
        if let (Some(a), Some(b)) = (start.layers().get(i), end.layers().get(i)) {
            if prop == CssAnimatedProperty::BackgroundPosition {
                layer.position = CssPosition { x: mix_lp(a.position.x, b.position.x, p), y: mix_lp(a.position.y, b.position.y, p) };
            } else {
                layer.size = mix_bg_size(a.size, b.size, p);
            }
        }
        layer
    }).collect();
    into.background_image = Some(CssBackgroundImage::with_layers(layers));
}

fn mix_transform(from: &CssIconTransform, to: &CssIconTransform, p: f64) -> CssIconTransform {
    let (start, end) = (from.functions(), to.functions());
    if start.is_empty() && end.is_empty() { return from.clone(); }
    if !start.iter().zip(end).all(|(a, b)| std::mem::discriminant(a) == std::mem::discriminant(b)) {
        let (Some(a), Some(b)) = (crate::css::css_transform_product(start), crate::css::css_transform_product(end)) else {
            return if p < 1.0 { from.clone() } else { to.clone() };
        };
        return CssIconTransform::from_functions(Arc::from([mix_transform_fn(
            CssTransformFunction::Matrix(a.coefficients()), CssTransformFunction::Matrix(b.coefficients()), p,
        )]));
    }
    let fns: Vec<_> = (0..start.len().max(end.len())).filter_map(|i| match (start.get(i), end.get(i)) {
        (Some(a), Some(b)) => Some(mix_transform_fn(*a, *b, p)),
        (Some(a), None) => Some(mix_transform_fn(*a, a.identity(), p)),
        (None, Some(b)) => Some(mix_transform_fn(b.identity(), *b, p)),
        (None, None) => None,
    }).collect();
    CssIconTransform::from_functions(fns.into())
}

fn mix_transform_fn(from: CssTransformFunction, to: CssTransformFunction, p: f64) -> CssTransformFunction {
    use CssTransformFunction as F;
    let pair = |a: [f64; 2], b: [f64; 2]| [lerp(a[0], b[0], p), lerp(a[1], b[1], p)];
    match (from, to) {
        (F::Matrix(a), F::Matrix(b)) => F::Matrix(std::array::from_fn(|i| lerp(a[i], b[i], p))),
        (F::Translate(a), F::Translate(b)) => F::Translate(pair(a, b)),
        (F::Scale(a), F::Scale(b)) => F::Scale(pair(a, b)),
        (F::Rotate(a), F::Rotate(b)) => F::Rotate(lerp(a, b, p)),
        (F::Skew(a), F::Skew(b)) => F::Skew(pair(a, b)),
        (F::SkewX(a), F::SkewX(b)) => F::SkewX(lerp(a, b, p)),
        (F::SkewY(a), F::SkewY(b)) => F::SkewY(lerp(a, b, p)),
        _ if p < 1.0 => from, _ => to,
    }
}

fn mix_shadows(from: &[CssBoxShadow], to: &[CssBoxShadow], p: f64) -> Option<Vec<CssBoxShadow>> {
    let mut out = Vec::with_capacity(from.len().max(to.len()));
    let blank = |inset: bool| CssBoxShadow {
        color: ProfiledColor::from_pixel(crate::surface::RgbaPixel::TRANSPARENT, RgbProfile::Srgb), inset, ..CssBoxShadow::default()
    };
    for i in 0..from.len().max(to.len()) {
        let (a, b) = match (from.get(i).copied(), to.get(i).copied()) {
            (Some(a), Some(b)) => (a, b), (Some(a), None) => (a, blank(a.inset)), (None, Some(b)) => (blank(b.inset), b), _ => return None,
        };
        if a.inset != b.inset { return None; }
        out.push(CssBoxShadow {
            horizontal_offset: lerp(a.horizontal_offset, b.horizontal_offset, p),
            vertical_offset: lerp(a.vertical_offset, b.vertical_offset, p),
            blur_radius: lerp(a.blur_radius, b.blur_radius, p).max(0.0),
            spread: lerp(a.spread, b.spread, p),
            color: mix_color(a.color, b.color, p),
            inset: a.inset,
        });
    }
    Some(out)
}

fn mix_image(from: &CssComputedStyle, to: &CssComputedStyle, p: f64) -> Option<CssBackgroundImage> {
    if p >= 1.0 || from.background_image == to.background_image { return to.background_image.clone(); }
    if p <= 0.0 { return from.background_image.clone(); }
    let template = to.background_image.clone().or_else(|| from.background_image.clone())?;
    let imgs = |s: &CssComputedStyle| -> Vec<Option<CssImage>> {
        s.background_image.as_ref().map_or_else(Vec::new, |bg| bg.layers().iter().map(|l| l.image.clone()).collect())
    };
    let (start, end) = (imgs(from), imgs(to));
    let faded = (0..template.layers().len())
        .map(|i| CssImage::cross_fade(p, start.get(i).cloned().flatten(), end.get(i).cloned().flatten()))
        .collect();
    Some(template.with_images(faded))
}

#[derive(Clone, Debug)]
struct StyleTransition { property: CssAnimatedProperty, from: CssComputedStyle, start: i64, duration: f64, delay: f64, timing: CssTiming }

impl StyleTransition {
    fn progress(&self, now: i64) -> Option<f64> {
        if !self.duration.is_finite() || !self.delay.is_finite() { return None; }
        let elapsed = (now - self.start) as f64 / US_PER_SEC - self.delay;
        if elapsed < 0.0 { return Some(0.0); }
        if self.duration <= 0.0 || elapsed >= self.duration { return None; }
        Some(self.timing.apply(elapsed / self.duration))
    }
}

#[derive(Clone, Debug)]
pub(crate) struct CssKeyframeStyles { pub frames: Vec<(f64, CssComputedStyle, Vec<CssAnimatedProperty>)> }

#[derive(Clone, Debug)]
struct StyleAnimationRun { animation: CssAnimation, keyframes: CssKeyframeStyles, start: i64, paused_elapsed: Option<f64> }

impl StyleAnimationRun {
    fn progress(&self, now: i64) -> (Option<f64>, bool) {
        let anim = &self.animation;
        let speed = f64::from(crate::motion::effective_speed_scale());
        let (duration, delay) = (anim.duration / speed, anim.delay / speed);
        if !duration.is_finite() || !delay.is_finite() || anim.iterations.is_nan() { return (None, false); }
        let elapsed = self.paused_elapsed.unwrap_or((now - self.start) as f64 / US_PER_SEC) - delay;
        if elapsed < 0.0 {
            if matches!(anim.fill, CssFillMode::Backwards | CssFillMode::Both) {
                let local = if matches!(anim.direction, CssAnimationDirection::Reverse | CssAnimationDirection::AlternateReverse) { 1.0 } else { 0.0 };
                return (Some(anim.timing.apply(local)), true);
            }
            return (None, true);
        }
        let running = duration > 0.0 && anim.iterations > 0.0 && (anim.iterations.is_infinite() || elapsed < duration * anim.iterations);
        let iter = if running {
            elapsed / duration
        } else if matches!(anim.fill, CssFillMode::Forwards | CssFillMode::Both) {
            if anim.iterations.is_infinite() { 1.0 } else { anim.iterations }
        } else {
            return (None, false);
        };
        let count = iter.floor();
        let mut local = iter - count;
        if local == 0.0 && iter > 0.0 && !running { local = 1.0; }
        let odd = (if local == 1.0 { count - 1.0 } else { count }) % 2.0 == 1.0;
        let reverse = match anim.direction {
            CssAnimationDirection::Normal => false, CssAnimationDirection::Reverse => true,
            CssAnimationDirection::Alternate => odd, CssAnimationDirection::AlternateReverse => !odd,
        };
        if reverse { local = 1.0 - local; }
        (Some(anim.timing.apply(local)), running)
    }

    fn apply(&self, progress: f64, base: &CssComputedStyle, into: &mut CssComputedStyle) {
        for prop in CssAnimatedProperty::ALL {
            let mut pts: Vec<(f64, &CssComputedStyle)> = self.keyframes.frames.iter()
                .filter(|(_, _, ps)| ps.contains(&prop)).map(|(off, s, _)| (*off, s)).collect();
            if pts.is_empty() { continue; }
            if pts[0].0 > 0.0 { pts.insert(0, (0.0, base)); }
            if pts[pts.len() - 1].0 < 1.0 { pts.push((1.0, base)); }
            let idx = pts.windows(2).position(|w| progress <= w[1].0).unwrap_or(pts.len() - 2);
            let ((start, from), (end, to)) = (pts[idx], pts[idx + 1]);
            let local = if end > start { (progress - start) / (end - start) } else { 1.0 };
            prop.interpolate(from, to, local, into);
        }
    }
}

#[derive(Default)]
pub(crate) struct StyleAnimator {
    base: Option<CssComputedStyle>,
    shown: Option<CssComputedStyle>,
    transitions: Vec<StyleTransition>,
    animations: Vec<StyleAnimationRun>,
    running: bool,
}

impl StyleAnimator {
    pub(crate) fn advance(
        &mut self,
        base: CssComputedStyle,
        now: i64,
        keyframes: &dyn Fn(&str) -> Option<CssKeyframeStyles>,
    ) -> (CssComputedStyle, bool) {
        if !crate::motion::effective_motion_enabled() {
            self.transitions.clear(); self.animations.clear();
            self.base = Some(base.clone()); self.shown = Some(base.clone()); self.running = false;
            return (base, false);
        }
        let speed = f64::from(crate::motion::effective_speed_scale());
        if let (Some(prev), Some(shown)) = (&self.base, &self.shown) {
            if *prev != base {
                for tr in base.transitions.iter() {
                    if !tr.duration.is_finite() || !tr.delay.is_finite() || tr.duration + tr.delay <= 0.0 { continue; }
                    for prop in CssAnimatedProperty::ALL {
                        if !tr.property.as_deref().is_none_or(|n| prop.named(n)) || !prop.differs(prev, &base) { continue; }
                        self.transitions.retain(|r| r.property != prop);
                        self.transitions.push(StyleTransition {
                            property: prop, from: shown.clone(), start: now,
                            duration: tr.duration / speed, delay: tr.delay / speed, timing: tr.timing,
                        });
                    }
                }
            }
        }
        let mut runs = Vec::new();
        for anim in base.animations.iter() {
            let run = if let Some(idx) = self.animations.iter().position(|r| r.animation.name == anim.name) {
                let mut run = self.animations.remove(idx);
                let elapsed = (now - run.start) as f64 / US_PER_SEC;
                run.paused_elapsed = match (anim.paused, run.paused_elapsed) {
                    (true, None) => Some(elapsed),
                    (false, Some(paused)) => { run.start = now - (paused * US_PER_SEC) as i64; None }
                    (_, paused) => paused,
                };
                run.animation = anim.clone();
                Some(run)
            } else {
                keyframes(&anim.name).map(|kf| StyleAnimationRun {
                    animation: anim.clone(), keyframes: kf, start: now, paused_elapsed: anim.paused.then_some(0.0),
                })
            };
            runs.extend(run);
        }
        self.animations = runs;
        let (mut shown, mut running) = (base.clone(), false);
        self.transitions.retain(|tr| match tr.progress(now) {
            Some(p) => { tr.property.interpolate(&tr.from, &base, p, &mut shown); running = true; true }
            None => false,
        });
        for run in &self.animations {
            let (progress, active) = run.progress(now);
            if let Some(p) = progress { let target = shown.clone(); run.apply(p, &target, &mut shown); }
            running |= active && run.paused_elapsed.is_none();
        }
        self.base = Some(base); self.shown = Some(shown.clone()); self.running = running;
        (shown, running)
    }

    pub(crate) fn unchanged_static(&self, style: &CssComputedStyle) -> bool {
        self.transitions.is_empty() && self.animations.is_empty()
            && self.base.as_ref() == Some(style) && self.shown.as_ref() == Some(style)
    }

    pub(crate) fn prune_settled(&mut self, now: i64) -> bool {
        if !crate::motion::effective_motion_enabled() { self.stop_all(); return false; }
        self.transitions.retain(|tr| tr.progress(now).is_some());
        let mut running = !self.transitions.is_empty();
        for run in &self.animations {
            let (_, active) = run.progress(now);
            running |= active && run.paused_elapsed.is_none();
        }
        if !running && self.animations.is_empty() { self.shown = self.base.clone(); }
        self.running = running;
        running
    }

    pub(crate) fn stop_all(&mut self) {
        self.transitions.clear(); self.animations.clear(); self.shown = self.base.clone(); self.running = false;
    }

    pub(crate) fn running(&self) -> bool { self.running }
}

#[cfg(test)]
mod m1_animation_tests {
    use super::*;
    use crate::css::{CssNode, CssState, CssStylesheet, resolve_css};
    use crate::frame_pacing::GdkFrameClock;
    use crate::style_context::StyleContext;
    use crate::widget::WidgetState;
    use std::cell::Cell;
    use std::rc::Rc;

    #[test]
    fn m1_zero_duration_infinite_animation_settles_with_zero_wakeups() {
        let sheet = CssStylesheet::parse(
            "@keyframes flash { from { opacity: 0.2; } to { opacity: 1.0; } } \
             button { animation: flash 0s linear 0s infinite forwards; }",
            0,
        ).unwrap();
        let node = CssNode::new("button", None, &[], CssState::default()).unwrap();
        let base = resolve_css(&[&sheet], &[node]).unwrap();
        let kf = CssKeyframeStyles {
            frames: vec![(0.0, base.clone(), vec![CssAnimatedProperty::Opacity]), (1.0, base.clone(), vec![CssAnimatedProperty::Opacity])],
        };
        let mut animator = StyleAnimator::default();
        let (_, running) = animator.advance(base, 1_000, &|_| Some(kf.clone()));
        assert!(!running, "zero-duration infinite animation must not keep waking frames");
        assert!(!animator.running());
    }

    #[test]
    fn m1_transition_settles_and_stops_frame_clock_wakeups() {
        let now = Rc::new(Cell::new(0_i64));
        let clock_now = now.clone();
        let clock = GdkFrameClock::with_source(move || clock_now.get());
        let scheduled = Rc::new(Cell::new(Some(0_i64)));
        let sched_out = scheduled.clone();
        clock.connect_schedule(move |deadline| sched_out.set(*deadline));

        let widget = WidgetState::new();
        let ctx = StyleContext::new(&widget, "button", None, &[], CssState::default()).unwrap();
        ctx.set_frame_clock(Some(&clock));
        let sheet = Arc::new(CssStylesheet::parse(
            "button { opacity: 0.2; transition: opacity 100ms linear; } button:hover { opacity: 1.0; }",
            0,
        ).unwrap());
        ctx.add_provider(sheet);

        let _ = ctx.capture().unwrap();
        assert_eq!(clock.next_wakeup_us(), None);

        ctx.set_state(CssState { hover: true, ..CssState::default() });
        let mid = ctx.capture().unwrap();
        assert!(mid.computed().opacity < 0.99);
        assert!(clock.next_wakeup_us().is_some(), "active transition must schedule clock");

        now.set(150_000);
        assert!(clock.drive_at(150_000).unwrap());
        assert_eq!(clock.next_wakeup_us(), None, "settled transition must leave zero pending frame clock wakeups");
        assert_eq!(scheduled.get(), None);
    }
}
